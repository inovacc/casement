//! What an answer of Lumi rests on (Lumi `spec/32` REF-001 to REF-005, drawn by the panel's 3.0 look).
//!
//! A tool that read something the person can go back to calls [`note`]: what was read is kept here and the tool's result carries its
//! mark, `"cite_as": "[s4821]"`, which the model writes after a statement that rests on it. [`cited`] turns the marks of an answer
//! into the numbers the panel draws, `[1]`, `[2]`, in the order they first appear. A source is only what a tool really read: a mark
//! nobody gave is taken out, and a number the model wrote by itself never becomes a citation.
//!
//! They are kept in memory only, the last [`KEPT`] of this run. An answer reopened after a restart shows its text without the marks.

use chrono::{DateTime, SecondsFormat, Utc};
use lumi::tools::Entry;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::{AppHandle, Url, Webview};

/// How many sources are kept.
const KEPT: usize = 500;
/// Said by the description of each tool that notes what it read.
pub(crate) const CITE: &str =
    " A `cite_as` in the result, or in an entry of it, is the mark of that source: write it, exactly as given, right after each statement that rests on it.";

/// A tool whose results carry marks says so to the model.
pub(crate) fn cites(mut entry: Entry) -> Entry {
    entry.declaration.description.push_str(CITE);
    entry
}

/// What a tool read.
#[derive(Clone, Debug)]
pub(crate) struct Source {
    /// `page`, `email`, `chat`, `document` or `post`; the panel's words for it are in `src/host-texts.ts`.
    pub kind: &'static str,
    pub title: String,
    /// Where it is, in words the person knows: the site, or who sent it.
    pub origin: String,
    /// The tab it was read in and its address, for a source that can be opened.
    pub page: Option<(u32, Url)>,
}

struct Noted {
    id: u32,
    at: DateTime<Utc>,
    source: Source,
}

struct Book {
    next: u32,
    noted: VecDeque<Noted>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn book() -> MutexGuard<'static, Option<Book>> {
    BOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Source {
    /// What cannot be opened from its number.
    pub(crate) fn kept(kind: &'static str, title: impl Into<String>, origin: impl Into<String>) -> Self {
        Self { kind, title: title.into(), origin: origin.into(), page: None }
    }
}

/// Keeps what was read and puts its mark in the tool's result.
pub(crate) fn note(value: &mut Value, source: Source) {
    let now = Utc::now();
    let mut book = book();
    // The marks of an earlier run stay in the stored conversations, so this run does not start again from the same number.
    let book = book.get_or_insert_with(|| Book {
        next: 1000 + u32::try_from(now.timestamp().rem_euclid(1_000_000)).unwrap_or_default(),
        noted: VecDeque::new(),
    });
    let id = book.next;
    book.next = book.next.wrapping_add(1);
    if book.noted.len() == KEPT {
        book.noted.pop_front();
    }
    book.noted.push_back(Noted { id, at: now, source });
    value["cite_as"] = Value::String(format!("[s{id}]"));
}

/// The ids of a bracket's inside when it holds marks and nothing else: `s12`, or `s12, s13`.
fn marks(inside: &str) -> Option<Vec<u32>> {
    inside
        .split([',', ';'])
        .map(|part| {
            let digits = part.trim().strip_prefix('s')?;
            (digits.len() >= 4 && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok()).flatten()
        })
        .collect()
}

/// The text with each mark replaced by what `number` gives for it; a mark it gives nothing for is taken out with the space before it.
fn replaced(text: &str, mut number: impl FnMut(u32) -> Option<usize>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let found = from.find(']').and_then(|end| marks(&from[1..end]).map(|ids| (end, ids)));
        let Some((end, ids)) = found else {
            out.push('[');
            rest = &from[1..];
            continue;
        };
        let numbers: Vec<usize> = ids.into_iter().filter_map(&mut number).collect();
        if numbers.is_empty() {
            out.truncate(out.trim_end_matches(' ').len());
        }
        for n in numbers {
            out.push_str(&format!("[{OURS}{n}]"));
        }
        rest = &from[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Stands inside our own numbers until the model's are told apart.
const OURS: char = '\u{E000}';
/// Drawn as nothing; a number that holds it is not a citation to the panel.
const JOINER: char = '\u{2060}';

/// `[1]` written by the model itself, outside code, is kept as text that the panel does not take for one of the `count` sources.
fn told_apart(text: &str, count: usize) -> String {
    let mut out = text.to_owned();
    for n in 1..=count {
        out = out.replace(&format!("[{n}]"), &format!("[{JOINER}{n}]"));
    }
    out.replace(OURS, "")
}

/// An answer as the panel draws it: its text with numbers, and the sources those numbers name.
pub(crate) fn cited(text: &str) -> (String, Vec<Value>) {
    let book = book();
    let noted = book.as_ref().map(|b| &b.noted);
    let mut order: Vec<u32> = Vec::new();
    let text = replaced(&text.replace(OURS, ""), |id| {
        noted?.iter().find(|n| n.id == id)?;
        let at = order.iter().position(|had| *had == id).unwrap_or_else(|| {
            order.push(id);
            order.len() - 1
        });
        Some(at + 1)
    });
    let references = order.iter().filter_map(|id| noted?.iter().find(|n| n.id == *id)).map(reference).collect();
    (told_apart(&text, order.len()), references)
}

/// The panel's `AnswerReference`. No address goes to the panel: it asks to open a source by its id.
fn reference(noted: &Noted) -> Value {
    let Noted { id, at, source } = noted;
    json!({"id": id.to_string(), "kind": source.kind, "title": source.title, "origin": source.origin,
        "retrievedAt": at.to_rfc3339_opts(SecondsFormat::Secs, true), "permission": "allowed", "verification": "verified",
        "canOpen": source.page.is_some()})
}

/// The panel's `PanelHost.openSource`: the tab it was read in while that tab still shows it, else its address in a Browser tab.
#[tauri::command]
pub(crate) async fn source_open(id: String, webview: Webview, app: AppHandle) -> Result<(), String> {
    if webview.label() != "lumi" {
        return Err("Only Lumi's panel opens a source.".to_owned());
    }
    let page = id.parse::<u32>().ok().and_then(|id| book().as_ref()?.noted.iter().find(|n| n.id == id)?.source.page.clone());
    let (tab, url) = page.ok_or_else(|| "This source can no longer be opened from here; ask Lumi again.".to_owned())?;
    tauri::async_runtime::spawn_blocking(move || {
        if crate::tabs::page_in(&app, tab).and_then(|p| p.url().ok()).is_some_and(|now| now == url) {
            return crate::tabs::select(&app, tab);
        }
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return Err("The page is no longer open, and its address is not one Casement opens by itself.".to_owned());
        }
        crate::tabs::open_new_browser_url(&app, url)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(title: &str) -> String {
        let mut value = json!({});
        let url = Url::parse("https://example.test/a").expect("an address");
        note(&mut value, Source { kind: "page", title: title.into(), origin: "example.test".into(), page: Some((1, url)) });
        value["cite_as"].as_str().expect("a mark").to_owned()
    }

    #[test]
    fn marks_become_numbers_in_the_order_they_appear_and_each_source_is_listed_once() {
        let (a, b) = (read("A"), read("B"));
        let (text, sources) = cited(&format!("Uno {b}. Dos {a}. Tres {b}."));
        assert_eq!(text, "Uno [1]. Dos [2]. Tres [1].");
        assert_eq!(sources.iter().map(|s| s["title"].as_str().unwrap_or_default()).collect::<Vec<_>>(), ["B", "A"]);
        assert!(sources[0]["canOpen"] == true && !sources[0].to_string().contains("https://"), "no address goes to the panel");
        let both = format!("Uno [{}, {}].", &a[1..a.len() - 1], &b[1..b.len() - 1]);
        assert_eq!(cited(&both).0, "Uno [1][2].");
    }

    #[test]
    fn a_mark_nobody_gave_is_taken_out_and_names_no_source() {
        assert_eq!(cited("Uno [s0000]. Dos."), ("Uno. Dos.".to_owned(), Vec::new()));
    }

    #[test]
    fn a_number_the_model_wrote_is_never_a_citation() {
        let a = read("A");
        let (text, sources) = cited(&format!("Ver [1] y {a}, no [2]."));
        assert_eq!(text, "Ver [\u{2060}1] y [1], no [2].");
        assert_eq!(sources.len(), 1);
        assert_eq!(cited("Ver [1].").0, "Ver [1].", "with no source the text is not touched");
    }

    #[test]
    fn other_brackets_stay_as_they_are() {
        for text in ["", "[", "a [b](https://x.test) c", "lista[i]", "[s12]", "[site]", "[s1234", "[]", "[á] [s123x4]"] {
            assert_eq!(cited(text).0, text);
        }
    }
}
