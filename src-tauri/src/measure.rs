//! The host's measurement (PROPOSED, `spec/26` section 27, Q-26.47 to Q-26.51, decision H-168): the library's `lumi::measure` store
//! under the app's data directory, `measurements/`, purged at start, and the helpers that write one measurement per act. There is
//! no setting, command or flag that turns it off; a write that fails is remembered and shown by `/measure` and sent to the bar as
//! the event `measure-failing` with its code, and the act it measured goes on (27.1).
//!
//! What is measured today: each `lumi_send` turn, each page load in the page webview, and each permission request a watcher
//! caught (`watchers.rs`). No action is dispatched by this example, so no `Action` measurement is written.
//!
//! Content: an origin (scheme, host, port), ids, kinds, counts and times. Never a path, a query, a title, a text or a value.

use lumi::measure::model::plain;
use lumi::measure::{origin_of, summary, ActKind, JsonlStore, Measurement, ModelId, Outcome, Store};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, Url};

/// The name and version the measurement records for a chat turn: the model platform's infer route (the route's own id is not recorded, L13).
const MODEL_NAME: &str = "platform-infer";
const MODEL_VERSION: &str = "1";

const DAY_MS: i64 = 86_400_000;

/// The managed state: the store, the writer's lock, the last failure and the load clock.
pub struct Measure {
    store: JsonlStore,
    write: Mutex<()>,
    failing: Mutex<Option<String>>,
    load_started: Mutex<Option<Instant>>,
}

impl Measure {
    fn new(dir: PathBuf) -> Self {
        Self { store: JsonlStore::new(dir), write: Mutex::new(()), failing: Mutex::new(None), load_started: Mutex::new(None) }
    }

    fn set_failing(&self, state: Option<String>) {
        if let Ok(mut slot) = self.failing.lock() {
            *slot = state;
        }
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX)).unwrap_or(0)
}

/// Whole milliseconds since `since`, on the monotonic clock.
pub fn ms_since(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A measurement of `kind` written now, with a fresh plain id.
pub fn act(kind: ActKind, outcome: Outcome) -> Measurement {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("{}-{:x}-{:x}", kind.as_str(), now_ms(), NEXT.fetch_add(1, Ordering::Relaxed));
    Measurement::new(&id, now_ms(), kind, outcome)
}

/// A code that passes the store's check: a plain word, else `unknown`.
pub fn code_of(raw: &str) -> String {
    if plain("code", raw).is_ok() {
        raw.to_owned()
    } else {
        "unknown".to_owned()
    }
}

/// The model of the chat's turn: the model platform (`engine.rs`).
pub fn chat_model() -> ModelId {
    ModelId { name: MODEL_NAME.to_owned(), version: MODEL_VERSION.to_owned() }
}

/// An address's origin, or none when it has none (`about:blank`) or is not an address.
pub fn origin(url: &str) -> Option<String> {
    origin_of(url).ok()
}

/// Opens the store under the app's data directory and purges what is older than seven days. Called once, at setup.
pub fn start(app: &AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("measurements");
    let measure = Measure::new(dir);
    if let Err(e) = measure.store.purge(now_ms()) {
        measure.set_failing(Some(e.to_string()));
    }
    app.manage(measure);
    Ok(())
}

/// Writes one measurement. A failure never stops the act: it is remembered, shown by `/measure`, and sent to the bar.
pub fn record(app: &AppHandle, m: Measurement) {
    let Some(state) = app.try_state::<Measure>() else { return };
    let _guard = state.write.lock().unwrap_or_else(|p| p.into_inner());
    match state.store.append(&m) {
        Ok(()) => state.set_failing(None),
        Err(e) => {
            state.set_failing(Some(e.to_string()));
            let _ = app.emit_to("main", "measure-failing", e.code());
        }
    }
}

/// The turn of one `lumi_send`, from the call to the answer.
pub fn turn_done(app: &AppHandle, started: Instant, answer: &Result<Value, String>) {
    let outcome = match answer {
        Ok(v) if v["kind"] == "failure" => Outcome::Error { code: code_of(v["code"].as_str().unwrap_or("unknown")) },
        Ok(_) => Outcome::Unknown,
        Err(_) => Outcome::Error { code: "host.unavailable".to_owned() },
    };
    let mut m = act(ActKind::Turn, outcome);
    m.model = Some(chat_model());
    m.phases.decided_ms = Some(ms_since(started));
    record(app, m);
}

/// Called by the page webview's `on_page_load` hook: from the start of a navigation to its end, one page-load measurement.
pub fn page_loaded(app: &AppHandle, event: PageLoadEvent, url: &Url) {
    let Some(state) = app.try_state::<Measure>() else { return };
    match event {
        PageLoadEvent::Started => {
            if let Ok(mut slot) = state.load_started.lock() {
                *slot = Some(Instant::now());
            }
        }
        PageLoadEvent::Finished => {
            let started = state.load_started.lock().ok().and_then(|mut slot| slot.take());
            if matches!(url.scheme(), "about") {
                return;
            }
            let Some(started) = started else { return };
            let mut m = act(ActKind::PageLoad, Outcome::Unknown);
            m.origin = origin(url.as_str());
            m.phases.load_ms = Some(ms_since(started));
            record(app, m);
        }
    }
}

/// The last seven days, summarised, for `/measure`.
#[tauri::command]
pub async fn measure_summary(app: AppHandle) -> Result<Value, String> {
    let state = app.try_state::<Measure>().ok_or_else(|| "the measurement is not started".to_owned())?;
    let since = now_ms() - 7 * DAY_MS;
    let read = state.store.read_since(since).map_err(|e| e.to_string())?;
    let failing = state.failing.lock().ok().and_then(|f| f.clone());
    Ok(json!({
        "since_unix_ms": since,
        "summary": summary(&read),
        "failing": failing,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_that_is_not_a_plain_word_becomes_unknown() {
        assert_eq!(code_of("model.timeout"), "model.timeout");
        assert_eq!(code_of("two words"), "unknown");
        assert_eq!(code_of(""), "unknown");
    }

    #[test]
    fn the_id_of_an_act_is_plain_and_the_origin_drops_the_path() {
        let m = act(ActKind::PageLoad, Outcome::Unknown);
        assert!(m.validate().is_ok());
        assert_eq!(origin("https://example.com:8443/a/b?c=d").as_deref(), Some("https://example.com:8443"));
        assert_eq!(origin("about:blank"), None);
    }
}
