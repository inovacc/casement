//! The shell's own life (`docs/designs/platform-architecture.md`, "The shell is the parent" and "Continuity", slice P2d):
//! the tray, what closing the window does, the one order of a quit, a start with no window, and the start with Windows.
//!
//! * **The tray.** One icon with a menu, Open Casement and Quit; a left click opens.
//! * **Closing the window hides it** (`[shell] close_hides`, on unless `casement.toml` says otherwise): the shell goes on
//!   supervising and the runtimes keep running. The first time on this installation the panel gets a note of the app
//!   saying so. With the setting off, closing the window is a quit.
//! * **A quit has one order**, whoever asks (the tray, a close with the setting off, the operating system): stop taking
//!   new work, drain the runtimes, close the page webviews, write what must be written, end. A second ask while the first
//!   is still draining ends the process at once; each runtime's job object ends its process with the shell's.
//! * **`--hidden`** starts with the window not shown, only the tray. It is what the start with Windows passes.
//! * **The start with Windows** is off until the person turns it on with `/startup on`. A development build never
//!   registers itself, so a run of this source does not change the machine's startup.
//!
//! Every decision is a function of plain values and is tested as one; the functions that touch Tauri are thin.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::Instant;

use serde::Serialize;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt as _;

use crate::identity::Kind;

/// The argument that starts the shell with its window not shown.
pub(crate) const HIDDEN_ARG: &str = "--hidden";
/// The tray's tooltip and the product's name in what a person reads here.
const NAME: &str = "Casement";
/// The tray icon's id and its two menu items.
const TRAY: &str = "casement";
const OPEN: &str = "open";
const QUIT: &str = "quit";
/// The event the panel hears when the window was hidden to the tray for the first time.
pub(crate) const TRAY_NOTICE_EVENT: &str = "shell-tray-notice";
/// The key in `settings.json` that remembers the notice was given on this installation.
const TRAY_NOTICE_KEY: &str = "tray_notice_shown";
/// The main window's label and the prefix of every page webview's label (`tabs.rs`).
pub(crate) const MAIN: &str = "main";
const PAGE_PREFIX: &str = "page-";
/// What a number not taken yet reads as.
const NOT_YET: u64 = u64::MAX;

/// The `[shell]` table of `casement.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShellSettings {
    /// Closing the window hides it to the tray; off, closing the window is a quit.
    pub close_hides: bool,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self { close_hides: true }
    }
}

/// What closing the main window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseAct {
    Hide,
    Quit,
}

/// The close decision: a function of the setting alone.
pub(crate) fn on_close(settings: ShellSettings) -> CloseAct {
    if settings.close_hides {
        CloseAct::Hide
    } else {
        CloseAct::Quit
    }
}

/// Whether the arguments of a start ask for no window.
pub(crate) fn starts_hidden<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == HIDDEN_ARG)
}

/// The argument that opens an application when the shell starts or is started again: `casement --open <app id>`.
pub(crate) const OPEN_ARG: &str = "--open";

/// The application `--open` names, when the arguments name one.
pub(crate) fn opens<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    valued(args, OPEN_ARG)
}

/// `--mail-import <file>`: the mailbox file `/mail import` reads, given on the command line (a first or a second start).
pub(crate) const MAIL_IMPORT_ARG: &str = "--mail-import";

/// The file `--mail-import` names, when the arguments name one.
pub(crate) fn mail_imports<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    valued(args, MAIL_IMPORT_ARG)
}

/// The value of `flag`, given as `flag value` or `flag=value`; an empty value is none.
pub(crate) fn valued<I, S>(args: I, flag: &str) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut args = args.into_iter();
    let joined = format!("{flag}=");
    while let Some(arg) = args.next() {
        if arg.as_ref() == flag {
            return args.next().map(|v| v.as_ref().to_owned()).filter(|v| !v.is_empty());
        }
        if let Some(v) = arg.as_ref().strip_prefix(joined.as_str()) {
            return Some(v.to_owned()).filter(|v| !v.is_empty());
        }
    }
    None
}

/// What an ask to quit gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// The first ask: run the order.
    Run,
    /// The order is already running: end at once.
    Force,
}

const IDLE: u8 = 0;
const RUNNING: u8 = 1;

/// Whether a quit is under way.
#[derive(Default)]
pub(crate) struct Quitting(AtomicU8);

impl Quitting {
    /// The first ask runs the order; every later one forces the end.
    pub(crate) fn ask(&self) -> Ask {
        match self.0.compare_exchange(IDLE, RUNNING, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => Ask::Run,
            Err(_) => Ask::Force,
        }
    }

    pub(crate) fn under_way(&self) -> bool {
        self.0.load(Ordering::SeqCst) != IDLE
    }
}

/// The steps of a quit, in the order `quit_in_order` calls them.
pub(crate) trait QuitSteps {
    fn stop_new_work(&mut self);
    fn drain_runtimes(&mut self);
    fn close_pages(&mut self);
    fn write(&mut self);
    fn end(&mut self);
}

/// The one order of a quit.
pub(crate) fn quit_in_order(steps: &mut dyn QuitSteps) {
    steps.stop_new_work();
    steps.drain_runtimes();
    steps.close_pages();
    steps.write();
    steps.end();
}

/// The start with Windows, as the commands see it.
pub(crate) trait Startup {
    fn is_on(&self) -> Result<bool, String>;
    fn turn(&self, on: bool) -> Result<(), String>;
}

const STARTUP_USAGE: &str = "Usage: /startup [on|off|status]";

/// Message M-3 (`docs/designs/stored-identity.md`, R-6): what a Development build answers to `/startup on`.
const STARTUP_REFUSED: &str = "Start with Windows belongs to the released Casement. This is a development build, so it was not registered.";

/// `/startup`: says or changes whether the shell starts with Windows. A Development build never turns it on, whatever its
/// compile profile: the entry is one registry value shared by both kinds of build.
pub(crate) fn startup_command(args: &str, startup: &dyn Startup, kind: Kind) -> String {
    match args.trim() {
        "" | "status" => match startup.is_on() {
            Ok(true) => format!("{NAME} starts with Windows, with no window: only its icon in the tray."),
            Ok(false) => format!("{NAME} does not start with Windows. To turn it on: /startup on"),
            Err(e) => format!("Whether {NAME} starts with Windows could not be read: {e}"),
        },
        "on" if kind == Kind::Development => STARTUP_REFUSED.to_owned(),
        "on" => match startup.turn(true) {
            Ok(()) => format!("{NAME} will start with Windows, with no window: only its icon in the tray."),
            Err(e) => format!("The start with Windows could not be turned on: {e}. Nothing changed."),
        },
        "off" => match startup.turn(false) {
            Ok(()) => format!("{NAME} no longer starts with Windows."),
            Err(e) => format!("The start with Windows could not be turned off: {e}. Nothing changed."),
        },
        _ => STARTUP_USAGE.to_owned(),
    }
}

/// The managed state of the shell's life.
pub(crate) struct Shell {
    settings: ShellSettings,
    /// True from a `--hidden` start until the window is first opened.
    hidden: AtomicBool,
    quitting: Quitting,
    started: Instant,
    /// Milliseconds from the start to the first time the window was shown; `NOT_YET` until then.
    window_ms: AtomicU64,
}

impl Shell {
    pub(crate) fn new(settings: ShellSettings, hidden: bool, started: Instant) -> Self {
        Self { settings, hidden: AtomicBool::new(hidden), quitting: Quitting::default(), started, window_ms: AtomicU64::new(NOT_YET) }
    }

    /// Whether the window must stay not shown: a `--hidden` start nobody opened yet.
    pub(crate) fn stays_hidden(&self) -> bool {
        self.hidden.load(Ordering::SeqCst)
    }

    /// The window is shown now: the first time is kept as this run's time to a window.
    pub(crate) fn shown(&self) {
        self.hidden.store(false, Ordering::SeqCst);
        let ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(NOT_YET - 1);
        let _ = self.window_ms.compare_exchange(NOT_YET, ms, Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Whether a quit is under way: a new turn is then refused.
    pub(crate) fn quitting(&self) -> bool {
        self.quitting.under_way()
    }

    fn window_ms(&self) -> Option<u64> {
        Some(self.window_ms.load(Ordering::SeqCst)).filter(|ms| *ms != NOT_YET)
    }
}

/// Shows the main window, takes it out of the taskbar's minimized state and gives it the focus. The window is looked up
/// as a window, not a webview window: it holds several webviews (`splash.rs`, `reveal_main_window`).
pub(crate) fn open_window(app: &AppHandle) {
    let Some(main) = app.get_window(MAIN) else { return };
    let _ = main.show();
    let _ = main.unminimize();
    let _ = main.set_focus();
    if let Some(shell) = app.try_state::<Shell>() {
        shell.shown();
    }
}

/// What `/window` was asked: only `show` exists (and is what an empty argument means). Anything else is refused with the usage.
fn window_asks_show(args: &str) -> Result<(), String> {
    match args.trim() {
        "" | "show" => Ok(()),
        other => Err(format!("\"{other}\" is not something /window does. Usage: /window show")),
    }
}

/// `/window show`: restores the main window from the taskbar and brings it to the front, then says what the window answers.
/// A session that needs the pages drawn (a hidden page draws no list) asks for this instead of a desktop hand
/// (`docs/BUGS.md`, B-no-command-restores-the-window).
#[tauri::command]
pub(crate) fn window_run(args: String, app: AppHandle) -> Result<String, String> {
    window_asks_show(&args)?;
    open_window(&app);
    let main = app.get_window(MAIN).ok_or("The main window is missing.")?;
    let minimized = main.is_minimized().map_err(|e| e.to_string())?;
    let visible = main.is_visible().map_err(|e| e.to_string())?;
    if minimized || !visible {
        return Err(format!("The window was asked to show and answers minimized={minimized}, visible={visible}."));
    }
    Ok("The window is shown and no longer minimized.".to_owned())
}

/// The last unread total the tray and the taskbar were told, or `NOT_YET`: kept here rather than with the icon, so a total that arrives
/// before the tray is made is the one the tray starts with (the reference shell `tray.rs:36-39`, `LAST_TOTAL`).
static SHOWN_UNREAD: AtomicU64 = AtomicU64::new(NOT_YET);

/// Whether `total` differs from the last one shown (`last`, as [`SHOWN_UNREAD`] holds it): only a change is drawn again.
fn unread_is_new(last: u64, total: u32) -> bool {
    last != u64::from(total)
}

/// The unread total, in the tray's tooltip and as the taskbar button's overlay disc (docs/BACKLOG.md B-110, slice 5; the reference shell
/// `tray.rs:115-127` and `notify.rs:866-883`). Called with every change of the tabs; a total already shown is not drawn again.
pub(crate) fn show_unread(app: &AppHandle, total: u32) {
    let last = SHOWN_UNREAD.swap(u64::from(total), Ordering::SeqCst);
    if !unread_is_new(last, total) {
        return;
    }
    if let Some(tray) = app.tray_by_id(TRAY) {
        if let Err(e) = tray.set_tooltip(Some(crate::unread::tooltip(total))) {
            eprintln!("shell: the tray's unread total was not shown: {e}");
        }
    }
    #[cfg(windows)]
    if let Some(window) = app.get_window(MAIN) {
        let icon = crate::badge::badge_rgba(total).map(|(rgba, w, h)| tauri::image::Image::new_owned(rgba, w, h));
        if let Err(e) = window.set_overlay_icon(icon) {
            eprintln!("shell: the taskbar's unread total was not shown: {e}");
        }
    }
}

/// The tray icon and its menu. A tray that cannot be made is an error of the start: without it a hidden window has no way back.
pub(crate) fn tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItemBuilder::with_id(OPEN, format!("Open {NAME}")).build(app)?;
    let quit = MenuItemBuilder::with_id(QUIT, "Quit").build(app)?;
    let menu = MenuBuilder::new(app).item(&open).item(&quit).build()?;
    let already = u32::try_from(SHOWN_UNREAD.load(Ordering::SeqCst)).unwrap_or(0);
    let mut builder = TrayIconBuilder::with_id(TRAY)
        .tooltip(crate::unread::tooltip(already))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => open_window(app),
            QUIT => quit_now(app, "the tray menu"),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                open_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// The main window was asked to close: hides it or quits, by the setting. The caller has already refused the close itself.
pub(crate) fn close_requested(app: &AppHandle) {
    let Some(shell) = app.try_state::<Shell>() else { return };
    match on_close(shell.settings) {
        CloseAct::Hide => {
            if let Some(main) = app.get_window(MAIN) {
                let _ = main.hide();
            }
            tray_notice_once(app);
        }
        CloseAct::Quit => quit_now(app, "the close of the main window"),
    }
}

/// The first time the window is hidden on this installation, the panel is told; it shows the note when the window comes back.
fn tray_notice_once(app: &AppHandle) {
    let Some(store) = app.try_state::<crate::theme::Store>() else { return };
    let Ok(mut settings) = store.0.lock() else { return };
    if settings.get_key(TRAY_NOTICE_KEY).and_then(serde_json::Value::as_bool) == Some(true) {
        return;
    }
    // A write that fails leaves the key as it was: the note is given again next time, which is the lesser harm.
    let _ = settings.set_key(TRAY_NOTICE_KEY, serde_json::Value::Bool(true));
    drop(settings);
    let _ = app.emit_to("lumi", TRAY_NOTICE_EVENT, ());
}

/// The steps of a quit against the running application.
struct AppSteps<'a>(&'a AppHandle);

impl QuitSteps for AppSteps<'_> {
    /// The site map's look is ended; a new turn is refused from the moment the quit was asked (`Shell::quitting`), and the
    /// supervisor starts nothing once its own shutdown began.
    fn stop_new_work(&mut self) {
        crate::map_command::stop_at_exit(self.0);
    }

    /// Every runtime is asked to drain, waited for within the drain wait, and its job object closed. Then the broker
    /// closes the domains' files: no runtime is left to ask for them.
    fn drain_runtimes(&mut self) {
        if let Some(supervisor) = self.0.try_state::<crate::supervisor::Supervisor>() {
            supervisor.shutdown();
        }
        if let Some(broker) = self.0.try_state::<std::sync::Arc<broker::Broker>>() {
            broker.close();
        }
    }

    /// The page webviews are closed so each browser profile is let go before the process ends.
    fn close_pages(&mut self) {
        for (label, webview) in self.0.webviews() {
            if label.starts_with(PAGE_PREFIX) {
                let _ = webview.close();
            }
        }
    }

    /// Nothing waits to be written: the history, the measurements, the start page's list and the settings are each
    /// written when they change.
    fn write(&mut self) {}

    fn end(&mut self) {
        self.0.exit(0);
    }
}

/// A quit, whoever asked. The first ask runs the order on its own thread, so the tray and the window answer meanwhile;
/// a second ask ends the process at once.
pub(crate) fn quit_now(app: &AppHandle, asked_by: &str) {
    // Every end says what asked for it, so a close nobody remembers can be traced (BUGS
    // `B-casement-closes-when-the-session-that-started-it-loses-its-shell`: four closes in one morning with no cause kept).
    eprintln!("quit: asked by {asked_by} at {}", chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let ask = app.try_state::<Shell>().map_or(Ask::Run, |shell| shell.quitting.ask());
    match ask {
        Ask::Force => std::process::exit(0),
        Ask::Run => {
            let handle = app.clone();
            let spawned = std::thread::Builder::new().name("quit".into()).spawn(move || quit_in_order(&mut AppSteps(&handle)));
            if spawned.is_err() {
                quit_in_order(&mut AppSteps(app));
            }
        }
    }
}

/// The start with Windows through the autostart plugin, which registers this executable with `--hidden`.
struct Registered<'a>(&'a AppHandle);

impl Startup for Registered<'_> {
    fn is_on(&self) -> Result<bool, String> {
        self.0.autolaunch().is_enabled().map_err(|e| e.to_string())
    }

    fn turn(&self, on: bool) -> Result<(), String> {
        let launch = self.0.autolaunch();
        if on { launch.enable() } else { launch.disable() }.map_err(|e| e.to_string())
    }
}

/// `/startup [on|off|status]`, from the panel. It runs no turn.
#[tauri::command]
pub(crate) fn startup_run(args: String, app: AppHandle) -> String {
    startup_command(&args, &Registered(&app), crate::identity::kind(&app.config().identifier))
}

/// This run's own numbers, for `/measure`.
#[derive(Serialize)]
pub(crate) struct RunNumbers {
    /// From the process's start to the first time its window was shown; none while it was never shown.
    window_ms: Option<u64>,
    /// The shell process's private memory now.
    shell_private_bytes: Option<u64>,
    /// Whether this run started with `--hidden` and its window was never opened.
    hidden: bool,
}

#[tauri::command]
pub(crate) fn shell_numbers(shell: tauri::State<'_, Shell>) -> RunNumbers {
    RunNumbers {
        window_ms: shell.window_ms(),
        shell_private_bytes: crate::supervisor::private_bytes_of(std::process::id()),
        hidden: shell.stays_hidden(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_takes_show_or_nothing_and_refuses_the_rest() {
        assert_eq!(super::window_asks_show(""), Ok(()));
        assert_eq!(super::window_asks_show("  show "), Ok(()));
        let refused = super::window_asks_show("hide").unwrap_err();
        assert!(refused.contains("\"hide\"") && refused.contains("/window show"), "{refused}");
        assert!(super::window_asks_show("show now").is_err());
    }

    use super::*;
    use std::cell::RefCell;

    #[test]
    fn only_a_changed_unread_total_is_drawn_again() {
        assert!(unread_is_new(NOT_YET, 0), "nothing was shown yet, so even 0 is drawn");
        assert!(unread_is_new(0, 1));
        assert!(!unread_is_new(5, 5));
        assert!(unread_is_new(5, 0));
        assert!(unread_is_new(u64::from(u32::MAX) - 1, u32::MAX));
        assert!(!unread_is_new(u64::from(u32::MAX), u32::MAX));
    }

    #[test]
    fn a_flag_takes_the_next_argument_or_its_joined_value_and_an_empty_one_is_none() {
        assert_eq!(opens(["--open", "linkedin"]), Some("linkedin".to_owned()));
        assert_eq!(opens(["x", "--open=jobs"]), Some("jobs".to_owned()));
        assert_eq!(opens(["--open"]), None);
        assert_eq!(opens(["--open="]), None);
        assert_eq!(
            mail_imports(["--open", "jobs", "--mail-import", r"F:\Takeout\all mail.mbox"]),
            Some(r"F:\Takeout\all mail.mbox".to_owned())
        );
        assert_eq!(mail_imports(["--mail-import=F:\\a.mbox"]), Some("F:\\a.mbox".to_owned()));
        assert_eq!(mail_imports(["--open", "jobs"]), None);
    }

    #[test]
    fn closing_the_window_hides_it_unless_the_setting_says_quit() {
        assert_eq!(on_close(ShellSettings::default()), CloseAct::Hide);
        assert_eq!(on_close(ShellSettings { close_hides: true }), CloseAct::Hide);
        assert_eq!(on_close(ShellSettings { close_hides: false }), CloseAct::Quit);
    }

    #[test]
    fn a_start_is_hidden_only_with_the_exact_argument() {
        assert!(starts_hidden(["--hidden"]));
        assert!(starts_hidden(["--other", "--hidden"]));
        assert!(!starts_hidden(Vec::<String>::new()));
        assert!(!starts_hidden(["--hidden=1", "hidden", "--Hidden"]));
    }

    #[derive(Default)]
    struct Steps(Vec<&'static str>);

    impl QuitSteps for Steps {
        fn stop_new_work(&mut self) {
            self.0.push("stop new work");
        }
        fn drain_runtimes(&mut self) {
            self.0.push("drain");
        }
        fn close_pages(&mut self) {
            self.0.push("close pages");
        }
        fn write(&mut self) {
            self.0.push("write");
        }
        fn end(&mut self) {
            self.0.push("end");
        }
    }

    #[test]
    fn a_quit_runs_its_steps_once_each_in_the_one_order() {
        let mut steps = Steps::default();
        quit_in_order(&mut steps);
        assert_eq!(steps.0, ["stop new work", "drain", "close pages", "write", "end"]);
    }

    #[test]
    fn the_first_ask_to_quit_runs_the_order_and_every_later_one_forces_the_end() {
        let quitting = Quitting::default();
        assert!(!quitting.under_way());
        assert_eq!(quitting.ask(), Ask::Run);
        assert!(quitting.under_way());
        assert_eq!(quitting.ask(), Ask::Force);
        assert_eq!(quitting.ask(), Ask::Force);
    }

    #[test]
    fn a_hidden_start_stays_hidden_until_the_window_is_shown_and_the_first_showing_is_the_time_kept() {
        let shell = Shell::new(ShellSettings::default(), true, Instant::now());
        assert!(shell.stays_hidden());
        assert_eq!(shell.window_ms(), None);
        shell.shown();
        assert!(!shell.stays_hidden());
        let first = shell.window_ms();
        assert!(first.is_some());
        std::thread::sleep(std::time::Duration::from_millis(5));
        shell.shown();
        assert_eq!(shell.window_ms(), first);
        assert!(!Shell::new(ShellSettings::default(), false, Instant::now()).stays_hidden());
    }

    /// A start with Windows that only remembers what it was asked.
    struct Fake {
        on: RefCell<bool>,
        asked: RefCell<Vec<bool>>,
        fails: bool,
    }

    impl Fake {
        fn new(on: bool) -> Self {
            Self { on: RefCell::new(on), asked: RefCell::new(Vec::new()), fails: false }
        }
    }

    impl Startup for Fake {
        fn is_on(&self) -> Result<bool, String> {
            if self.fails {
                Err("denied".into())
            } else {
                Ok(*self.on.borrow())
            }
        }
        fn turn(&self, on: bool) -> Result<(), String> {
            self.asked.borrow_mut().push(on);
            if self.fails {
                return Err("denied".into());
            }
            *self.on.borrow_mut() = on;
            Ok(())
        }
    }

    #[test]
    fn the_startup_command_says_the_state_and_changes_it_only_when_asked() {
        let startup = Fake::new(false);
        assert!(startup_command("", &startup, Kind::Permanent).contains("does not start with Windows"));
        assert!(startup_command("status", &startup, Kind::Permanent).contains("does not start with Windows"));
        assert!(startup.asked.borrow().is_empty());
        assert!(startup_command("on", &startup, Kind::Permanent).contains("will start with Windows"));
        assert!(startup_command(" status ", &startup, Kind::Permanent).contains("starts with Windows, with no window"));
        assert!(startup_command("off", &startup, Kind::Permanent).contains("no longer starts"));
        assert_eq!(*startup.asked.borrow(), [true, false]);
        assert_eq!(startup_command("maybe", &startup, Kind::Permanent), STARTUP_USAGE);
        assert_eq!(*startup.asked.borrow(), [true, false]);
    }

    #[test]
    fn a_development_build_never_turns_the_start_with_windows_on() {
        let startup = Fake::new(false);
        let answer = startup_command("on", &startup, Kind::Development);
        assert_eq!(answer, "Start with Windows belongs to the released Casement. This is a development build, so it was not registered.");
        assert!(startup.asked.borrow().is_empty());
        assert!(!*startup.on.borrow());
        // Status and off still work there.
        assert!(startup_command("status", &startup, Kind::Development).contains("does not start"));
        assert!(startup_command("off", &startup, Kind::Development).contains("no longer starts"));
        assert_eq!(*startup.asked.borrow(), [false]);
    }

    #[test]
    fn a_change_that_fails_says_so_and_that_nothing_changed() {
        let startup = Fake { on: RefCell::new(false), asked: RefCell::new(Vec::new()), fails: true };
        assert!(startup_command("on", &startup, Kind::Permanent).contains("Nothing changed"));
        assert!(startup_command("off", &startup, Kind::Permanent).contains("Nothing changed"));
        assert!(startup_command("status", &startup, Kind::Permanent).contains("could not be read"));
    }
}
