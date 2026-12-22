//! The panel's command `/map` (PROPOSED, `spec/26` sections 29.6 and 29.7, flag `q-26-65`): the Tauri side of the site map. It holds the
//! observer's hold on the page webview and the look's timer; the logic that is not Tauri's is `sitemap_host.rs`, and what reads the
//! webview is `observer.rs`. The command runs no turn and sends nothing; the answer is a note of the app.
//!
//! A look here is the person's own `/map start` or `/map open` on the page shown, not a run under an authorization of 25.4, 25.5 or
//! section 26 as 29.6 defines it, and there is no switch with its turn-on card (item 1): both are in the README's list of what is not built.
//!
//! The page cannot call `map_run`: Tauri 2.12.7 rejects every command from a non-local origin unless a `remote` capability exists
//! (`tauri-2.12.7/src/webview/mod.rs` lines 2077 to 2083), and `capabilities/default.json` has none and names only the `main` and
//! `lumi` webviews.
//!
//! Each look has a generation. The timer that ends a look by itself holds the generation of its own look and ends that look only
//! ([`timer_owns`]); a look that ended and another that began leave the earlier timer with nothing to end. The observer's hold, the
//! generation and the timer's sender are one value under one lock, so the check and the taking are one step.

use crate::sitemap_host::{self, Host, LumiFilter, LOOK_LIMIT_SECONDS, USAGE};
use crate::{observer, theme, Panes};
use lumi::sitemap::Time;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

/// The settings key that keeps the debug trace on or off.
const DEBUG_KEY: &str = "map_debug";

/// What holds the running look: its generation, the observer's hold and the sender whose drop ends the timer thread.
#[derive(Default)]
struct Slot {
    generation: Option<u64>,
    attached: Option<observer::Attached>,
    timer: Option<mpsc::Sender<()>>,
}

/// The map's managed state.
pub struct MapState {
    host: Mutex<Host>,
    slot: Mutex<Slot>,
    next_generation: AtomicU64,
    /// What a look that ended by itself said; `/map` alone shows it once.
    auto: Mutex<Option<String>>,
}

impl MapState {
    pub fn new(debug: bool) -> Self {
        let mut host = Host::default();
        host.set_debug(debug);
        Self { host: Mutex::new(host), slot: Mutex::new(Slot::default()), next_generation: AtomicU64::new(0), auto: Mutex::new(None) }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> Time {
    Time(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0))
}

/// Whether a timer made for the look of generation `mine` may end the look that runs now (`current`): only its own.
pub fn timer_owns(current: Option<u64>, mine: u64) -> bool {
    current == Some(mine)
}

/// What the person typed after `/map`.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Status,
    Start,
    Stop,
    Open(String),
    Show,
    Save,
    Clear,
    Debug(bool),
    Usage,
}

pub fn parse_args(args: &str) -> Request {
    let lower = args.trim().to_lowercase();
    let mut words = lower.split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (None, ..) => Request::Status,
        (Some("start"), None, _) => Request::Start,
        (Some("stop"), None, _) => Request::Stop,
        (Some("show"), None, _) => Request::Show,
        (Some("save"), None, _) => Request::Save,
        (Some("clear"), None, _) => Request::Clear,
        (Some("debug"), Some("on"), None) => Request::Debug(true),
        (Some("debug"), Some("off"), None) => Request::Debug(false),
        // The address keeps the case the person typed.
        (Some("open"), Some(_), None) => Request::Open(args.split_whitespace().nth(1).unwrap_or_default().to_owned()),
        _ => Request::Usage,
    }
}

/// Starts the look on `site` and attaches the observer to the page webview, with the timer that ends it. The text to add to the
/// answer when a map was dropped to keep at most the bound of sites.
fn begin(app: &AppHandle, site: &str) -> Result<String, String> {
    let state = app.state::<MapState>();
    let panes = app.state::<Panes>();
    let Some(page) = panes.page() else { return Err(crate::tabs::active_locked_message(app).unwrap_or_else(|| crate::NO_PAGE.to_owned())) };
    let dropped = lock(&state.host).start(site, now())?;
    let attached = match observer::attach(&page) {
        Ok(attached) => attached,
        Err(e) => {
            lock(&state.host).cancel();
            return Err(e);
        }
    };
    let generation = state.next_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let (keep, ended) = mpsc::channel::<()>();
    *lock(&state.slot) = Slot { generation: Some(generation), attached: Some(attached), timer: Some(keep) };
    let owner = app.clone();
    let spawned = std::thread::Builder::new().name("map-look-timer".into()).spawn(move || {
        if let Err(RecvTimeoutError::Timeout) = ended.recv_timeout(Duration::from_secs(LOOK_LIMIT_SECONDS)) {
            if let Some(result) = end_look(&owner, Some(generation)) {
                let said = result.unwrap_or_else(|e| e);
                *lock(&owner.state::<MapState>().auto) = Some(format!("The look ended by itself after 10 minutes. {said}"));
            }
        }
    });
    if spawned.is_err() {
        // No timer, no look: a look nobody can end by itself is not started.
        abort(app);
        return Err("The look's timer could not start; no look was started.".to_owned());
    }
    Ok(dropped.map_or(String::new(), |d| {
        format!(" The map of {d} was dropped: at most {} site maps are kept, the least recently used goes.", sitemap_host::MAX_SITES)
    }))
}

/// Takes the running look's hold out of the slot. With `only` (a timer's generation) it takes nothing, and answers `None`, unless
/// that is the generation running now.
fn take_slot(state: &MapState, only: Option<u64>) -> Option<Option<observer::Attached>> {
    let mut slot = lock(&state.slot);
    if let Some(mine) = only {
        if !timer_owns(slot.generation, mine) {
            return None;
        }
    }
    slot.generation = None;
    slot.timer = None;
    Some(slot.attached.take())
}

/// Ends the look and drops what it collected (the page could not be navigated, the timer did not start). Waits for the engine, so it is
/// not for the interface thread.
fn abort(app: &AppHandle) {
    let state = app.state::<MapState>();
    if let Some(Some(attached)) = take_slot(&state, None) {
        let _ = observer::stop(attached, None);
    }
    lock(&state.host).cancel();
}

/// `/map stop`, and the timer's end (`only` is its generation): the snapshot of the page shown, the detach, the fold, the answer.
/// `None` when a timer's look is not the one running. Every error path ends the look in the host too, and says so.
fn end_look(app: &AppHandle, only: Option<u64>) -> Option<Result<String, String>> {
    let state = app.state::<MapState>();
    let attached = take_slot(&state, only)?;
    let Some(attached) = attached else {
        lock(&state.host).cancel();
        return Some(Err("No look is running. /map start begins one.".to_owned()));
    };
    let Some(Ok(url)) = app.state::<Panes>().page().map(|p| p.url()) else {
        let collected = observer::stop(attached, None);
        lock(&state.host).cancel();
        let removal = if collected.receivers_removed { "" } else { " The removal of the observer's receivers was not confirmed." };
        return Some(Err(format!(
            "The page's address could not be read, so nothing was folded. The look was ended and the observer detached.{removal}"
        )));
    };
    let collected = observer::stop(attached, Some(url.as_str().to_owned()));
    let mut host = lock(&state.host);
    let filter = LumiFilter(lumi::host::secret_filter::Filter::new());
    Some(match host.finish(collected, now(), &filter) {
        Ok(summary) => Ok(host.describe(&summary, now())),
        Err(e) => {
            host.cancel();
            Err(format!("{e} The look was ended and nothing was folded."))
        }
    })
}

/// At exit, on the interface thread: the observer's receivers are removed with no answer waited for
/// (`observer::detach_now`), and the look dropped, nothing folded.
pub fn stop_at_exit(app: &AppHandle) {
    let Some(state) = app.try_state::<MapState>() else { return };
    if let Some(Some(attached)) = take_slot(&state, None) {
        observer::detach_now(attached);
    }
    lock(&state.host).cancel();
}

/// The command's work; blocks (the observer waits for the engine), so it is called off the async workers.
pub fn run(app: &AppHandle, args: &str) -> Result<String, String> {
    let state = app.state::<MapState>();
    match parse_args(args) {
        Request::Usage => Ok(USAGE.to_owned()),
        Request::Status => {
            let said = lock(&state.host).status();
            Ok(match lock(&state.auto).take() {
                Some(auto) => format!("{auto}\n{said}"),
                None => said,
            })
        }
        Request::Start => {
            let Some(page) = app.state::<Panes>().page() else {
                return Err(crate::tabs::active_locked_message(app).unwrap_or_else(|| crate::NO_PAGE.to_owned()));
            };
            let url = page.url().map_err(|e| e.to_string())?;
            let site = sitemap_host::site_of_url(url.as_str())?;
            let note = begin(app, &site)?;
            Ok(format!("A look started on {site} (PROPOSED, spec/26 section 29.6): browse or reload this page by hand, then /map stop. It ends by itself after 10 minutes.{note}"))
        }
        Request::Open(address) => {
            let url = crate::normalize(&address)?;
            let site = sitemap_host::site_of_url(url.as_str())?;
            let note = begin(app, &site)?;
            if let Err(e) = crate::open_in_page(app, url) {
                abort(app);
                return Err(format!("The page could not be opened ({e}); the look was dropped."));
            }
            Ok(format!("A look started on {site} and the page is opening. When it has loaded: /map stop.{note}"))
        }
        Request::Stop => end_look(app, None).unwrap_or_else(|| Err("No look is running.".to_owned())),
        Request::Show => Ok(lock(&state.host).show(now())),
        Request::Save => {
            let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
            let folder = lock(&state.host).save(&dir, now())?;
            Ok(format!(
                "Saved in {}: <site>.read.json (the read output), <site>.trace.json (the debug trace; empty when debug was off at the look) and <site>.curl.txt (the export, which says it is not a HAR).",
                folder.display()
            ))
        }
        Request::Clear => Ok(lock(&state.host).clear()),
        Request::Debug(on) => {
            if let Some(store) = app.try_state::<theme::Store>() {
                lock(&store.0).set_key(DEBUG_KEY, serde_json::Value::Bool(on))?;
            }
            lock(&state.host).set_debug(on);
            Ok(format!(
                "The debug trace is {}. It applies to the next look; it holds positions, rules and counts, never a value of the page.",
                if on { "on" } else { "off" }
            ))
        }
    }
}

/// The setting `/map debug` keeps, read at launch.
pub fn debug_setting(settings: &theme::Settings) -> bool {
    settings.get_key(DEBUG_KEY).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

/// The panel's command `/map`; the answer is the note the panel shows.
#[tauri::command]
pub async fn map_run(args: String, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || run(&app, &args)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_are_parsed_as_the_command_says() {
        assert_eq!(parse_args(""), Request::Status);
        assert_eq!(parse_args(" START "), Request::Start);
        assert_eq!(parse_args("stop"), Request::Stop);
        assert_eq!(parse_args("debug ON"), Request::Debug(true));
        assert_eq!(parse_args("debug off"), Request::Debug(false));
        assert_eq!(parse_args("open https://Shop.Example/A"), Request::Open("https://Shop.Example/A".into()));
        for bad in ["open", "debug", "debug maybe", "start now", "frobnicate"] {
            assert_eq!(parse_args(bad), Request::Usage, "{bad}");
        }
    }

    #[test]
    fn a_timer_of_an_earlier_generation_does_not_end_a_later_look() {
        assert!(timer_owns(Some(3), 3));
        assert!(!timer_owns(Some(4), 3), "a later look runs");
        assert!(!timer_owns(None, 3), "no look runs");
    }

    // A test that built a `MapState` would drop a webview and pull the whole webview runtime into the test binary, which then
    // does not start (the library's test executable has no manifest asking for the common controls the runtime imports); the
    // check is therefore the pure function `timer_owns`, which `take_slot` calls.
}
