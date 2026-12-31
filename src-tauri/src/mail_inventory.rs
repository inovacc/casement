//! `/mail inventory`: who writes, and which sites the mail links to (BACKLOG B-152).
//!
//! For the days asked it reads every kept message, and the source of every message an import left out (Spam, Trash), and writes one
//! JSON file: the domains of the senders and the domains the bodies link to, each with its messages, its first and last day, its
//! labels and its hosts. No person's address, no subject and no text goes in the file. A link that passes through a sender's click
//! counter names the counter's site: nothing is opened to follow it.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use broker::Broker;
use chrono::{NaiveDate, NaiveTime, Utc};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Url};

use crate::mail::{day, say, source_path, sources_root, Running, RUNNING};
use crate::outlook_list::date;
use crate::page_file::unquoted;
use crate::site_map::domain::registrable_domain;
use crate::stores::MAIL;

const USAGE: &str = "Use /mail inventory [--since <2019-01-01>] [--until <2026-12-31>] [to <folder>]; with no day, the whole archive.";
/// Messages read from the store at a time.
const PAGE: u32 = 200;
/// Messages between two progress notes.
const EVERY: u64 = 2_000;
/// Google's chats in a mail export: not mail.
const CHAT: &str = "Chat";

#[derive(Debug, PartialEq, Eq, Default)]
struct Asked {
    since: Option<NaiveDate>,
    until: Option<NaiveDate>,
    folder: Option<PathBuf>,
}

fn parse(args: &str) -> Option<Asked> {
    let mut asked = Asked::default();
    let mut rest = args.trim();
    while !rest.is_empty() {
        let (word, after) = rest.split_once(char::is_whitespace)?;
        let after = after.trim_start();
        if word == "to" {
            asked.folder = Some(unquoted(after).map(PathBuf::from).filter(|f| f.is_absolute())?);
            break;
        }
        let (value, left) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
        match word {
            "--since" => asked.since = Some(date(value)?),
            "--until" => asked.until = Some(date(value)?),
            _ => return None,
        }
        rest = left.trim();
    }
    Some(asked)
}

/// The days asked as UNIX seconds, the end not included; the days are UTC, as the mail's days are told everywhere.
fn range(asked: &Asked) -> (i64, i64) {
    let start = |d: NaiveDate| d.and_time(NaiveTime::MIN).and_utc().timestamp();
    (asked.since.map_or(i64::MIN, start), asked.until.and_then(|d| d.succ_opt()).map_or(i64::MAX, start))
}

/// What is known of one domain.
#[derive(Debug, Default)]
struct Seen {
    messages: u64,
    first: i64,
    last: i64,
    labels: BTreeMap<String, u64>,
    hosts: BTreeSet<String>,
}

#[derive(Debug, Default)]
struct Domains(BTreeMap<String, Seen>);

impl Domains {
    /// Counts one message for each domain of `hosts`, once however many of its hosts or links the message has.
    fn add(&mut self, hosts: impl IntoIterator<Item = String>, at: i64, labels: &[&str]) {
        let mut met: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for host in hosts {
            met.entry(registrable_domain(&host).unwrap_or_else(|| host.clone())).or_default().insert(host);
        }
        for (domain, hosts) in met {
            let seen = self.0.entry(domain).or_insert_with(|| Seen { first: at, last: at, ..Seen::default() });
            seen.messages += 1;
            seen.first = seen.first.min(at);
            seen.last = seen.last.max(at);
            seen.hosts.extend(hosts);
            for label in labels {
                *seen.labels.entry((*label).to_owned()).or_default() += 1;
            }
        }
    }

    /// The domain with more messages first.
    fn told(&self) -> Vec<Value> {
        let mut all: Vec<_> = self.0.iter().collect();
        all.sort_by_key(|(_, seen)| std::cmp::Reverse(seen.messages));
        all.into_iter()
            .map(|(domain, s)| {
                json!({"domain": domain, "messages": s.messages, "first": day(s.first), "last": day(s.last), "labels": s.labels,
                    "hosts": s.hosts})
            })
            .collect()
    }
}

/// The host a sender's address names.
fn sender_host(address: &str) -> Option<String> {
    address.rsplit_once('@').map(|(_, host)| host.trim().to_ascii_lowercase()).filter(|host| !host.is_empty())
}

/// The host of a web link; `None` for a `mailto:`, a relative one or one that is no address.
fn link_host(link: &str) -> Option<String> {
    let url = Url::parse(link).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    url.host_str().map(|host| host.trim_end_matches('.').to_owned()).filter(|host| !host.is_empty())
}

#[derive(Debug, Default)]
struct Found {
    senders: Domains,
    sites: Domains,
    /// Kept messages of the range, and among them those with no source kept and those whose source could not be read: of both, only
    /// the addresses written in their text are listed.
    kept: u64,
    without_source: u64,
    source_not_read: u64,
    /// Messages of the range the archive does not keep, read from their source, and the sources that gave no message or no date.
    left_out: u64,
    left_out_not_read: u64,
    without_sender: u64,
}

impl Found {
    fn add(&mut self, from: &str, at: i64, labels: &[&str], links: &[String]) {
        let sender = sender_host(from);
        if sender.is_none() {
            self.without_sender += 1;
        }
        self.senders.add(sender, at, labels);
        self.sites.add(links.iter().filter_map(|link| link_host(link)), at, labels);
    }
}

/// The source kept in the file of `hash`; `None` when the file is missing, damaged or not of the size recorded.
fn source_of(root: &Path, hash: &str, bytes: u64) -> Option<mailbox::Linked> {
    let file = File::open(source_path(root, hash)).ok()?;
    let mut raw = Vec::new();
    flate2::bufread::GzDecoder::new(BufReader::new(file)).take(bytes.checked_add(1)?).read_to_end(&mut raw).ok()?;
    (u64::try_from(raw.len()).ok()? == bytes).then(|| mailbox::linked(&raw)).flatten()
}

/// Reads the messages from `since` to just before `until`; `progress` hears how many every [`EVERY`].
fn read(broker: &Broker, root: &Path, (since, until): (i64, i64), progress: impl Fn(u64)) -> Result<Found, String> {
    let mut found = Found::default();
    let mut after = 0;
    loop {
        let page = broker.shell_read(MAIL, |conn| mail_store::held_between(conn, since, until, after, PAGE).map_err(|e| e.to_string()))?;
        let Some(last) = page.last() else { break };
        after = last.row;
        for m in &page {
            let source = m.source.as_ref().map(|(hash, bytes)| source_of(root, hash, *bytes));
            match &source {
                None => found.without_source += 1,
                Some(None) => found.source_not_read += 1,
                Some(Some(_)) => {}
            }
            let links = source.flatten().map_or_else(|| mailbox::links_in(&m.body), |read| read.links);
            let labels: Vec<&str> = m.labels.split(',').filter(|l| !l.is_empty()).collect();
            found.add(&m.from_address, m.received_at, &labels, &links);
            found.kept += 1;
            if found.kept.is_multiple_of(EVERY) {
                progress(found.kept);
            }
        }
    }
    let mut after = String::new();
    let mut met = HashSet::new();
    let mut not_read: Vec<Option<String>> = Vec::new();
    loop {
        let page = broker.shell_read(MAIL, |conn| mail_store::left_out_after(conn, &after, PAGE).map_err(|e| e.to_string()))?;
        let Some(last) = page.last() else { break };
        after.clone_from(&last.hash);
        for s in page {
            let inside = |at: i64| at >= since && at < until;
            if s.label.as_deref() == Some(CHAT) || s.separator_at.is_some_and(|at| !inside(at)) {
                continue;
            }
            // Two exports hold the same message, each with its own source: one that was read is enough.
            if s.message_id.as_ref().is_some_and(|id| met.contains(id)) {
                continue;
            }
            let Some((read, at)) = source_of(root, &s.hash, s.bytes).and_then(|read| s.separator_at.or(read.at).map(|at| (read, at)))
            else {
                not_read.push(s.message_id);
                continue;
            };
            if inside(at) {
                found.add(&read.from_address, at, s.label.as_deref().as_slice(), &read.links);
                found.left_out += 1;
                met.extend(s.message_id);
            }
        }
    }
    let lost = not_read.iter().filter(|id| id.as_ref().is_none_or(|id| !met.contains(id))).count();
    found.left_out_not_read = lost as u64;
    Ok(found)
}

/// What the file holds.
fn told(asked: &Asked, found: &Found, read_at: &str) -> Value {
    json!({
        "since": asked.since.map(|d| d.to_string()),
        "until": asked.until.map(|d| d.to_string()),
        "days_are": "UTC",
        "read_at": read_at,
        "messages": {
            "kept": found.kept,
            "kept_with_no_source": found.without_source,
            "kept_whose_source_could_not_be_read": found.source_not_read,
            "left_out_of_the_archive": found.left_out,
            "left_out_and_not_read": found.left_out_not_read,
            "without_sender": found.without_sender,
        },
        "limits": [
            "of a message with no source, or whose source could not be read, only the addresses written in its text are listed",
            "a link that passes through a sender's click counter names the counter's site",
            "a message left out of the archive that could not be read has no known day, so it is counted whatever the days asked",
            "what the mail service had already emptied from Spam and Trash is not here",
        ],
        "senders": found.senders.told(),
        "sites": found.sites.told(),
    })
}

/// Reads and writes the file, whole or not at all.
fn write(broker: &Broker, root: &Path, asked: &Asked, path: &Path) -> Result<String, String> {
    let found = read(broker, root, range(asked), |n| say(format!("Reading who writes and which sites the mail links to: {n} messages.")))?;
    let bytes = serde_json::to_vec_pretty(&told(asked, &found, &Utc::now().to_rfc3339())).map_err(|e| e.to_string())?;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path)).map_err(failed)?;
    let short = found.without_source + found.source_not_read;
    let mut words = format!(
        "{} sender domains and {} linked domains, of {} kept messages and {} the archive left out (Spam, Trash): {}",
        found.senders.0.len(),
        found.sites.0.len(),
        found.kept,
        found.left_out,
        path.display()
    );
    if short > 0 {
        words.push_str(&format!("\nOf {short} messages with no readable source only the addresses written in their text are listed."));
    }
    if found.left_out_not_read > 0 {
        words.push_str(&format!(
            "\n{} messages the archive left out could not be read, so their days are not known.",
            found.left_out_not_read
        ));
    }
    Ok(words)
}

/// `/mail inventory …`: starts the reading and says where the file will be; its end arrives as a note.
pub(crate) fn start(app: &AppHandle, broker: &Arc<Broker>, args: &str) -> String {
    let Some(asked) = parse(args) else { return USAGE.to_owned() };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return "A mail operation is running; /mail shows how far it is.".to_owned();
    }
    let folder = asked.folder.clone().unwrap_or_else(|| crate::paths::data(&["mail", "inventory"]));
    let path = folder.join(format!("{} mail inventory.json", chrono::Local::now().format("%Y-%m-%d %H%M%S")));
    let answer = format!(
        "Reading who writes and which sites the mail links to: minutes. /mail shows how far it is; the list will be in {}",
        path.display()
    );
    let (app, broker) = (app.clone(), Arc::clone(broker));
    let spawned = std::thread::Builder::new().name("mail-inventory".into()).spawn(move || {
        let _running = Running;
        let started = crate::history::stamp(Utc::now());
        let report = write(&broker, &sources_root(), &asked, &path)
            .unwrap_or_else(|why| format!("The inventory of the mail stopped ({why}); no list was written."));
        say(report.clone());
        crate::app_state::note_ran(&app, "gmail", "inventory", &started, &report);
        let _ = app.emit_to("lumi", "mail-import", json!({ "text": report, "done": true }));
    });
    match spawned {
        Ok(_) => answer,
        Err(why) => {
            RUNNING.store(false, Ordering::SeqCst);
            format!("The inventory of the mail could not start: {why}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn date_of(text: &str) -> Option<NaiveDate> {
        text.parse().ok()
    }

    #[test]
    fn a_line_names_its_days_and_its_folder() {
        assert_eq!(parse(""), Some(Asked::default()));
        assert_eq!(
            parse("--since 2019-01-01 --until 2026-12-31 to \"C:\\my lists\""),
            Some(Asked { since: date_of("2019-01-01"), until: date_of("2026-12-31"), folder: Some("C:\\my lists".into()) })
        );
        for bad in ["--since", "--since yesterday", "2019-01-01", "--from 2019-01-01", "to lists", "to"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_last_day_asked_is_inside_and_the_next_is_not() {
        let asked = Asked { since: date_of("2026-11-20"), until: date_of("2026-11-20"), folder: None };
        assert_eq!(range(&asked), (1_795_132_800, 1_795_132_800 + 86_400));
        assert_eq!(range(&Asked::default()), (i64::MIN, i64::MAX));
    }

    #[test]
    fn a_host_is_read_from_a_sender_and_from_a_web_link_only() {
        assert_eq!(sender_host("news@Mail.Shop.example").as_deref(), Some("mail.shop.example"));
        assert_eq!((sender_host(""), sender_host("nobody"), sender_host("a@")), (None, None, None));
        assert_eq!(link_host("HTTPS://user@www.Shop.example.:8443/x?u=https://other.example").as_deref(), Some("www.shop.example"));
        for no in ["mailto:a@shop.example", "/relative", "#top", "", "https://", "tel:123"] {
            assert_eq!(link_host(no), None, "{no}");
        }
    }

    /// One message of an export: its labels, sender, id, hour of 20 November 2026 and HTML.
    fn entry(labels: &str, from: &str, id: &str, hour: u8, html: &str) -> String {
        format!(
            "From {hour}@xxx Fri Nov 20 {hour}:00:00 +0000 2026\r\nX-Gmail-Labels: {labels}\r\nFrom: {from}\r\nSubject: private words\r\n\
Message-ID: <{id}@x>\r\nDate: Fri, 20 Nov 2026 {hour}:00:00 +0000\r\nContent-Type: text/html\r\n\r\n{html}\r\n\r\n"
        )
    }

    #[test]
    fn the_file_counts_each_message_once_per_domain_spam_too_and_holds_no_words_of_the_mail() {
        let folder = TestFolder::new("mail-inventory");
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let (file, root) = (folder.0.join("all.mbox"), folder.0.join("sources"));
        let mbox = [
            entry(
                "Inbox,Opened",
                "news@mail.shop.com",
                "one",
                10,
                "secret <a href=\"https://www.shop.com/a\">a</a><a href=https://shop.com/b>b</a>",
            ),
            entry(
                "Inbox",
                "person@gmail.com",
                "two",
                11,
                "see <a href=\"https://www.shop.com\">it</a>, write to <a href=\"mailto:x@y.com\">me</a>",
            ),
            entry("Spam", "win@prize.net", "three", 12, "<a href=\"http://prize.net/go\">go</a>"),
            entry("Spam", "win@prize.net", "three", 12, "<a href=\"http://prize.net/again\">go</a>"),
            entry("Chat", "friend@gmail.com", "four", 13, "<a href=\"https://chat.example.org\">x</a>"),
        ]
        .concat();
        std::fs::write(&file, mbox).unwrap();
        let now = 1_795_132_800 + 86_400;
        crate::mail::import(&broker, &file, now, "t-1", false, &folder.0.join("files"), &root, |_| {}).unwrap();

        let path = folder.0.join("lists").join("list.json");
        let said = write(&broker, &root, &Asked::default(), &path).unwrap();
        assert!(said.starts_with("3 sender domains and 2 linked domains, of 2 kept messages and 1 the archive left out"), "{said}");
        let text = std::fs::read_to_string(&path).unwrap();
        for private in ["secret", "private words", "person@", "news@"] {
            assert!(!text.contains(private), "{private}");
        }
        let list: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            list["sites"],
            json!([
                {"domain": "shop.com", "messages": 2, "first": "2026-11-20", "last": "2026-11-20", "labels": {"Inbox": 2, "Opened": 1},
                    "hosts": ["shop.com", "www.shop.com"]},
                {"domain": "prize.net", "messages": 1, "first": "2026-11-20", "last": "2026-11-20", "labels": {"Spam": 1}, "hosts": ["prize.net"]},
            ])
        );
        assert_eq!((&list["messages"]["kept"], &list["messages"]["kept_with_no_source"]), (&json!(2), &json!(0)));

        // The spam came twice. With its first copy gone, the second one is read.
        let copies = broker.shell_read(MAIL, |conn| mail_store::left_out_after(conn, "", 9).map_err(|e| e.to_string())).unwrap();
        let spam: Vec<_> = copies.iter().filter(|s| s.label.as_deref() == Some("Spam")).collect();
        assert_eq!(spam.len(), 2);
        std::fs::remove_file(source_path(&root, &spam[0].hash)).unwrap();
        let found = read(&broker, &root, range(&Asked::default()), |_| {}).unwrap();
        assert_eq!((found.left_out, found.left_out_not_read), (1, 0));

        // A source that is gone: the message is still counted, and the list says so.
        std::fs::remove_dir_all(&root).unwrap();
        let found = read(&broker, &root, range(&Asked::default()), |_| {}).unwrap();
        assert_eq!((found.kept, found.source_not_read, found.left_out, found.left_out_not_read), (2, 2, 0, 2));
        assert_eq!(found.senders.0.len(), 2);
        // A source that cannot be read has no known day, so it is told whatever the days asked.
        let empty = read(&broker, &root, (0, 1), |_| {}).unwrap();
        assert_eq!((empty.kept, empty.left_out, empty.left_out_not_read), (0, 0, 2));
    }
}
