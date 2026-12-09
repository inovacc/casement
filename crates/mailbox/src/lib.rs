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
    mut progress: impl FnMut(&Counts),
) -> std::io::Result<Counts> {
    let parser = MessageParser::new();
    let mut counts = Counts::default();
    for item in MessageIterator::new(reader) {
        let message = item?;
        counts.read += 1;
        counts.bytes += message.contents().len() as u64;
        if every > 0 && counts.read % every == 0 {
            progress(&counts);
        }
        let separator_at = i64::try_from(message.internal_date()).unwrap_or(0);
        let raw = message.contents();
        let Some(head) = parser.parse_headers(raw) else {
            counts.unreadable += 1;
            continue;
        };
        let at = if separator_at > 0 { separator_at } else { head.date().map_or(0, |d| d.to_timestamp()) };
        if at <= 0 {
            counts.unreadable += 1;
            continue;
        }
        if !window.holds(at) {
            counts.outside += 1;
            continue;
        }
        let labels = labels_of(&head);
        if labels.iter().any(|label| {
            label.eq_ignore_ascii_case("Chat")
                || (!include_spam_trash && SKIPPED_LABELS.iter().any(|skip| label.eq_ignore_ascii_case(skip)))
        }) {
            counts.skipped += 1;
            continue;
        }
        let Some(whole) = parser.parse(raw) else {
            counts.unreadable += 1;
            continue;
        };
        counts.kept += 1;
        if each(mail_of(&whole, at, labels)).is_break() {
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
    }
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

    #[test]
    fn gmail_label_ids_read_as_an_export_names_them() {
        let ids = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(gmail_labels(&ids(&["SENT", "CATEGORY_UPDATES", "Label_7"])), ["Sent", "Category Updates", "Label_7", "Opened"]);
        assert_eq!(gmail_labels(&ids(&["INBOX", "UNREAD"])), ["Inbox", "Unread"], "an unread message is not Opened");
        assert_eq!(gmail_labels(&[]), ["Opened"]);
        assert!(gmail_labels(&ids(&["TRASH"])).iter().any(|l| SKIPPED_LABELS.contains(&l.as_str())));
    }

    #[test]
    fn the_window_until_now_holds_any_age_and_nothing_after_now() {
        let w = Window::until(NOV_20);
        assert!(w.holds(1) && w.holds(NOV_20) && !w.holds(NOV_20 + 1));
        assert_eq!(Window::until(i64::MAX).until, i64::MAX, "no overflow at the edge");
    }
}
