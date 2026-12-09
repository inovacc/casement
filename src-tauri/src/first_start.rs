//! The long work of a start, off the setup thread: this application's vault, with the copy of any other vault a person
//! configured into it (`vault/mod.rs`). It runs on a thread named `first-start`, so the window shows at once; on a start
//! that has nothing left to bring it ends in a moment.
//!
//! Until the work ends, what it produces is not in the managed state. A reader of it is answered "not ready yet" here, in
//! one place: the commands the webviews call for the vault are this module's, and they call `vault` only once the state is there.
//!
//! Nothing here reads a vault; it holds the work's state (words and counts) and tells the `main` webview each change.

use serde::Serialize;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use tauri::{AppHandle, Manager};

use crate::vault;

/// The event the `main` webview hears at every change; its payload is a `View`.
pub(crate) const EVENT: &str = "first-start";

/// The answer to a reader of the vault while the vault's work has not ended.
pub(crate) const VAULT_NOT_READY: &str = "vault.not_ready";

/// What a work that ended by a panic says; the panic's own text is not kept (it could carry a path).
const STOPPED: &str = "it stopped unexpectedly";

/// One work's state. `Done` carries what was brought and how many of its parts failed; `NotNeeded` is a work that found nothing to bring.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub(crate) enum Work {
    Pending,
    Running,
    Done { brought: usize, problems: usize },
    Failed { reason: String },
    NotNeeded,
}

/// The work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub vault: Work,
}

/// What the `main` webview is told: the work's state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct View {
    pub vault: Work,
}

impl View {
    pub(crate) fn of(snapshot: &Snapshot) -> Self {
        View { vault: snapshot.vault.clone() }
    }
}

/// Told at every change, with the state after it.
pub(crate) type Changed = Box<dyn Fn(&Snapshot) + Send + Sync>;

/// The state of the work, shared by the thread that runs it and the commands.
pub(crate) struct FirstStart {
    /// Set by the one `run` that starts the work; a later `run` starts nothing.
    begun: AtomicBool,
    state: Mutex<Snapshot>,
    changed: Changed,
}

impl FirstStart {
    pub(crate) fn new(changed: Changed) -> Arc<Self> {
        Arc::new(FirstStart { begun: AtomicBool::new(false), state: Mutex::new(Snapshot { vault: Work::Pending }), changed })
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Writes the work's state and tells the change. The listener is called outside the lock.
    fn set(&self, work: Work) {
        let after = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.vault = work;
            state.clone()
        };
        (self.changed)(&after);
    }
}

/// A work's result, or the fixed words when it panicked: the thread never dies with a work.
fn guarded(work: impl FnOnce() -> Work) -> Work {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Work::Failed { reason: STOPPED.to_owned() })
}

/// Starts the work on one thread and returns at once. `Ok(None)`: it was started before (by this call's earlier self), and
/// nothing is started again. When the thread cannot be made, the work is failed with that reason and the error is returned.
pub(crate) fn run(state: &Arc<FirstStart>, vault: impl FnOnce() -> Work + Send + 'static) -> io::Result<Option<JoinHandle<()>>> {
    if state.begun.swap(true, Ordering::SeqCst) {
        return Ok(None);
    }
    let on_thread = Arc::clone(state);
    let spawned = std::thread::Builder::new().name("first-start".into()).spawn(move || {
        on_thread.set(Work::Running);
        on_thread.set(guarded(vault));
    });
    match spawned {
        Ok(handle) => Ok(Some(handle)),
        Err(e) => {
            state.set(Work::Failed { reason: format!("the work could not be started ({:?})", e.kind()) });
            Err(e)
        }
    }
}

/// The vault's work from its status: the vault not there is a failure with the reason the status carries; else as the rows say, an
/// `imported` row bringing its count of entries.
pub(crate) fn of_vault(status: &vault::Status) -> Work {
    if !status.present {
        // The vault's own sentence first (M-4: its file is here and its key is not), which Home shows as it is.
        let reason = status
            .message
            .map(str::to_owned)
            .or_else(|| status.imports.iter().find_map(|i| i.detail.clone()))
            .unwrap_or_else(|| "this application's vault is unavailable".to_owned());
        return Work::Failed { reason };
    }
    let rows: Vec<Row<'_>> = status
        .imports
        .iter()
        .map(|i| Row {
            name: &i.source,
            brought: if i.outcome == "imported" { i.entries } else { 0 },
            failed: i.outcome == "failed",
            detail: i.detail.as_deref(),
        })
        .collect();
    of_rows(&rows)
}

/// One part of a work: one other vault.
struct Row<'a> {
    name: &'a str,
    brought: usize,
    failed: bool,
    detail: Option<&'a str>,
}

fn of_rows(rows: &[Row<'_>]) -> Work {
    let brought: usize = rows.iter().map(|r| r.brought).sum();
    let failed: Vec<&Row<'_>> = rows.iter().filter(|r| r.failed).collect();
    match (brought, failed.len()) {
        (0, 0) => Work::NotNeeded,
        (0, _) => {
            let reason =
                failed.iter().map(|r| format!("{}: {}", r.name, r.detail.unwrap_or("no reason given"))).collect::<Vec<_>>().join("; ");
            Work::Failed { reason }
        }
        (brought, problems) => Work::Done { brought, problems },
    }
}

/// What a reader gets: the state when it is there, the fixed word when its work has not ended.
fn ready<T>(got: Option<T>, word: &'static str) -> Result<T, String> {
    got.ok_or_else(|| word.to_owned())
}

/// The work's state, for Home.
#[tauri::command]
pub(crate) fn first_start_status(state: tauri::State<'_, Arc<FirstStart>>) -> View {
    View::of(&state.snapshot())
}

// The commands the webviews call for the vault: the owning module's command name with `ready_` before it (a command's name is one per
// crate, and `vault` keeps its own). Each answers the fixed word until the work has put the state in place, then calls the module that
// owns the state. The owning module's own commands are not registered.

#[tauri::command]
pub(crate) fn ready_vault_status(app: AppHandle) -> Result<vault::Status, String> {
    Ok(vault::vault_status(ready(app.try_state::<vault::Vaults>(), VAULT_NOT_READY)?))
}

/// An answer of `vault` passed on as it serialises: its type's module is private to `vault`, and stays so.
fn passed_on<T: Serialize>(answer: T) -> Result<serde_json::Value, String> {
    serde_json::to_value(answer).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn ready_vault_import_with_hello(app: AppHandle, source: String) -> Result<serde_json::Value, String> {
    ready(app.try_state::<vault::Vaults>().map(|_| ()), VAULT_NOT_READY)?;
    passed_on(vault::vault_import_with_hello(app, source).await?)
}

#[tauri::command]
pub(crate) async fn ready_vault_transfer_run(app: AppHandle, name: String) -> Result<serde_json::Value, String> {
    ready(app.try_state::<vault::Vaults>().map(|_| ()), VAULT_NOT_READY)?;
    passed_on(vault::vault_transfer_run(app, name).await?)
}

#[tauri::command]
pub(crate) fn ready_vault_transfers(app: AppHandle) -> Result<Vec<vault::TransferView>, String> {
    Ok(vault::vault_transfers(ready(app.try_state::<vault::Vaults>(), VAULT_NOT_READY)?))
}

#[tauri::command]
pub(crate) async fn ready_vault_recovery_check(app: AppHandle) -> Result<serde_json::Value, String> {
    ready(app.try_state::<vault::Vaults>().map(|_| ()), VAULT_NOT_READY)?;
    passed_on(vault::vault_recovery_check(app).await?)
}

#[tauri::command]
pub(crate) fn ready_vault_recovery_words_once(webview: tauri::Webview, app: AppHandle) -> Result<Option<vault::Words>, String> {
    vault::vault_recovery_words_once(webview, ready(app.try_state::<vault::RecoveryWords>(), VAULT_NOT_READY)?)
}

/// The environment variable a development build reads to hold the work back, in milliseconds, so the start's state can be
/// watched on a machine that has nothing left to bring. A release build ignores it.
pub const HOLD_ENV: &str = "CASEMENT_FIRST_START_HOLD_MS";

/// Waits the time `HOLD_ENV` names, in a development build only.
pub fn hold_for_watching() {
    if !cfg!(debug_assertions) {
        return;
    }
    if let Some(ms) = std::env::var(HOLD_ENV).ok().and_then(|v| v.parse::<u64>().ok()) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A state that keeps every change it is told.
    fn recording() -> (Arc<FirstStart>, Arc<Mutex<Vec<Snapshot>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        (FirstStart::new(Box::new(move |s| sink.lock().unwrap().push(s.clone()))), seen)
    }

    fn snap(vault: Work) -> Snapshot {
        Snapshot { vault }
    }

    fn done(brought: usize) -> Work {
        Work::Done { brought, problems: 0 }
    }

    #[test]
    fn a_work_s_state_is_one_word_with_its_counts_or_its_reason() {
        let json = |w: &Work| serde_json::to_string(w).expect("json");
        assert_eq!(json(&Work::Pending), r#"{"state":"pending"}"#);
        assert_eq!(json(&Work::Running), r#"{"state":"running"}"#);
        assert_eq!(json(&Work::Done { brought: 3, problems: 1 }), r#"{"state":"done","brought":3,"problems":1}"#);
        assert_eq!(json(&Work::Failed { reason: "x".into() }), r#"{"state":"failed","reason":"x"}"#);
        assert_eq!(json(&Work::NotNeeded), r#"{"state":"not-needed"}"#);
    }

    #[test]
    fn the_view_carries_the_work_s_state() {
        let json = serde_json::to_value(View::of(&snap(Work::Running))).expect("json");
        assert_eq!(json["vault"]["state"], "running");
    }

    #[test]
    fn the_start_returns_while_the_work_runs_and_every_change_is_told_in_order() {
        let (state, seen) = recording();
        let (go, wait) = mpsc::channel::<()>();
        let (at, inside) = mpsc::channel::<()>();
        let handle = run(&state, move || {
            at.send(()).unwrap();
            wait.recv().unwrap();
            done(2)
        })
        .expect("the thread starts")
        .expect("the first run starts the work");
        // `run` has returned and the work has not: it is still waiting for this test.
        inside.recv_timeout(Duration::from_secs(10)).expect("the work began");
        assert_eq!(state.snapshot(), snap(Work::Running));
        go.send(()).unwrap();
        handle.join().expect("the thread ends");
        assert_eq!(*seen.lock().unwrap(), vec![snap(Work::Running), snap(done(2))]);
    }

    #[test]
    fn a_work_that_panics_ends_failed_with_the_fixed_words() {
        let (state, _) = recording();
        let handle = run(&state, || panic!("a path that must not be shown")).unwrap().unwrap();
        handle.join().expect("the thread outlives a work's panic");
        assert_eq!(state.snapshot(), snap(Work::Failed { reason: STOPPED.into() }));
    }

    #[test]
    fn the_work_is_started_once_whoever_asks_again() {
        let (state, seen) = recording();
        let ran = Arc::new(Mutex::new(0u32));
        let count = |ran: &Arc<Mutex<u32>>| {
            let ran = Arc::clone(ran);
            move || {
                *ran.lock().unwrap() += 1;
                Work::NotNeeded
            }
        };
        let first = run(&state, count(&ran)).unwrap().expect("the first run starts the work");
        let second = run(&state, count(&ran)).unwrap();
        assert!(second.is_none(), "a second run starts nothing");
        first.join().unwrap();
        assert_eq!(*ran.lock().unwrap(), 1, "the work ran once");
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_reader_is_told_not_ready_until_the_state_is_there() {
        assert_eq!(ready(None::<u8>, VAULT_NOT_READY), Err("vault.not_ready".to_owned()));
        assert_eq!(ready(Some(7u8), VAULT_NOT_READY), Ok(7));
    }

    fn row(name: &'static str, brought: usize, failed: bool, detail: Option<&'static str>) -> Row<'static> {
        Row { name, brought, failed, detail }
    }

    #[test]
    fn a_work_is_not_needed_done_or_failed_by_what_its_parts_say() {
        assert_eq!(of_rows(&[]), Work::NotNeeded);
        assert_eq!(of_rows(&[row("a", 0, false, None), row("b", 0, false, Some("a note"))]), Work::NotNeeded);
        assert_eq!(of_rows(&[row("a", 2, false, None), row("b", 3, false, None)]), Work::Done { brought: 5, problems: 0 });
        assert_eq!(of_rows(&[row("a", 1, false, None), row("b", 0, true, Some("why"))]), Work::Done { brought: 1, problems: 1 });
        assert_eq!(
            of_rows(&[row("a", 0, true, Some("PermissionDenied at c\\d")), row("b", 0, true, None)]),
            Work::Failed { reason: "a: PermissionDenied at c\\d; b: no reason given".into() }
        );
    }
}
