//! A mailbox file read as a stream (operator, 2026-11-25: the mail of the last year, from a Google Takeout export kept on
//! the disk, read for employment).
//!
//! Google Takeout exports Gmail as one `.mbox` file (`All mail Including Spam and Trash.mbox`), often tens of
//! gigabytes: it is never loaded whole. Each message is first parsed for its headers only; one outside the window
//! ([`Window`]), or labelled Spam, Trash or Chat by Gmail (`X-Gmail-Labels`), is counted and dropped there. Only a
//! message that is kept is parsed whole, for its text.
//!
//! What a kept message gives ([`Mail`]) is what a classifier of recruiting mail reads: sender (address and name),
//! reply-to, subject, date, the text body (cut to [`BODY_CHARS`]), the labels, whether it carries `List-Unsubscribe`,
//! and the receiving server's authentication results (`Authentication-Results`, SPF, DKIM and DMARC). Nothing is
//! written and nothing is sent: the caller decides what to keep.

use std::io::BufRead;
use std::ops::ControlFlow;

mod links;

pub use links::{linked, links_in, Linked};
pub use mail_parser::decoders::html::html_to_text;
use mail_parser::mailbox::mbox::MessageIterator;
use mail_parser::{Message, MessageParser};

/// Characters of a message's text kept.
pub const BODY_CHARS: usize = 16_000;

/// Gmail's labels whose messages are not read: what the person threw away or Gmail took for spam, and chats.
pub const SKIPPED_LABELS: &[&str] = &["Spam", "Trash", "Chat"];

/// The time window, in UNIX seconds: `since` included, `until` excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub since: i64,
    pub until: i64,
}

impl Window {
    /// The `days` before `now`, up to `now`.
    pub fn last_days(now: i64, days: i64) -> Self {
        Self { since: now - days * 86_400, until: now + 1 }
    }

    /// Everything received up to `now`, however old (operator, 2026-12-04: "todos los emails hasta hoy").
    pub fn until(now: i64) -> Self {
        Self { since: i64::MIN, until: now.saturating_add(1) }
    }

    fn holds(self, at: i64) -> bool {
        at >= self.since && at < self.until
    }
}

/// One result of an authentication method, as the receiving server wrote it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
    None,
    /// Not written, or written with a word that is none of the three above (`softfail`, `neutral`, `temperror`...).
    Unknown,
}

/// SPF, DKIM and DMARC of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Auth {
    pub spf: Verdict,
    pub dkim: Verdict,
    pub dmarc: Verdict,
}

impl Auth {
    pub const UNKNOWN: Auth = Auth { spf: Verdict::Unknown, dkim: Verdict::Unknown, dmarc: Verdict::Unknown };
}

/// What a kept message gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    /// The `Message-ID` without its brackets; a message with none gets `nomid:` and a digest of its sender, date and
    /// subject, so a second read of the same file gives the same id.
    pub id: String,
    /// When it was received (the mbox separator's date), else its `Date`, in UNIX seconds.
    pub at: i64,
    pub from_address: String,
    pub from_name: String,
    pub reply_to: Option<String>,
    pub subject: String,
    pub body: String,
    pub labels: Vec<String>,
    pub list_unsubscribe: bool,
    pub auth: Auth,
    /// Every attachment, in the order the parser lists them.
    pub attachments: Vec<Attachment>,
}

/// One attachment of a message: a part the parser lists as an attachment (a named inline image included, an attached
/// `message/rfc822` too, whose bytes are its source). The text and HTML bodies are not attachments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// The file name the sender gave it; `""` when it has none.
    pub name: String,
    /// Lower-case `type/subtype`; `application/octet-stream` when the part states none.
    pub mime: String,
    /// Whether the sender marked it to be shown inside the message.
    pub inline: bool,
    /// The content, transfer-decoded.
    pub bytes: Vec<u8>,
}

/// The counts of one read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Messages met in the file.
    pub read: u64,
    /// Messages that could not be parsed, or whose date could not be read.
    pub unreadable: u64,
    /// Messages outside the window.
    pub outside: u64,
    /// Messages dropped for one of [`SKIPPED_LABELS`].
    pub skipped: u64,
    /// Messages given to the caller.
    pub kept: u64,
    /// Bytes of the messages met.
    pub bytes: u64,
}

/// What became of one message of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Handed to the caller as a [`Mail`].
    Kept,
    /// Dropped for this one of [`SKIPPED_LABELS`] (as written there).
    Skipped(&'static str),
    /// Received outside the window.
    Outside,
    /// Its headers or its date could not be read, or it could not be parsed whole.
    Unreadable,
}

impl Outcome {
    /// `kept`, `skipped`, `outside` or `unreadable`.
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Kept => "kept",
            Outcome::Skipped(_) => "skipped",
            Outcome::Outside => "outside",
            Outcome::Unreadable => "unreadable",
        }
    }

    /// The label a skipped message was dropped for.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Outcome::Skipped(label) => Some(label),
            _ => None,
        }
    }
}

/// The source of one message of the file, handed over for EVERY message met, whatever became of it.
///
/// `raw` is what the mbox reader gives (mail-parser 1.0.2, `mailbox/mbox.rs`): the lines after the message's `From `
/// separator line up to the next separator, with one `>` taken off each `>From ` line (the qmail unquoting). The separator
/// line itself is not in it: its date is `separator_at`.
#[derive(Debug, Clone)]
pub struct Source<'a> {
    pub raw: &'a [u8],
    /// The date of the separator line in UNIX seconds; 0 when it is missing or does not parse.
    pub separator_at: i64,
    pub outcome: Outcome,
    /// The `Message-ID` without its brackets; for a kept message the id of its [`Mail`]; `None` when the headers could not
    /// be read or it has none.
    pub message_id: Option<String>,
}

/// What [`read_events`] hands the caller.
#[derive(Debug)]
pub enum Event<'a> {
    /// The source of a message, before anything else of it; every message gives one.
    Source(Source<'a>),
    /// A kept message, right after its source.
    Mail(Box<Mail>),
}

fn event(raw: &[u8], separator_at: i64, outcome: Outcome, message_id: Option<String>) -> Event<'_> {
    Event::Source(Source { raw, separator_at, outcome, message_id })
}

/// `*count += by`, checked: a count taken from the file must not wrap (the function's own error type is `io::Error`).
fn bump(count: &mut u64, by: u64) -> std::io::Result<()> {
    *count = count.checked_add(by).ok_or_else(|| std::io::Error::other("a count of the read passed 64 bits"))?;
    Ok(())
}

fn id_of(message: &Message<'_>) -> Option<String> {
    message.message_id().map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned)
}

/// Reads the mbox in `reader`: `each` gets every kept message and may stop the read; `progress` is called every
/// `every` messages met. The counts of what was read.
///
/// # Errors
/// A read of the file that failed: what was read until then was given to `each`.
pub fn read<R: BufRead>(
    reader: R,
    window: Window,
    each: impl FnMut(Mail) -> ControlFlow<()>,
    every: u64,
    progress: impl FnMut(&Counts),
) -> std::io::Result<Counts> {
    read_scoped(reader, window, false, each, every, progress)
}

/// Reads mail with optional Spam and Trash inclusion. Chat is outside either email scope.
///
/// # Errors
/// A read of the file failed. Earlier messages were already handed to the caller.
pub fn read_scoped<R: BufRead>(
    reader: R,
    window: Window,
    include_spam_trash: bool,
    mut each: impl FnMut(Mail) -> ControlFlow<()>,
    every: u64,
    progress: impl FnMut(&Counts),
) -> std::io::Result<Counts> {
    read_events(
        reader,
        window,
        include_spam_trash,
        |event| match event {
            Event::Mail(mail) => each(*mail),
            Event::Source(_) => ControlFlow::Continue(()),
        },
        every,
        progress,
    )
}

/// What [`read_scoped`] reads, with the source of every message handed over too (operator, 2026-12-10: the export file
/// is deleted afterwards, so each message it holds must exist inside the application): for every message met,
/// whatever its label, date or readability, `each` first gets [`Event::Source`] with its bytes and what became of it, then,
/// for a kept message, [`Event::Mail`]. Which messages are kept is exactly what [`read_scoped`] keeps. One message is in
/// memory at a time. `each` may stop the read.
///
/// # Errors
/// A read of the file failed. Earlier messages were already handed to the caller.
pub fn read_events<R: BufRead>(
    reader: R,
    window: Window,
    include_spam_trash: bool,
    mut each: impl FnMut(Event<'_>) -> ControlFlow<()>,
    every: u64,
    mut progress: impl FnMut(&Counts),
) -> std::io::Result<Counts> {
    let parser = MessageParser::new();
    let mut counts = Counts::default();
    for item in MessageIterator::new(reader) {
        let message = item?;
        bump(&mut counts.read, 1)?;
        bump(&mut counts.bytes, message.contents().len() as u64)?;
        if every > 0 && counts.read % every == 0 {
            progress(&counts);
        }
        let separator_at = i64::try_from(message.internal_date()).unwrap_or(0);
        let raw = message.contents();
        let Some(head) = parser.parse_headers(raw) else {
            bump(&mut counts.unreadable, 1)?;
            if each(event(raw, separator_at, Outcome::Unreadable, None)).is_break() {
                break;
            }
            continue;
        };
        let at = if separator_at > 0 { separator_at } else { head.date().map_or(0, |d| d.to_timestamp()) };
        if at <= 0 {
            bump(&mut counts.unreadable, 1)?;
            if each(event(raw, separator_at, Outcome::Unreadable, id_of(&head))).is_break() {
                break;
            }
            continue;
        }
        if !window.holds(at) {
            bump(&mut counts.outside, 1)?;
            if each(event(raw, separator_at, Outcome::Outside, id_of(&head))).is_break() {
                break;
            }
            continue;
        }
        let labels = labels_of(&head);
        // Chat is never read; Spam and Trash unless the caller asked for them. The first label that says so is the one named.
        let skipped_for = labels.iter().find_map(|label| {
            SKIPPED_LABELS
                .iter()
                .find(|skip| label.eq_ignore_ascii_case(skip) && (!include_spam_trash || skip.eq_ignore_ascii_case("Chat")))
                .copied()
        });
        if let Some(skip) = skipped_for {
            bump(&mut counts.skipped, 1)?;
            if each(event(raw, separator_at, Outcome::Skipped(skip), id_of(&head))).is_break() {
                break;
            }
            continue;
        }
        let Some(whole) = parser.parse(raw) else {
            bump(&mut counts.unreadable, 1)?;
            if each(event(raw, separator_at, Outcome::Unreadable, id_of(&head))).is_break() {
                break;
            }
            continue;
        };
        let mail = mail_of(&whole, at, labels);
        if each(event(raw, separator_at, Outcome::Kept, Some(mail.id.clone()))).is_break() {
            break;
        }
        bump(&mut counts.kept, 1)?;
        if each(Event::Mail(Box::new(mail))).is_break() {
            break;
        }
    }
    progress(&counts);
    Ok(counts)
}

/// The text of a header as written, with its folded lines joined; `None` when the message has no such header.
fn header_text(message: &Message<'_>, name: &str) -> Option<String> {
    let raw = message.headers().get(name)?.raw_value();
    let text = String::from_utf8_lossy(raw);
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn labels_of(message: &Message<'_>) -> Vec<String> {
    header_text(message, "X-Gmail-Labels").map(|text| labels(&text)).unwrap_or_default()
}

/// Who a message is addressed to, its `To` and then its `Cc`, each as `name <address>` or the address alone.
pub fn recipients(source: &[u8]) -> Vec<String> {
    let parser = MessageParser::new();
    let Some(head) = parser.parse_headers(source) else { return Vec::new() };
    [head.to(), head.cc()]
        .into_iter()
        .flatten()
        .flat_map(|list| list.mailboxes())
        .filter_map(|m| match (m.name(), m.address()) {
            (Some(name), Some(address)) if !name.trim().is_empty() => Some(format!("{} <{address}>", name.trim())),
            (_, address) => address.map(str::to_owned),
        })
        .collect()
}

/// One message by itself, its RFC 822 source (as Gmail's API gives it with `format=raw`): what [`read`] gives for a kept
/// message. `at` is when it was received (Gmail's own date, UNIX seconds), else, when it is not above 0, its `Date`; the
/// labels are the caller's. `None` when the source cannot be parsed or no date can be read.
pub fn one(source: &[u8], at: i64, labels: Vec<String>) -> Option<Mail> {
    let whole = MessageParser::new().parse(source)?;
    let at = if at > 0 { at } else { whole.date().map_or(0, |d| d.to_timestamp()) };
    if at <= 0 {
        return None;
    }
    Some(mail_of(&whole, at, labels))
}

/// Gmail's API names its labels by id (`INBOX`, `SENT`, `CATEGORY_UPDATES`, `Label_12`); a Takeout export by name (`Inbox`,
/// `Sent`, `Category Updates`, and `Opened` for a read message). The names of `ids` as an export writes them, so a message
/// kept from either reads the same (`Sent` is how the mail store finds what the person sent). A label of the person's own
/// keeps its id: its name is not in the message.
pub fn gmail_labels(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = ids
        .iter()
        .map(|id| {
            let name = match id.as_str() {
                "INBOX" => "Inbox",
                "SENT" => "Sent",
                "DRAFT" => "Drafts",
                "SPAM" => "Spam",
                "TRASH" => "Trash",
                "CHAT" => "Chat",
                "STARRED" => "Starred",
                "IMPORTANT" => "Important",
                "UNREAD" => "Unread",
                "CATEGORY_PERSONAL" => "Category Personal",
                "CATEGORY_SOCIAL" => "Category Social",
                "CATEGORY_PROMOTIONS" => "Category Promotions",
                "CATEGORY_UPDATES" => "Category Updates",
                "CATEGORY_FORUMS" => "Category Forums",
                other => other,
            };
            name.to_owned()
        })
        .collect();
    if !ids.iter().any(|id| id == "UNREAD") {
        out.push("Opened".to_owned());
    }
    out
}

/// The labels of an `X-Gmail-Labels` value: comma-separated, a label with a comma in its name written in double quotes
/// (`Inbox,"Jobs, 2026",Opened`).
pub fn labels(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut current, mut quoted) = (String::new(), false);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    out.push(current);
    out.into_iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect()
}

fn mail_of(message: &Message<'_>, at: i64, labels: Vec<String>) -> Mail {
    let from = message.from().and_then(|f| f.first());
    let from_address = from.as_ref().and_then(|m| m.address()).unwrap_or_default().to_ascii_lowercase();
    let from_name = from.as_ref().and_then(|m| m.name()).unwrap_or_default().to_owned();
    let reply_to = message.reply_to().and_then(|r| r.first()).and_then(|m| m.address().map(str::to_ascii_lowercase));
    let subject = message.subject().unwrap_or_default().to_owned();
    let body = message.body_text(0).map(|b| bounded(&b)).unwrap_or_default();
    let id = match message.message_id() {
        Some(id) if !id.trim().is_empty() => id.trim().to_owned(),
        _ => format!("nomid:{:016x}", fnv1a(&[from_address.as_bytes(), &at.to_le_bytes(), subject.as_bytes()])),
    };
    let auth = authentication(message);
    Mail {
        id,
        at,
        from_address,
        from_name,
        reply_to,
        subject,
        body,
        labels,
        list_unsubscribe: message.headers().contains("List-Unsubscribe"),
        auth,
        attachments: attachments_of(message),
    }
}

/// The attachments of the message's root, as `MessageRef::attachments` lists them (mail-parser 1.0.2,
/// `src/view/message.rs:570`); a part's bytes are `MessagePart::decoded` (`src/view/part.rs:476`), which for a nested
/// `message/rfc822` is the nested message's source.
fn attachments_of(message: &Message<'_>) -> Vec<Attachment> {
    message
        .attachments()
        .map(|part| {
            let mime = match part.content_type() {
                Some(ct) => match ct.subtype() {
                    Some(sub) => format!("{}/{}", ct.ctype(), sub).to_ascii_lowercase(),
                    None => ct.ctype().to_ascii_lowercase(),
                },
                None if part.is_message() => "message/rfc822".to_owned(),
                None => String::new(),
            };
            Attachment {
                name: part.attachment_name().unwrap_or_default().trim().to_owned(),
                mime: if mime.is_empty() { "application/octet-stream".to_owned() } else { mime },
                inline: part.is_inline(),
                bytes: part.decoded().into_owned(),
            }
        })
        .collect()
}

fn bounded(text: &str) -> String {
    text.chars().take(BODY_CHARS).collect()
}

/// A stable digest (FNV-1a, 64 bits) of some byte strings, each followed by a zero byte.
fn fnv1a(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.iter().chain(std::iter::once(&0u8)) {
            h ^= u64::from(*byte);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// The receiving server's results: of the `Authentication-Results` headers, the first one Google's servers wrote
/// (`mx.google.com`), else the first one; [`Auth::UNKNOWN`] with none.
fn authentication(message: &Message<'_>) -> Auth {
    let all: Vec<String> = message
        .headers()
        .iter()
        .filter(|h| h.raw_name().eq_ignore_ascii_case("Authentication-Results"))
        .map(|h| String::from_utf8_lossy(h.raw_value()).split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    let chosen = all.iter().find(|t| t.trim_start().to_ascii_lowercase().starts_with("mx.google.com")).or_else(|| all.first());
    chosen.map_or(Auth::UNKNOWN, |text| auth_of(text))
}

/// SPF, DKIM and DMARC as one `Authentication-Results` value states them (`dkim=pass header.i=...; spf=pass ...`).
pub fn auth_of(text: &str) -> Auth {
    let lower = text.to_ascii_lowercase();
    let verdict = |method: &str| {
        let key = format!("{method}=");
        let mut found = Verdict::Unknown;
        for (at, _) in lower.match_indices(&key) {
            // A method's name starts a clause: it follows the start, a `;` or a space, never a letter (`arc-dkim=`).
            let before = lower[..at].chars().next_back();
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
                continue;
            }
            let word: String = lower[at + key.len()..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            found = match word.as_str() {
                "pass" => Verdict::Pass,
                "fail" | "hardfail" => Verdict::Fail,
                "none" => Verdict::None,
                _ => Verdict::Unknown,
            };
            // DKIM may be written once per signature: a pass among them is a pass.
            if found == Verdict::Pass {
                break;
            }
        }
        found
    };
    Auth { spf: verdict("spf"), dkim: verdict("dkim"), dmarc: verdict("dmarc") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_a_mail_is_addressed_to_is_read_from_to_and_cc() {
        let source = b"From: ana@acme.com\r\nTo: Rui Prado <rui@acme.com>, bo@acme.com\r\nCc: \"Leal, Eva\" <eva@acme.com>\r\nSubject: x\r\n\r\nbody";
        assert_eq!(recipients(source), ["Rui Prado <rui@acme.com>", "bo@acme.com", "Leal, Eva <eva@acme.com>"]);
        assert!(recipients(b"Subject: x\r\n\r\nbody").is_empty());
    }

    /// 2026-11-20 10:00:00 UTC.
    const NOV_20: i64 = 1_795_168_800;

    fn mbox() -> Vec<u8> {
        let mut out = Vec::new();
        // In the window, a recruiter, with Google's results and a second, foreign results header first.
        out.extend_from_slice(b"From 1795168800000000001@xxx Fri Nov 20 10:00:00 +0000 2026\r\n");
        out.extend_from_slice(b"X-Gmail-Labels: Inbox,Category Updates,Opened\r\n");
        out.extend_from_slice(b"Authentication-Results: other.example; spf=fail\r\n");
        out.extend_from_slice(b"Authentication-Results: mx.google.com;\r\n       dkim=pass header.i=@acme.com;\r\n       spf=pass smtp.mailfrom=jobs@acme.com;\r\n       dmarc=pass (p=REJECT) header.from=acme.com\r\n");
        out.extend_from_slice(
            b"From: \"Ana Recruiter\" <Ana@Acme.com>\r\nReply-To: talent@acme.com\r\nSubject: =?UTF-8?Q?Entrevista_t=C3=A9cnica?=\r\n",
        );
        out.extend_from_slice(
            b"Message-ID: <abc@acme.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
        );
        out.extend_from_slice(b"Ol\xc3\xa1, gostar\xc3\xadamos de agendar uma entrevista.\r\n>From the team\r\n\r\n");
        // Two years before: outside the window.
        out.extend_from_slice(b"From 1700000000000000002@xxx Tue Nov 14 22:13:20 +0000 2023\r\n");
        out.extend_from_slice(b"From: old@example.com\r\nSubject: old\r\nDate: Tue, 14 Nov 2023 22:13:20 +0000\r\n\r\nold\r\n\r\n");
        // In the window, in Trash.
        out.extend_from_slice(b"From 1795168900000000003@xxx Fri Nov 20 10:01:40 +0000 2026\r\n");
        out.extend_from_slice(
            b"X-Gmail-Labels: Trash\r\nFrom: x@example.com\r\nSubject: thrown\r\nDate: Fri, 20 Nov 2026 10:01:40 +0000\r\n\r\nx\r\n\r\n",
        );
        // In the window, no Message-ID, an HTML body, List-Unsubscribe.
        out.extend_from_slice(b"From 1795169000000000004@xxx Fri Nov 20 10:03:20 +0000 2026\r\n");
        out.extend_from_slice(b"From: LinkedIn Job Alerts <jobalerts-noreply@linkedin.com>\r\nSubject: 5 new jobs\r\nList-Unsubscribe: <https://www.linkedin.com/u>\r\n");
        out.extend_from_slice(b"Date: Fri, 20 Nov 2026 10:03:20 +0000\r\nContent-Type: text/html\r\n\r\n<p>Rust <b>engineer</b></p>\r\n");
        out
    }

    fn all(window: Window) -> (Vec<Mail>, Counts) {
        let mut kept = Vec::new();
        let counts = read(
            &mbox()[..],
            window,
            |m| {
                kept.push(m);
                ControlFlow::Continue(())
            },
            0,
            |_| {},
        )
        .unwrap();
        (kept, counts)
    }

    #[test]
    fn the_window_and_the_labels_decide_what_is_kept() {
        let (kept, counts) = all(Window::last_days(NOV_20 + 3_600, 365));
        assert_eq!((counts.read, counts.outside, counts.skipped, counts.kept, counts.unreadable), (4, 1, 1, 2, 0));
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn a_kept_message_gives_its_sender_subject_text_labels_and_google_s_results() {
        let (kept, _) = all(Window::last_days(NOV_20 + 3_600, 365));
        let first = &kept[0];
        assert_eq!(first.id, "abc@acme.com");
        assert_eq!(first.at, NOV_20);
        assert_eq!((first.from_address.as_str(), first.from_name.as_str()), ("ana@acme.com", "Ana Recruiter"));
        assert_eq!(first.reply_to.as_deref(), Some("talent@acme.com"));
        assert_eq!(first.subject, "Entrevista técnica");
        assert!(first.body.contains("agendar uma entrevista"), "{}", first.body);
        assert_eq!(first.labels, vec!["Inbox", "Category Updates", "Opened"]);
        assert_eq!(
            first.auth,
            Auth { spf: Verdict::Pass, dkim: Verdict::Pass, dmarc: Verdict::Pass },
            "Google's header, not the first one"
        );
        assert!(!first.list_unsubscribe);
    }

    #[test]
    fn a_message_with_no_id_gets_a_stable_one_and_an_html_body_is_read_as_text() {
        let (a, _) = all(Window::last_days(NOV_20 + 3_600, 365));
        let (b, _) = all(Window::last_days(NOV_20 + 3_600, 365));
        let alert = &a[1];
        assert!(alert.id.starts_with("nomid:"));
        assert_eq!(alert.id, b[1].id);
        assert!(alert.list_unsubscribe);
        assert!(alert.body.contains("Rust") && alert.body.contains("engineer") && !alert.body.contains("<b>"), "{}", alert.body);
    }

    #[test]
    fn each_may_stop_the_read() {
        let mut n = 0;
        let counts = read(
            &mbox()[..],
            Window::last_days(NOV_20 + 3_600, 365),
            |_| {
                n += 1;
                ControlFlow::Break(())
            },
            0,
            |_| {},
        )
        .unwrap();
        assert_eq!((n, counts.kept), (1, 1));
    }

    #[test]
    fn a_quoted_label_keeps_its_comma_and_is_not_taken_for_trash() {
        assert_eq!(labels(r#"Inbox,"Trash, old jobs",Opened"#), vec!["Inbox", "Trash, old jobs", "Opened"]);
        assert_eq!(labels("Spam"), vec!["Spam"]);
        assert_eq!(labels(" , ,"), Vec::<String>::new());
    }

    #[test]
    fn auth_reads_each_method_and_takes_a_pass_among_several_signatures() {
        let a = auth_of("mx.google.com; dkim=fail header.i=@x; dkim=pass header.i=@y; spf=softfail; arc=pass; dmarc=none");
        assert_eq!(a, Auth { spf: Verdict::Unknown, dkim: Verdict::Pass, dmarc: Verdict::None });
        assert_eq!(auth_of("x; arc-dkim=pass").dkim, Verdict::Unknown, "a method inside another name is not that method");
        assert_eq!(auth_of(""), Auth::UNKNOWN);
    }

    #[test]
    fn one_message_reads_as_the_mbox_reads_it_and_falls_back_to_its_date() {
        let source = b"Authentication-Results: mx.google.com; dkim=pass; spf=pass; dmarc=pass\r\nFrom: \"Ana\" <Ana@Acme.com>\r\nSubject: Entrevista\r\nMessage-ID: <x1@acme.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n\r\nOl\xc3\xa1\r\n";
        let m = one(source, NOV_20 + 5, vec!["Inbox".into()]).expect("read");
        assert_eq!(
            (m.id.as_str(), m.at, m.from_address.as_str(), m.subject.as_str()),
            ("x1@acme.com", NOV_20 + 5, "ana@acme.com", "Entrevista")
        );
        assert_eq!((m.body.trim(), m.labels.as_slice()), ("Olá", ["Inbox".to_owned()].as_slice()));
        assert_eq!(m.auth.dkim, Verdict::Pass);
        assert_eq!(one(source, 0, Vec::new()).expect("its Date").at, NOV_20, "no received date: the Date header");
        let undated = b"From: a@b.c\r\nSubject: s\r\n\r\nx\r\n";
        assert_eq!(one(undated, 0, Vec::new()), None, "no date at all");
        assert_eq!(one(undated, 1, Vec::new()).map(|m| m.at), Some(1), "one second after the epoch is a date");
        assert_eq!(one(b"", NOV_20, Vec::new()), None);
    }

    const PDF: &[u8] = b"%PDF-1.4\x00\x01\x02 not really a pdf \xff\xfe";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

    fn base64(bytes: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn a_message_gives_its_attachments_with_their_exact_bytes_and_a_plain_one_gives_none() {
        let source = format!(
            "From: a@example.com\r\nSubject: with files\r\nMessage-ID: <att1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"B1\"\r\n\r\n\
--B1\r\nContent-Type: multipart/related; boundary=\"B2\"\r\n\r\n\
--B2\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>see <img src=\"cid:logo\"></p>\r\n\
--B2\r\nContent-Type: image/PNG; name=\"logo.png\"\r\nContent-Disposition: inline; filename=\"logo.png\"\r\nContent-ID: <logo>\r\nContent-Transfer-Encoding: base64\r\n\r\n{png}\r\n\
--B2--\r\n\
--B1\r\nContent-Type: application/pdf; name=\"cv.pdf\"\r\nContent-Disposition: attachment; filename=\"cv.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{pdf}\r\n\
--B1\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment\r\nContent-Transfer-Encoding: base64\r\n\r\n{pdf}\r\n\
--B1--\r\n",
            png = base64(PNG),
            pdf = base64(PDF)
        );
        let m = one(source.as_bytes(), NOV_20, Vec::new()).expect("read");
        let got: Vec<(&str, &str, bool, &[u8])> =
            m.attachments.iter().map(|a| (a.name.as_str(), a.mime.as_str(), a.inline, a.bytes.as_slice())).collect();
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.contains(&("logo.png", "image/png", true, PNG)), "{got:?}");
        assert!(got.contains(&("cv.pdf", "application/pdf", false, PDF)), "{got:?}");
        assert!(got.contains(&("", "application/octet-stream", false, PDF)), "an unnamed part keeps an empty name: {got:?}");
        assert!(m.body.contains("see"), "the body is still read: {}", m.body);

        let plain = one(b"From: a@example.com\r\nSubject: s\r\nContent-Type: text/plain\r\n\r\nhello\r\n", NOV_20, Vec::new()).unwrap();
        assert!(plain.attachments.is_empty());
    }

    #[test]
    fn an_attached_message_is_an_attachment_whose_bytes_are_its_source() {
        let inner = "From: b@example.com\r\nSubject: inner\r\nMessage-ID: <in@example.com>\r\n\r\ninner text\r\n";
        let source = format!(
            "From: a@example.com\r\nSubject: fwd\r\nMessage-ID: <att2@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"B1\"\r\n\r\n\
--B1\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n\
--B1\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=\"inner.eml\"\r\n\r\n{inner}\r\n\
--B1--\r\n"
        );
        let m = one(source.as_bytes(), NOV_20, Vec::new()).expect("read");
        assert_eq!(m.attachments.len(), 1, "{:?}", m.attachments);
        let a = &m.attachments[0];
        assert_eq!((a.name.as_str(), a.mime.as_str()), ("inner.eml", "message/rfc822"));
        assert_eq!(String::from_utf8_lossy(&a.bytes).trim_end(), inner.trim_end());
    }

    #[test]
    fn gmail_label_ids_read_as_an_export_names_them() {
        let ids = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(gmail_labels(&ids(&["SENT", "CATEGORY_UPDATES", "Label_7"])), ["Sent", "Category Updates", "Label_7", "Opened"]);
        assert_eq!(gmail_labels(&ids(&["INBOX", "UNREAD"])), ["Inbox", "Unread"], "an unread message is not Opened");
        assert_eq!(gmail_labels(&[]), ["Opened"]);
        assert!(gmail_labels(&ids(&["TRASH"])).iter().any(|l| SKIPPED_LABELS.contains(&l.as_str())));
    }

    /// One message of each outcome, each as the bytes between its separator line and the next one.
    fn five_outcomes() -> (Vec<u8>, Vec<Vec<u8>>) {
        let bodies: Vec<Vec<u8>> = vec![
            b"X-Gmail-Labels: Inbox,Opened\r\nFrom: a@example.com\r\nSubject: kept\r\nMessage-ID: <k1@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n\r\nkept body\r\n\r\n".to_vec(),
            b"X-Gmail-Labels: Chat\r\nFrom: b@example.com\r\nSubject: chat\r\nMessage-ID: <c1@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:01 +0000\r\n\r\nchat body\r\n\r\n".to_vec(),
            b"X-Gmail-Labels: Spam\r\nFrom: c@example.com\r\nSubject: spam\r\nMessage-ID: <s1@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:02 +0000\r\n\r\nspam body\r\n\r\n".to_vec(),
            b"From: d@example.com\r\nSubject: old\r\nMessage-ID: <o1@example.com>\r\nDate: Tue, 14 Nov 2023 22:13:20 +0000\r\n\r\nold body\r\n\r\n".to_vec(),
            b"From: e@example.com\r\nSubject: undated\r\n\r\nno date at all\r\n".to_vec(),
        ];
        let separators: [&[u8]; 5] = [
            b"From 1@xxx Fri Nov 20 10:00:00 +0000 2026\r\n",
            b"From 2@xxx Fri Nov 20 10:00:01 +0000 2026\r\n",
            b"From 3@xxx Fri Nov 20 10:00:02 +0000 2026\r\n",
            b"From 4@xxx Tue Nov 14 22:13:20 +0000 2023\r\n",
            b"From nobody@example.com\r\n",
        ];
        let mut file = Vec::new();
        for (separator, body) in separators.iter().zip(&bodies) {
            file.extend_from_slice(separator);
            file.extend_from_slice(body);
        }
        (file, bodies)
    }

    type Handed = Vec<(Outcome, Vec<u8>, Option<String>)>;

    fn handed(file: &[u8], include_spam_trash: bool) -> (Handed, usize, Counts) {
        let mut sources: Handed = Vec::new();
        let mut mails = 0;
        let counts = read_events(
            file,
            Window::last_days(NOV_20 + 3_600, 365),
            include_spam_trash,
            |event| {
                match event {
                    Event::Source(s) => sources.push((s.outcome, s.raw.to_vec(), s.message_id)),
                    Event::Mail(_) => mails += 1,
                }
                ControlFlow::Continue(())
            },
            0,
            |_| {},
        )
        .unwrap();
        (sources, mails, counts)
    }

    #[test]
    fn every_message_of_the_file_hands_over_its_source_whatever_became_of_it() {
        let (file, bodies) = five_outcomes();
        let (sources, mails, counts) = handed(&file, false);
        let outcomes: Vec<Outcome> = sources.iter().map(|s| s.0).collect();
        assert_eq!(outcomes, [Outcome::Kept, Outcome::Skipped("Chat"), Outcome::Skipped("Spam"), Outcome::Outside, Outcome::Unreadable]);
        for (got, want) in sources.iter().zip(&bodies) {
            assert_eq!(
                &got.1, want,
                "{:?}: the message as the reader gives it (these have no `>From` line, so it is also what the file holds)",
                got.0
            );
        }
        let ids: Vec<Option<&str>> = sources.iter().map(|s| s.2.as_deref()).collect();
        assert_eq!(ids, [Some("k1@example.com"), Some("c1@example.com"), Some("s1@example.com"), Some("o1@example.com"), None]);
        assert_eq!(mails, 1, "the messages that become rows are the same as before");
        assert_eq!((counts.read, counts.kept, counts.skipped, counts.outside, counts.unreadable), (5, 1, 2, 1, 1));
        let total: usize = sources.iter().map(|s| s.1.len()).sum();
        assert_eq!(total as u64, counts.bytes, "the bytes handed over are the bytes the iterator counted");
        assert_eq!(total, bodies.iter().map(Vec::len).sum::<usize>());
    }

    #[test]
    fn spam_is_kept_with_the_flag_and_chat_never_and_a_source_still_comes_for_each() {
        let (file, _) = five_outcomes();
        let (sources, mails, counts) = handed(&file, true);
        assert_eq!(sources.len(), 5);
        assert_eq!(sources[2].0, Outcome::Kept, "Spam is read when asked for");
        assert_eq!(sources[1].0, Outcome::Skipped("Chat"));
        assert_eq!((mails, counts.kept, counts.skipped), (2, 2, 1));
    }

    #[test]
    fn a_from_line_quoted_in_the_message_comes_back_without_one_quote_as_the_reader_gives_it() {
        let file = b"From 1@xxx Fri Nov 20 10:00:00 +0000 2026\r\nFrom: a@example.com\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n\r\n>From the team\r\n";
        let (sources, _, _) = handed(file, false);
        assert!(
            sources[0].1.ends_with(b"\r\n\r\nFrom the team\r\n"),
            "the one deviation from the file's bytes: {:?}",
            String::from_utf8_lossy(&sources[0].1)
        );
    }

    #[test]
    fn the_window_until_now_holds_any_age_and_nothing_after_now() {
        let w = Window::until(NOV_20);
        assert!(w.holds(1) && w.holds(NOV_20) && !w.holds(NOV_20 + 1));
        assert_eq!(Window::until(i64::MAX).until, i64::MAX, "no overflow at the edge");
    }
}
