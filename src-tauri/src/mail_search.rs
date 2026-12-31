//! `/mail search --from … --since … --until … ["<words>"] [to <folder>]`: the kept mail of one sender or of some days (BUGS
//! `B-mail-search-has-no-sender-or-date`).
//!
//! A search by words alone ranks by meaning and answers a few (`mail.rs`). This one leaves nothing out: every kept message that
//! matches is counted, the newest are shown, and with a folder all of them go in one JSON file. It only reads the archive, so it says
//! up to which day the archive goes: a mail that has not been read in yet is not "no mail".

use std::path::{Path, PathBuf};

use broker::Broker;
use chrono::{NaiveDate, NaiveTime, Utc};
use mail_store::{Hit, Wanted};
use serde_json::{json, Value};

use crate::mail::day;
use crate::outlook_list::date;
use crate::page_file::unquoted;
use crate::stores::MAIL;

const USAGE: &str = "Use /mail search [--from <address, domain or name>] [--since <2026-12-01>] [--until <2026-12-31>] [\"<words>\"] [to <folder>]; a name of several words goes in quotes.";
/// Messages shown in the answer; the file holds them all.
const SHOWN: u32 = 30;

#[derive(Debug, PartialEq, Eq, Default)]
struct Asked {
    from: String,
    since: Option<NaiveDate>,
    until: Option<NaiveDate>,
    words: String,
    folder: Option<PathBuf>,
}

/// Whether a search names a sender or days; any other line is a search by words, as before.
pub(crate) fn asks(args: &str) -> bool {
    let word = args.split_whitespace().next().unwrap_or_default();
    matches!(word, "--from" | "--since" | "--until")
}

/// The next value of a line, in quotes or one word, and what is left.
fn value(text: &str) -> Option<(&str, &str)> {
    let (value, left) = match text.strip_prefix('"') {
        Some(inner) => inner.split_once('"')?,
        None => text.split_once(char::is_whitespace).unwrap_or((text, "")),
    };
    (!value.trim().is_empty()).then(|| (value.trim(), left.trim()))
}

fn parse(args: &str) -> Option<Asked> {
    let mut asked = Asked::default();
    let mut rest = args.trim();
    while !rest.is_empty() {
        if rest.starts_with('"') {
            let (words, left) = value(rest).filter(|_| asked.words.is_empty())?;
            asked.words = words.to_owned();
            rest = left;
            continue;
        }
        let (word, after) = rest.split_once(char::is_whitespace)?;
        let after = after.trim_start();
        if word == "to" {
            asked.folder = Some(unquoted(after).map(PathBuf::from).filter(|f| f.is_absolute())?);
            break;
        }
        let (said, left) = value(after)?;
        match word {
            "--from" => asked.from = said.to_owned(),
            "--since" => asked.since = Some(date(said)?),
            "--until" => asked.until = Some(date(said)?),
            _ => return None,
        }
        rest = left;
    }
    Some(asked)
}

/// The days are UTC, as the mail's days are told everywhere.
fn wanted(asked: &Asked) -> Wanted<'_> {
    let start = |d: NaiveDate| d.and_time(NaiveTime::MIN).and_utc().timestamp();
    Wanted {
        from: &asked.from,
        since: asked.since.map_or(i64::MIN, start),
        until: asked.until.and_then(|d| d.succ_opt()).map_or(i64::MAX, start),
        words: &asked.words,
    }
}

/// What the file holds.
fn told(asked: &Asked, hits: &[Hit], newest: Option<i64>, read_at: &str) -> Value {
    let mails: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "id": h.message_id,
                "date": chrono::DateTime::from_timestamp(h.received_at, 0).map(|d| d.to_rfc3339()),
                "from": h.from_address,
                "name": h.from_name,
                "subject": h.subject,
                "class": h.class,
                "start": h.snippet,
            })
        })
        .collect();
    json!({
        "from": asked.from,
        "since": asked.since.map(|d| d.to_string()),
        "until": asked.until.map(|d| d.to_string()),
        "words": asked.words,
        "days_are": "UTC",
        "read_at": read_at,
        "archive_newest": newest.map(day),
        "count": mails.len(),
        "mails": mails,
    })
}

/// Writes the file, whole or not at all.
fn write(path: &Path, said: &Value) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let part = path.with_extension("part");
    let bytes = serde_json::to_vec_pretty(said).map_err(|e| e.to_string())?;
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path)).map_err(failed)
}

/// The search of a line and its answer.
pub(crate) fn run(broker: &Broker, args: &str) -> String {
    let Some(asked) = parse(args) else { return USAGE.to_owned() };
    let limit = if asked.folder.is_some() { u32::MAX } else { SHOWN };
    let read = broker.shell_read(MAIL, |conn| {
        let (total, hits) = mail_store::search_within(conn, &wanted(&asked), limit).map_err(|e| e.to_string())?;
        let (_, span) = mail_store::counts(conn).map_err(|e| e.to_string())?;
        Ok((total, hits, span.map(|(_, newest)| newest)))
    });
    let (total, hits, newest) = match read {
        Ok(read) => read,
        Err(why) => return format!("The mail could not be searched ({why})."),
    };
    let until = newest.map_or_else(|| "The archive is empty.".to_owned(), |at| format!("The archive goes up to {}.", day(at)));
    let mut out = match total {
        0 => return format!("No kept message matches. {until}"),
        n => format!("{n} messages match. {until}"),
    };
    if let Some(folder) = &asked.folder {
        let path = folder.join(format!("{} mail search.json", chrono::Local::now().format("%Y-%m-%d %H%M%S")));
        match write(&path, &told(&asked, &hits, newest, &Utc::now().to_rfc3339())) {
            Ok(()) => out.push_str(&format!(" All of them are in {}", path.display())),
            Err(why) => return format!("{out} The list could not be written ({why})."),
        }
    } else if total > hits.len() as u64 {
        out.push_str(&format!(" The newest {}; with `to <folder>`, all of them in a file:", hits.len()));
    }
    for h in hits.iter().take(SHOWN as usize) {
        let who = if h.from_name.is_empty() { h.from_address.clone() } else { format!("{} <{}>", h.from_name, h.from_address) };
        out.push_str(&format!("\n{} · {who} · {}", day(h.received_at), h.subject));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn message(id: &str, at: i64, from: &str, name: &str, subject: &str) -> mail_store::Message {
        mail_store::Message {
            message_id: id.into(),
            received_at: at,
            from_address: from.into(),
            from_name: name.into(),
            reply_to: None,
            subject: subject.into(),
            body: "the invoice of the month".into(),
            labels: Vec::new(),
            unsubscribe: false,
            spf: String::new(),
            dkim: String::new(),
            dmarc: String::new(),
            class: String::new(),
            source: String::new(),
        }
    }

    #[test]
    fn a_line_names_its_sender_its_days_its_words_and_its_folder() {
        assert!(asks("--from x@y") && asks("--since 2026-12-01") && !asks("from x@y") && !asks("invoice --from") && !asks(""));
        let day = |text: &str| text.parse().ok();
        assert_eq!(
            parse("--from \"Ana Maria\" --since 2026-12-01 --until 31/12/2026 \"invoice of\" to \"C:\\my lists\""),
            Some(Asked {
                from: "Ana Maria".into(),
                since: day("2026-12-01"),
                until: day("2026-12-31"),
                words: "invoice of".into(),
                folder: Some("C:\\my lists".into()),
            })
        );
        assert_eq!(parse("--from shop.example"), Some(Asked { from: "shop.example".into(), ..Asked::default() }));
        for bad in
            ["--from", "--from \"\"", "--from \"open", "--since yesterday", "--from a b", "--from a \"b\" \"c\"", "--from a to lists"]
        {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_answer_counts_them_all_and_the_file_holds_them_all() {
        let folder = TestFolder::new("mail-search");
        let broker = broker_in(folder.0.clone());
        // 20 November 2026, 00:00 UTC.
        let start = 1_795_132_800;
        let mut mails: Vec<_> = (0..31).map(|n| message(&format!("{n}@x"), start + n, "news@shop.example", "Shop", "Offer")).collect();
        mails.push(message("next@x", start + 86_400, "news@shop.example", "Shop", "The day after"));
        mails.push(message("other@x", start, "ana@mail.example", "Ana", "Dinner"));
        broker.shell_write(MAIL, "test", "test", |conn| mail_store::put(conn, &mails).map(|n| ((), n)).map_err(|e| e.to_string())).unwrap();

        let line = "--from shop.example --since 2026-11-20 --until 2026-11-20";
        let said = run(&broker, line);
        assert!(said.starts_with("31 messages match. The archive goes up to 2026-11-21. The newest 30;"), "{said}");
        assert_eq!(said.lines().count(), 31, "{said}");
        assert!(!said.contains("Dinner") && !said.contains("The day after"), "{said}");

        let out = folder.0.join("lists");
        let said = run(&broker, &format!("{line} \"invoice\" to \"{}\"", out.display()));
        assert!(said.contains("All of them are in"), "{said}");
        let file = std::fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
        let list: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!((list["count"].as_u64(), list["mails"].as_array().map(Vec::len)), (Some(31), Some(31)));
        assert_eq!(list["archive_newest"], "2026-11-21");

        assert_eq!(run(&broker, "--from nobody"), "No kept message matches. The archive goes up to 2026-11-21.");
    }
}
