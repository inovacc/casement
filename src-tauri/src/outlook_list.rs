//! The mails of Outlook's inbox since a date, or of a search, as one JSON file: `/mail list @outlook [--query "<search>"]
//! [--since <date>] [--until <date>] [to <folder>]` (asked by the edenred and legein sessions, 2026-12-24 and 2026-12-26).
//!
//! Nothing is opened, so nothing is marked as read. A reading that did not reach its date says so, and one that failed is never an
//! empty list.
//!
//! Read in the live page on 2026-12-26, before this was written:
//!
//! - The inbox has two tabs, "Destaques" and "Outros", each with a list of its own; one tab went down 143 rows and four months in 22 s.
//! - Every row has its date, a conversation's too (its newest message). `data-convid` was the same for nine of nine rows after a reload.
//!   It names the conversation: a new answer keeps the id and changes the date.
//! - A search that finds nothing says so in `#MailList`; a list that did not load says nothing.

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

use crate::outlook_save::{self as outlook, Read, Row};
use crate::page_file::{split_target, unquoted};
use crate::site_map::run::eval;

const USAGE: &str = "Use /mail list @outlook [--query \"<search>\"] [--since <2026-12-01>] [--until <2026-12-26>] [to <folder>], with --since or --query at least.";

/// The tabs of the inbox and which one is chosen; none in a search or in a folder without them.
const TABS: &str = r"return{tabs:[...document.querySelectorAll('[role=tab]')].filter(t=>/^(Destaques|Outros)$/.test(n(t.innerText)))
.map(t=>({name:n(t.innerText),on:t.getAttribute('aria-selected')==='true'}))}";
const CHOOSE: &str = "return one([...document.querySelectorAll('[role=tab]')].filter(t=>n(t.innerText)===name))";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Asked<'a> {
    pub(crate) target: &'a str,
    pub(crate) query: Option<String>,
    pub(crate) since: Option<NaiveDate>,
    pub(crate) until: Option<NaiveDate>,
    /// Mails not read yet too (`outlook_range.rs`); a list opens none and has no such word.
    pub(crate) unread: bool,
    pub(crate) folder: Option<PathBuf>,
}

/// `2026-12-01`, or `01/12/2026` as Outlook writes it.
pub(crate) fn date(text: &str) -> Option<NaiveDate> {
    ["%Y-%m-%d", "%d/%m/%Y"].iter().find_map(|f| NaiveDate::parse_from_str(text, f).ok())
}

fn parse(args: &str) -> Result<Asked<'_>, String> {
    parse_as(args, USAGE).and_then(|asked| if asked.unread { Err(USAGE.to_owned()) } else { Ok(asked) })
}

/// The search, the days and the folder of a line; `usage` is what a line that is not one gets.
pub(crate) fn parse_as<'a>(args: &'a str, usage: &str) -> Result<Asked<'a>, String> {
    let usage = || usage.to_owned();
    let (target, rest) = split_target(args);
    let target = target.filter(|t| t.split(':').next().is_some_and(|app| app.eq_ignore_ascii_case("outlook"))).ok_or_else(usage)?;
    let mut asked = Asked { target, query: None, since: None, until: None, unread: false, folder: None };
    let mut rest = rest.trim();
    while !rest.is_empty() {
        if let Some(left) = rest.strip_prefix("--unread").filter(|left| left.is_empty() || left.starts_with(char::is_whitespace)) {
            asked.unread = true;
            rest = left.trim();
            continue;
        }
        let (word, after) = rest.split_once(char::is_whitespace).ok_or_else(usage)?;
        let after = after.trim_start();
        if word == "to" {
            let folder = unquoted(after).map(PathBuf::from).filter(|f| f.is_absolute()).ok_or_else(usage)?;
            asked.folder = Some(folder);
            break;
        }
        if word == "--query" {
            let (query, left) = after.strip_prefix('"').and_then(|t| t.split_once('"')).ok_or_else(usage)?;
            asked.query = Some(query.trim().to_owned()).filter(|q| !q.is_empty());
            rest = left.trim();
            continue;
        }
        let (value, left) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
        let day = Some(date(value).ok_or_else(usage)?);
        match word {
            "--since" => asked.since = day,
            "--until" => asked.until = day,
            _ => return Err(usage()),
        }
        rest = left.trim();
    }
    if asked.query.is_none() && asked.since.is_none() {
        return Err(usage());
    }
    Ok(asked)
}

/// The time of a row as `2026-12-22T16:52`; empty when it is not read.
pub(crate) fn iso(when: &str) -> String {
    let stamp = outlook::stamp(when);
    match (stamp.get(..10), stamp.get(11..13), stamp.get(13..15)) {
        (Some(day), Some(hour), Some(minute)) => format!("{day}T{hour}:{minute}"),
        _ => String::new(),
    }
}

/// Whether a time, as Outlook shows it, is of the days asked. One that was not read is: it is told with no date and not dropped unsaid.
pub(crate) fn within(when: &str, asked: &Asked<'_>) -> bool {
    let day = iso(when).get(..10).and_then(date);
    day.is_none_or(|d| asked.since.is_none_or(|s| d >= s) && asked.until.is_none_or(|u| d <= u))
}

/// One list read: the inbox's tab, or none for a search.
struct Part {
    tab: Option<String>,
    read: Result<Read, String>,
}

/// What the file holds.
fn told(asked: &Asked<'_>, parts: &[Part], read_at: &str) -> Value {
    let mut mails = Vec::new();
    let mut lists = Vec::new();
    for part in parts {
        let (rows, whole, why): (&[Row], bool, Option<&str>) = match &part.read {
            Ok(read) => (&read.rows, read.whole, (!read.whole).then_some("the list was not read down to the date asked")),
            Err(why) => (&[], false, Some(why)),
        };
        let oldest = rows.iter().map(|r| iso(&r.when)).filter(|t| !t.is_empty()).min();
        lists.push(json!({"tab": part.tab, "complete": whole, "why": why, "rows_seen": rows.len(), "oldest_seen": oldest}));
        mails.extend(rows.iter().filter(|r| within(&r.when, asked)).map(|r| {
            json!({"id": r.id, "tab": part.tab, "when": iso(&r.when), "from": r.who, "subject": r.subject,
                "unread": r.unread, "conversation": r.thread})
        }));
    }
    json!({
        "application": "outlook",
        "id_is": "of the conversation: a new answer keeps the id and changes when",
        "query": asked.query,
        "since": asked.since.map(|d| d.to_string()),
        "until": asked.until.map(|d| d.to_string()),
        "read_at": read_at,
        "ok": parts.iter().any(|p| p.read.is_ok()),
        "complete": !parts.is_empty() && parts.iter().all(|p| p.read.as_ref().is_ok_and(|r| r.whole)),
        "lists": lists,
        "mails": mails,
    })
}

/// The inbox's tab, or none where there are no tabs, and what was done with its list.
pub(crate) type ByTab<T> = (Option<String>, Result<T, String>);

/// Does `work` in every tab of the inbox, told its name, and leaves the one that was chosen; once, with no name, where there are no tabs.
pub(crate) fn each_tab<T>(page: &Webview, mut work: impl FnMut(Option<&str>) -> Result<T, String>) -> Result<Vec<ByTab<T>>, String> {
    let read = eval(page, &outlook::script(TABS))?;
    let tabs: Vec<(String, bool)> = outlook::list(&read["tabs"]).iter().map(|t| (outlook::text(&t["name"]), t["on"] == true)).collect();
    if tabs.is_empty() {
        return Ok(vec![(None, work(None))]);
    }
    let choose = |name: &str| -> Result<(), String> {
        outlook::press(page, &outlook::script(&format!("const name={};{CHOOSE}", Value::from(name))), name)?;
        let on = |now: &Value| outlook::list(&now["tabs"]).iter().any(|t| t["name"] == name && t["on"] == true);
        outlook::until(page, &outlook::script(TABS), outlook::SHOWS_IN, on)?.ok_or_else(|| format!("Outlook did not show \"{name}\""))?;
        // The rows change with the tab; one gap keeps the rows of the tab before out of the first read.
        std::thread::sleep(outlook::GAP);
        Ok(())
    };
    let done = tabs.iter().map(|(name, _)| (Some(name.clone()), choose(name).and_then(|()| work(Some(name))))).collect();
    if let Some((name, _)) = tabs.iter().find(|(_, on)| *on) {
        // Where the person was; the reading stands when it cannot be put back.
        let _ = choose(name);
    }
    Ok(done)
}

/// Reads every tab of the inbox.
fn inbox(page: &Webview, since: Option<&str>) -> Result<Vec<Part>, String> {
    let read = each_tab(page, |_| outlook::rows(page, since))?;
    Ok(read.into_iter().map(|(tab, read)| Part { tab, read }).collect())
}

fn list(page: &Webview, asked: &Asked<'_>, folder: &Path) -> Result<(String, usize), String> {
    let since = asked.since.map(|d| format!("{d} 0000 "));
    let parts = match &asked.query {
        Some(query) => vec![Part {
            tab: None,
            read: outlook::searched(page, query, |any| {
                if any {
                    outlook::rows(page, since.as_deref())
                } else {
                    Ok(Read { rows: Vec::new(), whole: true })
                }
            }),
        }],
        None => inbox(page, since.as_deref())?,
    };
    let now = chrono::Local::now();
    let all = told(asked, &parts, &now.to_rfc3339());
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = folder.join(format!("{} outlook mails.json", now.format("%Y-%m-%d %H%M%S")));
    let bytes = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let count = outlook::list(&all["mails"]).len();
    let mut lines = vec![match (all["ok"] == true, all["complete"] == true) {
        (true, true) => format!("Listed {count} mails of Outlook, all of what was asked: {}", path.display()),
        (true, false) => format!("Listed {count} mails of Outlook, not all of what was asked: {}", path.display()),
        _ => format!("Outlook's mails could not be read; that is not an empty list: {}", path.display()),
    }];
    for part in outlook::list(&all["lists"]).iter().filter(|p| p["complete"] != true) {
        let name = part["tab"].as_str().unwrap_or("The list");
        let oldest = part["oldest_seen"].as_str().map(|t| format!("; the oldest mail seen is of {t}")).unwrap_or_default();
        lines.push(format!("- {name}: {}{oldest}.", part["why"].as_str().unwrap_or_default()));
    }
    Ok((lines.join("\n"), count))
}

/// `/mail list @outlook …`: writes the file and answers where it is.
pub(crate) async fn run(app: &AppHandle, args: &str) -> String {
    let target = match parse(args) {
        Ok(asked) => asked.target.to_owned(),
        Err(why) => return why,
    };
    let args = args.to_owned();
    outlook::with_page(app, &target, "list", "mails listed", "listed", move |page| {
        let asked = parse(&args)?;
        let folder = asked.folder.clone().unwrap_or_else(|| crate::paths::data(&["mail", "outlook"]));
        list(page, &asked, &folder)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, when: &str) -> Row {
        Row { id: id.to_owned(), subject: "Ata".to_owned(), when: when.to_owned(), ..Row::default() }
    }

    fn day(text: &str) -> Option<NaiveDate> {
        date(text)
    }

    #[test]
    fn a_line_names_the_search_the_days_and_the_folder() {
        let asked = parse(r#"@outlook --query "ata de reunião" --since 2026-12-01 --until 26/12/2026 to C:\some folder"#).unwrap();
        assert_eq!(asked.query.as_deref(), Some("ata de reunião"));
        assert_eq!((asked.since, asked.until), (day("2026-12-01"), day("2026-12-26")));
        assert_eq!(asked.folder, Some(PathBuf::from(r"C:\some folder")));
        assert_eq!(parse("@outlook --since 2026-12-01").unwrap().folder, None);
        for bad in [
            "@outlook",
            "@gmail --since 2026-12-01",
            "@outlook --since",
            "@outlook --since ayer",
            "@outlook --query ata",
            r#"@outlook --query """#,
            "@outlook --since 2026-12-01 to here",
            "@outlook --until 2026-12-01",
            "@outlook --since 2026-02-30",
            "@outlook --since 2026-12-01 --unread",
        ] {
            assert_eq!(parse(bad), Err(USAGE.to_owned()), "{bad}");
        }
    }

    #[test]
    fn only_the_days_asked_are_kept_their_edges_too() {
        let asked = parse("@outlook --since 2026-12-01 --until 2026-12-22").unwrap();
        let kept = |when: &str| within(when, &asked);
        assert!(kept("Ter, 01/12/2026 00:00") && kept("Ter, 22/12/2026 23:59") && kept(""));
        assert!(!kept("Seg, 30/11/2026 23:59") && !kept("Qua, 23/12/2026 00:00"));
        assert_eq!(iso("Ter, 22/12/2026 16:52"), "2026-12-22T16:52");
    }

    #[test]
    fn a_failed_or_short_reading_is_never_told_as_no_mail() {
        let asked = parse("@outlook --since 2026-12-01").unwrap();
        let part = |tab: &str, read| Part { tab: Some(tab.to_owned()), read };
        let rows = || vec![row("a", "Ter, 22/12/2026 16:52"), row("b", "Seg, 30/11/2026 10:00")];
        let whole = told(&asked, &[part("Destaques", Ok(Read { rows: rows(), whole: true }))], "now");
        assert!(whole["complete"] == true && whole["mails"].as_array().unwrap().len() == 1, "{whole}");
        assert_eq!(whole["lists"][0]["oldest_seen"], "2026-11-30T10:00");
        let half =
            told(&asked, &[part("Destaques", Ok(Read { rows: rows(), whole: true })), part("Outros", Err("not drawn".to_owned()))], "now");
        assert!(half["ok"] == true && half["complete"] == false && half["lists"][1]["why"] == "not drawn", "{half}");
        let none = told(&asked, &[part("Outros", Err("not drawn".to_owned()))], "now");
        assert!(none["ok"] == false && none["complete"] == false, "{none}");
        let short = told(&asked, &[part("Outros", Ok(Read { rows: rows(), whole: false }))], "now");
        assert!(short["ok"] == true && short["complete"] == false && !short["lists"][0]["why"].is_null(), "{short}");
    }
}
