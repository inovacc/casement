//! The startup splash and the ready handshake (`tauri/spec/04-startup.md`, R-4.1 to R-4.3).
//!
//! Two windows are declared in `tauri.conf.json`, both created hidden: `main` and `splashscreen`. The splash's page
//! (`src/splash.ts`) shows its own window once its mark is drawn (R-4.1; its capability, `capabilities/splash.json`, grants
//! `core:window:allow-show` and nothing else). The bar's page calls [`app_ready`] once its first screen has mounted
//! (`src/bar.ts`, R-4.2); the shell then shows the main window, focuses it and closes the splash. If that call never comes,
//! a timer of [`SAFETY_NET_TIMEOUT`] does the same and logs that it did (R-4.3). The timer is owned by managed state
//! ([`SafetyNet`]), is cancelled by [`app_ready`] (which only signals and never waits, because the timer's reveal waits for
//! the main thread), and is joined at exit within [`JOIN_BOUND`] (`RunEvent::Exit` in `lib.rs`).
//!
//! The startup update gate (R-4.4, R-6.8): the splash runs the startup check (`updates.rs`) and reports its outcome with
//! [`update_outcome`]; while it installs it says so with [`update_installing`]. The main window is revealed only once both
//! `app_ready` and an outcome have arrived, never while an update installs ([`GateState::may_reveal`]). The safety net
//! counts as both when it fires, unless an install is under way; an install counts as an outcome after
//! [`INSTALL_CEILING`], whatever the frontend does.
//!
//! Not ported, on purpose:
//! - **Start minimized (R-4.7)**: the example has no autostart (R-4.6, R-4.8), so no start carries `--autostart` and the
//!   splash is always shown.
//!
//! Other differences from the standard: none known. The splash is closed with `Window::close`, not destroyed.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager as _};

/// R-4.3: how long the shell waits for `app_ready` before revealing the main window itself.
pub(crate) const SAFETY_NET_TIMEOUT: Duration = Duration::from_secs(8);
/// R-4.3: how long exit waits for the timer's thread to end.
pub(crate) const JOIN_BOUND: Duration = Duration::from_secs(2);
/// R-6.8: the shell's own ceiling on an install, from its start, independent of the frontend.
pub(crate) const INSTALL_CEILING: Duration = Duration::from_secs(15 * 60);

/// What the reveal waits for (R-4.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GateState {
    /// The bar's page mounted (`app_ready`), or the safety net fired.
    pub ready: bool,
    /// The startup check reported an outcome, or it no longer counts.
    pub outcome: bool,
    /// An update is installing: the main window stays hidden.
    pub installing: bool,
    /// The main window was revealed once already.
    pub revealed: bool,
}

impl GateState {
    pub(crate) fn may_reveal(self) -> bool {
        self.ready && self.outcome && !self.installing && !self.revealed
    }
}

/// Managed state holding [`GateState`].
#[derive(Default)]
pub(crate) struct Gate {
    state: Mutex<GateState>,
}

impl Gate {
    /// Applies `change` and answers whether the main window is to be revealed now; a `true` is given once.
    pub(crate) fn apply(&self, change: impl FnOnce(&mut GateState)) -> bool {
        let Ok(mut state) = self.state.lock() else { return false };
        change(&mut state);
        let reveal = state.may_reveal();
        if reveal {
            state.revealed = true;
        }
        reveal
    }
}

/// Applies `change` to the app's gate and reveals the main window when it allows it.
fn through_gate(app: &AppHandle, change: impl FnOnce(&mut GateState)) {
    if app.try_state::<Gate>().is_some_and(|gate| gate.apply(change)) {
        reveal_main_window(app);
    }
}

/// R-4.4: the splash's startup check has an outcome (nothing to install, unavailable, timed out, skipped, an error, or an
/// install the person cancelled or that stalled).
#[tauri::command]
pub(crate) fn update_outcome(app: AppHandle) {
    through_gate(&app, |s| {
        s.outcome = true;
        s.installing = false;
    });
}

/// R-4.4, R-6.8: an update is installing; the main window stays hidden until an outcome or [`INSTALL_CEILING`].
#[tauri::command]
pub(crate) fn update_installing(app: AppHandle) {
    through_gate(&app, |s| s.installing = true);
    std::thread::spawn(move || {
        std::thread::sleep(INSTALL_CEILING);
        through_gate(&app, |s| {
            if s.installing {
                eprintln!("splash: the install did not end within {} min; showing the main window", INSTALL_CEILING.as_secs() / 60);
                s.installing = false;
                s.outcome = true;
            }
        });
    });
}

/// The running timer's cancel signal and join handle.
struct Running {
    cancel: Sender<()>,
    thread: JoinHandle<()>,
}

/// Managed state owning the safety-net thread. Managed empty at build, so [`app_ready`] finds it whenever it arrives, and
/// armed by [`SafetyNet::start`] at `setup`. `None` before that and once [`SafetyNet::join`] has retired the thread.
#[derive(Default)]
pub(crate) struct SafetyNet {
    running: Mutex<Option<Running>>,
}

impl SafetyNet {
    /// Starts the timer against `app`; call once, from `setup`. The callback looks the windows up by label when the
    /// timeout elapses.
    pub(crate) fn start(&self, app: AppHandle) {
        let (cancel, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            run_after(&rx, SAFETY_NET_TIMEOUT, || {
                eprintln!("splash: app_ready did not arrive within {} s; showing the main window", SAFETY_NET_TIMEOUT.as_secs());
                through_gate(&app, |s| {
                    s.ready = true;
                    if !s.installing {
                        s.outcome = true;
                    }
                });
            });
        });
        if let Ok(mut guard) = self.running.lock() {
            *guard = Some(Running { cancel, thread });
        }
    }

    /// Cancels the timer: wakes its thread so it ends instead of waiting out the timeout. Never waits for the thread: the
    /// caller is `app_ready`, and a reveal the timer has already begun waits on the main thread. The handle stays here
    /// until [`Self::join`] retires it. A poisoned lock or a thread that already ended is ignored.
    pub(crate) fn cancel(&self) {
        if let Ok(guard) = self.running.lock() {
            if let Some(running) = guard.as_ref() {
                let _ = running.cancel.send(());
            }
        }
    }

    /// Wakes the thread and waits for it to end, at most [`JOIN_BOUND`]; called from `RunEvent::Exit`.
    pub(crate) fn join(&self) {
        self.join_within(JOIN_BOUND);
    }

    /// [`Self::join`] with the bound as a parameter, so a test need not wait the real one. A thread not ended by `bound`
    /// is left to end with the process.
    fn join_within(&self, bound: Duration) {
        let Some(running) = self.running.lock().ok().and_then(|mut guard| guard.take()) else {
            return;
        };
        let _ = running.cancel.send(());
        let deadline = Instant::now() + bound;
        while !running.thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if running.thread.is_finished() {
            let _ = running.thread.join();
        } else {
            eprintln!("splash: the safety-net thread had not ended {} ms after exit began", bound.as_millis());
        }
    }
}

/// Waits for a message on `rx` or for `timeout`, whichever comes first, and runs `on_timeout` only when the timeout wins.
/// Returns whether it timed out. A dropped sender counts as a cancel, not as a timeout.
fn run_after(rx: &mpsc::Receiver<()>, timeout: Duration, on_timeout: impl FnOnce()) -> bool {
    match rx.recv_timeout(timeout) {
        Ok(()) | Err(RecvTimeoutError::Disconnected) => false,
        Err(RecvTimeoutError::Timeout) => {
            on_timeout();
            true
        }
    }
}

/// Shows the main window, focuses it, and closes the splash; the one place both are touched. A window not found is
/// written to the log, never passed over in silence.
///
/// Both are looked up as windows (`get_window`), not as webview windows: once `setup` adds the page and Lumi webviews to
/// the main window (`add_child`), it holds several webviews and `get_webview_window("main")` no longer finds it (found
/// 2026-11-20 on the operator's machine: the main window never appeared and nothing was logged).
fn reveal_main_window(app: &AppHandle) {
    // A start with `--hidden` shows no window until the person opens it from the tray (`shell.rs`); the splash is still closed.
    let stays_hidden = app.try_state::<crate::shell::Shell>().is_some_and(|shell| shell.stays_hidden());
    match app.get_window("main") {
        Some(_) if stays_hidden => {}
        Some(main) => {
            if let Err(error) = main.show() {
                eprintln!("splash: showing the main window failed: {error}");
            }
            if let Err(error) = main.set_focus() {
                eprintln!("splash: focusing the main window failed: {error}");
            }
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.shown();
            }
        }
        None => eprintln!("splash: the main window was not found; it stays hidden"),
    }
    if let Some(splash) = app.get_window("splashscreen") {
        if let Err(error) = splash.close() {
            eprintln!("splash: closing the splash failed: {error}");
        }
    }
}

/// The ready handshake (R-4.2): the bar's page calls this once its first screen has mounted. Cancels the safety net, shows
/// the main window and closes the splash. Idempotent, so a second call (or a plain browser with no splash) does nothing
/// harmful. Never fails.
#[tauri::command(async)]
pub(crate) fn app_ready(app: AppHandle, net: tauri::State<'_, SafetyNet>) {
    net.cancel();
    through_gate(&app, |s| s.ready = true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn the_standard_fixes_the_two_bounds() {
        assert_eq!(SAFETY_NET_TIMEOUT, Duration::from_secs(8));
        assert_eq!(JOIN_BOUND, Duration::from_secs(2));
    }

    #[test]
    fn the_timeout_runs_the_reveal_once_and_reports_it() {
        let (_keep, rx) = mpsc::channel::<()>();
        let ran = AtomicBool::new(false);
        let timed_out = run_after(&rx, Duration::from_millis(20), || ran.store(true, Ordering::SeqCst));
        assert!(timed_out);
        assert!(ran.load(Ordering::SeqCst));
    }

    #[test]
    fn a_cancel_ends_the_wait_at_once_without_the_reveal() {
        let (cancel, rx) = mpsc::channel();
        cancel.send(()).unwrap();
        let started = Instant::now();
        let timed_out = run_after(&rx, Duration::from_secs(30), || panic!("the reveal must not run after a cancel"));
        assert!(!timed_out);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_dropped_sender_is_a_cancel_not_a_timeout() {
        let (cancel, rx) = mpsc::channel::<()>();
        drop(cancel);
        assert!(!run_after(&rx, Duration::from_secs(30), || panic!("no reveal")));
    }

    /// A net whose thread waits `timeout` on a real channel, as `start` does, with the reveal replaced by a flag.
    fn net_with_flag(timeout: Duration) -> (SafetyNet, Arc<AtomicBool>) {
        let flag = Arc::new(AtomicBool::new(false));
        let seen = flag.clone();
        let (cancel, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            run_after(&rx, timeout, || seen.store(true, Ordering::SeqCst));
        });
        (SafetyNet { running: Mutex::new(Some(Running { cancel, thread })) }, flag)
    }

    #[test]
    fn cancel_signals_and_never_waits_for_the_thread() {
        let (net, flag) = net_with_flag(Duration::from_secs(30));
        let started = Instant::now();
        net.cancel();
        net.cancel(); // twice is harmless
        assert!(started.elapsed() < Duration::from_secs(1));
        net.join_within(Duration::from_secs(2));
        assert!(!flag.load(Ordering::SeqCst), "a cancelled net must not reveal");
    }

    #[test]
    fn join_ends_the_thread_within_the_bound_and_is_repeatable() {
        let (net, _flag) = net_with_flag(Duration::from_secs(30));
        let started = Instant::now();
        net.join_within(Duration::from_secs(2));
        assert!(started.elapsed() < Duration::from_secs(2));
        net.join_within(Duration::from_secs(2)); // already retired: a no-op
    }

    #[test]
    fn join_gives_up_at_the_bound_on_a_thread_that_will_not_end() {
        let (cancel, _rx) = mpsc::channel();
        let thread = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(600)));
        let net = SafetyNet { running: Mutex::new(Some(Running { cancel, thread })) };
        let started = Instant::now();
        net.join_within(Duration::from_millis(100));
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(100) && took < Duration::from_millis(500), "{took:?}");
    }

    #[test]
    fn an_unarmed_net_cancels_and_joins_without_effect() {
        let net = SafetyNet::default();
        net.cancel();
        net.join();
    }

    #[test]
    fn the_main_window_waits_for_ready_and_an_outcome_and_never_shows_during_an_install() {
        let gate = Gate::default();
        assert!(!gate.apply(|s| s.ready = true), "ready alone");
        assert!(!gate.apply(|s| s.installing = true), "installing");
        assert!(!gate.apply(|s| s.outcome = true), "an outcome while installing still waits");
        assert!(gate.apply(|s| s.installing = false), "install over: reveal");
        assert!(!gate.apply(|s| s.ready = true), "revealed once only");

        let gate = Gate::default();
        assert!(!gate.apply(|s| s.outcome = true), "outcome alone");
        assert!(gate.apply(|s| s.ready = true), "ready after the outcome");
        assert_eq!(INSTALL_CEILING, Duration::from_secs(900));
    }
}
