//! Tabs nobody uses rest (operator, 2026-12-30: "quiero que esta app sepa que pestañas estan abiertas, y que dependiendo del uso las
//! suspenda o cierre"; BACKLOG B-156). A tab unused for a while is put to sleep: the engine stops its timers and lets Windows take its
//! memory, and it goes on where it was when it is used. One asleep for long is put away: its page is closed and the tab stays in
//! the strip, to load the same address again when it is used. No tab leaves the strip by itself.
//!
//! What is decided is here ([`decide`]); the tabs and their pages are in `tabs.rs`.

use std::collections::HashMap;
use std::sync::{mpsc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tauri::{Url, Webview};

use crate::apps::{App, Unread};

/// How often the tabs are looked at.
pub(crate) const EVERY: Duration = Duration::from_secs(30);
/// The minutes unused after which a tab sleeps, and after which a sleeping one is put away, until the person says others.
pub(crate) const USUAL: (u64, u64) = (20, 240);
/// The longest time taken: a week.
const MOST: u64 = 7 * 24 * 60;

/// Applications with no unread count that still tell the person of something new by themselves.
const TELLS: [&str; 2] = ["google-calendar", "outlook-calendar"];

pub(crate) const USAGE: &str =
    "Use /tab rest, /tab rest on|off, or /tab rest <minutes until a tab sleeps> [<minutes until its page is closed>].";

/// When a script last ran in each page, by its label: work that holds a page and never asks for it again still counts as use.
static TOUCHED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);

/// A script runs in the page `label` now.
pub(crate) fn touch(label: &str) {
    TOUCHED.lock().unwrap_or_else(PoisonError::into_inner).insert(label.to_owned(), Instant::now());
}

/// When a script last ran in the page `label`, or `other` when that is later.
pub(crate) fn last_use(label: &str, other: Instant) -> Instant {
    TOUCHED.lock().unwrap_or_else(PoisonError::into_inner).get(label).map_or(other, |at| other.max(*at))
}

/// The page `label` was closed.
pub(crate) fn forget(label: &str) {
    TOUCHED.lock().unwrap_or_else(PoisonError::into_inner).remove(label);
}

/// What is known of a tab when it is looked at.
#[derive(Clone, Copy, Default)]
pub(crate) struct Facts {
    pub(crate) active: bool,
    /// A job, a line of `/tab run` or a camera or microphone permission holds it.
    pub(crate) held: bool,
    /// Its page tells the person of messages, mail or appointments, which it cannot do asleep.
    pub(crate) tells: bool,
    pub(crate) asleep: bool,
    /// Its address loads the same page again and nothing was typed in it.
    pub(crate) comes_back: bool,
    pub(crate) unused: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Keep,
    Sleep,
    PutAway,
}

/// What is done with a tab, `limits` in minutes.
pub(crate) fn decide(tab: Facts, limits: (u64, u64)) -> Act {
    let past = |minutes: u64| tab.unused >= Duration::from_secs(minutes.saturating_mul(60));
    if tab.active || tab.held || tab.tells {
        Act::Keep
    } else if !tab.asleep {
        if past(limits.0) {
            Act::Sleep
        } else {
            Act::Keep
        }
    } else if tab.comes_back && past(limits.1) {
        Act::PutAway
    } else {
        Act::Keep
    }
}

/// Whether an application tells of something new by itself, so its page is never put to sleep.
pub(crate) fn tells(app: &App) -> bool {
    app.category == "messaging" || app.unread() != Unread::None || TELLS.contains(&app.id)
}

/// Whether the page at `url` is there again when its address is loaded: a conversation the site keeps nowhere is not.
pub(crate) fn loads_again(url: &Url) -> bool {
    let address = url.as_str().to_lowercase();
    matches!(url.scheme(), "http" | "https") && !["temporary", "incognito"].iter().any(|word| address.contains(word))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Show,
    On,
    Off,
    Limits(u64, u64),
}

/// The words after `/tab rest`. With one number, the page is closed at the usual time, or at the sleep's when that is later.
pub(crate) fn parse(words: &str) -> Result<Asked, String> {
    let words: Vec<&str> = words.split_whitespace().collect();
    let minutes = |w: &str| w.parse::<u64>().ok().filter(|m| (1..=MOST).contains(m)).ok_or_else(|| USAGE.to_owned());
    match words[..] {
        [] => Ok(Asked::Show),
        ["on"] => Ok(Asked::On),
        ["off"] => Ok(Asked::Off),
        [sleep] => minutes(sleep).map(|s| Asked::Limits(s, USUAL.1.max(s))),
        [sleep, away] => {
            let (sleep, away) = (minutes(sleep)?, minutes(away)?);
            if away < sleep {
                return Err(format!("A page is closed after it slept: the second number cannot be smaller. {USAGE}"));
            }
            Ok(Asked::Limits(sleep, away))
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// The settings in words.
pub(crate) fn told(limits: Option<(u64, u64)>) -> String {
    match limits {
        None => "Unused tabs do not rest. /tab rest on turns it on.".to_owned(),
        Some((sleep, away)) => format!(
            "A tab unused for {sleep} min sleeps, and after {away} min its page is closed; the tab stays and loads again when it is used. \
             Never: the active tab, messages, mail and calendar, a tab with sound, a job, a download or a camera or microphone permission. \
             A page with something typed in it sleeps and is not closed. /tab list says how each one is."
        ),
    }
}

/// Whether anything is typed or chosen in the page's own fields. A field that came filled counts too: its page is then kept.
/// The first option of a drop-down is chosen without the page having said so, so it counts only in a list that shows several.
pub(crate) const TYPED: &str = r#"[...document.querySelectorAll("textarea, input, select, [contenteditable]")].some((e) => {
    if (e.isContentEditable) return e.textContent.trim() !== "";
    if (e.matches("select")) return [...e.options].some((o) => o.selected !== o.defaultSelected && (o.index > 0 || e.multiple || e.size > 1));
    if (e.matches("input[type=checkbox], input[type=radio]")) return e.checked !== e.defaultChecked;
    return !e.matches("input[type=hidden], input[type=button], input[type=submit], input[type=reset], input[type=image], input[type=range], input[type=color]") && e.value !== "";
})"#;

/// Whether a video or a sound of the page plays and is not muted. The engine's own word ([`plays`]) is about the sound that comes out: it is "no" in a
/// silent stretch, and always on a computer with no sound device (a clean machine, 2026-12-31: a video was put to sleep while it played).
pub(crate) const ALOUD: &str =
    r#"[...document.querySelectorAll("video, audio")].some((m) => !m.paused && !m.ended && !m.muted && m.volume > 0)"#;

/// Whether the page plays a sound now. A page that does not say is taken as playing: it is left as it is.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn plays(page: &Webview) -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
    use windows::core::{Interface, BOOL};

    let (said, heard) = mpsc::channel();
    let asked = page.with_webview(move |platform| {
        let mut playing = BOOL(1);
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live; the engine writes the
        // one value before it returns.
        let read = unsafe {
            platform
                .controller()
                .CoreWebView2()
                .and_then(|core| core.cast::<ICoreWebView2_8>())
                .and_then(|core| core.IsDocumentPlayingAudio(&mut playing))
        };
        let _ = said.send(read.is_err() || playing.as_bool());
    });
    asked.is_err() || heard.recv_timeout(Duration::from_secs(5)).unwrap_or(true)
}

/// Puts the page to sleep. The engine refuses while the page is visible to it, so it is hidden first; it does the rest when it can.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn sleep(page: &Webview) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use webview2_com::TrySuspendCompletedHandler;
    use windows::core::{Interface, BOOL};

    let _ = page.hide();
    let label = page.label().to_owned();
    let _ = page.with_webview(move |platform| {
        let controller = platform.controller();
        // SAFETY: as in `plays`.
        let core = match unsafe { controller.CoreWebView2() }.and_then(|core| core.cast::<ICoreWebView2_3>()) {
            Ok(core) => core,
            Err(e) => return eprintln!("rest: {label} could not be put to sleep: {e}"),
        };
        let (done, page) = (label.clone(), core.clone());
        let handler = TrySuspendCompletedHandler::create(Box::new(move |result, asleep| {
            if result.is_err() || !asleep {
                eprintln!("rest: {done} did not go to sleep: {result:?}");
            }
            let mut visible = BOOL(0);
            // Used again before the engine had put it to sleep: it goes on.
            // SAFETY: the engine calls this on the interface thread, which owns both; it writes the one value before it returns.
            if unsafe { controller.IsVisible(&mut visible) }.is_ok() && visible.as_bool() {
                let _ = unsafe { page.Resume() };
            }
            Ok(())
        }));
        // SAFETY: as in `plays`; the handler is the engine's to keep until it calls it once.
        let asked = unsafe { core.TrySuspend(&handler) };
        if let Err(e) = asked {
            eprintln!("rest: {label} could not be put to sleep: {e}");
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn plays(_page: &Webview) -> bool {
    true
}

#[cfg(not(windows))]
pub(crate) fn sleep(_page: &Webview) {}

/// The page goes on: the engine wakes it when it is visible again.
pub(crate) fn wake(page: &Webview) {
    let _ = page.show();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unused(minutes: u64) -> Facts {
        Facts { unused: Duration::from_secs(minutes * 60), ..Facts::default() }
    }

    #[test]
    fn a_tab_sleeps_at_its_limit_and_not_before() {
        let short = Facts { unused: Duration::from_secs(20 * 60 - 1), ..Facts::default() };
        assert_eq!((decide(short, (20, 240)), decide(unused(20), (20, 240))), (Act::Keep, Act::Sleep));
        assert_eq!(decide(unused(9999), (20, 240)), Act::Sleep, "a page is never closed before it slept");
    }

    #[test]
    fn a_sleeping_page_is_closed_only_past_the_second_limit_and_when_it_comes_back_whole() {
        let asleep = |minutes, comes_back| Facts { asleep: true, comes_back, ..unused(minutes) };
        assert_eq!(decide(asleep(239, true), (20, 240)), Act::Keep);
        assert_eq!(decide(asleep(240, true), (20, 240)), Act::PutAway);
        assert_eq!(decide(asleep(9999, false), (20, 240)), Act::Keep);
    }

    #[test]
    fn a_tab_in_use_is_left_alone_however_long() {
        for kept in [Facts { active: true, ..unused(9999) }, Facts { held: true, ..unused(9999) }, Facts { tells: true, ..unused(9999) }] {
            assert_eq!(decide(kept, (20, 240)), Act::Keep);
            assert_eq!(decide(Facts { asleep: true, comes_back: true, ..kept }, (20, 240)), Act::Keep);
        }
        let tells = |id| tells(crate::apps::find(id).expect("an application"));
        assert!(tells("whatsapp") && tells("gmail") && tells("outlook") && tells("google-calendar") && !tells("youtube"));
    }

    #[test]
    fn a_page_its_address_does_not_bring_back_is_not_closed() {
        let at = |address| loads_again(&Url::parse(address).expect("an address"));
        assert!(at("https://chatgpt.com/c/abc") && at("http://localhost/"));
        assert!(!at("https://chatgpt.com/?temporary-chat=true") && !at("https://claude.ai/new?incognito") && !at("about:blank"));
    }

    #[test]
    fn the_command_takes_minutes_in_range_and_in_order() {
        assert_eq!(parse(""), Ok(Asked::Show));
        assert_eq!((parse(" on "), parse("off")), (Ok(Asked::On), Ok(Asked::Off)));
        assert_eq!((parse("5"), parse("300")), (Ok(Asked::Limits(5, 240)), Ok(Asked::Limits(300, 300))));
        assert_eq!((parse("1 1"), parse("1 10080")), (Ok(Asked::Limits(1, 1)), Ok(Asked::Limits(1, 10080))));
        for refused in ["0", "-1", "+", "1 10081", "10 5", "1 2 3", "soon", "99999999999999999999999"] {
            assert!(parse(refused).is_err(), "{refused}");
        }
    }
}
