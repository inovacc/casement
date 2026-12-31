//! `/diagnose`: Casement collects the evidence of a misbehaving page, or of a browser extension's background worker, itself,
//! through the engine's developer protocol and with no DevTools window (operator, 2026-12-08: "Cuando detectes un gap … abre el
//! debugging console, indaga el problema de raíz"; docs/BACKLOG.md B-104, B-105). the desktop hand could not drive the DevTools window (a
//! blank capture), and a session typing JavaScript by hand through `/tab run` was the only other way in.
//!
//! What it records, for N seconds (default [`DEFAULT_SECONDS`], [`MIN_SECONDS`] to [`MAX_SECONDS`], refused outside that), on one
//! page: console calls (`Runtime.consoleAPICalled`), uncaught exceptions (`Runtime.exceptionThrown`), log entries
//! (`Log.entryAdded`), navigations with their final address (`Page.frameNavigated`), failed requests (`Network.loadingFailed`)
//! and answers of status 400 or more (`Network.responseReceived`). A request is told as its method, its host and its path; never a
//! query string, a fragment, a header, a body, a cookie or a token (the addresses go through [`strip_query`], and no header or
//! body is ever asked of the engine). Console text is the page's own and is cut at [`TEXT_MAX`] characters a line.
//!
//! Where it goes: the answer in the panel is the summary ([`summary`]: counts per kind, the first [`SHOWN`] lines of each), and
//! the whole record is rows of the `apps` database (`diagnosis`, `diagnosis_entry`, batch 5 of `app_state.rs`), read back by
//! `/diagnose last` and `/diagnose show <id>`; no file is written.
//!
//! The protocol is reached in-process, as `observer.rs` and `devtools.rs` do (`ICoreWebView2::CallDevToolsProtocolMethod`,
//! `GetDevToolsProtocolEventReceiver`, webview2-com 0.39.1 `bindings.rs`), not through a remote debugging port. The receivers this
//! module adds are its own and are removed when the window ends; it sends `Page.disable` at the end and leaves
//! `Runtime`, `Log` and `Network` enabled, because the page log (`devtools.rs`) and the calls (`calls.rs`) depend on them.
//!
//! Extension workers (`/diagnose worker <extension id | name> [seconds] [@<app>]`): the page's session is asked
//! `Target.getTargets`, the targets of type `service_worker` (and `background_page`) whose address starts with
//! `chrome-extension://<id>/` are attached with `Target.attachToTarget {flatten: true}`, and `Runtime.enable` and `Log.enable`
//! are sent in each attached session through `ICoreWebView2_11::CallDevToolsProtocolMethodForSession`; their events arrive in the
//! same receivers, told apart by `ICoreWebView2DevToolsProtocolEventReceivedEventArgs2::SessionId`. `/diagnose targets` lists
//! what the page's session exposes (type and address without query), which is the evidence of what WebView2 gives; what it
//! answered on the day is in docs/BUGS.md (`B-diagnose-worker-targets`).
//!
//! Tabs opened during an act (`B-diagnose-act-records-the-wrong-tab`): `/diagnose act` arms its recording, so that `tabs::create_view`
//! hands every page webview it makes while the recording is open to [`tab_created`], which attaches the same receivers to it
//! before anything else runs (the first navigation and its redirects are in the record) and sends `Runtime`, `Log`, `Page` and
//! `Network` `enable` without waiting for the engine (`create_view` may run on the interface thread). One recording holds several
//! sources (the target page, each tab opened, and the page that holds an extension's worker sessions); each row says which tab it
//! came from. The navigations of a tab are rows of kind `nav` ([`nav::Step`]) told as an ordered chain ([`nav::chain`]), in the
//! answer and in `/diagnose show`. When the command belongs to an extension (`/jira rovo ...`, [`extension_of_command`]) the
//! extension worker's console for the same window is in the same answer.
//!
//! `unsafe`: as in `observer.rs`, COM interfaces of WebView2; each block has its `SAFETY` line. Windows only.

mod nav;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use broker::Broker;
use rusqlite::params;
use serde_json::Value;
use tauri::{AppHandle, Manager};

/// Seconds a recording lasts when none is given.
pub(crate) const DEFAULT_SECONDS: u64 = 10;
/// The fewest seconds a recording may last.
pub(crate) const MIN_SECONDS: u64 = 1;
/// The most seconds a recording may last.
pub(crate) const MAX_SECONDS: u64 = 120;
/// Characters of one console line kept; the rest is cut and the cut said.
const TEXT_MAX: usize = 500;
/// Lines of each kind the summary shows.
const SHOWN: usize = 10;
/// Lines of a whole record `/diagnose show` prints.
const SHOW_LIMIT: usize = 300;
/// Entries one recording keeps; past it they are counted, not kept.
const ENTRY_CAP: usize = 2_000;
/// Requests remembered to name a failure (the engine's failure event carries no address).
const REQUEST_CAP: usize = 4_000;
/// A begun recording nobody ended is stopped after this long.
const STALE: Duration = Duration::from_secs(300);

const USAGE: &str = "Usage: /diagnose [@<app>[:<account>]] [seconds] | /diagnose act [@<app>[:<account>]] [seconds] <command> | \
    /diagnose worker <extension id | name> [seconds] [@<app>] | /diagnose targets [@<app>] | /diagnose last | /diagnose show <id>. \
    Seconds: 1 to 120, default 10.";

// ---------------------------------------------------------------------------------------------------------------------------
// Pure parts
// ---------------------------------------------------------------------------------------------------------------------------

/// One thing a recording saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Milliseconds after the recording began.
    pub(crate) ms: u64,
    /// `console`, `exception`, `log`, `nav` (a step of a navigation, [`nav::Step`]), `failed`, `http`, `note`, `tab` (a tab joined the
    /// recording: its level is `target`, `opened` or `closed`, its text what the tab is called), or one of the first three as
    /// `worker-…`. A record kept before steps existed has `navigation`.
    pub(crate) kind: String,
    /// The console call's type, the log level, the status, the step's name for a `nav`.
    pub(crate) level: String,
    pub(crate) text: String,
    /// The tab the row came from (its webview's label, `page-4`); empty for a worker's, a note, or a record of one page.
    pub(crate) tab: String,
}

/// An address with nothing a person or a site could have put a secret in: no query string, no fragment, no user or password. A
/// `data:` address is told as `data:` alone, whatever follows.
pub(crate) fn strip_query(url: &str) -> String {
    let url = url.trim();
    if url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("data:")) {
        return "data:".to_owned();
    }
    let base = &url[..url.find(['?', '#']).unwrap_or(url.len())];
    match base.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = match rest.find('/') {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            };
            let host = authority.rsplit('@').next().unwrap_or(authority);
            format!("{scheme}://{host}{path}")
        }
        None => base.to_owned(),
    }
}

/// [`strip_query`] without the scheme: `host/path`.
pub(crate) fn host_path(url: &str) -> String {
    let clean = strip_query(url);
    match clean.split_once("://") {
        Some((_, rest)) => rest.to_owned(),
        None => clean,
    }
}

/// A line of text on one line, cut at [`TEXT_MAX`] characters with the number left out said.
pub(crate) fn cut(text: &str) -> String {
    let one: String = text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let count = one.chars().count();
    if count <= TEXT_MAX {
        return one;
    }
    let kept: String = one.chars().take(TEXT_MAX).collect();
    format!("{kept} [+{} characters]", count - TEXT_MAX)
}

/// The seconds a recording lasts: none given is [`DEFAULT_SECONDS`]; a word that is not a whole number, or one outside
/// [`MIN_SECONDS`] to [`MAX_SECONDS`], is refused with the range said.
pub(crate) fn parse_seconds(word: Option<&str>) -> Result<u64, String> {
    let Some(word) = word else { return Ok(DEFAULT_SECONDS) };
    let refusal = || format!("Seconds are a whole number from {MIN_SECONDS} to {MAX_SECONDS}; \"{}\" is not.", cut(word));
    let n: u64 = word.trim().parse().map_err(|_| refusal())?;
    if (MIN_SECONDS..=MAX_SECONDS).contains(&n) {
        Ok(n)
    } else {
        Err(refusal())
    }
}

/// What one protocol event says, as an [`Entry`]; `None` for an event this record does not keep, one that cannot be read, and the
/// request events that only teach `requests` an address. `requests` maps a request id to `METHOD host/path`.
pub(crate) fn entry_of(event: &str, params: &Value, ms: u64, requests: &mut HashMap<String, String>) -> Option<Entry> {
    let entry = |kind: &str, level: String, text: String| Entry { ms, kind: kind.to_owned(), level, text: cut(&text), tab: String::new() };
    match event {
        "Runtime.consoleAPICalled" => {
            let args = params.get("args")?.as_array()?;
            let text = args.iter().map(crate::devtools::shown).collect::<Vec<_>>().join(" ");
            let level = params.get("type").and_then(Value::as_str).unwrap_or("log").to_owned();
            Some(entry("console", level, text))
        }
        "Runtime.exceptionThrown" => {
            let details = params.get("exceptionDetails")?;
            let text = details
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .or_else(|| details.get("text").and_then(Value::as_str))
                .unwrap_or("exception");
            let at = details.get("url").and_then(Value::as_str).filter(|u| !u.is_empty());
            let text = match at {
                Some(url) => format!("{text} ({})", strip_query(url)),
                None => text.to_owned(),
            };
            Some(entry("exception", "error".to_owned(), text))
        }
        "Log.entryAdded" => {
            let log = params.get("entry")?;
            let text = log.get("text").and_then(Value::as_str).unwrap_or_default();
            let level = log.get("level").and_then(Value::as_str).unwrap_or("info").to_owned();
            let text = match log.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                Some(url) => format!("{text} ({})", strip_query(url)),
                None => text.to_owned(),
            };
            Some(entry("log", level, text))
        }
        "Network.requestWillBeSent" => {
            let id = params.get("requestId")?.as_str()?;
            let request = params.get("request")?;
            let method = request.get("method").and_then(Value::as_str).unwrap_or("GET");
            let url = request.get("url").and_then(Value::as_str)?;
            if requests.len() >= REQUEST_CAP {
                requests.clear();
            }
            requests.insert(id.to_owned(), format!("{method} {}", host_path(url)));
            None
        }
        "Network.loadingFailed" => {
            let id = params.get("requestId")?.as_str()?;
            let what = requests.get(id).cloned().unwrap_or_else(|| "a request".to_owned());
            let error = params.get("errorText").and_then(Value::as_str).unwrap_or("failed");
            let blocked = params.get("blockedReason").and_then(Value::as_str).map(|b| format!(", blocked: {b}")).unwrap_or_default();
            Some(entry("failed", "error".to_owned(), format!("{what}: {error}{blocked}")))
        }
        "Network.responseReceived" => {
            let id = params.get("requestId")?.as_str()?;
            let response = params.get("response")?;
            let status = response.get("status").and_then(Value::as_u64).filter(|s| *s >= 400)?;
            let what = match (requests.get(id), response.get("url").and_then(Value::as_str)) {
                (Some(known), _) => known.clone(),
                (None, Some(url)) => format!("? {}", host_path(url)),
                (None, None) => "a request".to_owned(),
            };
            Some(entry("http", status.to_string(), format!("{what} answered {status}")))
        }
        _ => None,
    }
}

/// What a recording has collected while it runs.
pub(crate) struct Sink {
    started: Instant,
    entries: Vec<Entry>,
    /// The requests each tab made, by request id (ids are the engine's own per webview, so they are kept apart).
    requests: HashMap<String, HashMap<String, String>>,
    /// The sessions attached to workers.
    workers: HashSet<String>,
    /// Entries past [`ENTRY_CAP`].
    dropped: u64,
    /// Set when the recording ended: an event that arrives after it is dropped.
    ended: bool,
}

impl Sink {
    pub(crate) fn new() -> Self {
        Self { started: Instant::now(), entries: Vec::new(), requests: HashMap::new(), workers: HashSet::new(), dropped: 0, ended: false }
    }

    fn ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// One event of the engine, from tab `tab` (its webview's label), from `session` (empty: the page's own). A worker's rows have no
    /// tab: the worker is the extension's, whichever page it was reached through.
    pub(crate) fn accept(&mut self, tab: &str, event: &str, params: &Value, session: &str) {
        let worker = !session.is_empty();
        if self.ended || (worker && !self.workers.contains(session)) {
            return;
        }
        let ms = self.ms();
        let tab = if worker { "" } else { tab };
        if !worker {
            if let Some(step) = nav::step_of(event, params) {
                self.push(step.to_entry(ms, tab));
            }
        }
        let entry = {
            let requests = self.requests.entry(tab.to_owned()).or_default();
            entry_of(event, params, ms, requests)
        };
        let Some(mut entry) = entry else { return };
        if worker {
            entry.kind = format!("worker-{}", entry.kind);
        }
        entry.tab = tab.to_owned();
        self.push(entry);
    }

    /// Whether tab `key` joined the recording already.
    pub(crate) fn has_tab(&self, key: &str) -> bool {
        self.entries.iter().any(|e| e.kind == "tab" && e.tab == key && e.level != "closed")
    }

    /// Tab `key` (called `label`) joins the recording as its `target` or as one `opened` during it.
    pub(crate) fn open_tab(&mut self, key: &str, label: &str, role: &str) {
        let ms = self.ms();
        self.push(Entry { ms, kind: "tab".to_owned(), level: role.to_owned(), text: cut(label), tab: key.to_owned() });
    }

    /// Tab `key` was closed while the recording ran.
    pub(crate) fn tab_closed(&mut self, key: &str) {
        if self.has_tab(key) {
            let ms = self.ms();
            self.push(Entry { ms, kind: "tab".to_owned(), level: "closed".to_owned(), text: String::new(), tab: key.to_owned() });
        }
    }

    fn push(&mut self, entry: Entry) {
        if self.entries.len() >= ENTRY_CAP {
            self.dropped += 1;
        } else {
            self.entries.push(entry);
        }
    }

    /// A line of the recording's own (a worker that could not be attached, say).
    pub(crate) fn note(&mut self, text: &str) {
        let ms = self.ms();
        self.push(Entry { ms, kind: "note".to_owned(), level: "info".to_owned(), text: cut(text), tab: String::new() });
    }

    fn take(&mut self) -> (Vec<Entry>, u64) {
        self.ended = true;
        (std::mem::take(&mut self.entries), self.dropped)
    }
}

/// The kinds in the order the summary lists them, with their headings. `nav` is told as a chain, not as lines.
const KINDS: [(&str, &str); 10] = [
    ("note", "Notes"),
    (nav::KIND, "Navigations"),
    ("exception", "Exceptions"),
    ("console", "Console"),
    ("log", "Browser log"),
    ("failed", "Failed requests"),
    ("http", "Requests answered 400 or more"),
    ("worker-exception", "Worker exceptions"),
    ("worker-console", "Worker console"),
    ("worker-log", "Worker log"),
];

fn when(ms: u64) -> String {
    format!("+{}.{}s", ms / 1_000, (ms % 1_000) / 100)
}

fn line_of(e: &Entry) -> String {
    format!("{} {}: {}", when(e.ms), e.level, e.text)
}

/// Lines of one tab's chain the answer tells; `/diagnose show` tells [`SHOW_LIMIT`].
const CHAIN_SHOWN: usize = 40;

/// One tab of a recording, as its `tab` rows tell it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabInfo {
    pub(crate) key: String,
    pub(crate) label: String,
    /// `target` or `opened`; `row` for a tab that has rows but no `tab` row of its own (a record that does not tell).
    pub(crate) role: String,
    pub(crate) closed: bool,
}

/// The tabs of a recording in the order they joined it, then those that only have rows.
pub(crate) fn tabs_of(entries: &[Entry]) -> Vec<TabInfo> {
    let mut tabs: Vec<TabInfo> = Vec::new();
    for e in entries.iter().filter(|e| e.kind == "tab") {
        match tabs.iter_mut().find(|t| t.key == e.tab) {
            Some(t) if e.level == "closed" => t.closed = true,
            Some(_) => {}
            None => tabs.push(TabInfo { key: e.tab.clone(), label: e.text.clone(), role: e.level.clone(), closed: e.level == "closed" }),
        }
    }
    for e in entries.iter().filter(|e| !e.tab.is_empty() && e.kind != "tab") {
        if !tabs.iter().any(|t| t.key == e.tab) {
            tabs.push(TabInfo { key: e.tab.clone(), label: e.tab.clone(), role: "row".to_owned(), closed: false });
        }
    }
    tabs
}

fn tab_heading(t: &TabInfo) -> String {
    let role = match t.role.as_str() {
        "target" => "the tab recorded",
        "opened" => "a tab opened during the recording",
        _ => "a tab",
    };
    let closed = if t.closed { ", closed before the recording ended" } else { "" };
    format!("Tab {}: {} ({role}{closed})", t.key, t.label)
}

/// The navigation chain of `group`, as a heading and its numbered lines, or nothing when the group did not navigate.
fn chain_section(group: &[&Entry], indent: &str, cap: usize) -> Option<String> {
    let chain = nav::chain(group, cap);
    if chain.lines.is_empty() && chain.hidden == 0 {
        return None;
    }
    let mut out = format!("\n\n{indent}Navigations ({} steps):", group.iter().filter(|e| nav::Step::from_entry(e).is_some()).count());
    for line in &chain.lines {
        out.push_str(&format!("\n{indent}  {line}"));
    }
    if chain.hidden > 0 {
        out.push_str(&format!("\n{indent}  ({} steps of subframes are not told)", chain.hidden));
    }
    Some(out)
}

/// The kinds of `group`, in the order of [`KINDS`]: the navigation chain, then the first [`SHOWN`] lines of each other kind.
fn sections(group: &[&Entry], indent: &str) -> String {
    let mut out = String::new();
    for (kind, heading) in KINDS {
        if kind == nav::KIND {
            out.extend(chain_section(group, indent, CHAIN_SHOWN));
            continue;
        }
        let of: Vec<&&Entry> = group.iter().filter(|e| e.kind == kind).collect();
        if of.is_empty() {
            continue;
        }
        out.push_str(&format!("\n\n{indent}{heading} ({}):", of.len()));
        for e in of.iter().take(SHOWN) {
            out.push_str(&format!("\n{indent}  {}", line_of(e)));
        }
        if of.len() > SHOWN {
            out.push_str(&format!("\n{indent}  ... and {} more", of.len() - SHOWN));
        }
    }
    out
}

/// The answer in the panel: how many of each kind, then one block per tab (its navigation chain and the first [`SHOWN`] lines of each
/// other kind), then what belongs to no tab (notes, an extension worker's console).
pub(crate) fn summary(label: &str, seconds: u64, entries: &[Entry], dropped: u64) -> String {
    let tabs = tabs_of(entries);
    let real: Vec<&Entry> = entries.iter().filter(|e| e.kind != "tab").collect();
    let opened = tabs.iter().filter(|t| t.role == "opened").count();
    if real.is_empty() && dropped == 0 && opened == 0 {
        return format!("Nothing was recorded on {label} in {seconds} s: no console line, exception, navigation or failed request.");
    }
    let counts: Vec<String> = KINDS
        .iter()
        .filter_map(|(kind, _)| {
            let n = real.iter().filter(|e| e.kind == *kind).count();
            (n > 0).then(|| format!("{kind} {n}"))
        })
        .collect();
    let mut out = format!("Recorded {} entries on {label} in {seconds} s ({}).", real.len() as u64 + dropped, counts.join(", "));
    if dropped > 0 {
        out.push_str(&format!(" {dropped} past the {ENTRY_CAP} kept were counted, not kept."));
    }
    if tabs.len() > 1 || opened > 0 {
        out.push_str(&format!(" Tabs recorded: {}.", tabs.len()));
    }
    for t in &tabs {
        let group: Vec<&Entry> = real.iter().copied().filter(|e| e.tab == t.key).collect();
        out.push_str(&format!("\n\n{}", tab_heading(t)));
        let body = sections(&group, "  ");
        if body.is_empty() {
            out.push_str("\n  nothing was recorded on it");
        } else {
            out.push_str(&body);
        }
    }
    let rest: Vec<&Entry> = real.iter().copied().filter(|e| e.tab.is_empty()).collect();
    out.push_str(&sections(&rest, ""));
    out
}

/// One target of the engine's browser, as `Target.getTargets` tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetInfo {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) url: String,
}

/// The targets in a `Target.getTargets` answer; an answer that is not that is no targets.
pub(crate) fn targets_of(json: &str) -> Vec<TargetInfo> {
    let Ok(value) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(list) = value.get("targetInfos").and_then(Value::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|t| {
            Some(TargetInfo {
                id: t.get("targetId")?.as_str()?.to_owned(),
                kind: t.get("type")?.as_str()?.to_owned(),
                url: t.get("url").and_then(Value::as_str).unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

/// The targets that are extension `id`'s background: a `service_worker` (or a `background_page` of a manifest 2 extension) whose
/// address starts with `chrome-extension://<id>/`, each target once, in the order they were listed. An extension can have more
/// than one (a stopped one beside a new one), and every one is wanted.
pub(crate) fn workers_of<'a>(targets: &'a [TargetInfo], id: &str) -> Vec<&'a TargetInfo> {
    let prefix = format!("chrome-extension://{id}/");
    let mut seen = HashSet::new();
    targets
        .iter()
        .filter(|t| (t.kind == "service_worker" || t.kind == "background_page") && t.url.starts_with(&prefix) && seen.insert(t.id.as_str()))
        .collect()
}

/// What the page's session exposes: how many of each type, then each target's type and address without its query.
pub(crate) fn targets_text(targets: &[TargetInfo]) -> String {
    if targets.is_empty() {
        return "The page's protocol session listed no target.".to_owned();
    }
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for t in targets {
        match kinds.iter_mut().find(|(k, _)| *k == t.kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((&t.kind, 1)),
        }
    }
    let counts: Vec<String> = kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
    let mut out = format!("{} targets ({}):", targets.len(), counts.join(", "));
    for t in targets.iter().take(60) {
        out.push_str(&format!("\n  {}  {}", t.kind, strip_query(&t.url)));
    }
    if targets.len() > 60 {
        out.push_str(&format!("\n  ... and {} more", targets.len() - 60));
    }
    out
}

/// The extension a word names: its id as typed, else the one extension among `known` (`(id, name)`) whose name holds the word
/// (case ignored). Several, or none, are refused with what to type.
pub(crate) fn resolve_extension(word: &str, known: &[(String, String)]) -> Result<String, String> {
    let word = word.trim();
    if crate::extensions::valid_id(word) {
        return Ok(word.to_owned());
    }
    if word.is_empty() {
        return Err("Name an extension: its id (32 letters) or part of its name.".to_owned());
    }
    let wanted = word.to_lowercase();
    let mut found: Vec<&(String, String)> = known.iter().filter(|(_, name)| name.to_lowercase().contains(&wanted)).collect();
    found.dedup_by(|a, b| a.0 == b.0);
    match found.as_slice() {
        [(id, _)] => Ok(id.clone()),
        [] => Err(format!("No extension is named like \"{}\". Type its id (32 letters).", cut(word))),
        many => Err(format!(
            "\"{}\" names {} extensions: {}. Type the id.",
            cut(word),
            many.len(),
            many.iter().map(|(id, name)| format!("{name} {id}")).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// What `/diagnose <words>` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verb {
    Record { target: Option<String>, seconds: u64 },
    Worker { extension: String, target: Option<String>, seconds: u64 },
    Targets { target: Option<String> },
    Last,
    Show(i64),
}

/// A target word (`@jira`, `@whatsapp:work`) without its `@`, or `None` for a word that is not one.
fn target_word(word: &str) -> Option<String> {
    word.strip_prefix('@').filter(|w| !w.is_empty()).map(str::to_owned)
}

/// Reads `/diagnose`'s words: `[@target] [seconds]`, `worker <ext> [seconds] [@target]`, `targets [@target]`, `last`, `show <id>`.
pub(crate) fn parse(args: &str) -> Result<Verb, String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let verb = words.first().map(|w| w.to_ascii_lowercase());
    match verb.as_deref() {
        Some("last") if words.len() == 1 => Ok(Verb::Last),
        Some("show") => match words.as_slice() {
            [_, id] => id
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .map(Verb::Show)
                .ok_or_else(|| format!("\"{}\" is not a diagnosis number. {USAGE}", cut(id))),
            _ => Err(USAGE.to_owned()),
        },
        Some("targets") => match words.as_slice() {
            [_] => Ok(Verb::Targets { target: None }),
            [_, t] => target_word(t).map(|t| Verb::Targets { target: Some(t) }).ok_or_else(|| USAGE.to_owned()),
            _ => Err(USAGE.to_owned()),
        },
        Some("worker") => {
            let extension = words.get(1).ok_or_else(|| USAGE.to_owned())?;
            let (target, seconds) = target_and_seconds(&words[2..])?;
            Ok(Verb::Worker { extension: (*extension).to_owned(), target, seconds })
        }
        Some("act") => Err("`/diagnose act` runs from Lumi's panel: /diagnose act [@<app>] [seconds] <command>.".to_owned()),
        _ => {
            let (target, seconds) = target_and_seconds(&words)?;
            Ok(Verb::Record { target, seconds })
        }
    }
}

/// `[@target] [seconds]` in either order, each at most once.
pub(crate) fn target_and_seconds(words: &[&str]) -> Result<(Option<String>, u64), String> {
    let (mut target, mut seconds) = (None, None);
    for word in words {
        if let Some(t) = target_word(word) {
            if target.replace(t).is_some() {
                return Err(USAGE.to_owned());
            }
        } else if seconds.replace(*word).is_some() {
            return Err(USAGE.to_owned());
        }
    }
    Ok((target, parse_seconds(seconds)?))
}

/// A whole record, read back.
pub(crate) struct Record {
    pub(crate) id: i64,
    pub(crate) target: String,
    pub(crate) command: String,
    pub(crate) started_at: String,
    pub(crate) seconds: u64,
    pub(crate) entries: Vec<Entry>,
}

/// A stored record as text: its header and then its summary, or with `all` every line (at most [`SHOW_LIMIT`]).
pub(crate) fn record_text(r: &Record, all: bool) -> String {
    let command = if r.command.is_empty() { String::new() } else { format!(", while running {}", cut(&r.command)) };
    let head = format!("Diagnosis #{} of {} at {}{command}.", r.id, r.target, r.started_at);
    if !all {
        return format!("{head}\n{}", summary(&r.target, r.seconds, &r.entries, 0));
    }
    let lines: Vec<&Entry> = r.entries.iter().filter(|e| e.kind != "tab" && e.kind != nav::KIND && e.kind != "navigation").collect();
    let mut out = format!("{head} {} entries:", r.entries.iter().filter(|e| e.kind != "tab").count());
    out.push_str(&chains_text(&r.entries, SHOW_LIMIT));
    if !lines.is_empty() {
        out.push_str("\n\nLines:");
    }
    for e in lines.iter().take(SHOW_LIMIT) {
        let tab = if e.tab.is_empty() { String::new() } else { format!(" [{}]", e.tab) };
        out.push_str(&format!(
            "\n{} {}{tab}: {}",
            when(e.ms),
            e.kind,
            if e.level.is_empty() { e.text.clone() } else { format!("{} {}", e.level, e.text) }
        ));
    }
    if lines.len() > SHOW_LIMIT {
        out.push_str(&format!("\n... and {} more", lines.len() - SHOW_LIMIT));
    }
    out
}

/// The navigation chain of every tab of a record (and of what belongs to no tab), each under its tab's heading.
fn chains_text(entries: &[Entry], cap: usize) -> String {
    let mut out = String::new();
    for t in tabs_of(entries) {
        let group: Vec<&Entry> = entries.iter().filter(|e| e.tab == t.key && e.kind != "tab").collect();
        if let Some(chain) = chain_section(&group, "  ", cap) {
            out.push_str(&format!("\n\n{}{chain}", tab_heading(&t)));
        }
    }
    let rest: Vec<&Entry> = entries.iter().filter(|e| e.tab.is_empty() && e.kind != "tab").collect();
    out.extend(chain_section(&rest, "", cap));
    out
}

// ---------------------------------------------------------------------------------------------------------------------------
// The database
// ---------------------------------------------------------------------------------------------------------------------------

/// Keeps a recording: one `diagnosis` row and its `diagnosis_entry` rows. The new row's number.
pub(crate) fn save(broker: &Broker, target: &str, command: &str, started_at: &str, seconds: u64, entries: &[Entry]) -> Result<i64, String> {
    broker.shell_write(crate::app_state::DOMAIN, &format!("diagnosis-{started_at}"), "diagnosis.saved", |conn| {
        conn.execute(
            "INSERT INTO diagnosis(target, command, started_at, seconds) VALUES (?1, ?2, ?3, ?4)",
            params![target, command, started_at, seconds as i64],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        let mut insert = conn
            .prepare("INSERT INTO diagnosis_entry(diagnosis, seq, ms, kind, level, text, tab) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")
            .map_err(|e| e.to_string())?;
        for (seq, e) in entries.iter().enumerate() {
            insert.execute(params![id, seq as i64, e.ms as i64, e.kind, e.level, e.text, e.tab]).map_err(|e| e.to_string())?;
        }
        Ok((id, 1 + entries.len() as u64))
    })
}

/// A record by its number, or the newest with `None`; `None` when there is none.
pub(crate) fn load(broker: &Broker, id: Option<i64>) -> Result<Option<Record>, String> {
    broker.shell_read(crate::app_state::DOMAIN, |conn| {
        let head = match id {
            Some(id) => {
                conn.query_row("SELECT id, target, command, started_at, seconds FROM diagnosis WHERE id = ?1", params![id], head_of)
            }
            None => conn.query_row("SELECT id, target, command, started_at, seconds FROM diagnosis ORDER BY id DESC LIMIT 1", [], head_of),
        };
        let (id, target, command, started_at, seconds) = match head {
            Ok(h) => h,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut select = conn
            .prepare("SELECT ms, kind, level, text, tab FROM diagnosis_entry WHERE diagnosis = ?1 ORDER BY seq")
            .map_err(|e| e.to_string())?;
        let entries = select
            .query_map(params![id], |r| {
                Ok(Entry { ms: r.get::<_, i64>(0)? as u64, kind: r.get(1)?, level: r.get(2)?, text: r.get(3)?, tab: r.get(4)? })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(Some(Record { id, target, command, started_at, seconds: seconds as u64, entries }))
    })
}

fn head_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, String, String, String, i64)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
}

// ---------------------------------------------------------------------------------------------------------------------------
// Recordings that are running
// ---------------------------------------------------------------------------------------------------------------------------

/// One recording begun and not ended.
struct Running {
    recording: imp::Recording,
    label: String,
    seconds: u64,
    begun: Instant,
    /// Whether it listens to a worker rather than the page.
    worker: bool,
}

static RUNNING: Mutex<Option<(u32, Running)>> = Mutex::new(None);
static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn running() -> std::sync::MutexGuard<'static, Option<(u32, Running)>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The text a target is called in an answer: `the active tab`, `jira`, `whatsapp:work`.
fn label_of(target: Option<&str>) -> String {
    target.map_or_else(|| "the active tab".to_owned(), str::to_owned)
}

/// What a recording is asked to hold.
struct Ask {
    /// Whether the page's own events are kept (a worker recording keeps what the workers say and nothing of the page).
    page_events: bool,
    /// Whether every tab created while it is open joins it (`/diagnose act`).
    arm: bool,
    /// An extension whose background worker is recorded in the same window.
    worker: Option<String>,
}

/// What the engine side is told to attach: the page, what to keep, and where the worker sessions are looked for.
pub(crate) struct Plan {
    /// What the target is called in the answer.
    pub(crate) label: String,
    pub(crate) page_events: bool,
    pub(crate) arm: bool,
    /// The extension id and the page of its profile (or why there is none).
    pub(crate) worker: Option<(String, Result<tauri::Webview, String>)>,
}

/// The extension an `act` command belongs to, when it is one: `/jira rovo ...` is Atlassian Rovo's.
pub(crate) fn extension_of_command(command: &str) -> Option<&'static str> {
    let mut words = command.split_whitespace().map(str::to_ascii_lowercase);
    match (words.next().as_deref(), words.next().as_deref()) {
        (Some("/jira"), Some("rovo")) => Some(crate::jira_rovo::OFFICIAL_ROVO_ID),
        _ => None,
    }
}

/// Begins a recording on the page `target` names, one at a time (a stale one is ended first). The handle that ends it, and how
/// many workers the recording attached to.
async fn begin(app: &AppHandle, target: Option<&str>, seconds: u64, ask: Ask) -> Result<(u32, usize), String> {
    let page = crate::tabs::page_for(app, target).await?;
    let label = label_of(target);
    let worker = match ask.worker {
        None => None,
        // The extension lives in the Jira profile (`jira_rovo.rs`): its worker is looked for through that page, which is the target
        // itself in a worker recording.
        Some(id) if ask.page_events => Some((id, crate::tabs::page_for(app, Some("jira")).await)),
        Some(id) => Some((id, Ok(page.clone()))),
    };
    let is_worker_only = !ask.page_events;
    let plan = Plan { label: label.clone(), page_events: ask.page_events, arm: ask.arm, worker };
    tauri::async_runtime::spawn_blocking(move || {
        let mut slot = running();
        if let Some((_, old)) = slot.as_ref() {
            if old.begun.elapsed() < STALE {
                return Err("A diagnosis is running; wait for it to end.".to_owned());
            }
            if let Some((_, old)) = slot.take() {
                let _ = imp::stop(old.recording);
            }
        }
        drop(slot);
        let recording = imp::start(&page, plan)?;
        let attached = recording.attached();
        let handle = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *running() = Some((handle, Running { recording, label, seconds, begun: Instant::now(), worker: is_worker_only }));
        Ok((handle, attached))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Waits the recording's seconds from now, ends it, keeps it in the database and answers its summary. `command` is what was run
/// while it recorded (`/diagnose act`), empty otherwise.
async fn end(app: &AppHandle, handle: u32, command: String) -> Result<String, String> {
    let taken = {
        let mut slot = running();
        match slot.take() {
            Some((h, r)) if h == handle => r,
            other => {
                *slot = other;
                return Err("That diagnosis is not running (it ended, or was replaced).".to_owned());
            }
        }
    };
    let Running { recording, label, seconds, worker, .. } = taken;
    let started_at = crate::app_state::stamp_now();
    let (entries, dropped) = tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        imp::stop(recording)
    })
    .await
    .map_err(|e| e.to_string())?;
    let shown = if worker { format!("{label}'s extension worker") } else { label.clone() };
    let mut text = summary(&shown, seconds, &entries, dropped);
    let saved = crate::app_state::blocking(app.clone(), move |broker| save(broker, &label, &command, &started_at, seconds, &entries)).await;
    match saved {
        Ok(id) => text.push_str(&format!(
            "\n\nKept as diagnosis #{id}: /diagnose show {id} lists every line, /diagnose last shows this summary again."
        )),
        Err(e) => text.push_str(&format!("\n\nThe record could not be kept in the database: {e}")),
    }
    Ok(text)
}

/// The extensions Casement knows by name: the ones fetched (`extension` table) and Rovo.
fn known_extensions(app: &AppHandle) -> Vec<(String, String)> {
    let mut known = vec![(crate::jira_rovo::OFFICIAL_ROVO_ID.to_owned(), "Atlassian Rovo".to_owned())];
    if let Some(broker) = app.try_state::<Arc<Broker>>() {
        let rows = broker.shell_read(crate::app_state::DOMAIN, |conn| {
            let mut s = conn.prepare("SELECT id, name FROM extension ORDER BY name").map_err(|e| e.to_string())?;
            let rows = s
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            Ok(rows)
        });
        known.extend(rows.unwrap_or_default());
    }
    known.dedup_by(|a, b| a.0 == b.0);
    known
}

/// `/diagnose [@<app>[:<account>]] [seconds]`, `worker`, `targets`, `last` and `show <id>`; `act` is `diagnose_begin` and
/// `diagnose_end` run around the other command by the panel (`src/lumi.tsx`), because a Lumi command lives there.
#[tauri::command]
pub(crate) async fn diagnose_run(args: String, app: AppHandle) -> Result<String, String> {
    match parse(&args)? {
        verb @ (Verb::Last | Verb::Show(_)) => {
            let (id, all) = match verb {
                Verb::Show(id) => (Some(id), true),
                _ => (None, false),
            };
            let found = crate::app_state::blocking(app, move |broker| load(broker, id)).await?;
            Ok(found.map_or_else(|| "No diagnosis has been kept yet. /diagnose records one.".to_owned(), |r| record_text(&r, all)))
        }
        Verb::Record { target, seconds } => {
            let (handle, _) = begin(&app, target.as_deref(), seconds, Ask { page_events: true, arm: false, worker: None }).await?;
            end(&app, handle, String::new()).await
        }
        Verb::Targets { target } => {
            let page = crate::tabs::page_for(&app, target.as_deref()).await?;
            let json = tauri::async_runtime::spawn_blocking(move || imp::targets(&page)).await.map_err(|e| e.to_string())??;
            Ok(targets_text(&targets_of(&json)))
        }
        Verb::Worker { extension, target, seconds } => {
            let known = known_extensions(&app);
            let id = resolve_extension(&extension, &known)?;
            // The extension lives in the Jira profile (`jira_rovo.rs`), so that is the page asked unless one is named.
            let target = target.unwrap_or_else(|| "jira".to_owned());
            let (handle, attached) =
                begin(&app, Some(&target), seconds, Ask { page_events: false, arm: false, worker: Some(id.clone()) }).await?;
            if attached == 0 {
                return end_unattached(handle, &id).await;
            }
            end(&app, handle, format!("worker {id}")).await
        }
    }
}

/// A worker recording that attached to nothing: ended at once, with what the session did expose said.
async fn end_unattached(handle: u32, id: &str) -> Result<String, String> {
    let taken = running().take();
    let Some((_, running)) = taken.filter(|(h, _)| *h == handle) else { return Err("That diagnosis is not running.".to_owned()) };
    let (entries, _) = tauri::async_runtime::spawn_blocking(move || imp::stop(running.recording)).await.map_err(|e| e.to_string())?;
    let notes: Vec<String> = entries.iter().map(|e| e.text.clone()).collect();
    Ok(format!(
        "No worker of the extension {id} could be attached.
{}
/diagnose targets lists what the page's session exposes.",
        notes.join(
            "
"
        )
    ))
}

/// Begins the recording `/diagnose act` runs `command` inside of; the handle for [`diagnose_end`]. The recording is armed: every tab
/// the command opens joins it from its creation; when `command` belongs to an extension, that extension's worker joins it too.
#[tauri::command]
pub(crate) async fn diagnose_begin(
    target: Option<String>,
    seconds: Option<String>,
    command: Option<String>,
    app: AppHandle,
) -> Result<u32, String> {
    let seconds = parse_seconds(seconds.as_deref())?;
    let target = target.map(|t| t.trim_start_matches('@').to_owned()).filter(|t| !t.is_empty());
    let worker = command.as_deref().and_then(extension_of_command).map(str::to_owned);
    begin(&app, target.as_deref(), seconds, Ask { page_events: true, arm: true, worker }).await.map(|(handle, _)| handle)
}

/// A tab's webview was just made (`tabs::create_view`): when a recording is armed, the tab joins it before its first navigation
/// goes further. `application` is the application the tab holds, `first_url` the address it was made at.
pub(crate) fn tab_created(view: &tauri::Webview, application: Option<&str>, first_url: &str) {
    imp::attach_new(view, &nav::tab_label(application, first_url));
}

/// Whether a recording of the pages is open.
pub(crate) fn recording() -> bool {
    RUNNING.lock().map_or(true, |running| running.is_some())
}

/// A tab's webview is being closed: a recording that holds it says so.
pub(crate) fn tab_closed(label: &str) {
    imp::tab_closed(label);
}

/// Ends the recording `handle`: records the window's seconds more, then answers the summary with the command that ran.
#[tauri::command]
pub(crate) async fn diagnose_end(handle: u32, command: Option<String>, app: AppHandle) -> Result<String, String> {
    end(&app, handle, command.unwrap_or_default()).await
}

// ---------------------------------------------------------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------------------------------------------------------

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use super::{targets_of, workers_of, Entry, Plan, Sink};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::Duration;
    use tauri::Webview;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2DevToolsProtocolEventReceivedEventArgs, ICoreWebView2DevToolsProtocolEventReceivedEventArgs2, ICoreWebView2_11,
    };
    use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler};
    use windows::core::{Interface, HSTRING, PWSTR};

    const WAIT: Duration = Duration::from_secs(10);
    const DETACH_WAIT: Duration = Duration::from_secs(3);

    /// The events heard, in the order their tokens are kept.
    const EVENTS: [&str; 10] = [
        "Runtime.consoleAPICalled",
        "Runtime.exceptionThrown",
        "Log.entryAdded",
        "Page.frameNavigated",
        "Page.frameRequestedNavigation",
        "Page.navigatedWithinDocument",
        "Page.javascriptDialogOpening",
        "Network.requestWillBeSent",
        "Network.responseReceived",
        "Network.loadingFailed",
    ];

    fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One page a recording listens to.
    struct Source {
        page: Webview,
        /// The receivers added to the page, one per event of [`EVENTS`] in order.
        tokens: Vec<i64>,
        /// Whether `Page` and `Network` were enabled by the recording (and are disabled at its end).
        domains: bool,
        /// Whether the end waits for the engine in this page (the target) or not (a tab that may be gone by then).
        blocking: bool,
    }

    /// The sink and the sources of a recording, shared with the hook that attaches tabs created while it is armed.
    #[derive(Clone)]
    struct Shared {
        sink: Arc<Mutex<Sink>>,
        sources: Arc<Mutex<Vec<Source>>>,
    }

    /// The recording tabs created from now join, when there is one armed.
    static ARMED: Mutex<Option<Shared>> = Mutex::new(None);

    /// A recording's hold on its pages.
    pub(super) struct Recording {
        shared: Shared,
        /// The page each worker session was attached through.
        sessions: Vec<(Webview, String)>,
        attached: usize,
    }

    impl Recording {
        /// How many workers it is attached to.
        pub(super) fn attached(&self) -> usize {
            self.attached
        }
    }

    /// One protocol method called in the page's session, or in `session`'s when given; the answer is the method's result as JSON.
    /// Never call it from the interface thread: it waits for the engine's answer, which is delivered on that thread.
    fn call(page: &Webview, session: Option<&str>, method: &str, params: &str, wait: Duration) -> Result<String, String> {
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let failed = tx.clone();
        let (session, method, params) = (session.map(str::to_owned), method.to_owned(), params.to_owned());
        page.with_webview(move |platform| {
            // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live. The engine takes
            // its own reference to the handler, which it calls once. The strings are `HSTRING`s that outlive the call.
            let started = unsafe {
                platform.controller().CoreWebView2().and_then(|core| {
                    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
                        let _ = tx.send(result.map(|()| json).map_err(|e| e.to_string()));
                        Ok(())
                    }));
                    match session {
                        None => core.CallDevToolsProtocolMethod(&HSTRING::from(method.as_str()), &HSTRING::from(params.as_str()), &handler),
                        Some(session) => core.cast::<ICoreWebView2_11>().and_then(|core| {
                            core.CallDevToolsProtocolMethodForSession(
                                &HSTRING::from(session.as_str()),
                                &HSTRING::from(method.as_str()),
                                &HSTRING::from(params.as_str()),
                                &handler,
                            )
                        }),
                    }
                })
            };
            if let Err(e) = started {
                let _ = failed.send(Err(e.to_string()));
            }
        })
        .map_err(|e| e.to_string())?;
        rx.recv_timeout(wait).map_err(|_| "the engine did not answer in time".to_owned())?
    }

    /// The session an event comes from; empty for the page's own.
    fn session_of(args: &ICoreWebView2DevToolsProtocolEventReceivedEventArgs) -> String {
        let Ok(args2) = args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>() else { return String::new() };
        let mut out = PWSTR::null();
        // SAFETY: `args2` is the live event argument, borrowed on the interface thread; `&mut out` is a valid out-parameter and the
        // string it receives, when not null, is the engine's allocation, taken and freed by `take_pwstr`.
        unsafe {
            if args2.SessionId(&mut out).is_err() || out.is_null() {
                return String::new();
            }
            take_pwstr(out)
        }
    }

    /// The raw `Target.getTargets` answer of the page's session.
    pub(super) fn targets(page: &Webview) -> Result<String, String> {
        call(page, None, "Target.getTargets", "{}", WAIT).map_err(|e| format!("Target.getTargets was refused: {e}"))
    }

    /// One protocol method sent to the page's session without waiting for the engine's answer: for a page made a moment ago, which
    /// `create_view` may be making on the interface thread that would deliver the answer. A refusal is not told.
    fn call_nowait(page: &Webview, method: &str, params: &str) {
        let (method, params) = (method.to_owned(), params.to_owned());
        let _ = page.with_webview(move |platform| {
            // SAFETY: runs on the interface thread that owns the controller (see `call`); the strings are `HSTRING`s that outlive the
            // call and the engine takes its own reference to the handler, which does nothing with the answer.
            let _ = unsafe {
                platform.controller().CoreWebView2().and_then(|core| {
                    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_result, _json| Ok(())));
                    core.CallDevToolsProtocolMethod(&HSTRING::from(method.as_str()), &HSTRING::from(params.as_str()), &handler)
                })
            };
        });
    }

    /// Adds this module's receivers to `page`: each event of [`EVENTS`] goes to `sink` as tab `key`'s. With `page_events` false only
    /// what comes from a worker's session is kept. The tokens, in the order of [`EVENTS`].
    fn listen(page: &Webview, sink: &Arc<Mutex<Sink>>, key: &str, page_events: bool) -> Result<Vec<i64>, String> {
        let tokens: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
        let (done, answer) = mpsc::channel::<Result<(), String>>();
        let (heard, shared, key) = (sink.clone(), tokens.clone(), key.to_owned());
        page.with_webview(move |platform| {
            // SAFETY: runs on the interface thread that owns the controller (see `call`).
            let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else {
                let _ = done.send(Err("the page has no engine object yet".to_owned()));
                return;
            };
            for name in EVENTS {
                let sink = heard.clone();
                let key = key.clone();
                // SAFETY: as above; the handler is the engine's to keep until the receiver is removed, `&mut token` is a valid
                // out-parameter, and the string the event hands out is the engine's allocation, taken by `take_pwstr`.
                let step = unsafe {
                    core.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)).and_then(|receiver| {
                        let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_sender, args| {
                            let Some(args) = args.as_ref() else { return Ok(()) };
                            let mut out = PWSTR::null();
                            if args.ParameterObjectAsJson(&mut out).is_err() {
                                return Ok(());
                            }
                            let json = take_pwstr(out);
                            let session = session_of(args);
                            if session.is_empty() && !page_events {
                                return Ok(());
                            }
                            if let Ok(params) = serde_json::from_str::<serde_json::Value>(&json) {
                                locked(&sink).accept(&key, name, &params, &session);
                            }
                            Ok(())
                        }));
                        let mut token = 0_i64;
                        receiver.add_DevToolsProtocolEventReceived(&handler, &mut token).map(|()| token)
                    })
                };
                match step {
                    Ok(token) => locked(&shared).push(token),
                    Err(e) => {
                        let _ = done.send(Err(e.to_string()));
                        return;
                    }
                }
            }
            let _ = done.send(Ok(()));
        })
        .map_err(|e| e.to_string())?;
        let registered = answer.recv_timeout(WAIT).map_err(|_| "the engine did not take the receivers in time".to_owned()).and_then(|r| r);
        let got = locked(&tokens).clone();
        match registered {
            Ok(()) => Ok(got),
            Err(e) => {
                unlisten(page, &got);
                Err(e)
            }
        }
    }

    /// Removes the receivers `listen` added to `page`, waiting for the engine's thread to have done it.
    fn unlisten(page: &Webview, tokens: &[i64]) {
        let tokens = tokens.to_vec();
        let (told, removed) = mpsc::channel::<()>();
        let sent = page.with_webview(move |platform| {
            // SAFETY: on the interface thread that owns the controller; the tokens are the ones `listen` registered, one per event of
            // [`EVENTS`] in order.
            unsafe {
                if let Ok(core) = platform.controller().CoreWebView2() {
                    for (name, token) in EVENTS.iter().zip(tokens.iter()) {
                        let _ = core
                            .GetDevToolsProtocolEventReceiver(&HSTRING::from(*name))
                            .and_then(|receiver| receiver.remove_DevToolsProtocolEventReceived(*token));
                    }
                }
            }
            let _ = told.send(());
        });
        if sent.is_ok() {
            let _ = removed.recv_timeout(DETACH_WAIT);
        }
    }

    /// The domains whose events the recording reads.
    const DOMAINS: [&str; 4] = ["Runtime.enable", "Log.enable", "Page.enable", "Network.enable"];

    /// Makes `page` a source of the recording: the receivers first, then the domains enabled. `blocking` waits for the engine's
    /// answers (a page made long ago, from a thread that is not the interface's); a tab made a moment ago is not waited for.
    fn add_source(shared: &Shared, page: &Webview, key: &str, page_events: bool, blocking: bool) -> Result<(), String> {
        let tokens = listen(page, &shared.sink, key, page_events)?;
        if page_events {
            for method in DOMAINS {
                if blocking {
                    if let Err(e) = call(page, None, method, "{}", WAIT) {
                        unlisten(page, &tokens);
                        return Err(format!("{method} was refused: {e}"));
                    }
                } else {
                    call_nowait(page, method, "{}");
                }
            }
        }
        locked(&shared.sources).push(Source { page: page.clone(), tokens, domains: page_events, blocking });
        Ok(())
    }

    /// Begins listening on `page` as the target; with `plan.worker`, to the background of an extension as well; with `plan.arm`,
    /// to every tab made from now until [`stop`].
    pub(super) fn start(page: &Webview, plan: Plan) -> Result<Recording, String> {
        let shared = Shared { sink: Arc::new(Mutex::new(Sink::new())), sources: Arc::new(Mutex::new(Vec::new())) };
        let mut recording = Recording { shared: shared.clone(), sessions: Vec::new(), attached: 0 };
        let key = page.label().to_owned();
        if plan.page_events {
            locked(&shared.sink).open_tab(&key, &plan.label, "target");
        }
        if let Err(e) = add_source(&shared, page, &key, plan.page_events, true) {
            let _ = stop(recording);
            return Err(format!("The diagnosis could not attach: {e}"));
        }
        if let Some((id, worker_page)) = plan.worker {
            match worker_page {
                Ok(worker_page) => {
                    // The same webview as the target already listens for the workers' sessions; another page is a source of its own.
                    if worker_page.label() != page.label() {
                        if let Err(e) = add_source(&shared, &worker_page, "", false, true) {
                            locked(&shared.sink).note(&format!("The page that holds the worker of {id} could not be listened to: {e}"));
                        }
                    }
                    attach_workers(&mut recording, &worker_page, &id);
                }
                Err(e) => locked(&shared.sink).note(&format!("No page was found to look for the worker of {id}: {e}")),
            }
        }
        if plan.arm {
            *locked(&ARMED) = Some(shared);
        }
        Ok(recording)
    }

    /// A tab's webview was made: when a recording is armed, the tab joins it. Never waits for the engine.
    pub(super) fn attach_new(view: &Webview, label: &str) {
        let Some(shared) = locked(&ARMED).clone() else { return };
        let key = view.label().to_owned();
        if locked(&shared.sink).has_tab(&key) {
            return;
        }
        locked(&shared.sink).open_tab(&key, label, "opened");
        if let Err(e) = add_source(&shared, view, &key, true, false) {
            locked(&shared.sink).note(&format!("The tab {key} could not be listened to: {e}"));
        }
    }

    /// A tab's webview is closing: a recording that holds it says so.
    pub(super) fn tab_closed(label: &str) {
        let Some(shared) = locked(&ARMED).clone() else { return };
        locked(&shared.sink).tab_closed(label);
    }

    /// Attaches to the background targets of extension `id`, found through `page`'s session, saying in the sink what it could not do.
    fn attach_workers(rec: &mut Recording, page: &Webview, id: &str) {
        let listed = match targets(page) {
            Ok(json) => targets_of(&json),
            Err(e) => {
                locked(&rec.shared.sink).note(&e);
                return;
            }
        };
        let found = workers_of(&listed, id);
        if found.is_empty() {
            let mut kinds: Vec<String> = listed.iter().map(|t| t.kind.clone()).collect();
            kinds.sort();
            kinds.dedup();
            locked(&rec.shared.sink).note(&format!(
                "The page's session lists {} targets (types: {}) and none is a service worker or background page of {id}.",
                listed.len(),
                kinds.join(", ")
            ));
            return;
        }
        for target in found {
            let attached = call(page, None, "Target.attachToTarget", &format!(r#"{{"targetId":"{}","flatten":true}}"#, target.id), WAIT)
                .and_then(|json| {
                    serde_json::from_str::<serde_json::Value>(&json)
                        .ok()
                        .and_then(|v| v.get("sessionId").and_then(|s| s.as_str().map(str::to_owned)))
                        .ok_or_else(|| "the answer had no sessionId".to_owned())
                });
            let session = match attached {
                Ok(s) => s,
                Err(e) => {
                    locked(&rec.shared.sink).note(&format!("Target.attachToTarget was refused for a {}: {e}", target.kind));
                    continue;
                }
            };
            // The session is known before its domains are enabled: enabling replays what the worker already wrote.
            locked(&rec.shared.sink).workers.insert(session.clone());
            rec.sessions.push((page.clone(), session.clone()));
            let mut enabled = true;
            for method in ["Runtime.enable", "Log.enable"] {
                if let Err(e) = call(page, Some(&session), method, "{}", WAIT) {
                    locked(&rec.shared.sink).note(&format!("{method} was refused in the worker's session: {e}"));
                    enabled = false;
                }
            }
            if enabled {
                rec.attached += 1;
            }
        }
    }

    /// Ends the recording: the receivers removed, the sessions detached, what it collected.
    pub(super) fn stop(rec: Recording) -> (Vec<Entry>, u64) {
        // No tab joins from here on.
        {
            let mut armed = locked(&ARMED);
            if armed.as_ref().is_some_and(|a| Arc::ptr_eq(&a.sink, &rec.shared.sink)) {
                *armed = None;
            }
        }
        for (page, session) in &rec.sessions {
            let _ = call(page, None, "Target.detachFromTarget", &format!(r#"{{"sessionId":"{session}"}}"#), DETACH_WAIT);
        }
        let sources = std::mem::take(&mut *locked(&rec.shared.sources));
        for source in &sources {
            if source.domains {
                if source.blocking {
                    let _ = call(&source.page, None, "Page.disable", "{}", DETACH_WAIT);
                } else {
                    call_nowait(&source.page, "Page.disable", "{}");
                }
            }
            unlisten(&source.page, &source.tokens);
        }
        locked(&rec.shared.sink).take()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Entry;
    use tauri::Webview;

    pub(super) struct Recording;

    impl Recording {
        pub(super) fn attached(&self) -> usize {
            0
        }
    }

    pub(super) fn targets(_page: &Webview) -> Result<String, String> {
        Err("The developer protocol is reached on WebView2 for Windows only.".to_owned())
    }

    pub(super) fn start(_page: &Webview, _plan: super::Plan) -> Result<Recording, String> {
        Err("The developer protocol is reached on WebView2 for Windows only.".to_owned())
    }

    pub(super) fn attach_new(_view: &Webview, _label: &str) {}

    pub(super) fn tab_closed(_label: &str) {}

    pub(super) fn stop(_rec: Recording) -> (Vec<Entry>, u64) {
        (Vec::new(), 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};
    use serde_json::json;

    fn entry(ms: u64, kind: &str, level: &str, text: &str) -> Entry {
        Entry { ms, kind: kind.to_owned(), level: level.to_owned(), text: text.to_owned(), tab: String::new() }
    }

    fn in_tab(tab: &str, mut e: Entry) -> Entry {
        e.tab = tab.to_owned();
        e
    }

    #[test]
    fn a_query_a_fragment_and_a_password_never_survive_an_address() {
        assert_eq!(strip_query("https://a.example/c/d?token=abc#frag"), "https://a.example/c/d");
        assert_eq!(strip_query("https://a.example?token=abc"), "https://a.example", "no path at all");
        assert_eq!(strip_query("https://user:pw@a.example/c"), "https://a.example/c");
        assert_eq!(strip_query("https://a.example/c#only-a-fragment?x"), "https://a.example/c");
        assert_eq!(strip_query("data:text/html,secret?x"), "data:");
        assert_eq!(strip_query("DATA:text/plain,x"), "data:");
        assert_eq!(strip_query("about:blank"), "about:blank");
        assert_eq!(strip_query(""), "");
        assert_eq!(host_path("https://u:p@a.example/c?q=1"), "a.example/c");
        assert_eq!(host_path("chrome-extension://abc/page.html?x"), "abc/page.html");
        assert_eq!(host_path("about:blank"), "about:blank");
    }

    #[test]
    fn seconds_are_one_to_one_hundred_twenty_and_checked() {
        assert_eq!(parse_seconds(None), Ok(10));
        assert_eq!(parse_seconds(Some("1")), Ok(1));
        assert_eq!(parse_seconds(Some("120")), Ok(120));
        for bad in ["0", "121", "-1", "ten", "", "1.5", "99999999999999999999"] {
            assert!(parse_seconds(Some(bad)).is_err(), "{bad:?}");
        }
        assert!(parse_seconds(Some("0")).unwrap_err().contains("1 to 120"));
    }

    #[test]
    fn a_console_line_is_cut_at_five_hundred_characters_and_says_so() {
        let long = "x".repeat(TEXT_MAX + 7);
        let cut = cut(&long);
        assert!(cut.ends_with("[+7 characters]"), "{cut}");
        assert_eq!(cut.chars().take(TEXT_MAX).collect::<String>(), "x".repeat(TEXT_MAX));
        assert_eq!(super::cut("a\nb\r\nc"), "a b  c");
        assert_eq!(super::cut(&"y".repeat(TEXT_MAX)), "y".repeat(TEXT_MAX));
    }

    #[test]
    fn console_exception_and_log_events_become_entries() {
        let mut requests = HashMap::new();
        let console = json!({"type": "warning", "args": [{"type": "string", "value": "a"}, {"type": "number", "value": 2}]});
        let e = entry_of("Runtime.consoleAPICalled", &console, 5, &mut requests).unwrap();
        assert_eq!((e.kind.as_str(), e.level.as_str(), e.text.as_str(), e.ms), ("console", "warning", "a 2", 5));
        let thrown = json!({"exceptionDetails": {"text": "Uncaught", "url": "chrome-extension://x/bg.js?v=1", "exception": {"description": "TypeError: no"}}});
        let e = entry_of("Runtime.exceptionThrown", &thrown, 0, &mut requests).unwrap();
        assert_eq!((e.kind.as_str(), e.text.as_str()), ("exception", "TypeError: no (chrome-extension://x/bg.js)"));
        let log = json!({"entry": {"level": "error", "text": "Failed to load", "url": "https://h.example/a?k=secret"}});
        let e = entry_of("Log.entryAdded", &log, 0, &mut requests).unwrap();
        assert_eq!(e.text, "Failed to load (https://h.example/a)");
    }

    #[test]
    fn a_navigation_is_a_step_row_of_its_tab_and_no_longer_a_plain_line() {
        let mut sink = Sink::new();
        let main = json!({"frame": {"id": "1", "url": "chrome-search://local-ntp/local-ntp.html?x=1"}});
        sink.accept("page-2", "Page.frameNavigated", &main, "");
        let (entries, _) = sink.take();
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].kind.as_str(), entries[0].level.as_str(), entries[0].tab.as_str()), ("nav", "navigated", "page-2"));
        let mut requests = HashMap::new();
        assert!(entry_of("Page.frameNavigated", &main, 0, &mut requests).is_none());
    }

    #[test]
    fn a_failed_request_is_named_by_method_host_and_path_from_the_request_that_started_it() {
        let mut requests = HashMap::new();
        let sent = json!({"requestId": "7", "request": {"method": "POST", "url": "https://api.example/v1/x?auth=secret", "headers": {"Authorization": "Bearer t"}}});
        assert!(entry_of("Network.requestWillBeSent", &sent, 0, &mut requests).is_none());
        let failed = json!({"requestId": "7", "errorText": "net::ERR_BLOCKED_BY_CLIENT", "blockedReason": "inspector"});
        let e = entry_of("Network.loadingFailed", &failed, 3, &mut requests).unwrap();
        assert_eq!(e.text, "POST api.example/v1/x: net::ERR_BLOCKED_BY_CLIENT, blocked: inspector");
        assert!(!e.text.contains("secret") && !e.text.contains("Bearer"));
        let unknown = json!({"requestId": "99", "errorText": "net::ERR_FAILED"});
        assert_eq!(entry_of("Network.loadingFailed", &unknown, 0, &mut requests).unwrap().text, "a request: net::ERR_FAILED");
    }

    #[test]
    fn only_a_status_of_four_hundred_or_more_is_an_entry() {
        let mut requests = HashMap::new();
        requests.insert("1".to_owned(), "GET a.example/ok".to_owned());
        let answer = |status: u64| json!({"requestId": "1", "response": {"status": status, "url": "https://a.example/ok?q=1"}});
        assert!(entry_of("Network.responseReceived", &answer(200), 0, &mut requests).is_none());
        assert!(entry_of("Network.responseReceived", &answer(399), 0, &mut requests).is_none());
        let e = entry_of("Network.responseReceived", &answer(400), 0, &mut requests).unwrap();
        assert_eq!((e.kind.as_str(), e.level.as_str(), e.text.as_str()), ("http", "400", "GET a.example/ok answered 400"));
        let other = json!({"requestId": "2", "response": {"status": 503, "url": "https://b.example/p?q=1"}});
        assert_eq!(entry_of("Network.responseReceived", &other, 0, &mut requests).unwrap().text, "? b.example/p answered 503");
    }

    #[test]
    fn malformed_and_unknown_events_are_nothing() {
        let mut requests = HashMap::new();
        for event in [
            "Runtime.consoleAPICalled",
            "Runtime.exceptionThrown",
            "Log.entryAdded",
            "Page.frameNavigated",
            "Network.loadingFailed",
            "Network.responseReceived",
            "Network.requestWillBeSent",
        ] {
            assert!(entry_of(event, &json!({}), 0, &mut requests).is_none(), "{event}");
            assert!(entry_of(event, &json!("text"), 0, &mut requests).is_none(), "{event}");
        }
        assert!(entry_of("Runtime.somethingElse", &json!({"a": 1}), 0, &mut requests).is_none());
    }

    #[test]
    fn a_sink_keeps_the_pages_events_marks_a_workers_and_ignores_other_sessions() {
        let console = json!({"type": "log", "args": [{"type": "string", "value": "hi"}]});
        let mut sink = Sink::new();
        sink.workers.insert("w1".to_owned());
        sink.accept("page-1", "Runtime.consoleAPICalled", &console, "");
        sink.accept("page-1", "Runtime.consoleAPICalled", &console, "w1");
        sink.accept("page-1", "Runtime.consoleAPICalled", &console, "stranger");
        let (entries, dropped) = sink.take();
        assert_eq!(entries.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["console", "worker-console"]);
        assert_eq!(entries.iter().map(|e| e.tab.as_str()).collect::<Vec<_>>(), ["page-1", ""], "a worker's row belongs to no tab");
        assert_eq!(dropped, 0);
    }

    #[test]
    fn a_sink_that_ended_hears_nothing_more() {
        let console = json!({"type": "log", "args": [{"type": "string", "value": "late"}]});
        let mut sink = Sink::new();
        sink.accept("page-1", "Runtime.consoleAPICalled", &console, "");
        assert_eq!(sink.take().0.len(), 1);
        sink.accept("page-1", "Runtime.consoleAPICalled", &console, "");
        assert!(sink.take().0.is_empty(), "an event after the end is dropped");
    }

    #[test]
    fn two_tabs_with_the_same_request_id_do_not_name_each_others_failures() {
        let sent = |url: &str| json!({"requestId": "7", "request": {"method": "GET", "url": url}});
        let mut sink = Sink::new();
        sink.accept("page-1", "Network.requestWillBeSent", &sent("https://one.example/a"), "");
        sink.accept("page-2", "Network.requestWillBeSent", &sent("https://two.example/b"), "");
        let failed = json!({"requestId": "7", "errorText": "net::ERR_FAILED"});
        sink.accept("page-2", "Network.loadingFailed", &failed, "");
        let (entries, _) = sink.take();
        let failure = entries.iter().find(|e| e.kind == "failed").unwrap();
        assert_eq!((failure.tab.as_str(), failure.text.as_str()), ("page-2", "GET two.example/b: net::ERR_FAILED"));
    }

    #[test]
    fn a_tab_joins_once_and_a_closing_is_told_only_for_a_tab_that_joined() {
        let mut sink = Sink::new();
        assert!(!sink.has_tab("page-9"));
        sink.tab_closed("page-9");
        sink.open_tab("page-9", "jira (extension page)", "opened");
        assert!(sink.has_tab("page-9"));
        sink.tab_closed("page-9");
        let (entries, _) = sink.take();
        assert_eq!(entries.iter().map(|e| (e.kind.as_str(), e.level.as_str())).collect::<Vec<_>>(), [("tab", "opened"), ("tab", "closed")]);
    }

    #[test]
    fn a_sink_past_its_cap_counts_instead_of_keeping() {
        let console = json!({"type": "log", "args": [{"type": "string", "value": "n"}]});
        let mut sink = Sink::new();
        for _ in 0..ENTRY_CAP + 3 {
            sink.accept("", "Runtime.consoleAPICalled", &console, "");
        }
        let (entries, dropped) = sink.take();
        assert_eq!((entries.len(), dropped), (ENTRY_CAP, 3));
    }

    #[test]
    fn the_summary_counts_each_kind_and_shows_ten_lines_of_each() {
        assert!(summary("jira", 10, &[], 0).starts_with("Nothing was recorded on jira in 10 s"));
        let many: Vec<Entry> = (0..12).map(|n| entry(n * 100, "console", "log", &format!("line {n}"))).collect();
        let mut all = many;
        all.push(entry(1_500, "exception", "error", "TypeError: x"));
        let text = summary("the active tab", 5, &all, 0);
        assert!(text.contains("Recorded 13 entries on the active tab in 5 s (exception 1, console 12)."), "{text}");
        assert!(text.contains("Console (12):") && text.contains("line 9") && !text.contains("line 10"), "{text}");
        assert!(text.contains("... and 2 more"), "{text}");
        assert!(text.contains("+1.5s error: TypeError: x"), "{text}");
        assert!(text.find("Exceptions").unwrap() < text.find("Console").unwrap(), "exceptions come first");
    }

    const ROVO_PAGE: &str = "chrome-extension://npbjhobkibekbklkghlhfhieggcggpdb/new_tab_page.html?rovoNtp=true";

    /// What an act of `/jira rovo open newtab` would record, fed through the sink as the engine's events would: the target's own
    /// navigation, the tab the command opens (its first request, the request to move on, the page it ends on), and the worker.
    fn rovo_act_entries() -> Vec<Entry> {
        let mut sink = Sink::new();
        sink.open_tab("page-1", "jira", "target");
        let jira = json!({"frame": {"id": "J", "url": "https://acme.atlassian.net/jira/your-work?token=secret"}});
        sink.accept("page-1", "Page.frameNavigated", &jira, "");
        sink.open_tab("page-4", "jira (extension page)", "opened");
        let first = json!({"type": "Document", "frameId": "N", "requestId": "9", "request": {"method": "GET", "url": ROVO_PAGE},
            "initiator": {"type": "other"}});
        sink.accept("page-4", "Network.requestWillBeSent", &first, "");
        let moves =
            json!({"frameId": "N", "url": "chrome-search://local-ntp/local-ntp.html", "reason": "other", "disposition": "currentTab"});
        sink.accept("page-4", "Page.frameRequestedNavigation", &moves, "");
        let ends = json!({"frame": {"id": "N", "url": "chrome-search://local-ntp/local-ntp.html"}});
        sink.accept("page-4", "Page.frameNavigated", &ends, "");
        sink.workers.insert("w1".to_owned());
        let said = json!({"type": "debug", "args": [{"type": "string", "value": "rovo: new tab requested"}]});
        sink.accept("page-1", "Runtime.consoleAPICalled", &said, "w1");
        sink.take().0
    }

    #[test]
    fn an_act_that_opens_a_tab_tells_a_block_per_tab_with_its_chain_and_the_workers_console_in_the_same_answer() {
        let text = summary("jira", 12, &rovo_act_entries(), 0);
        assert!(text.contains("Tabs recorded: 2."), "{text}");
        let target = text.find("Tab page-1: jira (the tab recorded)").expect(&text);
        let opened = text.find("Tab page-4: jira (extension page) (a tab opened during the recording)").expect(&text);
        let worker = text.find("Worker console (1):").expect(&text);
        assert!(target < opened && opened < worker, "{text}");
        assert!(text.contains("1. https://acme.atlassian.net/jira/your-work (committed)") && !text.contains("secret"), "{text}");
        assert!(
            text.contains(&format!("1. {ROVO_PAGE} (document, initiator other)"))
                && text.contains("2. → chrome-search://local-ntp/local-ntp.html (requested, reason other, currentTab)")
                && text.contains("3. → chrome-search://local-ntp/local-ntp.html (committed)"),
            "{text}"
        );
        assert!(text.contains("rovo: new tab requested"), "{text}");
    }

    #[test]
    fn two_tabs_opened_in_one_act_are_two_blocks_in_the_order_they_opened() {
        let mut sink = Sink::new();
        sink.open_tab("page-1", "jira", "target");
        sink.open_tab("page-5", "chatgpt", "opened");
        sink.open_tab("page-6", "extension page", "opened");
        let log = |t: &str| json!({"entry": {"level": "info", "text": t}});
        sink.accept("page-6", "Log.entryAdded", &log("six"), "");
        sink.accept("page-5", "Log.entryAdded", &log("five"), "");
        let text = summary("jira", 5, &sink.take().0, 0);
        assert!(text.contains("Tabs recorded: 3."), "{text}");
        let (one, five, six) = (text.find("Tab page-1").unwrap(), text.find("Tab page-5").unwrap(), text.find("Tab page-6").unwrap());
        assert!(one < five && five < six, "{text}");
        assert!(text[five..six].contains("five") && !text[five..six].contains("six"), "{text}");
        assert!(text[one..five].contains("nothing was recorded on it"), "the target said nothing: {text}");
    }

    #[test]
    fn a_tab_created_and_closed_inside_the_window_is_told_with_what_it_did_before_it_went() {
        let mut sink = Sink::new();
        sink.open_tab("page-1", "jira", "target");
        sink.open_tab("page-7", "jira (extension page)", "opened");
        let ends = json!({"frame": {"id": "N", "url": "chrome-search://local-ntp/local-ntp.html"}});
        sink.accept("page-7", "Page.frameNavigated", &ends, "");
        sink.tab_closed("page-7");
        let entries = sink.take().0;
        assert_eq!(tabs_of(&entries).iter().map(|t| t.closed).collect::<Vec<_>>(), [false, true]);
        let text = summary("jira", 5, &entries, 0);
        assert!(text.contains("(a tab opened during the recording, closed before the recording ended)"), "{text}");
        assert!(text.contains("1. chrome-search://local-ntp/local-ntp.html (committed)"), "{text}");
    }

    #[test]
    fn a_tab_opened_that_recorded_nothing_is_still_an_answer_and_a_quiet_window_is_not() {
        let mut sink = Sink::new();
        sink.open_tab("page-1", "jira", "target");
        assert!(summary("jira", 3, &sink.take().0, 0).starts_with("Nothing was recorded on jira in 3 s"));
        let mut sink = Sink::new();
        sink.open_tab("page-1", "jira", "target");
        sink.open_tab("page-2", "extension page", "opened");
        let text = summary("jira", 3, &sink.take().0, 0);
        assert!(text.starts_with("Recorded 0 entries on jira in 3 s ()."), "{text}");
        assert!(text.contains("Tab page-2: extension page") && text.contains("nothing was recorded on it"), "{text}");
    }

    #[test]
    fn a_window_with_no_navigation_tells_no_chain_and_a_dropped_count_still_shows() {
        let text = summary("jira", 5, &[in_tab("page-1", entry(1, "console", "log", "x"))], 4);
        assert!(!text.contains("Navigations"), "{text}");
        assert!(text.contains("Recorded 5 entries") && text.contains("4 past the"), "{text}");
    }

    #[test]
    fn a_record_kept_before_steps_existed_tells_its_navigations_as_a_chain() {
        let old = [entry(1, "navigation", "main", "https://a.example/"), entry(2, "navigation", "subframe", "https://ads.example/")];
        let text = summary("the active tab", 5, &old, 0);
        assert!(text.contains("Navigations (2 steps):") && text.contains("1. https://a.example/ (committed)"), "{text}");
    }

    #[test]
    fn the_extension_an_act_command_belongs_to_is_found_by_its_first_two_words() {
        let rovo = Some(crate::jira_rovo::OFFICIAL_ROVO_ID);
        assert_eq!(extension_of_command("/jira rovo open newtab"), rovo);
        assert_eq!(extension_of_command("  /JIRA   Rovo status"), rovo);
        assert_eq!(extension_of_command("/jira rovo"), rovo);
        assert_eq!(extension_of_command("/jira projects"), None);
        assert_eq!(extension_of_command("/tab url"), None);
        assert_eq!(extension_of_command("/jira"), None);
        assert_eq!(extension_of_command(""), None);
    }

    #[test]
    fn a_stored_record_shows_the_same_chains_per_tab_as_the_answer() {
        let folder = TestFolder::new("diagnose-tabs");
        let broker = broker_in(folder.0.clone());
        let entries = rovo_act_entries();
        let id = save(&broker, "jira", "/jira rovo open newtab", "2026-12-09T12:00:00Z", 12, &entries).unwrap();
        let got = load(&broker, Some(id)).unwrap().unwrap();
        assert_eq!(got.entries, entries, "the tab of every row survives the database");
        let text = record_text(&got, true);
        assert!(text.contains("Tab page-4: jira (extension page)"), "{text}");
        assert!(text.contains(&format!("1. {ROVO_PAGE} (document, initiator other)")), "{text}");
        assert!(text.contains("3. → chrome-search://local-ntp/local-ntp.html (committed)"), "{text}");
        assert!(text.contains("Lines:") && text.contains("worker-console: debug rovo: new tab requested"), "{text}");
        assert!(!text.contains('\u{1f}'), "the field separator never reaches the person");
        let again = record_text(&got, false);
        assert!(again.contains("Tabs recorded: 2.") && again.contains("Tab page-4"), "{again}");
    }

    #[test]
    fn the_sixth_batch_adds_the_tab_column_and_a_row_kept_before_it_has_none() {
        assert!(crate::app_state::MIGRATIONS.len() >= 6, "the sixth batch adds the tab column");
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for batch in &crate::app_state::MIGRATIONS[..5] {
            conn.execute_batch(batch).unwrap();
        }
        conn.execute("INSERT INTO diagnosis(target, command, started_at, seconds) VALUES ('t', '', 's', 1)", []).unwrap();
        conn.execute("INSERT INTO diagnosis_entry(diagnosis, seq, ms, kind, level, text) VALUES (1, 0, 0, 'k', 'l', 't')", []).unwrap();
        conn.execute_batch(crate::app_state::MIGRATIONS[5]).unwrap();
        let tab: String = conn.query_row("SELECT tab FROM diagnosis_entry", [], |r| r.get(0)).unwrap();
        assert_eq!(tab, "");
    }

    fn list(targets: &[(&str, &str, &str)]) -> Vec<TargetInfo> {
        targets.iter().map(|(id, kind, url)| TargetInfo { id: (*id).into(), kind: (*kind).into(), url: (*url).into() }).collect()
    }

    #[test]
    fn the_targets_of_an_answer_are_read_and_a_wrong_answer_is_none() {
        let json = r#"{"targetInfos":[{"targetId":"A","type":"page","title":"t","url":"https://x/"},{"targetId":"B","type":"service_worker","url":"chrome-extension://e/sw.js"},{"type":"page"}]}"#;
        assert_eq!(targets_of(json), list(&[("A", "page", "https://x/"), ("B", "service_worker", "chrome-extension://e/sw.js")]));
        for bad in ["", "not json", "{}", r#"{"targetInfos":"x"}"#, "[]"] {
            assert!(targets_of(bad).is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn a_worker_is_a_service_worker_of_that_extension_and_two_of_the_same_extension_are_both_picked() {
        let id = "npbjhobkibekbklkghlhfhieggcggpdb";
        let targets = list(&[
            ("1", "page", &format!("chrome-extension://{id}/new_tab_page.html")),
            ("2", "service_worker", &format!("chrome-extension://{id}/background.js")),
            ("3", "service_worker", "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/background.js"),
            ("4", "service_worker", &format!("chrome-extension://{id}/background.js")),
            ("2", "service_worker", &format!("chrome-extension://{id}/background.js")),
            ("5", "background_page", &format!("chrome-extension://{id}/bg.html")),
            ("6", "service_worker", &format!("chrome-extension://{id}extra/background.js")),
        ]);
        let picked: Vec<&str> = workers_of(&targets, id).iter().map(|t| t.id.as_str()).collect();
        assert_eq!(picked, ["2", "4", "5"]);
        assert!(workers_of(&[], id).is_empty());
        assert!(workers_of(&targets, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").is_empty());
    }

    #[test]
    fn the_targets_text_counts_types_and_shows_no_query() {
        let text = targets_text(&list(&[
            ("1", "page", "https://a/?s=1"),
            ("2", "page", "https://b/"),
            ("3", "service_worker", "chrome-extension://e/sw.js"),
        ]));
        assert!(text.starts_with("3 targets (page 2, service_worker 1):"), "{text}");
        assert!(text.contains("page  https://a/") && !text.contains("s=1"), "{text}");
        assert_eq!(targets_text(&[]), "The page's protocol session listed no target.");
    }

    #[test]
    fn an_extension_is_named_by_id_or_by_a_name_that_picks_exactly_one() {
        let known = vec![
            ("npbjhobkibekbklkghlhfhieggcggpdb".to_owned(), "Atlassian Rovo".to_owned()),
            ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(), "Atlassian Companion".to_owned()),
        ];
        assert_eq!(resolve_extension("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", &known).unwrap(), "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        assert_eq!(resolve_extension("rovo", &known).unwrap(), "npbjhobkibekbklkghlhfhieggcggpdb");
        assert!(resolve_extension("atlassian", &known).unwrap_err().contains("names 2 extensions"));
        assert!(resolve_extension("nothing", &known).is_err());
        assert!(resolve_extension("  ", &known).is_err());
        assert!(resolve_extension("rovo", &[]).is_err());
    }

    #[test]
    fn the_words_of_the_command_are_read_in_any_order_and_a_wrong_word_is_the_usage() {
        let record = |t: Option<&str>, s: u64| Ok(Verb::Record { target: t.map(str::to_owned), seconds: s });
        assert_eq!(parse(""), record(None, 10));
        assert_eq!(parse("@jira"), record(Some("jira"), 10));
        assert_eq!(parse("@jira 30"), record(Some("jira"), 30));
        assert_eq!(parse("30 @whatsapp:work"), record(Some("whatsapp:work"), 30));
        assert_eq!(parse("120"), record(None, 120));
        assert!(parse("0").is_err() && parse("121").is_err() && parse("@a @b").is_err() && parse("5 6").is_err() && parse("@").is_err());
        assert_eq!(parse("LAST"), Ok(Verb::Last));
        assert!(parse("last now").is_err());
        assert_eq!(parse("show 4"), Ok(Verb::Show(4)));
        assert!(parse("show").is_err() && parse("show 0").is_err() && parse("show x").is_err() && parse("show 1 2").is_err());
        assert_eq!(parse("targets"), Ok(Verb::Targets { target: None }));
        assert_eq!(parse("targets @jira"), Ok(Verb::Targets { target: Some("jira".into()) }));
        assert_eq!(parse("worker rovo 20 @jira"), Ok(Verb::Worker { extension: "rovo".into(), target: Some("jira".into()), seconds: 20 }));
        assert_eq!(parse("worker rovo"), Ok(Verb::Worker { extension: "rovo".into(), target: None, seconds: 10 }));
        assert!(parse("worker").is_err() && parse("worker rovo 500").is_err());
        assert!(parse("act @jira /jira rovo open newtab").unwrap_err().contains("panel"));
    }

    #[test]
    fn a_record_is_kept_and_read_back_whole_and_the_newest_is_last() {
        let folder = TestFolder::new("diagnose");
        let broker = broker_in(folder.0.clone());
        assert!(load(&broker, None).unwrap().is_none());
        let first = [entry(10, "console", "log", "one"), entry(20, "exception", "error", "two")];
        let a = save(&broker, "jira", "", "2026-12-09T10:00:00Z", 10, &first).unwrap();
        let b = save(&broker, "the active tab", "/jira rovo open newtab", "2026-12-09T10:05:00Z", 5, &[]).unwrap();
        assert!(b > a);
        let got = load(&broker, Some(a)).unwrap().unwrap();
        assert_eq!((got.target.as_str(), got.seconds, got.entries.as_slice()), ("jira", 10, first.as_slice()));
        let last = load(&broker, None).unwrap().unwrap();
        assert_eq!((last.id, last.command.as_str(), last.entries.len()), (b, "/jira rovo open newtab", 0));
        assert!(load(&broker, Some(999)).unwrap().is_none());
        let text = record_text(&got, true);
        assert!(text.contains("Diagnosis #") && text.contains("+0.0s console: log one") && text.contains("exception: error two"), "{text}");
        assert!(record_text(&last, false).contains("while running /jira rovo open newtab"));
    }

    #[test]
    fn the_fifth_batch_makes_the_diagnosis_tables() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for batch in crate::app_state::MIGRATIONS {
            conn.execute_batch(batch).unwrap();
        }
        conn.execute("INSERT INTO diagnosis(target, command, started_at, seconds) VALUES ('t', '', 's', 1)", []).unwrap();
        conn.execute("INSERT INTO diagnosis_entry(diagnosis, seq, ms, kind, level, text) VALUES (1, 0, 0, 'k', 'l', 't')", []).unwrap();
        assert!(conn
            .execute("INSERT INTO diagnosis_entry(diagnosis, seq, ms, kind, level, text) VALUES (1, 0, 0, 'k', 'l', 't')", [])
            .is_err());
    }
}
