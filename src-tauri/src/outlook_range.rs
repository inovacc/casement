//! The mails of a range of days of Outlook as `.eml` files in one folder, with an index: `/mail save @outlook --since <date> [--until <date>]
//! [--query "<search>"] [--unread] [to <folder>]` (BUGS `B-no-delivery-of-chats-and-mail-by-date-range`, asked by the edenred session).
//!
//! The rows come from the list (`outlook_list.rs`) and each file from the same steps as one mail (`outlook_save.rs`). It runs beside the
//! panel: `/mail` says how far it is and the end arrives as a note.
//!
//! Opening a mail marks it as read, so one that was not read is left out, and said, unless the line asks for those too. A mail whose file is
//! in the folder already is not opened again, so the same line goes on where it stopped. What was not saved is in the index with why.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Webview};

use crate::mail::{say, Running, RUNNING};
use crate::outlook_list::{date, each_tab, iso, parse_as, within, Asked};
use crate::outlook_save::{self as outlook, Row};
use crate::page_file::split_target;

const USAGE: &str = "Use /mail save @outlook --since <2026-12-01> [--until <2026-12-26>] [--query \"<search>\"] [--unread] [to <folder>]. A mail not read yet is left out unless --unread is there: opening it marks it as read.";

/// Mails one line saves at most; the same line again goes on with the rest.
const MOST_MAILS: usize = 200;
/// The rest between two mails: a person's pace.
const PAUSE: Duration = Duration::from_secs(1);
/// Rows that do not open, one after another, before the list is left: the page is no longer the one that was read. A mail that opens and gives
/// no file does not count: Outlook gives none of some invitations.
const MOST_FAILED: usize = 3;

const NOT_READ: &str = "it was not read yet, and opening it marks it as read; --unread saves those too";
const TOO_MANY: &str = "one line saves 200 mails at most; the same line again goes on with the rest";

/// Whether a `/mail save` line asks for a range: its words begin with an option and not with a subject.
pub(crate) fn asks(args: &str) -> bool {
    split_target(args).1.trim_start().starts_with("--")
}

fn parse(args: &str) -> Result<Asked<'_>, String> {
    parse_as(args, USAGE).and_then(|asked| if asked.since.is_some() { Ok(asked) } else { Err(USAGE.to_owned()) })
}

/// The words a file's subject must have to be of `subject`: without the marks of an answer or a forward, which the messages of one
/// conversation do not all have, and none for a mail that has no subject.
fn words(subject: &str) -> Vec<String> {
    let words = outlook::words_of(subject);
    if words == ["sem", "assunto"] {
        return Vec::new();
    }
    let marks = ["re", "res", "fw", "fwd", "enc", "rv", "tr"];
    words.into_iter().skip_while(|w| marks.contains(&w.as_str())).collect()
}

/// Whether a row may hold a mail of the days asked: a conversation shows only its newest message.
fn wanted(row: &Row, asked: &Asked<'_>) -> bool {
    within(&row.when, asked) || row.thread && iso(&row.when).get(..10).and_then(date) >= asked.since
}

/// The id of the mail in a file, and what the index says of it; `None` when it does not read as a mail.
fn entry(path: &Path, row: &Row, tab: Option<&str>, there: bool) -> Option<(String, Value)> {
    let source = std::fs::read(path).ok()?;
    let mail = mailbox::one(&source, 0, Vec::new())?;
    let from = if mail.from_name.is_empty() { mail.from_address } else { format!("{} <{}>", mail.from_name, mail.from_address) };
    let attachments: Vec<&str> = mail.attachments.iter().filter(|a| !a.inline).map(|a| a.name.as_str()).collect();
    let said = json!({
        "file": path.file_name().map(|n| n.to_string_lossy()),
        "subject": mail.subject,
        "from": from,
        "to": mailbox::recipients(&source),
        "date": chrono::DateTime::from_timestamp(mail.at, 0).map(|d| d.to_rfc3339()),
        "attachments": attachments,
        "bytes": source.len(),
        "conversation": row.id,
        "tab": tab,
        "was_there": there,
    });
    Some((mail.id, said))
}

/// One line's work.
struct Run<'a> {
    asked: &'a Asked<'a>,
    folder: &'a Path,
    mails: Vec<Value>,
    left: Vec<Value>,
    /// The files that already answer for a mail: two mails of one minute and one subject are two files.
    taken: HashSet<PathBuf>,
    /// The mails in them, by their id: a file of a mail that is in the index already answers for no other.
    ids: HashSet<String>,
    /// The messages the page gave, by the page's own key.
    done: Vec<String>,
    saved: usize,
    /// Rows that did not open, one after another.
    failed: usize,
}

impl Run<'_> {
    fn leave(&mut self, row: &Row, when: &str, tab: Option<&str>, why: &str) {
        self.left.push(json!({"subject": row.subject, "from": row.who, "when": iso(when), "conversation": row.id, "tab": tab, "why": why}));
    }

    /// The file of the mail shown at `when`, when the folder has one that no other mail answers for.
    fn there(&self, when: &str, words: &[String]) -> Option<PathBuf> {
        let stamp = outlook::stamp(when);
        if stamp.is_empty() {
            return None;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.folder)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("eml")) && !self.taken.contains(p))
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&stamp)))
            .collect();
        files.sort();
        files.into_iter().find(|p| {
            let mail = std::fs::read(p).ok().and_then(|source| mailbox::one(&source, 0, Vec::new()));
            mail.is_some_and(|m| outlook::holds(&m.subject, words) && !self.ids.contains(&m.id))
        })
    }

    /// Takes the file of a mail into the index.
    fn keep(&mut self, path: PathBuf, row: &Row, when: &str, tab: Option<&str>, there: bool) {
        match entry(&path, row, tab, there) {
            Some((id, _)) if self.ids.contains(&id) => {
                self.leave(row, when, tab, "Outlook gave the file of a mail that is in the folder already")
            }
            Some((id, said)) => {
                self.ids.insert(id);
                self.mails.push(said);
            }
            None => self.leave(row, when, tab, "its file does not read as a mail"),
        }
        self.taken.insert(path);
    }

    /// The mails of the list the page shows; whether it was read down to the first day.
    fn part(&mut self, page: &Webview, tab: Option<&str>) -> Result<(bool, usize), String> {
        let asked = self.asked;
        let since = asked.since.map(|d| format!("{d} 0000 "));
        let read = outlook::rows(page, since.as_deref())?;
        let rows: Vec<&Row> = read.rows.iter().filter(|r| wanted(r, asked)).collect();
        for (at, row) in rows.iter().enumerate() {
            say(format!("Saving mails of Outlook{}: {} of {}.", tab.map(|t| format!(", {t}")).unwrap_or_default(), at + 1, rows.len()));
            self.row(page, row, tab);
            if self.failed >= MOST_FAILED {
                for row in &rows[at + 1..] {
                    self.leave(row, &row.when, tab, "the ones before it did not open, so it was not tried");
                }
                break;
            }
        }
        Ok((read.whole, read.rows.len()))
    }

    fn row(&mut self, page: &Webview, row: &Row, tab: Option<&str>) {
        let asked = self.asked;
        let words = words(&row.subject);
        if !row.thread {
            if let Some(path) = self.there(&row.when, &words) {
                return self.keep(path, row, &row.when, tab, true);
            }
        }
        if row.unread && !asked.unread {
            return self.leave(row, &row.when, tab, NOT_READ);
        }
        if self.saved >= MOST_MAILS {
            return self.leave(row, &row.when, tab, TOO_MANY);
        }
        let (times, of) = match outlook::open(page, row) {
            Ok(open) => {
                self.failed = 0;
                open
            }
            Err(why) => {
                self.failed += 1;
                return self.leave(row, &row.when, tab, &why);
            }
        };
        if of > times.len() {
            self.leave(row, &row.when, tab, &format!("the conversation has {of} messages and Outlook showed {}", times.len()));
        }
        for (at, when) in times.iter().enumerate().filter(|(_, when)| within(when, asked)) {
            if let Some(path) = self.there(when, &words).filter(|_| row.thread) {
                self.keep(path, row, when, tab, true);
                continue;
            }
            if self.saved >= MOST_MAILS {
                self.leave(row, when, tab, TOO_MANY);
                continue;
            }
            match outlook::save_message(page, row, &words, at, when, self.folder, &mut self.done) {
                Ok(saved) => {
                    self.saved += 1;
                    self.keep(saved.path, row, when, tab, false);
                }
                Err(why) => self.leave(row, when, tab, &why),
            }
            std::thread::sleep(PAUSE);
        }
    }
}

/// One list as the index tells it.
fn listed(tab: Option<&str>, read: &Result<(bool, usize), String>) -> Value {
    let (whole, seen, why) = match read {
        Ok((whole, seen)) => (*whole, *seen, (!whole).then_some("the list was not read down to the date asked")),
        Err(why) => (false, 0, Some(why.as_str())),
    };
    json!({"tab": tab, "complete": whole, "why": why, "rows_seen": seen})
}

/// The index of the folder.
fn index(asked: &Asked<'_>, lists: Vec<Value>, mails: Vec<Value>, left: Vec<Value>, read_at: &str) -> Value {
    json!({
        "application": "outlook",
        "query": asked.query,
        "since": asked.since.map(|d| d.to_string()),
        "until": asked.until.map(|d| d.to_string()),
        "read_at": read_at,
        "complete": left.is_empty() && !lists.is_empty() && lists.iter().all(|l| l["complete"] == true),
        "lists": lists,
        "mails": mails,
        "not_saved": left,
    })
}

/// What is said at the end.
fn told(all: &Value, path: &Path) -> String {
    let (mails, left, lists) = (outlook::list(&all["mails"]), outlook::list(&all["not_saved"]), outlook::list(&all["lists"]));
    let there = mails.iter().filter(|m| m["was_there"] == true).count();
    let mut lines = vec![format!(
        "{} mails of Outlook are in the folder as .eml files, {there} of them from before{}. The index: {}",
        mails.len(),
        if all["complete"] == true { ": all of what was asked" } else { "; not all of what was asked" },
        path.display()
    )];
    let mut whys: BTreeMap<&str, usize> = BTreeMap::new();
    for mail in left {
        *whys.entry(mail["why"].as_str().unwrap_or_default()).or_default() += 1;
    }
    lines.extend(whys.iter().map(|(why, count)| format!("- {count} not saved: {why}.")));
    lines.extend(
        lists
            .iter()
            .filter(|l| l["complete"] != true)
            .map(|l| format!("- {}: {}.", l["tab"].as_str().unwrap_or("The list"), l["why"].as_str().unwrap_or_default())),
    );
    lines.join("\n")
}

fn save(page: &Webview, asked: &Asked<'_>, folder: &Path) -> Result<(String, usize), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut run = Run {
        asked,
        folder,
        mails: Vec::new(),
        left: Vec::new(),
        taken: HashSet::new(),
        ids: HashSet::new(),
        done: Vec::new(),
        saved: 0,
        failed: 0,
    };
    let parts = match &asked.query {
        Some(query) => vec![(None, outlook::searched(page, query, |any| if any { run.part(page, None) } else { Ok((true, 0)) }))],
        None => each_tab(page, |tab| run.part(page, tab))?,
    };
    let lists = parts.iter().map(|(tab, read)| listed(tab.as_deref(), read)).collect();
    let now = chrono::Local::now();
    let all = index(asked, lists, run.mails, run.left, &now.to_rfc3339());
    let path = folder.join(format!("{} outlook index.json", now.format("%Y-%m-%d %H%M%S")));
    let bytes = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((told(&all, &path), run.saved))
}

/// `/mail save @outlook --since …`: starts the work and says where the files will be.
pub(crate) fn start(app: &AppHandle, args: &str) -> String {
    let (target, folder) = match parse(args) {
        Ok(asked) => (asked.target.to_owned(), asked.folder.unwrap_or_else(|| crate::paths::data(&["mail", "outlook"]))),
        Err(why) => return why,
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return "A mail operation is running; /mail shows how far it is.".to_owned();
    }
    let running = Running;
    say("Reading Outlook's list.".to_owned());
    let answer =
        format!("Saving the mails of those days, about ten a minute. /mail shows how far it is; the files go to {}", folder.display());
    let (app, args) = (app.clone(), args.to_owned());
    tauri::async_runtime::spawn(async move {
        let _running = running;
        let report = outlook::with_page(&app, &target, "save", "mail files saved", "saved", move |page| {
            let asked = parse(&args)?;
            save(page, &asked, &folder)
        })
        .await;
        say(report.clone());
        let _ = app.emit_to("lumi", "mail-import", json!({ "text": report, "done": true }));
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(when: &str, thread: bool) -> Row {
        Row { id: "c1".to_owned(), subject: "Ata".to_owned(), when: when.to_owned(), thread, ..Row::default() }
    }

    fn eml(subject: &str) -> String {
        format!("From: Ana Prado <ana@acme.com>\r\nTo: Rui <rui@acme.com>\r\nDate: Tue, 22 Dec 2026 16:51:00 -0300\r\nSubject: {subject}\r\n\r\nbody")
    }

    fn run<'a>(asked: &'a Asked<'a>, folder: &'a Path) -> Run<'a> {
        Run {
            asked,
            folder,
            mails: Vec::new(),
            left: Vec::new(),
            taken: HashSet::new(),
            ids: HashSet::new(),
            done: Vec::new(),
            saved: 0,
            failed: 0,
        }
    }

    #[test]
    fn a_line_with_options_first_is_a_range_and_needs_its_first_day() {
        assert!(asks("@outlook --since 2026-12-01") && !asks("@outlook Ata de reunião --at 22/12/2026 16:51"));
        let asked = parse(r#"@outlook --since 2026-12-01 --unread --query "ata" to C:\mails"#).unwrap();
        assert!(asked.unread && asked.query.as_deref() == Some("ata") && asked.folder == Some(PathBuf::from(r"C:\mails")));
        assert!(!parse("@outlook --since 2026-12-01").unwrap().unread);
        for bad in [
            r#"@outlook --query "ata""#,
            "@outlook --until 2026-12-01",
            "@outlook --since 2026-12-01 --unreads",
            "@gmail --since 2026-12-01",
        ] {
            assert_eq!(parse(bad), Err(USAGE.to_owned()), "{bad}");
        }
    }

    #[test]
    fn a_conversation_newer_than_the_range_is_opened_and_a_mail_is_not() {
        let asked = parse("@outlook --since 2026-12-10 --until 2026-12-20").unwrap();
        assert!(wanted(&row("Ter, 22/12/2026 16:51", true), &asked) && !wanted(&row("Ter, 22/12/2026 16:51", false), &asked));
        assert!(wanted(&row("Dom, 20/12/2026 23:59", false), &asked) && wanted(&row("Qui, 10/12/2026 00:00", false), &asked));
        assert!(!wanted(&row("Qua, 09/12/2026 23:59", true), &asked) && !wanted(&row("Qua, 09/12/2026 23:59", false), &asked));
        assert!(wanted(&row("", false), &asked) && wanted(&row("", true), &asked));
    }

    #[test]
    fn the_marks_of_an_answer_are_not_words_of_the_subject() {
        assert_eq!(words("RES: Re: Ata de reunião"), ["ata", "de", "reuniao"]);
        assert_eq!(words("Ata re"), ["ata", "re"]);
        assert!(words("(Sem assunto)").is_empty() && words("").is_empty());
    }

    #[test]
    fn a_file_answers_for_one_mail_of_its_minute_and_subject() {
        let folder = crate::stores::TestFolder::new("outlook-range");
        std::fs::create_dir_all(&folder.0).unwrap();
        let asked = parse("@outlook --since 2026-12-01").unwrap();
        let mut run = run(&asked, &folder.0);
        let when = "Ter, 22/12/2026 16:51";
        let file = folder.0.join("2026-12-22 1651 Ata.eml");
        std::fs::write(&file, eml("RE: Ata")).unwrap();
        std::fs::write(folder.0.join("2026-12-22 1651 Outra.eml"), eml("Outra")).unwrap();
        assert_eq!(run.there(when, &words("Ata")), Some(file.clone()));
        assert_eq!(run.there("Ter, 22/12/2026 16:52", &words("Ata")), None);
        assert_eq!(run.there("", &words("Ata")), None);
        run.keep(file, &row(when, false), when, Some("Outros"), true);
        std::fs::write(folder.0.join("2026-12-22 1651 Ata (1).eml"), eml("RE: Ata")).unwrap();
        assert_eq!(run.there(when, &words("Ata")), None, "the second file is of the same mail");
        run.keep(folder.0.join("2026-12-22 1651 Ata (1).eml"), &row(when, false), when, None, false);
        assert!(run.mails.len() == 1 && run.left.len() == 1, "one mail is not told twice");
        let kept = &run.mails[0];
        assert_eq!((kept["from"].as_str(), kept["to"][0].as_str()), (Some("Ana Prado <ana@acme.com>"), Some("Rui <rui@acme.com>")));
        assert_eq!((kept["file"].as_str(), kept["date"].as_str()), (Some("2026-12-22 1651 Ata.eml"), Some("2026-12-22T19:51:00+00:00")));
    }

    #[test]
    fn what_was_not_saved_is_told_and_the_index_is_then_not_whole() {
        let asked = parse("@outlook --since 2026-12-01").unwrap();
        let whole =
            |left: Vec<Value>, read| index(&asked, vec![listed(Some("Outros"), &read)], vec![json!({"was_there": true})], left, "now");
        let all = whole(Vec::new(), Ok((true, 3)));
        assert!(
            all["complete"] == true
                && told(&all, Path::new("i.json")).contains("1 mails")
                && told(&all, Path::new("i.json")).contains(": all of")
        );
        let left = whole(vec![json!({"why": NOT_READ}), json!({"why": NOT_READ})], Ok((true, 3)));
        assert!(left["complete"] == false && told(&left, Path::new("i.json")).contains("2 not saved: it was not read yet"), "{left}");
        let failed = whole(Vec::new(), Err("not drawn".to_owned()));
        assert!(failed["complete"] == false && told(&failed, Path::new("i.json")).contains("Outros: not drawn"), "{failed}");
        assert_eq!(index(&asked, Vec::new(), Vec::new(), Vec::new(), "now")["complete"], false);
    }
}
