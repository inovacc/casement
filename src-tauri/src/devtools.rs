//! The page debug log (operator, 2026-11-25: "activate the debugger mode to see what each page is doing"): every page
//! webview a tab makes is tapped through the engine's developer protocol for what its own console says, the exceptions
//! it throws and the browser's log entries (network failures carry their address there). Each event becomes one JSON
//! line in `<app data>/logs/pages-<local day>.jsonl` and is kept, the last [`RECENT`] of them, for `/pagelog`.
//! `/devtools` opens the engine's own developer tools window on the active page, or on the panel.
//!
//! On by default in a development build and off in a release build; `/pagelog on|off` changes it for the run. A tap
//! stays on its page while the page lives; with the log off its events are dropped where they arrive. What a page
//! writes to its console is the page's text: it stays on this machine, in that file, for [`KEEP_DAYS`] days, and is
//! never given to the model.
//!
//! `unsafe`: as in `observer.rs`, the protocol is reached through WebView2's COM interfaces; every block has its
//! `SAFETY` line. Windows only; on another system nothing is tapped.

use std::collections::VecDeque;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, PoisonError};

use chrono::{Duration as Days, Local, NaiveDate, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, Webview};

/// Lines kept for `/pagelog`.
pub(crate) const RECENT: usize = 400;
/// Days a day's file is kept.
pub(crate) const KEEP_DAYS: i64 = 7;
/// Characters of one event's text kept; the rest is cut and said to be cut.
const TEXT_MAX: usize = 2_000;

/// One event of one page.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Line {
    /// UTC, RFC 3339 with milliseconds.
    pub at: String,
    pub tab: u32,
    pub app: Option<String>,
    /// `console`, `exception` or `log`.
    pub kind: &'static str,
    /// The console call's type (`log`, `warning`, `error`, ...), or the log entry's level; `error` for an exception.
    pub level: String,
    pub text: String,
    /// Where it came from, when the engine says: the script or the failed request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// The log's state: whether it writes, the last lines, and the writer thread's queue.
pub(crate) struct PageLog {
    on: AtomicBool,
    recent: Mutex<VecDeque<Line>>,
    writer: Mutex<Option<Sender<Line>>>,
    dir: PathBuf,
}

impl PageLog {
    /// The log of this run, writing under `dir` from a thread of its own; older files are pruned now.
    pub(crate) fn start(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        prune(&dir, Local::now().date_naive());
        let (tx, rx) = mpsc::channel::<Line>();
        let at = dir.clone();
        let spawned = std::thread::Builder::new().name("page-log".into()).spawn(move || {
            for line in rx {
                let _ = append(&at, &line);
            }
        });
        Self {
            on: AtomicBool::new(cfg!(debug_assertions)),
            recent: Mutex::new(VecDeque::new()),
            writer: Mutex::new(spawned.ok().map(|_| tx)),
            dir,
        }
    }

    pub(crate) fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub(crate) fn set(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Keeps one event, when the log is on.
    pub(crate) fn keep(&self, line: Line) {
        if !self.is_on() {
            return;
        }
        {
            let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
            if recent.len() == RECENT {
                recent.pop_front();
            }
            recent.push_back(line.clone());
        }
        if let Some(tx) = self.writer.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            let _ = tx.send(line);
        }
    }

    /// The last `n` lines, oldest first.
    pub(crate) fn last(&self, n: usize) -> Vec<Line> {
        let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent.iter().skip(recent.len().saturating_sub(n)).cloned().collect()
    }
}

fn file_of(dir: &Path, day: NaiveDate) -> PathBuf {
    dir.join(format!("pages-{}.jsonl", day.format("%Y-%m-%d")))
}

fn append(dir: &Path, line: &Line) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(file_of(dir, Local::now().date_naive()))?;
    let mut text = serde_json::to_string(line).unwrap_or_default();
    text.push('\n');
    file.write_all(text.as_bytes())
}

/// Removes the day files older than [`KEEP_DAYS`]; a file whose name is not a day is left alone.
fn prune(dir: &Path, today: NaiveDate) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let oldest = today - Days::days(KEEP_DAYS);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let day =
            name.strip_prefix("pages-").and_then(|n| n.strip_suffix(".jsonl")).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        if day.is_some_and(|d| d < oldest) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Cuts a text to [`TEXT_MAX`] characters, saying how many were left out.
fn bounded(text: &str) -> String {
    let count = text.chars().count();
    if count <= TEXT_MAX {
        return text.to_owned();
    }
    let kept: String = text.chars().take(TEXT_MAX).collect();
    format!("{kept} [... {} characters left out]", count - TEXT_MAX)
}

/// A remote object of a console call as text: its value, else its description, else its type.
pub(crate) fn shown(arg: &Value) -> String {
    match arg.get("value") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => v.to_string(),
        _ => arg
            .get("description")
            .or_else(|| arg.get("unserializableValue"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| arg.get("type").and_then(Value::as_str).unwrap_or("?").to_owned()),
    }
}

/// The first frame of a stack trace as `url:line`.
fn frame(params: &Value, at: &str) -> Option<String> {
    let first = params.pointer(at)?.as_array()?.first()?;
    let url = first.get("url").and_then(Value::as_str).filter(|u| !u.is_empty())?;
    let line = first.get("lineNumber").and_then(Value::as_u64).map(|l| l + 1).unwrap_or(0);
    Some(format!("{url}:{line}"))
}

/// One protocol event as a line; `None` for an event this log does not keep or cannot read.
pub(crate) fn line_of(event: &str, params: &Value, tab: u32, app: Option<String>) -> Option<Line> {
    let at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let (kind, level, text, source) = match event {
        "Runtime.consoleAPICalled" => {
            let args = params.get("args")?.as_array()?;
            let text = args.iter().map(shown).collect::<Vec<_>>().join(" ");
            let level = params.get("type").and_then(Value::as_str).unwrap_or("log").to_owned();
            ("console", level, text, frame(params, "/stackTrace/callFrames"))
        }
        "Runtime.exceptionThrown" => {
            let details = params.get("exceptionDetails")?;
            let text = details
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .or_else(|| details.get("text").and_then(Value::as_str))
                .unwrap_or("exception")
                .to_owned();
            let source = details.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()).map(|u| {
                let line = details.get("lineNumber").and_then(Value::as_u64).map(|l| l + 1).unwrap_or(0);
                format!("{u}:{line}")
            });
            ("exception", "error".to_owned(), text, source.or_else(|| frame(details, "/stackTrace/callFrames")))
        }
        "Log.entryAdded" => {
            let entry = params.get("entry")?;
            let text = entry.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
            let level = entry.get("level").and_then(Value::as_str).unwrap_or("info").to_owned();
            let source = entry.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_owned);
            ("log", level, text, source)
        }
        _ => return None,
    };
    Some(Line { at, tab, app, kind, level, text: bounded(&text), source })
}

/// `/pagelog [on|off|<n>|errors]`: the log's state, a change of it, or its last lines.
pub(crate) fn run(log: &PageLog, args: &str) -> String {
    let arg = args.trim().to_ascii_lowercase();
    match arg.as_str() {
        "on" => {
            log.set(true);
            format!("The page log is on. Pages opened from now on and the ones open are written to {}.", log.dir().display())
        }
        "off" => {
            log.set(false);
            "The page log is off; what pages say is no longer kept.".to_owned()
        }
        _ => {
            let errors_only = arg == "errors";
            let n = if errors_only { RECENT } else { arg.parse::<usize>().unwrap_or(20).clamp(1, RECENT) };
            let mut lines = log.last(n);
            if errors_only {
                lines.retain(|l| l.kind == "exception" || l.level == "error" || l.level == "assert");
                let skip = lines.len().saturating_sub(20);
                lines.drain(..skip);
            }
            let state = if log.is_on() { "on" } else { "off" };
            if lines.is_empty() {
                return format!("The page log is {state}; nothing kept yet. Folder: {}", log.dir().display());
            }
            let mut out = format!("The page log is {state}. Folder: {}\n", log.dir().display());
            for l in lines {
                let time = l.at.get(11..19).unwrap_or(&l.at);
                let app = l.app.as_deref().unwrap_or("-");
                let source = l.source.as_deref().map(|s| format!(" ({s})")).unwrap_or_default();
                let text: String = l.text.chars().take(240).collect();
                out.push_str(&format!("\n{time} tab {} {app} {} {}: {text}{source}", l.tab, l.kind, l.level));
            }
            out
        }
    }
}

#[tauri::command]
pub(crate) fn pagelog_run(args: String, app: AppHandle) -> String {
    match app.try_state::<PageLog>() {
        Some(log) => {
            let answer = run(&log, &args);
            if log.is_on() {
                for (tab, page) in crate::tabs::all_pages(&app) {
                    tap(&app, &page, tab);
                }
            }
            answer
        }
        None => "The page log is not ready yet.".to_owned(),
    }
}

/// `/devtools [panel]`: opens the engine's developer tools on the active page, or on the panel.
#[tauri::command]
pub(crate) fn devtools_open(args: String, app: AppHandle) -> String {
    let panel = args.trim().eq_ignore_ascii_case("panel");
    let target =
        if panel { app.webviews().into_iter().find(|(label, _)| label == "lumi").map(|(_, w)| w) } else { crate::tabs::active_page(&app) };
    let Some(view) = target else {
        return if panel {
            "The panel's webview was not found.".to_owned()
        } else {
            "No page is open in the active tab; /devtools panel opens them on the panel.".to_owned()
        };
    };
    open(&view)
}

#[cfg(debug_assertions)]
fn open(view: &Webview) -> String {
    view.open_devtools();
    "The developer tools are open in their own window.".to_owned()
}

#[cfg(not(debug_assertions))]
fn open(_view: &Webview) -> String {
    "The developer tools open only in a development build.".to_owned()
}

/// Taps a page webview, once per webview: its console, exceptions and log entries reach the page log.
pub(crate) fn tap(app: &AppHandle, page: &Webview, tab: u32) {
    if !TAPPED.lock().unwrap_or_else(PoisonError::into_inner).insert(page.label().to_owned()) {
        return;
    }
    if !imp::tap(app.clone(), page, tab) {
        untapped(page.label());
    }
}

/// The labels of the webviews tapped in this run.
static TAPPED: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());

/// A tab's webview was closed: a later webview under the same label is tapped again.
pub(crate) fn untapped(label: &str) {
    TAPPED.lock().unwrap_or_else(PoisonError::into_inner).remove(label);
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use super::{line_of, PageLog};
    use tauri::{AppHandle, Manager, Webview};
    use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler};
    use windows::core::{HSTRING, PWSTR};

    const EVENTS: [&str; 3] = ["Runtime.consoleAPICalled", "Runtime.exceptionThrown", "Log.entryAdded"];
    const ENABLE: [&str; 2] = ["Runtime.enable", "Log.enable"];

    /// Whether the tap was handed to the webview's thread.
    pub(super) fn tap(app: AppHandle, page: &Webview, tab: u32) -> bool {
        let label = page.label().to_owned();
        page.with_webview(move |platform| {
            // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
            let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else { return };
            for name in EVENTS {
                let (app, label) = (app.clone(), label.clone());
                // SAFETY: as above; the handler is the engine's to keep for the webview's life, `&mut token` is a valid
                // out-parameter, and the string the event hands out is the engine's allocation, taken by `take_pwstr`.
                let _ = unsafe {
                    core.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)).and_then(|receiver| {
                        let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_sender, args| {
                            let Some(args) = args.as_ref() else { return Ok(()) };
                            let Some(log) = app.try_state::<PageLog>() else { return Ok(()) };
                            if !log.is_on() {
                                return Ok(());
                            }
                            let mut out = PWSTR::null();
                            if args.ParameterObjectAsJson(&mut out).is_err() {
                                return Ok(());
                            }
                            let json = take_pwstr(out);
                            let Ok(params) = serde_json::from_str::<serde_json::Value>(&json) else { return Ok(()) };
                            let owner = crate::tabs::app_for_page_label(&app, &label);
                            if let Some(line) = line_of(name, &params, tab, owner) {
                                log.keep(line);
                            }
                            Ok(())
                        }));
                        let mut token = 0_i64;
                        receiver.add_DevToolsProtocolEventReceived(&handler, &mut token)
                    })
                };
            }
            for method in ENABLE {
                // SAFETY: as above; the handler is the engine's to keep until it calls it once, and it does nothing.
                unsafe {
                    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_result, _json| Ok(())));
                    let _ = core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from("{}"), &handler);
                }
            }
        })
        .is_ok()
    }
}

#[cfg(not(windows))]
mod imp {
    use tauri::{AppHandle, Webview};

    pub(super) fn tap(_app: AppHandle, _page: &Webview, _tab: u32) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_console_call_joins_its_arguments_and_names_its_first_frame() {
        let params = json!({"type": "error", "args": [{"type": "string", "value": "failed"}, {"type": "number", "value": 3}, {"type": "object", "description": "Object"}],
            "stackTrace": {"callFrames": [{"url": "https://www.linkedin.com/a.js", "lineNumber": 9}]}});
        let line = line_of("Runtime.consoleAPICalled", &params, 4, Some("jobs".into())).unwrap();
        assert_eq!((line.kind, line.level.as_str(), line.text.as_str()), ("console", "error", "failed 3 Object"));
        assert_eq!(line.source.as_deref(), Some("https://www.linkedin.com/a.js:10"));
        assert_eq!((line.tab, line.app.as_deref()), (4, Some("jobs")));
    }

    #[test]
    fn an_exception_takes_its_description_and_a_log_entry_its_url() {
        let thrown = json!({"exceptionDetails": {"text": "Uncaught", "url": "https://x/y.js", "lineNumber": 0, "exception": {"description": "TypeError: a is undefined"}}});
        let line = line_of("Runtime.exceptionThrown", &thrown, 1, None).unwrap();
        assert_eq!(
            (line.kind, line.level.as_str(), line.text.as_str(), line.source.as_deref()),
            ("exception", "error", "TypeError: a is undefined", Some("https://x/y.js:1"))
        );
        let entry = json!({"entry": {"source": "network", "level": "error", "text": "Failed to load resource: net::ERR_BLOCKED_BY_CLIENT", "url": "https://ads/x"}});
        let line = line_of("Log.entryAdded", &entry, 1, None).unwrap();
        assert_eq!((line.kind, line.level.as_str(), line.source.as_deref()), ("log", "error", Some("https://ads/x")));
        assert!(line_of("Network.requestWillBeSent", &json!({}), 1, None).is_none());
    }

    #[test]
    fn a_long_text_is_cut_and_says_by_how_much() {
        let text = "a".repeat(TEXT_MAX + 5);
        assert!(bounded(&text).ends_with("[... 5 characters left out]"));
        assert_eq!(bounded("short"), "short");
    }

    #[test]
    fn the_log_keeps_only_when_on_and_only_the_last_lines() {
        let dir = std::env::temp_dir().join(format!("casement-pagelog-{}", std::process::id()));
        let log = PageLog::start(dir.clone());
        log.set(false);
        let line = |n: u32| Line {
            at: "2026-11-25T12:00:00.000Z".into(),
            tab: n,
            app: None,
            kind: "console",
            level: "log".into(),
            text: n.to_string(),
            source: None,
        };
        log.keep(line(0));
        assert!(log.last(5).is_empty());
        log.set(true);
        for n in 1..=(RECENT as u32 + 3) {
            log.keep(line(n));
        }
        let last = log.last(2);
        assert_eq!(last.iter().map(|l| l.tab).collect::<Vec<_>>(), vec![RECENT as u32 + 2, RECENT as u32 + 3]);
        assert_eq!(log.last(usize::MAX).len(), RECENT);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn prune_removes_old_day_files_and_leaves_other_files() {
        let dir = std::env::temp_dir().join(format!("casement-prune-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        for name in ["pages-2026-11-10.jsonl", "pages-2026-11-24.jsonl", "notes.txt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        prune(&dir, today);
        assert!(!dir.join("pages-2026-11-10.jsonl").exists());
        assert!(dir.join("pages-2026-11-24.jsonl").exists() && dir.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
