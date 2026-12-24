//! `/kb add`, `/kb about` and `/kb list`: one knowledge table in the application database (`kb_item`, migration 9 of
//! `app_state.rs`), one intake (the live page of a tab) and one query that answers from those items AND from the mail store in one
//! reply, each line with its source and a reference. Mail is not copied: it is read where it is (`mail_store::search`).
//!
//! The `/kb video` and `/kb status` verbs stay in `video_kb.rs`; `src/lumi.tsx` sends `add`, `about` and `list` here.
//!
//! Everything a page or a message supplies is untrusted: the page's answer is cleaned and cut ([`parse_page`]), and every line
//! shown is stripped of control characters and capped ([`display`]). The search is deterministic (SQLite FTS5 and the mail
//! store's own search); no language model is involved.
//!
//! Besides pages, mail and calendar events, `/kb add file <path>` keeps a file of meeting minutes (`.txt`, `.md`) or a meeting
//! transcript (`.vtt`, `.srt`) as one item of the source `meeting`; the pure part is `kb_files.rs`.
//!
//! NOT built yet: deleting an item, items from sources other than a page, a calendar and a meeting file, a Gmail link for a message (the mail store's `Hit` has
//! no such field), a bound on the size of the page's answer before Rust receives it (`crate::tabs::run_in` returns it whole; the
//! page cuts its text to [`MAX_TEXT`] characters itself).

use broker::Broker;
use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tauri::{AppHandle, Manager};

use crate::kb_files;
use crate::page_images::{all_tags, answer_value, clean_host, valid_tag};
use crate::stores::MAIL;

/// The most characters of a page's text that are kept. Written inside [`PAGE`] too (a test checks it).
const MAX_TEXT: usize = 400_000;
/// The most characters of a title.
const MAX_TITLE: usize = 300;
/// The most characters of an address.
const MAX_URL: usize = 2_000;
/// How many knowledge items and how many messages `/kb about` asks for.
const ABOUT_LIMIT: u32 = 20;
/// How many rows `/kb list` shows.
const LIST_LIMIT: u32 = 30;
/// The longest line of a reply, in characters.
const LINE_MAX: usize = 300;
/// The longest snippet, in characters.
const SNIPPET_MAX: usize = 200;
/// The most words of a query and the most characters of one word.
const MAX_WORDS: usize = 12;
const MAX_WORD: usize = 64;
/// The longest `@source` word.
const MAX_SOURCE: usize = 100;
/// The audit name of the write.
const ADDED: &str = "kb_item.kept";
/// The kind of an item that is a page.
const KIND_PAGE: &str = "page";
/// The name `/kb about` gives the mail block, and the source word that selects mail alone.
const MAIL_SOURCE: &str = "mail";

/// The source of an item kept from a file of meeting minutes or a meeting transcript (`/kb add file`, `kb_files.rs`), and the source
/// word that selects those alone (`/kb about <words> @meeting`).
const MEETING_SOURCE: &str = "meeting";
/// The audit name of the write of a file.
const FILE_KEPT: &str = "kb_item.file_kept";
const FILE_ADD_USAGE: &str =
    "Usage: /kb add file <path> [#tag ...] (the path may be in double quotes; .txt, .md, .docx, .vtt and .srt files)";

const KB_USAGE: &str = "Use `/kb add [@<app>[:<account>]] [#tag ...]`, `/kb add file <path> [#tag ...]`, `/kb about <words> [#tag ...] [@source]`, `/kb list [#tag ...] [@source]`, `/kb sync calendar [days-back] [days-ahead]`, `/kb sync jira [days-back]`, `/kb sync chat [days-back]`, `/kb video <YouTube address> [language]` or `/kb status [video id]`.";
const ADD_USAGE: &str = "Usage: /kb add [@<app>[:<account>]] [#tag ...] or /kb add file <path> [#tag ...]";
const ABOUT_USAGE: &str = "Usage: /kb about <words> [#tag ...] [@source]";
const LIST_USAGE: &str = "Usage: /kb list [#tag ...] [@source]";

/// Run in the page by `/kb add`: the title, the address, the host and the text of the page (`document.body.innerText`), the text
/// cut to 400000 characters in the page (a lone high surrogate left at the cut is dropped) and `chars`, its full length.
const PAGE: &str = r#"(()=>{const t=document.body?document.body.innerText:"";let s=t.slice(0,400000);if(s.length>0&&/[\ud800-\udbff]/.test(s[s.length-1]))s=s.slice(0,-1);return {title:String(document.title||"").slice(0,600),url:String(location.href).slice(0,4000),host:String(location.host).slice(0,300),text:s,chars:t.length};})()"#;

/// `raw` as the address of an item: it must parse as http or https with a host; the fragment is dropped; at most 2000 characters.
fn clean_url(raw: &str) -> Result<String, String> {
    let refused = || "The page's address is not an http or https address, so nothing was kept.".to_owned();
    let mut parsed = url::Url::parse(raw.trim()).map_err(|_| refused())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none_or(str::is_empty) {
        return Err(refused());
    }
    parsed.set_fragment(None);
    Ok(parsed.as_str().chars().take(MAX_URL).collect())
}

/// A title a page reports, cleaned: no control characters, at most 300 characters.
fn clean_title(title: &str) -> String {
    title.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect::<String>().trim().to_owned()
}

/// The text a page reports, cleaned: control characters other than a new line and a tab removed, at most 400000 characters.
fn clean_text(text: &str) -> String {
    text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).take(MAX_TEXT).collect()
}

/// The address of an item kept from a file: a `file:` address with no host, no query and no fragment, a path that does not end in `/`,
/// at most 2000 characters. [`clean_url`] still refuses a `file:` address, so a page can never supply one: only `/kb add file` builds
/// this one, from the path it read.
fn clean_file_url(raw: &str) -> Result<String, String> {
    let refused = || "The file's address is not a plain file address, so nothing was kept.".to_owned();
    let parsed = url::Url::parse(raw.trim()).map_err(|_| refused())?;
    if parsed.scheme() != "file"
        || parsed.host_str().is_some_and(|h| !h.is_empty())
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path().len() <= 1
        || parsed.path().ends_with('/')
        || parsed.as_str().chars().count() > MAX_URL
    {
        return Err(refused());
    }
    Ok(parsed.as_str().to_owned())
}

/// What a line of `/kb about` or `/kb list` shows as the reference of an item: the file name for a meeting item, the address
/// for every other.
fn shown_reference(source: &str, url: &str) -> String {
    if source == MEETING_SOURCE {
        if let Some(name) = kb_files::file_name_of_url(url) {
            return name;
        }
    }
    url.to_owned()
}

/// `text` for a reply line: control characters become spaces, runs of spaces one, at most `max` characters.
pub(crate) fn display(text: &str, max: usize) -> String {
    let spaced: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// What a page said about itself, checked.
#[derive(Debug, PartialEq, Eq)]
struct Page {
    title: String,
    url: String,
    source: String,
    text: String,
    /// The full length the page said its text had.
    chars: u64,
}

/// [`PAGE`]'s answer as a [`Page`]; the address must pass [`clean_url`].
fn parse_page(value: &Value) -> Result<Page, String> {
    let text = clean_text(value.get("text").and_then(Value::as_str).unwrap_or(""));
    let said = value.get("chars").and_then(Value::as_u64).unwrap_or(0);
    let kept = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
    Ok(Page {
        title: clean_title(value.get("title").and_then(Value::as_str).unwrap_or("")),
        url: clean_url(value.get("url").and_then(Value::as_str).unwrap_or(""))?,
        source: clean_host(value.get("host").and_then(Value::as_str).unwrap_or("")),
        text,
        chars: said.max(kept),
    })
}

/// What `/kb add` was asked: the target word (an application, with its account when given) and the tags typed.
fn parse_add(args: &str) -> Result<(Option<String>, Vec<String>), String> {
    let mut target: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();
    for word in args.split_whitespace() {
        if let Some(app) = word.strip_prefix('@') {
            if target.is_some() {
                return Err(ADD_USAGE.to_owned());
            }
            valid_tag(app.split(':').next().unwrap_or(""))?;
            target = Some(app.to_owned());
        } else if word.starts_with('#') {
            let tag = valid_tag(word)?;
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        } else {
            return Err(ADD_USAGE.to_owned());
        }
    }
    Ok((target, tags))
}

/// A source word: lower case, 1 to 100 characters of `[a-z0-9.:-]`.
fn valid_source(raw: &str) -> Result<String, String> {
    let text = raw.trim().to_lowercase();
    if text.is_empty()
        || text.chars().count() > MAX_SOURCE
        || !text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == ':' || c == '-')
    {
        return Err(format!(
            "A source has 1 to {MAX_SOURCE} characters of a-z, 0-9, . : and -; \"{}\" is not one.",
            display(raw, MAX_TAG_SHOWN)
        ));
    }
    Ok(text)
}

/// How much of a refused word an error shows.
const MAX_TAG_SHOWN: usize = 40;

/// The tags and the source a `/kb about` or `/kb list` line carries, and the words left.
#[derive(Debug, PartialEq, Eq, Default)]
struct Filters {
    words: Vec<String>,
    tags: Vec<String>,
    source: Option<String>,
}

fn parse_filters(args: &str, usage: &str, allow_words: bool) -> Result<Filters, String> {
    let mut out = Filters::default();
    for word in args.split_whitespace() {
        if let Some(name) = word.strip_prefix('@') {
            if out.source.is_some() {
                return Err(usage.to_owned());
            }
            out.source = Some(valid_source(name)?);
        } else if word.starts_with('#') {
            let tag = valid_tag(word)?;
            if !out.tags.contains(&tag) {
                out.tags.push(tag);
            }
        } else if allow_words {
            out.words.push(word.to_owned());
        } else {
            return Err(usage.to_owned());
        }
    }
    if allow_words && query_words(&out.words.join(" ")).is_empty() {
        return Err(usage.to_owned());
    }
    Ok(out)
}

/// The words of a query: split at every character that is not a letter or a digit (so no operator of FTS5's syntax survives),
/// each at most 64 characters, at most 12 words.
fn query_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.chars().take(MAX_WORD).collect::<String>())
        .take(MAX_WORDS)
        .collect()
}

/// The FTS5 query of `words`: each one a quoted phrase of its own, joined by `joiner` (` AND ` or ` OR `). `words` come from
/// [`query_words`], so a quote cannot be in one.
fn fts_query(words: &[String], joiner: &str) -> String {
    words.iter().map(|w| format!("\"{}\"", w.replace('"', ""))).collect::<Vec<_>>().join(joiner)
}

/// One row to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NewItem {
    source: String,
    kind: String,
    key: String,
    title: String,
    body: String,
    url: String,
    at: i64,
    hash: String,
    added_at: i64,
}

/// What putting an item did; the number is the item's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stored {
    Added(i64),
    Updated(i64),
    Unchanged(i64),
}

impl Stored {
    fn id(self) -> i64 {
        match self {
            Self::Added(id) | Self::Updated(id) | Self::Unchanged(id) => id,
        }
    }
}

/// Keeps `item`: a new row; the same source and key with another body updates the row (same id); the same body changes nothing.
fn put_item(conn: &Connection, item: &NewItem) -> Result<Stored, String> {
    let found: Option<(i64, String, String, String)> = conn
        .query_row("SELECT id, hash, title, url FROM kb_item WHERE source = ?1 AND key = ?2", params![item.source, item.key], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()
        .map_err(|e| e.to_string())?;
    match found {
        None => {
            conn.execute(
                "INSERT INTO kb_item(source, kind, key, title, body, url, at, hash, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![item.source, item.kind, item.key, item.title, item.body, item.url, item.at, item.hash, item.added_at],
            )
            .map_err(|e| e.to_string())?;
            Ok(Stored::Added(conn.last_insert_rowid()))
        }
        Some((id, hash, title, url)) if hash == item.hash && title == item.title && url == item.url => Ok(Stored::Unchanged(id)),
        Some((id, _, _, _)) => {
            conn.execute(
                "UPDATE kb_item SET title = ?2, body = ?3, url = ?4, at = ?5, hash = ?6, added_at = ?7 WHERE id = ?1",
                params![id, item.title, item.body, item.url, item.at, item.hash, item.added_at],
            )
            .map_err(|e| e.to_string())?;
            Ok(Stored::Updated(id))
        }
    }
}

/// Adds `tags` to the item `id`; a tag it already has is left as it is.
fn add_tags(conn: &Connection, id: i64, tags: &[String]) -> Result<(), String> {
    for tag in tags {
        conn.execute("INSERT OR IGNORE INTO kb_item_tag(item, tag) VALUES (?1, ?2)", params![id, tag]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// An item `/kb about` found.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ItemHit {
    source: String,
    title: String,
    url: String,
    at: i64,
    snippet: String,
}

/// The items matching the FTS5 query `query`, newest first, at most `ABOUT_LIMIT`, with the source and the tags given.
fn query_items(conn: &Connection, query: &str, tags: &[String], source: Option<&str>) -> Result<Vec<ItemHit>, String> {
    let mut sql =
        "SELECT i.source, i.title, i.url, CASE WHEN i.at > 0 THEN i.at ELSE i.added_at END, snippet(kb_item_fts, -1, '[', ']', '…', 32)
         FROM kb_item_fts JOIN kb_item i ON i.id = kb_item_fts.rowid
         WHERE kb_item_fts MATCH ?"
            .to_owned();
    let mut values: Vec<String> = vec![query.to_owned()];
    if let Some(source) = source {
        sql.push_str(" AND i.source = ?");
        values.push(source.to_owned());
    }
    for tag in tags {
        sql.push_str(" AND i.id IN (SELECT item FROM kb_item_tag WHERE tag = ?)");
        values.push(tag.clone());
    }
    sql.push_str(&format!(" ORDER BY i.added_at DESC, i.id DESC LIMIT {ABOUT_LIMIT}"));
    let mut statement = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), |r| {
            Ok(ItemHit { source: r.get(0)?, title: r.get(1)?, url: r.get(2)?, at: r.get(3)?, snippet: r.get(4)? })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string());
    rows
}

/// The items holding every word; when none does and there are several words, the items holding any of them (the flag says so).
fn find_items(conn: &Connection, words: &[String], tags: &[String], source: Option<&str>) -> Result<(Vec<ItemHit>, bool), String> {
    if words.is_empty() {
        return Ok((Vec::new(), false));
    }
    let all = query_items(conn, &fts_query(words, " AND "), tags, source)?;
    if !all.is_empty() || words.len() < 2 {
        return Ok((all, false));
    }
    let any = query_items(conn, &fts_query(words, " OR "), tags, source)?;
    let loosened = !any.is_empty();
    Ok((any, loosened))
}

/// A row of `/kb list`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Listed {
    source: String,
    title: String,
    url: String,
    at: i64,
}

fn list_items(conn: &Connection, tags: &[String], source: Option<&str>) -> Result<Vec<Listed>, String> {
    let mut sql = "SELECT i.source, i.title, i.url, CASE WHEN i.at > 0 THEN i.at ELSE i.added_at END FROM kb_item i WHERE 1 = 1".to_owned();
    let mut values: Vec<String> = Vec::new();
    if let Some(source) = source {
        sql.push_str(" AND i.source = ?");
        values.push(source.to_owned());
    }
    for tag in tags {
        sql.push_str(" AND i.id IN (SELECT item FROM kb_item_tag WHERE tag = ?)");
        values.push(tag.clone());
    }
    sql.push_str(&format!(" ORDER BY i.added_at DESC, i.id DESC LIMIT {LIST_LIMIT}"));
    let mut statement = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), |r| Ok(Listed { source: r.get(0)?, title: r.get(1)?, url: r.get(2)?, at: r.get(3)? }))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string());
    rows
}

fn day(at: i64, offset: FixedOffset) -> String {
    DateTime::<Utc>::from_timestamp(at, 0).map_or_else(|| "?".to_owned(), |t| t.with_timezone(&offset).format("%Y-%m-%d").to_string())
}

fn count_text(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What the mail side of an `about` was.
#[derive(Debug)]
enum MailPart<'a> {
    /// Not asked: a tag or a source other than mail was given, and the mail has neither.
    NotAsked,
    /// The mail store could not be read.
    Unavailable,
    /// The messages found.
    Hits(&'a [mail_store::Hit]),
}

/// A line of the reply: `date title — reference`, at most 300 characters, then the snippet on the next line, indented.
fn entry(date: &str, title: &str, reference: &str, snippet: &str, out: &mut Vec<String>) {
    let title = display(title, LINE_MAX);
    let title = if title.is_empty() { "(untitled)".to_owned() } else { title };
    out.push(display(&format!("{date} {title} — {}", display(reference, LINE_MAX)), LINE_MAX));
    let snippet = display(snippet, SNIPPET_MAX);
    if !snippet.is_empty() {
        out.push(format!("    {snippet}"));
    }
}

/// The reply of `/kb about`: counts first, then a block per source, the mail block last.
fn about_text(words: &str, items: &[ItemHit], loosened: bool, mail: &MailPart<'_>, offset: FixedOffset) -> String {
    let words = display(words, LINE_MAX);
    let messages: &[mail_store::Hit] = match mail {
        MailPart::Hits(hits) => hits,
        _ => &[],
    };
    let mut lines: Vec<String> = Vec::new();
    if items.is_empty() && messages.is_empty() {
        lines.push(format!("Nothing kept mentions \"{words}\"."));
    } else {
        let mut head = format!("About \"{words}\": {}", count_text(items.len(), "knowledge item", "knowledge items"));
        if matches!(mail, MailPart::Hits(_)) {
            head.push_str(&format!(", {}", count_text(messages.len(), "message", "messages")));
        }
        head.push('.');
        lines.push(head);
        if loosened {
            lines.push("No item holds every word; these hold at least one of them.".to_owned());
        }
        let mut sources: Vec<&str> = Vec::new();
        for item in items {
            if !sources.contains(&item.source.as_str()) {
                sources.push(&item.source);
            }
        }
        for source in sources {
            let own: Vec<&ItemHit> = items.iter().filter(|i| i.source == source).collect();
            lines.push(format!("{} ({})", display(source, LINE_MAX), own.len()));
            for item in own {
                entry(&day(item.at, offset), &item.title, &shown_reference(&item.source, &item.url), &item.snippet, &mut lines);
            }
        }
        if !messages.is_empty() {
            lines.push(format!("{MAIL_SOURCE} ({})", messages.len()));
            for hit in messages {
                let subject = if hit.subject.trim().is_empty() { "(no subject)" } else { hit.subject.as_str() };
                entry(&day(hit.received_at, offset), subject, &format!("mail:{}", hit.message_id), &hit.snippet, &mut lines);
            }
        }
    }
    if matches!(mail, MailPart::Unavailable) {
        lines.push("Mail could not be read: the mail store did not answer.".to_owned());
    }
    lines.join("\n")
}

/// The reply of `/kb list`.
fn list_text(rows: &[Listed], offset: FixedOffset) -> String {
    if rows.is_empty() {
        return "No knowledge item matches. /kb add keeps the page open in a tab.".to_owned();
    }
    let mut lines = vec![format!("Knowledge items, newest first ({}):", rows.len())];
    for r in rows {
        let title = display(&r.title, LINE_MAX);
        let title = if title.is_empty() { "(untitled)".to_owned() } else { title };
        lines.push(display(
            &format!(
                "{} {} {} {}",
                day(r.at, offset),
                display(&r.source, LINE_MAX),
                title,
                display(&shown_reference(&r.source, &r.url), LINE_MAX)
            ),
            LINE_MAX,
        ));
    }
    lines.join("\n")
}

/// The reply of `/kb add`.
fn add_text(stored: Stored, page: &Page, kept_chars: u64, tags: &[String]) -> String {
    let title = if page.title.is_empty() { "(untitled)" } else { page.title.as_str() };
    let cut = if page.chars > kept_chars { format!(", the page had {} and was cut", page.chars) } else { String::new() };
    let tags = if tags.is_empty() { "none".to_owned() } else { tags.join(", ") };
    match stored {
        Stored::Added(_) => format!("Added \"{title}\" from {} to the knowledge base ({kept_chars} characters{cut}). Tags: {tags}.", page.source),
        Stored::Updated(_) => {
            format!("Updated \"{title}\" from {} in the knowledge base ({kept_chars} characters{cut}). Tags: {tags}.", page.source)
        }
        Stored::Unchanged(_) => format!(
            "\"{title}\" from {} is already in the knowledge base with the same text ({kept_chars} characters{cut}); nothing changed. Tags: {tags}.",
            page.source
        ),
    }
}

/// `/kb add`: reads the page, keeps it. Blocking.
fn add(app: &AppHandle, view: &tauri::Webview, app_word: &str, typed: &[String]) -> Result<String, String> {
    let answer = crate::tabs::run_in(view, PAGE)?;
    let page = parse_page(answer_value(&answer)?)?;
    let tags = all_tags(typed, app_word, &page.source);
    let now = Utc::now().timestamp();
    let item = NewItem {
        source: page.source.clone(),
        kind: KIND_PAGE.to_owned(),
        key: page.url.clone(),
        title: page.title.clone(),
        body: page.text.clone(),
        url: page.url.clone(),
        at: now,
        hash: sha256_hex(&page.text),
        added_at: now,
    };
    let kept_chars = u64::try_from(page.text.chars().count()).unwrap_or(u64::MAX);
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        return Err("The database is not available; nothing was kept.".to_owned());
    };
    let stamp = crate::app_state::stamp_now();
    let stored = broker
        .shell_write(crate::app_state::DOMAIN, &format!("kb-{stamp}"), ADDED, |conn| {
            let stored = put_item(conn, &item)?;
            add_tags(conn, stored.id(), &tags)?;
            Ok((stored, 1))
        })
        .map_err(|_| "The database refused the item; nothing was kept.".to_owned())?;
    Ok(add_text(stored, &page, kept_chars, &tags))
}

/// What `/kb add file` was asked: the path (what follows `file` up to the first ` #` tag, one pair of double quotes removed) and the
/// tags typed.
fn parse_add_file(rest: &str) -> Result<(String, Vec<String>), String> {
    let (path, tail) = kb_files::split_path(rest).ok_or_else(|| FILE_ADD_USAGE.to_owned())?;
    let mut tags: Vec<String> = Vec::new();
    for word in tail.split_whitespace() {
        if !word.starts_with('#') {
            return Err(FILE_ADD_USAGE.to_owned());
        }
        let tag = valid_tag(word)?;
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    Ok((path, tags))
}

/// A file's [`kb_files::Prepared`] as the row to keep: the source `meeting`, the `file:` address (checked by [`clean_file_url`]) as the
/// key and the link.
fn file_item(p: &kb_files::Prepared, now: i64) -> Result<NewItem, String> {
    let url = clean_file_url(&p.url)?;
    Ok(NewItem {
        source: MEETING_SOURCE.to_owned(),
        kind: p.kind.to_owned(),
        key: url.clone(),
        title: p.title.clone(),
        body: p.body.clone(),
        url,
        at: p.at,
        hash: sha256_hex(&p.body),
        added_at: now,
    })
}

fn outcome(stored: Stored) -> kb_files::Outcome {
    match stored {
        Stored::Added(_) => kb_files::Outcome::Added,
        Stored::Updated(_) => kb_files::Outcome::Updated,
        Stored::Unchanged(_) => kb_files::Outcome::Unchanged,
    }
}

/// `/kb add file <path> [#tag ...]`: reads the file, keeps it as one item of the source `meeting`. Blocking.
fn add_file(app: &AppHandle, path_text: &str, tags: &[String]) -> Result<String, String> {
    let path = std::path::Path::new(path_text);
    let read = kb_files::read_file(path)?;
    keep_prepared(app, path, read.format, &read.text, read.modified, tags, read.replacement_chars)
}

/// Keeps the knowledge base the platform made from a recording (`kb.md`, `text`) as one item of the source `meeting`, named after the
/// recording `recording` and addressed by its `file:` address. Called from `video_kb.rs` (`run_local`) when a job on a local recording
/// ends well; the recording itself is only named, never read. Blocking.
pub(crate) fn keep_meeting(app: &AppHandle, recording: &std::path::Path, text: &str, modified: Option<i64>) -> Result<String, String> {
    keep_prepared(app, recording, kb_files::Format::Markdown, text, modified, &[], 0)
}

/// What `add_file` and `keep_meeting` share: prepares the item of `path` from the decoded `text`, writes it through the broker with its
/// `tags` and answers the sentence of what was kept.
fn keep_prepared(
    app: &AppHandle,
    path: &std::path::Path,
    format: kb_files::Format,
    text: &str,
    modified: Option<i64>,
    tags: &[String],
    replacement_chars: usize,
) -> Result<String, String> {
    let now = Utc::now().timestamp();
    let prepared = kb_files::prepare(path, format, text, modified, now, MAX_TEXT, MAX_TITLE)?;
    let item = file_item(&prepared, now)?;
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        return Err("The database is not available; nothing was kept.".to_owned());
    };
    let stamp = crate::app_state::stamp_now();
    let stored = broker
        .shell_write(crate::app_state::DOMAIN, &format!("kb-{stamp}"), FILE_KEPT, |conn| {
            let stored = put_item(conn, &item)?;
            add_tags(conn, stored.id(), tags)?;
            Ok((stored, 1))
        })
        .map_err(|_| "The database refused the item; nothing was kept.".to_owned())?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(kb_files::kept_text(outcome(stored), &prepared, &file_name, tags, replacement_chars))
}

/// The source of a calendar item, and the source word that selects the calendar alone (`/kb about <words> @calendar`).
const CALENDAR_SOURCE: &str = "calendar";
/// The kind of an item that is a calendar event.
const KIND_EVENT: &str = "event";
/// The audit name of the calendar write.
const CALENDAR_SYNCED: &str = "kb_item.calendar_synced";
/// The most characters of an event's text.
const MAX_EVENT_BODY: usize = 20_000;
/// The most events one `/kb sync calendar` reads.
const CALENDAR_CEILING: usize = 2_000;
/// Days back and ahead when none is typed, and the most either may be.
const DEFAULT_BACK: u32 = 90;
const DEFAULT_AHEAD: u32 = 60;
const MAX_DAYS: u32 = 730;
const SYNC_USAGE: &str = "Usage: /kb sync calendar [days-back] [days-ahead], /kb sync jira [days-back] or /kb sync chat [days-back]";

/// One number of days: a whole number from 0 to 730.
fn parse_days(word: &str) -> Result<u32, String> {
    match word.parse::<u32>() {
        Ok(n) if n <= MAX_DAYS => Ok(n),
        _ => Err(format!("Days are a whole number from 0 to {MAX_DAYS}; \"{}\" is not one.", display(word, MAX_TAG_SHOWN))),
    }
}

/// What `/kb sync` was asked: `calendar`, then the days back and the days ahead (90 and 60 when not typed).
fn parse_sync(args: &str) -> Result<(u32, u32), String> {
    let mut words = args.split_whitespace();
    if !words.next().is_some_and(|w| w.eq_ignore_ascii_case(CALENDAR_SOURCE)) {
        return Err(SYNC_USAGE.to_owned());
    }
    let back = words.next().map_or(Ok(DEFAULT_BACK), parse_days)?;
    let ahead = words.next().map_or(Ok(DEFAULT_AHEAD), parse_days)?;
    if words.next().is_some() {
        return Err(SYNC_USAGE.to_owned());
    }
    Ok((back, ahead))
}

/// The window `back` days before `now` to `ahead` days after it; `None` when a date does not exist.
fn calendar_window(now: DateTime<Utc>, back: u32, ahead: u32) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let from = now.checked_sub_signed(chrono::Duration::try_days(i64::from(back))?)?;
    let to = now.checked_add_signed(chrono::Duration::try_days(i64::from(ahead))?)?;
    Some((from, to))
}

/// The start of an event as unix seconds: an instant (RFC 3339) or a day (`YYYY-MM-DD`, midnight UTC); 0 when it is neither.
fn event_start(text: &str) -> i64 {
    let text = text.trim();
    if let Ok(instant) = DateTime::parse_from_rfc3339(text) {
        return instant.timestamp();
    }
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)).map_or(0, |d| d.and_utc().timestamp())
}

/// The text of an event: When, Where, Organizer, Attendees and Description, one per line, each only when the event has it;
/// no control characters (the description keeps its new lines and tabs); at most 20000 characters.
fn event_body(e: &google::CalendarEvent) -> String {
    let mut lines: Vec<String> = Vec::new();
    let (start, end) = (display(e.start.text(), 64), display(e.end.text(), 64));
    if !start.is_empty() {
        lines.push(if end.is_empty() { format!("When: {start}") } else { format!("When: {start} to {end}") });
    }
    let place = display(&e.location, 500);
    if !place.is_empty() {
        lines.push(format!("Where: {place}"));
    }
    let organizer = display(&e.organizer.label(), 500);
    if !organizer.is_empty() {
        lines.push(format!("Organizer: {organizer}"));
    }
    let people: Vec<String> = e.attendees.iter().map(|a| display(&a.label(), 300)).filter(|w| !w.is_empty()).collect();
    if !people.is_empty() {
        lines.push(format!("Attendees: {}", display(&people.join("; "), 8_000)));
    }
    let description = clean_text(&e.description);
    let description = description.trim();
    if !description.is_empty() {
        lines.push(format!("Description: {description}"));
    }
    lines.join("\n").chars().take(MAX_EVENT_BODY).collect()
}

/// An event as an item; `None` when it has no id (the id is the item's key, and none is invented).
fn event_item(e: &google::CalendarEvent, now: i64) -> Option<NewItem> {
    let key = e.id.trim();
    if key.is_empty() {
        return None;
    }
    let title = clean_title(&e.summary);
    let body = event_body(e);
    Some(NewItem {
        source: CALENDAR_SOURCE.to_owned(),
        kind: KIND_EVENT.to_owned(),
        key: key.to_owned(),
        title: if title.is_empty() { "(no title)".to_owned() } else { title },
        url: clean_url(&e.link).unwrap_or_default(),
        at: event_start(e.start.text()),
        hash: sha256_hex(&body),
        body,
        added_at: now,
    })
}

/// How many items a sync added, updated and left as they were.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    added: usize,
    updated: usize,
    unchanged: usize,
}

fn bump(n: &mut usize) -> Result<(), String> {
    *n = n.checked_add(1).ok_or_else(|| "The count of events overflowed.".to_owned())?;
    Ok(())
}

/// Keeps every item of `items`, counting what each did.
fn sync_items(conn: &Connection, items: &[NewItem]) -> Result<Tally, String> {
    let mut tally = Tally::default();
    for item in items {
        match put_item(conn, item)? {
            Stored::Added(_) => bump(&mut tally.added)?,
            Stored::Updated(_) => bump(&mut tally.updated)?,
            Stored::Unchanged(_) => bump(&mut tally.unchanged)?,
        }
    }
    Ok(tally)
}

/// The reply of `/kb sync calendar`.
fn calendar_text(read: usize, skipped: usize, from: &str, to: &str, tally: &Tally, more: bool) -> String {
    let mut text = format!(
        "Calendar: {read} events read from {from} to {to}: {} added, {} updated, {} unchanged.",
        tally.added, tally.updated, tally.unchanged
    );
    if skipped > 0 {
        text.push_str(&format!(" {skipped} had no identifier and were not kept."));
    }
    if more {
        text.push_str(&format!(" There were more than {CALENDAR_CEILING}; the rest was not read."));
    }
    text
}

/// `/kb sync calendar`: reads the primary calendar's events and keeps them. Blocking.
fn sync_calendar(app: &AppHandle, back: u32, ahead: u32, offset: FixedOffset) -> Result<String, String> {
    let now = Utc::now();
    let (from, to) =
        calendar_window(now, back, ahead).ok_or_else(|| "That window is outside the dates the calendar can name.".to_owned())?;
    let (events, more) = crate::google_command::live_calendar_events(
        app,
        &from.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        &to.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        CALENDAR_CEILING,
    )
    .map_err(|e| e.say())?;
    let items: Vec<NewItem> = events.iter().filter_map(|e| event_item(e, now.timestamp())).collect();
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        return Err("The database is not available; nothing was kept.".to_owned());
    };
    let stamp = crate::app_state::stamp_now();
    let tally = broker
        .shell_write(crate::app_state::DOMAIN, &format!("kb-{stamp}"), CALENDAR_SYNCED, |conn| {
            let tally = sync_items(conn, &items)?;
            let written = tally.added.saturating_add(tally.updated);
            Ok((tally, u64::try_from(written).unwrap_or(u64::MAX)))
        })
        .map_err(|_| "The database refused the events; nothing was kept.".to_owned())?;
    let skipped = events.len().saturating_sub(items.len());
    Ok(calendar_text(events.len(), skipped, &day(from.timestamp(), offset), &day(to.timestamp(), offset), &tally, more))
}

/// The source of a Jira item, and the source word that selects Jira alone (`/kb about <words> @jira`).
const JIRA_SOURCE: &str = "jira";
/// The kind of an item that is a Jira issue.
const KIND_ISSUE: &str = "issue";
/// The audit name of the Jira write.
const JIRA_SYNCED: &str = "kb_item.jira_synced";
/// The most characters of an issue's description.
const MAX_ISSUE_BODY: usize = 20_000;
/// The most issues one `/kb sync jira` reads.
const JIRA_CEILING: usize = 2_000;
/// The issues one page of the site's search answers (`maxResults`).
const JIRA_PAGE: usize = 100;
/// Days back when none is typed.
const DEFAULT_JIRA_BACK: u32 = 365;
const JIRA_USAGE: &str = "Usage: /kb sync jira [days-back]";
/// The fields asked of the site's search.
const JIRA_FIELDS: &str = "summary,description,status,project,updated,issuetype";
/// The sentence when no Jira page of an Atlassian site is open.
pub(crate) const JIRA_NOT_OPEN: &str =
    "Open Jira in Casement (`/app jira`) and go to the Atlassian site first: the issues are read by its signed-in page.";

/// The days back of `/kb sync jira [days-back]` (365 when not typed; 0 to 730). `rest` is what follows the word `sync`, the word
/// `jira` first.
fn parse_jira_sync(rest: &str) -> Result<u32, String> {
    let mut words = rest.split_whitespace();
    if !words.next().is_some_and(|w| w.eq_ignore_ascii_case(JIRA_SOURCE)) {
        return Err(SYNC_USAGE.to_owned());
    }
    let back = words.next().map_or(Ok(DEFAULT_JIRA_BACK), parse_days)?;
    if words.next().is_some() {
        return Err(JIRA_USAGE.to_owned());
    }
    Ok(back)
}

/// The line that reads one page of the site's issue search from inside the signed-in page: the issues updated in the last `days`
/// days, newest first, `JIRA_PAGE` at a time, from the page `token` names (none for the first). The JQL and the token are written
/// as JSON strings, so a quote or a backslash in either cannot leave the string. The line answers the page's body, or
/// `{ refused: <status> }` when the site did not answer 200.
fn jira_page_line(days: u32, token: Option<&str>) -> String {
    let jql = serde_json::to_string(&format!("updated >= -{days}d order by updated desc")).unwrap_or_default();
    let mut params = format!("jql: {jql}, maxResults: \"{JIRA_PAGE}\", fields: \"{JIRA_FIELDS}\"");
    if let Some(token) = token {
        params.push_str(&format!(", nextPageToken: {}", serde_json::to_string(token).unwrap_or_default()));
    }
    format!("fetch(\"/rest/api/2/search/jql?\" + new URLSearchParams({{ {params} }})).then(r => r.ok ? r.json() : {{ refused: r.status }})")
}

/// One issue the site returned, its text cleaned and its time read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct JiraIssue {
    key: String,
    summary: String,
    description: Option<String>,
    status: String,
    project: String,
    issuetype: String,
    /// `fields.updated` as unix seconds.
    updated: i64,
}

/// One page of the search: its issues, the token of the next page (none on the last), and how many issues were skipped.
#[derive(Debug, PartialEq, Eq)]
struct JiraPage {
    issues: Vec<JiraIssue>,
    next: Option<String>,
    skipped: usize,
}

/// The page `value` (the body of one search answer) as issues. An issue with no key of the form `ABC-12`, no summary or a time that
/// does not parse is skipped and counted. `{ refused: <status> }` is an error naming the status.
fn parse_jira_page(value: &Value) -> Result<JiraPage, String> {
    if let Some(status) = value.get("refused") {
        let status = status.as_u64().map_or_else(|| "an unknown status".to_owned(), |n| n.to_string());
        return Err(format!("The Jira site refused the search (status {status})."));
    }
    let Some(list) = value.get("issues").and_then(Value::as_array) else {
        return Err("The Jira site answered something other than a list of issues.".to_owned());
    };
    let text = |v: &Value| v.as_str().map(|s| display(s, MAX_TITLE)).unwrap_or_default();
    let mut issues = Vec::new();
    let mut skipped = 0usize;
    for raw in list {
        let fields = &raw["fields"];
        let key = raw["key"].as_str().unwrap_or_default().trim().to_owned();
        let summary = text(&fields["summary"]);
        let updated = fields["updated"]
            .as_str()
            .and_then(|t| DateTime::parse_from_str(t.trim(), "%Y-%m-%dT%H:%M:%S%.f%z").ok())
            .map(|t| t.timestamp());
        let (true, false, Some(updated)) = (crate::jira_record::is_key(&key), summary.is_empty(), updated) else {
            skipped = skipped.saturating_add(1);
            continue;
        };
        issues.push(JiraIssue {
            key,
            summary,
            description: fields["description"].as_str().map(str::to_owned),
            status: text(&fields["status"]["name"]),
            project: text(&fields["project"]["key"]),
            issuetype: text(&fields["issuetype"]["name"]),
            updated,
        });
    }
    let next = value.get("nextPageToken").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_owned);
    Ok(JiraPage { issues, next, skipped })
}

/// An issue as an item: the key is the item's key (a second sync of the same issue replaces it, `UNIQUE(source, key)`), the title is
/// `<KEY> · <summary>`, the body is a line `project · type · status` and the description cut to 20000 characters, the address is the
/// issue's page on `site`, the time is its last update.
fn issue_item(site: &str, i: &JiraIssue, now: i64) -> NewItem {
    let header: Vec<&str> = [i.project.as_str(), i.issuetype.as_str(), i.status.as_str()].into_iter().filter(|w| !w.is_empty()).collect();
    let mut body = header.join(" · ");
    let description = clean_text(i.description.as_deref().unwrap_or_default());
    let description = description.trim();
    if !description.is_empty() {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&kb_files::cut_chars(description, MAX_ISSUE_BODY).0);
    }
    NewItem {
        source: JIRA_SOURCE.to_owned(),
        kind: KIND_ISSUE.to_owned(),
        key: i.key.clone(),
        title: clean_title(&format!("{} · {}", i.key, i.summary)),
        url: clean_url(&format!("{}/browse/{}", site.trim_end_matches('/'), i.key)).unwrap_or_default(),
        at: i.updated,
        hash: sha256_hex(&body),
        body,
        added_at: now,
    }
}

/// The reply of `/kb sync jira`.
fn jira_text(read: usize, skipped: usize, host: &str, days: u32, tally: &Tally, more: bool) -> String {
    let mut text = format!(
        "Jira: {read} issues of {host} updated in the last {days} days: {} added, {} updated, {} unchanged.",
        tally.added, tally.updated, tally.unchanged
    );
    if skipped > 0 {
        text.push_str(&format!(" {skipped} had no usable key, summary or time and were not kept."));
    }
    if more {
        text.push_str(&format!(" There were more than {JIRA_CEILING}; the rest was not read."));
    }
    text
}

/// `/kb sync jira`: reads, through the signed-in Jira page, the issues of its Atlassian site updated in the last `days` days and keeps
/// them. Blocking.
fn sync_jira(app: &AppHandle, days: u32) -> Result<String, String> {
    let page = crate::tabs::page_of(app, &["jira"]).ok_or_else(|| JIRA_NOT_OPEN.to_owned())?;
    let url = page.url().map_err(|e| e.to_string())?;
    let host = url.host_str().filter(|h| h.ends_with(".atlassian.net")).map(str::to_owned).ok_or_else(|| JIRA_NOT_OPEN.to_owned())?;
    let site = url.origin().ascii_serialization();
    let mut issues: Vec<JiraIssue> = Vec::new();
    let (mut skipped, mut more) = (0usize, false);
    let mut token: Option<String> = None;
    // A token Jira gave twice would read the same page again (Codex review of pull request 24): the sync stops and keeps nothing.
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut ended = false;
    for _ in 0..=JIRA_CEILING.div_ceil(JIRA_PAGE) {
        let answer = crate::tabs::run_in(&page, &jira_page_line(days, token.as_deref()))?;
        if let Some(why) = answer.get("error").and_then(Value::as_str) {
            return Err(format!("The Jira page could not run the search: {}", display(why, LINE_MAX)));
        }
        let got = parse_jira_page(&answer["value"])?;
        skipped = skipped.saturating_add(got.skipped);
        let empty = got.issues.is_empty();
        issues.extend(got.issues);
        token = got.next;
        if let Some(next) = &token {
            if !seen.insert(next.clone()) {
                return Err("Jira gave the same page token twice, so the search would read one page again; nothing was kept.".to_owned());
            }
        }
        if issues.len() >= JIRA_CEILING {
            more = issues.len() > JIRA_CEILING || token.is_some();
            issues.truncate(JIRA_CEILING);
            ended = true;
            break;
        }
        if token.is_none() || empty {
            // An empty page that still names a next one ends the read cut, not complete.
            more = token.is_some();
            ended = true;
            break;
        }
    }
    // The page bound reached with a token still given: the read is cut, and the answer says so.
    if !ended {
        more = true;
    }
    let now = Utc::now().timestamp();
    let items: Vec<NewItem> = issues.iter().map(|i| issue_item(&site, i, now)).collect();
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        return Err("The database is not available; nothing was kept.".to_owned());
    };
    let stamp = crate::app_state::stamp_now();
    let tally = broker
        .shell_write(crate::app_state::DOMAIN, &format!("kb-{stamp}"), JIRA_SYNCED, |conn| {
            let tally = sync_items(conn, &items)?;
            let written = tally.added.saturating_add(tally.updated);
            Ok((tally, u64::try_from(written).unwrap_or(u64::MAX)))
        })
        .map_err(|_| "The database refused the issues; nothing was kept.".to_owned())?;
    Ok(jira_text(items.len(), skipped, &host, days, &tally, more))
}

// ---- Google Chat (GOAL H1-H3) ---------------------------------------------------------------------------------------------------
//
// Read in the signed-in Google Chat tab, proven in the live page on 2026-12-11 (pull request 50): the home (`/app/home`) lists each
// conversation as `[data-group-id][role=listitem]` with an id `dm/<id>` (direct) or `space/<id>`; `/app/chat/<id>` shows the
// conversation, each message a `[data-message-id]` with `data-member-id`, inside a `[data-topic-id]` that carries the sender's
// `[data-member-id][data-name]` and `[data-absolute-timestamp]` (milliseconds). The same two reads answered the same in the
// conversation and back at home. Only direct conversations were on the account: a space's page is read the same way and is unproven.
// Only the messages the page has drawn are read; older ones need a scroll the sync does not do, and its reply says so.

// Read again in the live page on 2026-12-23 (Casement's own Google Chat tab, one direct conversation with one message; the same
// answer twice and after a reload, an empty list at home): `[data-message-id]` is now the sender's name, a `SPAN` that carries
// `data-member-id` and `data-name`; the message is its ancestor `div[role=group][data-id]`, `data-id` equal to the message id; its
// text alone is the `[data-ia]` inside it, and its own `[data-absolute-timestamp]` is the time. A message with no `[data-ia]` has no
// text here and is not kept: other kinds of message (a file, a card) are unproven.

/// The source of a Google Chat item, and the word that selects it (`/kb about <words> @chat`).
const CHAT_SOURCE: &str = "chat";
/// The kind of an item that is one chat message.
const KIND_CHAT_MESSAGE: &str = "message";
/// The audit name of the chat write.
const CHAT_SYNCED: &str = "kb_item.chat_synced";
/// Days back when none is typed.
const DEFAULT_CHAT_BACK: u32 = 30;
/// The most conversations one `/kb sync chat` opens.
const CHAT_GROUPS: usize = 50;
/// The most messages one `/kb sync chat` keeps.
const CHAT_CEILING: usize = 2_000;
/// The most characters of one message.
const MAX_CHAT_BODY: usize = 8_000;
const CHAT_USAGE: &str = "Usage: /kb sync chat [days-back]";
const CHAT_NOT_OPEN: &str = "Google Chat did not show its conversations: open it in Casement (`/app google-chat`) and sign in first.";
const CHAT_HOME: &str = "https://chat.google.com/app/home";

/// The conversations the page lists: `[{id, label}]`, each id once.
const CHAT_LIST_JS: &str = r#"(()=>{const seen=new Map();for(const e of document.querySelectorAll("[data-group-id][role=listitem]")){const g=e.getAttribute("data-group-id");if(/^(dm|space)\//.test(g)&&!seen.get(g)){const n=e.querySelector("[data-name]");seen.set(g,((n&&n.getAttribute("data-name"))||e.getAttribute("aria-label")||"").trim().slice(0,120))}}return [...seen].map(([id,label])=>({id,label}))})()"#;
/// The messages the page has drawn: `[{id, member, name, at, text}]`, `at` in milliseconds.
const CHAT_READ_JS: &str = r#"(()=>{const out=[];for(const g of document.querySelectorAll("div[role=group][data-id]")){const who=g.querySelector("[data-message-id]");const body=g.querySelector("[data-ia]");const ts=g.querySelector("[data-absolute-timestamp]");out.push({id:g.getAttribute("data-id"),member:(who&&who.getAttribute("data-member-id"))||"",name:who?(who.getAttribute("data-name")||""):"",at:ts?Number(ts.getAttribute("data-absolute-timestamp")):0,text:body?(body.innerText||"").trim():""})}return out})()"#;

/// The days back of `/kb sync chat [days-back]` (30 when not typed). `rest` is what follows the word `sync`, the word `chat` first.
fn parse_chat_sync(rest: &str) -> Result<u32, String> {
    let mut words = rest.split_whitespace();
    if !words.next().is_some_and(|w| w.eq_ignore_ascii_case(CHAT_SOURCE)) {
        return Err(SYNC_USAGE.to_owned());
    }
    let back = words.next().map_or(Ok(DEFAULT_CHAT_BACK), parse_days)?;
    if words.next().is_some() {
        return Err(CHAT_USAGE.to_owned());
    }
    Ok(back)
}

/// A conversation of the page's list: the part of its id after `dm/` or `space/` when it is only letters, digits, `-` and `_`
/// (it is written into an address), and its label.
fn chat_group(value: &Value) -> Option<(String, String)> {
    let id = value.get("id").and_then(Value::as_str)?;
    let (kind, id) = id.split_once('/')?;
    if kind != "dm" && kind != "space" {
        return None;
    }
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    Some((id.to_owned(), clean_title(value.get("label").and_then(Value::as_str).unwrap_or_default())))
}

/// One message the page drew, as an item: none when it has no id, no time or no text, or is older than `since` (unix seconds).
/// The key is `<conversation>/<message>`, so a second sync replaces it; the title is `<sender> · <conversation's label>`; the
/// address is the conversation's page.
fn chat_item(group: &str, label: &str, value: &Value, since: i64, now: i64) -> Option<NewItem> {
    let id = value.get("id").and_then(Value::as_str).filter(|i| !i.is_empty() && i.len() <= 128)?;
    // Milliseconds, a whole number as the page gives it; none or not positive is not a message's time.
    let at = value.get("at").and_then(Value::as_i64).filter(|ms| *ms > 0)? / 1000;
    if at < since {
        return None;
    }
    let text = clean_text(value.get("text").and_then(Value::as_str).unwrap_or_default());
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let body = kb_files::cut_chars(text, MAX_CHAT_BODY).0;
    let name = value.get("name").and_then(Value::as_str).unwrap_or_default().trim();
    let title = match (name.is_empty(), label.is_empty()) {
        (false, false) => format!("{name} · {label}"),
        (false, true) => name.to_owned(),
        (true, false) => label.to_owned(),
        (true, true) => "Google Chat".to_owned(),
    };
    Some(NewItem {
        source: CHAT_SOURCE.to_owned(),
        kind: KIND_CHAT_MESSAGE.to_owned(),
        key: format!("{group}/{id}"),
        title: clean_title(&title),
        url: clean_url(&format!("https://chat.google.com/app/chat/{group}")).unwrap_or_default(),
        at,
        hash: sha256_hex(&body),
        body,
        added_at: now,
    })
}

/// Runs `line` in the page until it answers a non-empty list twice the same, a second apart, or `tries` seconds pass; the last
/// list read (empty when the page never drew one).
fn chat_settled(page: &tauri::Webview, line: &str, tries: u32) -> Vec<Value> {
    let mut last: Vec<Value> = Vec::new();
    for _ in 0..tries {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let Ok(answer) = crate::tabs::run_in(page, line) else { continue };
        let now = answer.get("value").and_then(Value::as_array).cloned().unwrap_or_default();
        if !now.is_empty() && now == last {
            return now;
        }
        last = now;
    }
    last
}

/// The reply of `/kb sync chat`: counts and conversations, never a message's text.
fn chat_text(groups: usize, opened: usize, read: usize, kept: usize, days: u32, tally: &Tally, more: bool) -> String {
    let mut text = format!(
        "Google Chat: {opened} of {groups} conversations opened, {read} messages read, {kept} of the last {days} days kept: {} added, {} updated, {} unchanged. Only the messages each conversation's page had drawn were read.",
        tally.added, tally.updated, tally.unchanged
    );
    if more {
        text.push_str(&format!(" The limits ({CHAT_GROUPS} conversations, {CHAT_CEILING} messages) were reached; the rest was not read."));
    }
    text
}

/// `/kb sync chat`: opens, in a Google Chat tab it holds for the run, each conversation the home lists and keeps the messages of
/// the last `days` days its page has drawn. Blocking.
fn sync_chat(app: &AppHandle, days: u32) -> Result<String, String> {
    let home = tauri::Url::parse(CHAT_HOME).map_err(|e| e.to_string())?;
    let (page, _lease, fresh) = crate::tabs::take_page(app, "google-chat", "kb sync chat", Some(home))?;
    if !fresh {
        crate::tabs::run_in(&page, r#"(location.href="/app/home", true)"#)?;
    }
    let groups: Vec<(String, String)> = chat_settled(&page, CHAT_LIST_JS, 30).iter().filter_map(chat_group).collect();
    if groups.is_empty() {
        return Err(CHAT_NOT_OPEN.to_owned());
    }
    let now = Utc::now().timestamp();
    let since = now.saturating_sub(i64::from(days).saturating_mul(86_400));
    let mut items: Vec<NewItem> = Vec::new();
    let (mut opened, mut read, mut more) = (0usize, 0usize, groups.len() > CHAT_GROUPS);
    for (group, label) in groups.iter().take(CHAT_GROUPS) {
        let go = format!("(location.href={}, true)", serde_json::to_string(&format!("/app/chat/{group}")).unwrap_or_default());
        if crate::tabs::run_in(&page, &go).is_err() {
            continue;
        }
        // The messages are taken only while the page is on this conversation: before the move ends the page still shows the one
        // before, and a move that ended elsewhere (a sign-in page) answers none.
        let read_here = format!(
            "(location.pathname.endsWith({}) ? {CHAT_READ_JS} : [])",
            serde_json::to_string(&format!("/{group}")).unwrap_or_default()
        );
        let drawn = chat_settled(&page, &read_here, 15);
        if drawn.is_empty() {
            continue;
        }
        opened = opened.saturating_add(1);
        read = read.saturating_add(drawn.len());
        for message in &drawn {
            if let Some(item) = chat_item(group, label, message, since, now) {
                items.push(item);
            }
        }
        if items.len() >= CHAT_CEILING {
            more = true;
            items.truncate(CHAT_CEILING);
            break;
        }
    }
    let _ = crate::tabs::run_in(&page, r#"(location.href="/app/home", true)"#);
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        return Err("The database is not available; nothing was kept.".to_owned());
    };
    let stamp = crate::app_state::stamp_now();
    let tally = broker
        .shell_write(crate::app_state::DOMAIN, &format!("kb-{stamp}"), CHAT_SYNCED, |conn| {
            let tally = sync_items(conn, &items)?;
            let written = tally.added.saturating_add(tally.updated);
            Ok((tally, u64::try_from(written).unwrap_or(u64::MAX)))
        })
        .map_err(|_| "The database refused the messages; nothing was kept.".to_owned())?;
    Ok(chat_text(groups.len(), opened, read, items.len(), days, &tally, more))
}

/// `/kb about <words>` over every source, for a caller on its own thread (`refine_story.rs`): the same answer the panel shows.
pub(crate) fn about_for(app: &AppHandle, words: &str) -> Result<String, String> {
    let filters = Filters { words: words.split_whitespace().map(str::to_owned).collect(), ..Filters::default() };
    let offset = *chrono::Local::now().offset();
    tauri::async_runtime::block_on(crate::app_state::blocking(app.clone(), move |broker| about(broker, &filters, offset)))
}

/// The link of the newest synced Jira item (`/kb sync jira`), for a caller on its own thread: its site is where the issue API answers.
pub(crate) fn newest_jira_link(app: &AppHandle) -> Option<String> {
    let read = crate::app_state::blocking(app.clone(), |broker| {
        broker.shell_read(crate::app_state::DOMAIN, |c| {
            c.query_row(
                "SELECT url FROM kb_item WHERE source = ?1 AND url <> '' ORDER BY added_at DESC, id DESC LIMIT 1",
                [JIRA_SOURCE],
                |r| r.get::<_, String>(0),
            )
            .map_err(|e| e.to_string())
        })
    });
    tauri::async_runtime::block_on(read).ok()
}

/// `/kb about`: the knowledge items and the kept messages, in one reply. A failure of the mail store is told in fixed words.
fn about(broker: &Broker, filters: &Filters, offset: FixedOffset) -> Result<String, String> {
    let words = query_words(&filters.words.join(" "));
    let source = filters.source.as_deref();
    let (items, loosened) = if source == Some(MAIL_SOURCE) {
        (Vec::new(), false)
    } else {
        broker
            .shell_read(crate::app_state::DOMAIN, |c| find_items(c, &words, &filters.tags, source))
            .map_err(|_| "The knowledge base could not be read.".to_owned())?
    };
    let asked = filters.tags.is_empty() && source.is_none_or(|s| s == MAIL_SOURCE);
    let found = if asked {
        Some(broker.shell_read(MAIL, |c| mail_store::search(c, &words.join(" "), ABOUT_LIMIT).map_err(|e| e.to_string())))
    } else {
        None
    };
    let mail = match &found {
        None => MailPart::NotAsked,
        Some(Ok(hits)) => MailPart::Hits(hits),
        Some(Err(_)) => MailPart::Unavailable,
    };
    Ok(about_text(&filters.words.join(" "), &items, loosened, &mail, offset))
}

/// `/kb add [@<app>[:<account>]] [#tag ...]`, `/kb add file <path> [#tag ...]` (`kb_files.rs`), `/kb about <words> [#tag ...] [@source]`,
/// `/kb list [#tag ...] [@source]`.
#[tauri::command]
pub(crate) async fn kb_knowledge(args: String, app: AppHandle) -> Result<String, String> {
    let (verb, rest) = args.trim().split_once(char::is_whitespace).map_or((args.trim(), ""), |(v, r)| (v, r.trim()));
    let rest = rest.to_owned();
    let offset = *chrono::Local::now().offset();
    match verb.to_ascii_lowercase().as_str() {
        "add" if kb_files::file_arguments(&rest).is_some() => {
            let (path, tags) = parse_add_file(kb_files::file_arguments(&rest).unwrap_or(""))?;
            tauri::async_runtime::spawn_blocking(move || add_file(&app, &path, &tags)).await.map_err(|e| e.to_string())?
        }
        "add" => {
            let (target, typed) = parse_add(&rest)?;
            let app_word = match &target {
                Some(word) => valid_tag(word.split(':').next().unwrap_or(""))?,
                None => String::new(),
            };
            let view = crate::tabs::page_for(&app, target.as_deref()).await?;
            tauri::async_runtime::spawn_blocking(move || add(&app, &view, &app_word, &typed)).await.map_err(|e| e.to_string())?
        }
        "sync" => {
            if rest.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case(CHAT_SOURCE)) {
                let days = parse_chat_sync(&rest)?;
                return tauri::async_runtime::spawn_blocking(move || sync_chat(&app, days)).await.map_err(|e| e.to_string())?;
            }
            if rest.split_whitespace().next().is_some_and(|w| w.eq_ignore_ascii_case(JIRA_SOURCE)) {
                let days = parse_jira_sync(&rest)?;
                return tauri::async_runtime::spawn_blocking(move || sync_jira(&app, days)).await.map_err(|e| e.to_string())?;
            }
            let (back, ahead) = parse_sync(&rest)?;
            tauri::async_runtime::spawn_blocking(move || sync_calendar(&app, back, ahead, offset)).await.map_err(|e| e.to_string())?
        }
        "about" => {
            let filters = parse_filters(&rest, ABOUT_USAGE, true)?;
            crate::app_state::blocking(app, move |broker| about(broker, &filters, offset)).await
        }
        "list" => {
            let filters = parse_filters(&rest, LIST_USAGE, false)?;
            crate::app_state::blocking(app, move |broker| {
                let rows = broker.shell_read(crate::app_state::DOMAIN, |c| list_items(c, &filters.tags, filters.source.as_deref()))?;
                Ok(list_text(&rows, offset))
            })
            .await
        }
        _ => Err(KB_USAGE.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for batch in crate::app_state::MIGRATIONS {
            conn.execute_batch(batch).unwrap();
        }
        conn
    }

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).unwrap()
    }

    fn item(key: &str, source: &str, title: &str, body: &str, added_at: i64) -> NewItem {
        NewItem {
            source: source.to_owned(),
            kind: KIND_PAGE.to_owned(),
            key: key.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            url: key.to_owned(),
            at: added_at,
            hash: sha256_hex(body),
            added_at,
        }
    }

    fn words(text: &str) -> Vec<String> {
        query_words(text)
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    fn hit(id: &str, subject: &str, snippet: &str, received_at: i64) -> mail_store::Hit {
        mail_store::Hit {
            message_id: id.to_owned(),
            received_at,
            from_address: "a@b.c".to_owned(),
            from_name: String::new(),
            subject: subject.to_owned(),
            class: String::new(),
            snippet: snippet.to_owned(),
        }
    }

    fn ihit(source: &str, title: &str, url: &str, at: i64, snippet: &str) -> ItemHit {
        ItemHit { source: source.to_owned(), title: title.to_owned(), url: url.to_owned(), at, snippet: snippet.to_owned() }
    }

    #[test]
    fn the_page_expression_cuts_where_rust_does() {
        assert!(PAGE.contains(&format!("slice(0,{MAX_TEXT})")));
    }

    #[test]
    fn an_address_is_http_or_https_and_loses_its_fragment() {
        assert_eq!(clean_url("https://Example.com/a?b=1#top").unwrap(), "https://example.com/a?b=1");
        assert_eq!(clean_url(" http://example.com/x ").unwrap(), "http://example.com/x");
        for bad in
            ["javascript:alert(1)", "about:blank", "file:///c:/x", "data:text/html,hi", "ftp://example.com/", "", "example.com", "https://"]
        {
            assert!(clean_url(bad).is_err(), "{bad}");
        }
        let long = format!("https://example.com/{}", "a".repeat(5_000));
        assert_eq!(clean_url(&long).unwrap().chars().count(), MAX_URL);
    }

    #[test]
    fn titles_and_text_are_cleaned_and_cut() {
        assert_eq!(clean_title("  a\u{0}b\nc\u{7f}d  "), "abcd");
        assert_eq!(clean_title(&"x".repeat(500)).chars().count(), MAX_TITLE);
        assert_eq!(clean_text("a\u{0}b\r\nc\td\u{1b}e"), "ab\nc\tde");
        assert_eq!(clean_text(&"y".repeat(MAX_TEXT + 10)).chars().count(), MAX_TEXT);
        assert_eq!(display("a\u{0}\n  b   c", 300), "a b c");
        assert_eq!(display(&"z".repeat(400), LINE_MAX).chars().count(), LINE_MAX);
    }

    #[test]
    fn a_page_answer_is_checked() {
        let good = serde_json::json!({"title": "T\u{0}", "url": "https://Docs.Example.com/p#x", "host": "Docs.Example.com", "text": "hello\u{0}", "chars": 900_000});
        let page = parse_page(&good).unwrap();
        assert_eq!(page.title, "T");
        assert_eq!(page.url, "https://docs.example.com/p");
        assert_eq!(page.source, "docs.example.com");
        assert_eq!(page.text, "hello");
        assert_eq!(page.chars, 900_000);
        let bad = serde_json::json!({"title": "T", "url": "javascript:1", "host": "x", "text": "t", "chars": 1});
        assert!(parse_page(&bad).is_err());
        let odd = serde_json::json!({"url": "https://a.example/", "host": "a b/c"});
        let page = parse_page(&odd).unwrap();
        assert_eq!(page.source, "a-b-c");
        assert_eq!(page.chars, 0);
    }

    #[test]
    fn adding_again_says_updated_or_unchanged_and_keeps_the_id() {
        let conn = memory();
        let first = put_item(&conn, &item("https://a.example/p", "a.example", "One", "alpha beta", 100)).unwrap();
        let Stored::Added(id) = first else { panic!("{first:?}") };
        let same = put_item(&conn, &item("https://a.example/p", "a.example", "One", "alpha beta", 200)).unwrap();
        assert_eq!(same, Stored::Unchanged(id));
        let changed = put_item(&conn, &item("https://a.example/p", "a.example", "One v2", "gamma delta", 300)).unwrap();
        assert_eq!(changed, Stored::Updated(id));
        let (title, body, added_at): (String, String, i64) = conn
            .query_row("SELECT title, body, added_at FROM kb_item WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((title.as_str(), body.as_str(), added_at), ("One v2", "gamma delta", 300));
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM kb_item", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1);
        // the same text under a new title is an update: the title kept is the page's title now
        let retitled = put_item(&conn, &item("https://a.example/p", "a.example", "One final", "gamma delta", 350)).unwrap();
        assert_eq!(retitled, Stored::Updated(id));
        let title: String = conn.query_row("SELECT title FROM kb_item WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(title, "One final");
        // the same title and text under a new link is an update too: the link kept is the one given now
        let mut moved = item("https://a.example/p", "a.example", "One final", "gamma delta", 360);
        moved.url = "https://a.example/p?v=2".to_owned();
        assert_eq!(put_item(&conn, &moved).unwrap(), Stored::Updated(id));
        assert_eq!(put_item(&conn, &moved).unwrap(), Stored::Unchanged(id));
        let moved_back = item("https://a.example/p", "a.example", "One final", "gamma delta", 370);
        assert_eq!(put_item(&conn, &moved_back).unwrap(), Stored::Updated(id));
        let other = put_item(&conn, &item("https://b.example/p", "b.example", "Two", "alpha", 400)).unwrap();
        assert!(matches!(other, Stored::Added(n) if n != id));
        // the index follows the update: the old body is gone, the new one is found
        assert!(find_items(&conn, &words("beta"), &[], None).unwrap().0.is_empty());
        assert_eq!(find_items(&conn, &words("gamma"), &[], None).unwrap().0.len(), 1);
    }

    #[test]
    fn a_word_of_the_body_or_of_the_title_finds_the_item() {
        let conn = memory();
        put_item(&conn, &item("https://a.example/1", "a.example", "Quarterly roadmap", "We shipped the exporter in March.", 100)).unwrap();
        let by_body = find_items(&conn, &words("exporter"), &[], None).unwrap().0;
        assert_eq!(by_body.len(), 1);
        assert!(by_body[0].snippet.contains("[exporter]"), "{}", by_body[0].snippet);
        let by_title = find_items(&conn, &words("ROADMAP"), &[], None).unwrap().0;
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].url, "https://a.example/1");
        assert!(find_items(&conn, &words("absent"), &[], None).unwrap().0.is_empty());
    }

    #[test]
    fn all_the_words_first_then_any_of_them_and_it_says_so() {
        let conn = memory();
        put_item(&conn, &item("https://a.example/1", "a.example", "One", "red apples and pears", 100)).unwrap();
        put_item(&conn, &item("https://a.example/2", "a.example", "Two", "green apples", 200)).unwrap();
        let (and, loosened) = find_items(&conn, &words("red apples"), &[], None).unwrap();
        assert_eq!((and.len(), loosened), (1, false));
        let (or, loosened) = find_items(&conn, &words("red green"), &[], None).unwrap();
        assert_eq!((or.len(), loosened), (2, true));
        assert_eq!(or[0].title, "Two", "newest first");
        let (none, loosened) = find_items(&conn, &words("blue purple"), &[], None).unwrap();
        assert_eq!((none.len(), loosened), (0, false));
        assert_eq!(fts_query(&words("a b"), " AND "), "\"a\" AND \"b\"");
    }

    #[test]
    fn quotes_and_operators_cannot_break_the_query() {
        let conn = memory();
        put_item(&conn, &item("https://a.example/1", "a.example", "Near star", "near the star-ship, minus one", 100)).unwrap();
        for text in [
            "\"",
            "*",
            "NEAR",
            "NEAR(a b)",
            "-star",
            "a OR b",
            "\"unbalanced",
            "star*",
            "(",
            "a:b",
            "title:star",
            "^star",
            "x\u{0}y",
            "\"\" AND \"\"",
        ] {
            let found = words(text);
            let result = find_items(&conn, &found, &[], None);
            assert!(result.is_ok(), "{text}: {result:?}");
        }
        assert_eq!(find_items(&conn, &words("NEAR star"), &[], None).unwrap().0.len(), 1);
        assert_eq!(find_items(&conn, &words("-star*"), &[], None).unwrap().0.len(), 1);
        assert!(words("\"*-()").is_empty());
        assert_eq!(words(&"w ".repeat(30)).len(), MAX_WORDS);
        assert_eq!(words(&"w".repeat(100))[0].chars().count(), MAX_WORD);
    }

    #[test]
    fn tags_and_the_source_filter_items() {
        let conn = memory();
        let Stored::Added(one) = put_item(&conn, &item("https://a.example/1", "a.example", "One", "topic text", 100)).unwrap() else {
            panic!()
        };
        let Stored::Added(two) = put_item(&conn, &item("https://b.example/1", "b.example", "Two", "topic text", 200)).unwrap() else {
            panic!()
        };
        add_tags(&conn, one, &tags(&["work", "host-a-example"])).unwrap();
        add_tags(&conn, one, &tags(&["work"])).unwrap();
        add_tags(&conn, two, &tags(&["home"])).unwrap();
        let w = words("topic");
        assert_eq!(find_items(&conn, &w, &[], None).unwrap().0.len(), 2);
        assert_eq!(find_items(&conn, &w, &tags(&["work"]), None).unwrap().0.len(), 1);
        assert_eq!(find_items(&conn, &w, &tags(&["work", "home"]), None).unwrap().0.len(), 0);
        assert_eq!(find_items(&conn, &w, &[], Some("b.example")).unwrap().0[0].title, "Two");
        assert_eq!(find_items(&conn, &w, &tags(&["work"]), Some("b.example")).unwrap().0.len(), 0);
        let listed = list_items(&conn, &tags(&["home"]), None).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Two");
        let all = list_items(&conn, &[], None).unwrap();
        assert_eq!(all.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Two", "One"]);
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM kb_item_tag", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 3);
    }

    #[test]
    fn the_filters_of_a_line_are_read() {
        let f = parse_filters("sales report #Work @Docs.Example.com #work", ABOUT_USAGE, true).unwrap();
        assert_eq!(f.words, ["sales", "report"]);
        assert_eq!(f.tags, ["work"]);
        assert_eq!(f.source.as_deref(), Some("docs.example.com"));
        assert_eq!(parse_filters("#a", ABOUT_USAGE, true).unwrap_err(), ABOUT_USAGE);
        assert_eq!(parse_filters("\"*", ABOUT_USAGE, true).unwrap_err(), ABOUT_USAGE);
        assert!(parse_filters("x @a @b", ABOUT_USAGE, true).is_err());
        assert!(parse_filters("x #bad_tag", ABOUT_USAGE, true).is_err());
        assert!(parse_filters("x @bad/source", ABOUT_USAGE, true).is_err());
        assert_eq!(parse_filters("word", LIST_USAGE, false).unwrap_err(), LIST_USAGE);
        assert!(parse_filters("", LIST_USAGE, false).is_ok());
        assert_eq!(parse_add("@Instagram:two #a #A").unwrap(), (Some("Instagram:two".to_owned()), tags(&["a"])));
        assert!(parse_add("word").is_err());
        assert!(parse_add("@a @b").is_err());
    }

    #[test]
    fn the_reply_for_items_only() {
        let items = [
            ihit("a.example", "One", "https://a.example/1", 86_400, "the [topic] here"),
            ihit("b.example", "Two", "https://b.example/2", 172_800, ""),
            ihit("a.example", "Three", "https://a.example/3", 0, "x"),
        ];
        let text = about_text("topic", &items, false, &MailPart::Hits(&[]), utc());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "About \"topic\": 3 knowledge items, 0 messages.");
        assert_eq!(lines[1], "a.example (2)");
        assert_eq!(lines[2], "1970-01-02 One — https://a.example/1");
        assert_eq!(lines[3], "    the [topic] here");
        assert_eq!(lines[4], "1970-01-01 Three — https://a.example/3");
        assert_eq!(lines[6], "b.example (1)");
        assert_eq!(lines[7], "1970-01-03 Two — https://b.example/2");
        assert_eq!(lines.len(), 8, "{text}");
        let one = about_text("topic", &items[..1], true, &MailPart::NotAsked, utc());
        assert!(one.starts_with("About \"topic\": 1 knowledge item."), "{one}");
        assert!(one.contains("No item holds every word"), "{one}");
        assert!(!one.contains("message"), "{one}");
    }

    #[test]
    fn the_reply_for_mail_only_and_for_both() {
        let hits = [hit("<m1@x>", "Invoice", "pay the [topic]", 86_400), hit("<m2@x>", "", "", 0)];
        let text = about_text("topic", &[], false, &MailPart::Hits(&hits), utc());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "About \"topic\": 0 knowledge items, 2 messages.");
        assert_eq!(lines[1], "mail (2)");
        assert_eq!(lines[2], "1970-01-02 Invoice — mail:<m1@x>");
        assert_eq!(lines[3], "    pay the [topic]");
        assert_eq!(lines[4], "1970-01-01 (no subject) — mail:<m2@x>");
        assert_eq!(lines.len(), 5, "{text}");
        let items = [ihit("a.example", "One", "https://a.example/1", 86_400, "s")];
        let both = about_text("topic", &items, false, &MailPart::Hits(&hits[..1]), utc());
        let lines: Vec<&str> = both.lines().collect();
        assert_eq!(lines[0], "About \"topic\": 1 knowledge item, 1 message.");
        assert_eq!(lines[1], "a.example (1)");
        assert_eq!(lines[4], "mail (1)");
    }

    #[test]
    fn the_reply_for_nothing_and_for_mail_that_could_not_be_read() {
        assert_eq!(about_text("zzz", &[], false, &MailPart::Hits(&[]), utc()), "Nothing kept mentions \"zzz\".");
        assert_eq!(about_text("zzz", &[], false, &MailPart::NotAsked, utc()), "Nothing kept mentions \"zzz\".");
        let items = [ihit("a.example", "One", "https://a.example/1", 86_400, "")];
        let text = about_text("topic", &items, false, &MailPart::Unavailable, utc());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "About \"topic\": 1 knowledge item.");
        assert_eq!(lines.last().copied(), Some("Mail could not be read: the mail store did not answer."));
        assert!(text.contains("a.example (1)"), "{text}");
        let empty = about_text("topic", &[], false, &MailPart::Unavailable, utc());
        assert_eq!(empty, "Nothing kept mentions \"topic\".\nMail could not be read: the mail store did not answer.");
    }

    #[test]
    fn what_a_page_or_a_message_supplies_is_shown_as_clean_capped_text() {
        let nasty = format!("T\u{1b}[31m\u{0}{}", "t".repeat(400));
        let items = [ihit("a.example", &nasty, "https://a.example/1\u{7}", 86_400, &format!("s\u{0}\n{}", "n".repeat(400)))];
        let hits = [hit("<m\n1>", "Sub\u{0}ject", "snip\u{1b}pet", 0)];
        let text = about_text("to\u{0}pic", &items, false, &MailPart::Hits(&hits), utc());
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text:?}");
        for line in text.lines() {
            assert!(line.chars().count() <= LINE_MAX, "{line}");
        }
        assert!(text.contains("\"to pic\""), "{text}");
        assert!(text.contains("mail:<m 1>"), "{text}");
        let snippet = text.lines().find(|l| l.starts_with("    s ")).unwrap();
        assert!(snippet.chars().count() <= SNIPPET_MAX + 4, "{snippet}");
    }

    #[test]
    fn the_listing_and_the_add_reply() {
        let rows = [Listed { source: "a.example".to_owned(), title: "One".to_owned(), url: "https://a.example/1".to_owned(), at: 86_400 }];
        assert_eq!(list_text(&rows, utc()), "Knowledge items, newest first (1):\n1970-01-02 a.example One https://a.example/1");
        assert!(list_text(&[], utc()).starts_with("No knowledge item matches."));
        let page = Page {
            title: "T".to_owned(),
            url: "https://a.example/".to_owned(),
            source: "a.example".to_owned(),
            text: "x".repeat(10),
            chars: 10,
        };
        assert_eq!(
            add_text(Stored::Added(1), &page, 10, &tags(&["work", "host-a-example"])),
            "Added \"T\" from a.example to the knowledge base (10 characters). Tags: work, host-a-example."
        );
        let cut = Page { chars: 900_000, ..page };
        assert_eq!(
            add_text(Stored::Updated(1), &cut, 400_000, &[]),
            "Updated \"T\" from a.example in the knowledge base (400000 characters, the page had 900000 and was cut). Tags: none."
        );
        assert!(add_text(Stored::Unchanged(1), &cut, 400_000, &[]).contains("nothing changed"));
    }

    fn event(id: &str, summary: &str, link: &str) -> google::CalendarEvent {
        google::CalendarEvent {
            id: id.to_owned(),
            summary: summary.to_owned(),
            link: link.to_owned(),
            start: google::CalendarWhen { date_time: Some("1970-01-02T00:00:00Z".to_owned()), date: None },
            end: google::CalendarWhen { date_time: Some("1970-01-02T01:00:00Z".to_owned()), date: None },
            ..Default::default()
        }
    }

    #[test]
    fn an_event_becomes_an_item() {
        let mut full = event("e1", "  Plan\u{0}ning  ", "https://www.google.com/calendar/event?eid=x#frag");
        full.location = "Room\u{7} 4".to_owned();
        full.organizer = google::CalendarPerson { email: Some("a@x.test".to_owned()), name: Some("Ana".to_owned()), response: None };
        full.attendees = vec![
            google::CalendarPerson { email: Some("b@x.test".to_owned()), name: None, response: None },
            google::CalendarPerson::default(),
        ];
        full.description = "line one\u{1b}\nline\ttwo".to_owned();
        let it = event_item(&full, 500).unwrap();
        assert_eq!((it.source.as_str(), it.kind.as_str(), it.key.as_str(), it.title.as_str()), ("calendar", "event", "e1", "Planning"));
        assert_eq!(it.url, "https://www.google.com/calendar/event?eid=x");
        assert_eq!((it.at, it.added_at), (86_400, 500));
        assert_eq!(
            it.body,
            "When: 1970-01-02T00:00:00Z to 1970-01-02T01:00:00Z\nWhere: Room 4\nOrganizer: Ana <a@x.test>\nAttendees: b@x.test\nDescription: line one\nline\ttwo"
        );
        assert_eq!(it.hash, sha256_hex(&it.body));
        // an empty title, no link, a link that is not http(s)
        let bare = event_item(&event("e2", "   ", ""), 1).unwrap();
        assert_eq!((bare.title.as_str(), bare.url.as_str()), ("(no title)", ""));
        assert_eq!(event_item(&event("e3", "T", "javascript:alert(1)"), 1).unwrap().url, "");
        // an all-day event keeps its day; no id means no item
        let mut day_only = event("e4", "Holiday", "");
        day_only.start = google::CalendarWhen { date_time: None, date: Some("1970-01-03".to_owned()) };
        assert_eq!(event_item(&day_only, 1).unwrap().at, 172_800);
        assert!(event_item(&event("  ", "T", ""), 1).is_none());
        // a body over the cap
        let mut long = event("e5", "Long", "");
        long.description = "d".repeat(MAX_EVENT_BODY * 2);
        assert_eq!(event_item(&long, 1).unwrap().body.chars().count(), MAX_EVENT_BODY);
        assert!(!event_item(&full, 1).unwrap().body.chars().any(|c| c.is_control() && c != '\n' && c != '\t'));
    }

    #[test]
    fn the_days_of_a_sync_are_read_and_bounded() {
        assert_eq!(parse_sync("calendar").unwrap(), (90, 60));
        assert_eq!(parse_sync("Calendar 10").unwrap(), (10, 60));
        assert_eq!(parse_sync("calendar 0 730").unwrap(), (0, 730));
        for bad in ["calendar 731", "calendar -1", "calendar x", "calendar 1 731", "calendar 1 2 3", "", "mail"] {
            assert!(parse_sync(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_sync("mail").unwrap_err(), SYNC_USAGE);
        assert!(parse_sync("calendar 731").unwrap_err().contains("0 to 730"));
        let now = DateTime::<Utc>::from_timestamp(10 * 86_400, 0).unwrap();
        let (from, to) = calendar_window(now, 2, 3).unwrap();
        assert_eq!((from.timestamp(), to.timestamp()), (8 * 86_400, 13 * 86_400));
        assert!(calendar_window(DateTime::<Utc>::MAX_UTC, 0, 730).is_none());
    }

    #[test]
    fn the_days_of_a_jira_sync_are_read_and_bounded() {
        assert_eq!(parse_jira_sync("jira").unwrap(), 365);
        assert_eq!(parse_jira_sync("Jira 0").unwrap(), 0);
        assert_eq!(parse_jira_sync("jira 730").unwrap(), 730);
        assert!(parse_jira_sync("jira 731").unwrap_err().contains("0 to 730"));
        assert!(parse_jira_sync("jira abc").unwrap_err().contains("0 to 730"));
        assert_eq!(parse_jira_sync("jira 1 2").unwrap_err(), JIRA_USAGE);
        assert_eq!(parse_jira_sync("mail").unwrap_err(), SYNC_USAGE);
        assert!(SYNC_USAGE.contains("/kb sync jira"));
    }

    #[test]
    fn the_jira_page_line_escapes_what_it_carries() {
        let first = jira_page_line(365, None);
        assert!(first.contains("jql: \"updated >= -365d order by updated desc\""), "{first}");
        assert!(
            first.contains("maxResults: \"100\"") && first.contains("fields: \"summary,description,status,project,updated,issuetype\"")
        );
        assert!(!first.contains("nextPageToken") && first.ends_with("{ refused: r.status })"), "{first}");
        let next = jira_page_line(7, Some("a\"b\\c"));
        assert!(next.contains("nextPageToken: \"a\\\"b\\\\c\""), "{next}");
    }

    #[test]
    fn the_chat_sync_words_are_the_source_and_an_optional_count_of_days() {
        assert_eq!(parse_chat_sync("chat"), Ok(DEFAULT_CHAT_BACK));
        assert_eq!(parse_chat_sync("CHAT 7"), Ok(7));
        assert_eq!(parse_chat_sync("chat 7 8"), Err(CHAT_USAGE.to_owned()));
        assert_eq!(parse_chat_sync("chats"), Err(SYNC_USAGE.to_owned()));
        assert!(parse_chat_sync("chat -1").is_err());
    }

    #[test]
    fn a_conversation_id_is_taken_only_when_it_can_be_written_into_an_address() {
        let ok = serde_json::json!({ "id": "dm/Ab_1-xyz", "label": "  Ana  " });
        assert_eq!(chat_group(&ok), Some(("Ab_1-xyz".to_owned(), "Ana".to_owned())));
        assert_eq!(chat_group(&serde_json::json!({ "id": "space/AAA", "label": "" })), Some(("AAA".to_owned(), String::new())));
        assert_eq!(chat_group(&serde_json::json!({ "id": "dm/", "label": "x" })), None);
        assert_eq!(chat_group(&serde_json::json!({ "id": "dm/a/../b", "label": "x" })), None);
        assert_eq!(chat_group(&serde_json::json!({ "id": "dm/a\"b", "label": "x" })), None);
        assert_eq!(chat_group(&serde_json::json!({ "id": "nothing", "label": "x" })), None);
        assert_eq!(chat_group(&serde_json::json!({ "id": "x/AAA", "label": "x" })), None, "only dm and space");
        assert_eq!(chat_group(&serde_json::json!({ "label": "x" })), None);
    }

    #[test]
    fn a_chat_message_is_an_item_at_the_edge_of_the_window_and_not_one_second_before() {
        let since = 1_000_000;
        let at = |ms: i64| serde_json::json!({ "id": "m1", "member": "user/1", "name": "Ana", "at": ms, "text": " hola zebra " });
        let item = chat_item("G1", "Ana Souza", &at(1_000_000_000), since, 5).unwrap();
        assert_eq!((item.source.as_str(), item.kind.as_str(), item.key.as_str()), ("chat", "message", "G1/m1"));
        assert_eq!((item.title.as_str(), item.body.as_str(), item.at), ("Ana · Ana Souza", "hola zebra", 1_000_000));
        assert_eq!(item.url, "https://chat.google.com/app/chat/G1");
        assert!(chat_item("G1", "x", &at(999_999_999), since, 5).is_none(), "one millisecond before the window's second");
        assert!(chat_item("G1", "x", &at(0), since, 5).is_none(), "no time");
        assert!(chat_item("G1", "x", &at(-5), since, 5).is_none(), "a negative time");
        let no_text = serde_json::json!({ "id": "m1", "at": 2_000_000_000_i64, "text": "   " });
        assert!(chat_item("G1", "x", &no_text, since, 5).is_none());
        let no_id = serde_json::json!({ "id": "", "at": 2_000_000_000_i64, "text": "a" });
        assert!(chat_item("G1", "x", &no_id, since, 5).is_none());
        let bare = serde_json::json!({ "id": "m2", "at": 2_000_000_000_i64, "text": "a" });
        assert_eq!(chat_item("G1", "", &bare, since, 5).unwrap().title, "Google Chat");
    }

    #[test]
    fn the_chat_reply_carries_counts_and_never_a_message() {
        let tally = Tally { added: 2, updated: 1, unchanged: 0 };
        let text = chat_text(3, 2, 9, 3, 30, &tally, false);
        assert!(
            text.starts_with(
                "Google Chat: 2 of 3 conversations opened, 9 messages read, 3 of the last 30 days kept: 2 added, 1 updated, 0 unchanged."
            ),
            "{text}"
        );
        assert!(!text.contains("limits"));
        assert!(chat_text(60, 50, 2500, 2000, 30, &tally, true).contains("The limits (50 conversations, 2000 messages) were reached"));
    }

    fn jira_value() -> Value {
        serde_json::json!({
            "issues": [
                { "key": "INV-80", "fields": { "summary": "Atualizar contratos", "description": "h3. Texto\nlinha", "status": { "name": "Tarefas pendentes" },
                  "project": { "key": "INV" }, "issuetype": { "name": "História" }, "updated": "2026-12-01T10:20:30.000-0300" } },
                { "key": "INV-81", "fields": { "summary": "Sem descricao", "description": null, "status": { "name": "Done" },
                  "project": { "key": "INV" }, "issuetype": { "name": "Task" }, "updated": "2026-12-02T00:00:00.000+0000" } },
                { "key": "nope", "fields": { "summary": "bad key", "updated": "2026-12-02T00:00:00.000+0000" } },
                { "key": "INV-82", "fields": { "summary": "bad time", "updated": "yesterday" } },
                { "key": "INV-83", "fields": { "summary": "  ", "updated": "2026-12-02T00:00:00.000+0000" } }
            ],
            "nextPageToken": "tok1",
            "isLast": false
        })
    }

    #[test]
    fn a_jira_page_is_read_and_its_bad_issues_are_counted() {
        let page = parse_jira_page(&jira_value()).unwrap();
        assert_eq!((page.issues.len(), page.skipped, page.next.as_deref()), (2, 3, Some("tok1")));
        let first = &page.issues[0];
        assert_eq!(
            (first.key.as_str(), first.summary.as_str(), first.status.as_str()),
            ("INV-80", "Atualizar contratos", "Tarefas pendentes")
        );
        assert_eq!((first.project.as_str(), first.issuetype.as_str(), first.updated), ("INV", "História", 1_796_131_230));
        assert_eq!(first.description.as_deref(), Some("h3. Texto\nlinha"));
        assert_eq!(page.issues[1].description, None);
        // the last page has no token; an empty token is none
        let last = parse_jira_page(&serde_json::json!({ "issues": [], "isLast": true })).unwrap();
        assert_eq!((last.issues.len(), last.next), (0, None));
        let empty = parse_jira_page(&serde_json::json!({ "issues": [], "nextPageToken": "" })).unwrap();
        assert_eq!(empty.next, None);
        // a refused page and an answer that is not a search
        assert!(parse_jira_page(&serde_json::json!({ "refused": 400 })).unwrap_err().contains("400"));
        assert!(parse_jira_page(&serde_json::json!({ "errorMessages": ["x"] })).is_err());
        assert!(parse_jira_page(&Value::Null).is_err());
    }

    #[test]
    fn a_jira_issue_becomes_an_item_that_a_second_sync_replaces() {
        let issues = parse_jira_page(&jira_value()).unwrap().issues;
        let it = issue_item("https://x.atlassian.net", &issues[0], 500);
        assert_eq!((it.source.as_str(), it.kind.as_str(), it.key.as_str()), ("jira", "issue", "INV-80"));
        assert_eq!(it.title, "INV-80 · Atualizar contratos");
        assert_eq!(it.url, "https://x.atlassian.net/browse/INV-80");
        assert_eq!((it.at, it.added_at), (1_796_131_230, 500));
        assert_eq!(it.body, "INV · História · Tarefas pendentes\n\nh3. Texto\nlinha");
        assert_eq!(it.hash, sha256_hex(&it.body));
        // no description: the header line alone; a description over the cap is cut
        assert_eq!(issue_item("https://x.atlassian.net/", &issues[1], 1).body, "INV · Task · Done");
        let mut long = issues[0].clone();
        long.description = Some("d".repeat(MAX_ISSUE_BODY * 2));
        assert_eq!(
            issue_item("https://x.atlassian.net", &long, 1).body.chars().count(),
            "INV · História · Tarefas pendentes\n\n".chars().count() + MAX_ISSUE_BODY
        );
        // twice: added, then unchanged; a new summary updates the same row, and `@jira` finds it
        let conn = memory();
        let items: Vec<NewItem> = issues.iter().map(|i| issue_item("https://x.atlassian.net", i, 10)).collect();
        assert_eq!(sync_items(&conn, &items).unwrap(), Tally { added: 2, updated: 0, unchanged: 0 });
        assert_eq!(sync_items(&conn, &items).unwrap(), Tally { added: 0, updated: 0, unchanged: 2 });
        let mut renamed = issues.clone();
        renamed[0].summary = "Contratos renovados".to_owned();
        let again: Vec<NewItem> = renamed.iter().map(|i| issue_item("https://x.atlassian.net", i, 20)).collect();
        assert_eq!(sync_items(&conn, &again).unwrap(), Tally { added: 0, updated: 1, unchanged: 1 });
        let found = find_items(&conn, &words("renovados"), &[], Some(JIRA_SOURCE)).unwrap().0;
        assert_eq!((found.len(), found[0].title.as_str()), (1, "INV-80 · Contratos renovados"));
        assert!(valid_source("jira").is_ok());
    }

    #[test]
    fn the_jira_reply() {
        let tally = Tally { added: 3, updated: 1, unchanged: 2 };
        assert_eq!(
            jira_text(6, 0, "x.atlassian.net", 365, &tally, false),
            "Jira: 6 issues of x.atlassian.net updated in the last 365 days: 3 added, 1 updated, 2 unchanged."
        );
        let long = jira_text(6, 2, "x.atlassian.net", 30, &tally, true);
        assert!(long.contains("2 had no usable key") && long.contains("more than 2000"), "{long}");
    }

    #[test]
    fn syncing_twice_adds_then_leaves_and_a_new_title_updates() {
        let conn = memory();
        let items: Vec<NewItem> = [event("a", "One", ""), event("b", "Two", "")].iter().filter_map(|e| event_item(e, 10)).collect();
        assert_eq!(sync_items(&conn, &items).unwrap(), Tally { added: 2, updated: 0, unchanged: 0 });
        assert_eq!(sync_items(&conn, &items).unwrap(), Tally { added: 0, updated: 0, unchanged: 2 });
        let id: i64 = conn.query_row("SELECT id FROM kb_item WHERE key = 'a'", [], |r| r.get(0)).unwrap();
        let again: Vec<NewItem> = [event("a", "One renamed", ""), event("b", "Two", "")].iter().filter_map(|e| event_item(e, 20)).collect();
        assert_eq!(sync_items(&conn, &again).unwrap(), Tally { added: 0, updated: 1, unchanged: 1 });
        let (same, title): (i64, String) =
            conn.query_row("SELECT id, title FROM kb_item WHERE key = 'a'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((same, title.as_str()), (id, "One renamed"));
        let found = find_items(&conn, &words("renamed"), &[], Some("calendar")).unwrap().0;
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn the_calendar_reply() {
        let tally = Tally { added: 3, updated: 1, unchanged: 2 };
        assert_eq!(
            calendar_text(6, 0, "2026-09-11", "2027-02-08", &tally, false),
            "Calendar: 6 events read from 2026-09-11 to 2027-02-08: 3 added, 1 updated, 2 unchanged."
        );
        assert_eq!(
            calendar_text(2000, 0, "a", "b", &Tally::default(), true),
            "Calendar: 2000 events read from a to b: 0 added, 0 updated, 0 unchanged. There were more than 2000; the rest was not read."
        );
        assert_eq!(
            calendar_text(0, 0, "a", "b", &Tally::default(), false),
            "Calendar: 0 events read from a to b: 0 added, 0 updated, 0 unchanged."
        );
        assert_eq!(
            calendar_text(3, 1, "a", "b", &Tally { added: 2, updated: 0, unchanged: 0 }, false),
            "Calendar: 3 events read from a to b: 2 added, 0 updated, 0 unchanged. 1 had no identifier and were not kept."
        );
    }

    fn meeting_url(name: &str) -> String {
        kb_files::file_url(&std::env::temp_dir().join(name)).unwrap()
    }

    #[test]
    fn a_file_address_is_accepted_only_when_it_is_a_plain_file_path() {
        let good = meeting_url("acta uno.txt");
        assert_eq!(clean_file_url(&good).unwrap(), good);
        assert_eq!(clean_file_url(" file:///C:/a/b.vtt ").unwrap(), "file:///C:/a/b.vtt");
        for bad in [
            "file://host/share/x.txt",
            "file:///",
            "file:///C:/dir/",
            "file:///C:/x.txt#frag",
            "file:///C:/x.txt?q=1",
            "http://a.example/x.txt",
            "https://a.example/",
            "javascript:alert(1)",
            "",
            "C:\\x.txt",
        ] {
            assert!(clean_file_url(bad).is_err(), "{bad}");
        }
        let long = format!("file:///C:/{}", "a".repeat(MAX_URL));
        assert!(clean_file_url(&long).is_err());
        // a page can never supply one
        assert!(clean_url(&good).is_err());
        let from_page = serde_json::json!({"title": "T", "url": good, "host": "x", "text": "t", "chars": 1});
        assert!(parse_page(&from_page).is_err());
    }

    #[test]
    fn the_path_and_the_tags_of_add_file_are_read() {
        assert_eq!(parse_add_file(r"C:\a b\c.txt #One #one #two").unwrap(), (r"C:\a b\c.txt".to_owned(), tags(&["one", "two"])));
        assert_eq!(parse_add_file(r#""C:\a b\c.vtt" #x"#).unwrap(), (r"C:\a b\c.vtt".to_owned(), tags(&["x"])));
        assert_eq!(parse_add_file(r"C:\a.srt").unwrap(), (r"C:\a.srt".to_owned(), Vec::new()));
        for bad in ["", "   ", "#tag", r#""C:\a.txt"#, r#""C:\a.txt" word"#, r"C:\a.txt #bad_tag"] {
            assert!(parse_add_file(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_add_file("").unwrap_err(), FILE_ADD_USAGE);
        // the word `file` does not touch `/kb add [@app] [#tag]`
        assert_eq!(kb_files::file_arguments("@Instagram:two #a"), None);
        assert_eq!(kb_files::file_arguments("#a"), None);
        assert_eq!(kb_files::file_arguments(""), None);
        assert_eq!(parse_add("@Instagram:two #a").unwrap(), (Some("Instagram:two".to_owned()), tags(&["a"])));
        assert!(parse_add("file").is_err());
    }

    #[test]
    fn a_meeting_item_is_stored_found_by_its_source_and_shown_by_its_file_name() {
        let conn = memory();
        let prepared = kb_files::prepare(
            &std::env::temp_dir().join("2026-12-10 acta.md"),
            kb_files::Format::Markdown,
            "# Budget review\n\nThe zebra budget was approved.",
            None,
            50,
            MAX_TEXT,
            MAX_TITLE,
        )
        .unwrap();
        let first = file_item(&prepared, 100).unwrap();
        assert_eq!((first.source.as_str(), first.kind.as_str(), first.title.as_str()), ("meeting", "minutes", "Budget review"));
        assert_eq!(first.key, first.url);
        let Stored::Added(id) = put_item(&conn, &first).unwrap() else { panic!() };
        add_tags(&conn, id, &tags(&["acta"])).unwrap();
        // the same file again with the same content
        assert_eq!(put_item(&conn, &file_item(&prepared, 200).unwrap()).unwrap(), Stored::Unchanged(id));
        // the same path with changed content updates the same row
        let edited = kb_files::prepare(
            &std::env::temp_dir().join("2026-12-10 acta.md"),
            kb_files::Format::Markdown,
            "# Budget review\n\nThe zebra budget was rejected.",
            None,
            50,
            MAX_TEXT,
            MAX_TITLE,
        )
        .unwrap();
        assert_eq!(put_item(&conn, &file_item(&edited, 300).unwrap()).unwrap(), Stored::Updated(id));
        // a page of another source with the same words
        put_item(&conn, &item("https://a.example/1", "a.example", "Zebras", "the zebra", 10)).unwrap();
        let all = find_items(&conn, &words("zebra"), &[], None).unwrap().0;
        assert_eq!(all.len(), 2);
        let meeting = find_items(&conn, &words("zebra rejected"), &tags(&["acta"]), Some(MEETING_SOURCE)).unwrap().0;
        assert_eq!(meeting.len(), 1);
        assert_eq!(meeting[0].source, "meeting");
        let text = about_text("zebra", &meeting, false, &MailPart::NotAsked, utc());
        assert!(text.contains("meeting (1)"), "{text}");
        assert!(text.contains("Budget review — 2026-12-10 acta.md"), "{text}");
        assert!(!text.contains("file:///"), "{text}");
        let listed = list_items(&conn, &[], Some(MEETING_SOURCE)).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(list_text(&listed, utc()).ends_with("meeting Budget review 2026-12-10 acta.md"));
        // the other sources keep the address as the reference
        assert_eq!(shown_reference("a.example", "https://a.example/1"), "https://a.example/1");
        assert_eq!(shown_reference("calendar", &meeting_url("x.txt")), meeting_url("x.txt"));
        assert_eq!(shown_reference("meeting", "not a file address"), "not a file address");
        assert_eq!(shown_reference("meeting", &meeting_url("acta uno.txt")), "acta uno.txt");
    }

    #[test]
    fn the_meeting_source_is_a_valid_filter_word() {
        assert_eq!(parse_filters("budget @meeting", ABOUT_USAGE, true).unwrap().source.as_deref(), Some("meeting"));
        assert_eq!(parse_filters("@Meeting", LIST_USAGE, false).unwrap().source.as_deref(), Some("meeting"));
        assert_eq!(valid_source("meeting").unwrap(), MEETING_SOURCE);
        assert!(KB_USAGE.contains("/kb add file <path>"));
    }

    #[test]
    fn the_ninth_batch_keeps_the_index_in_step_with_the_table() {
        assert!(crate::app_state::MIGRATIONS.len() >= 9, "the ninth batch is the knowledge tables");
        let conn = memory();
        put_item(&conn, &item("https://a.example/1", "a.example", "One", "zebra", 100)).unwrap();
        conn.execute("DELETE FROM kb_item", []).unwrap();
        assert!(find_items(&conn, &words("zebra"), &[], None).unwrap().0.is_empty());
    }
}
