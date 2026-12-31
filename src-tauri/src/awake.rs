//! A page that stays visible to itself while Casement works in it, with the window minimized or its tab behind another
//! (operator's rule of 2026-12-09; `docs/BUGS.md`, B-minimized-window-makes-pages-hidden).
//!
//! A hidden page gets no frame: Outlook draws no list and Teams opens no chat. The engine counts a page as shown while something
//! captures it, and its focus emulation does that. It is asked for while a line works in the page and given up after, so a page nobody
//! works in rests as before. While it is held the page also believes it has the focus.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use tauri::Webview;

/// How long a page is kept after one line of `/tab run`: the lines of one piece of work come seconds apart.
const AFTER_A_LINE: Duration = Duration::from_secs(60);

/// How many hold each page, by its label.
static HELD: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Mutex::default);

/// The page is visible to itself until this is dropped.
pub(crate) struct Awake(Webview);

/// Counts one more, or one less, on `label`; whether the engine has to be told.
fn count(held: &mut HashMap<String, u32>, label: &str, more: bool) -> bool {
    let n = held.entry(label.to_owned()).or_default();
    if more {
        *n = n.saturating_add(1);
        return *n == 1;
    }
    *n = n.saturating_sub(1);
    let last = *n == 0;
    if last {
        held.remove(label);
    }
    last
}

/// Whether work holds the page `label` now.
pub(crate) fn held(label: &str) -> bool {
    HELD.lock().unwrap_or_else(PoisonError::into_inner).contains_key(label)
}

fn turn(page: &Webview, on: bool) {
    // The lock is kept while the engine is asked, so that a release and a hold of the same moment reach it in this order.
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if count(&mut held, page.label(), on) {
        ask(page, on);
    }
}

pub(crate) fn hold(page: &Webview) -> Awake {
    turn(page, true);
    Awake(page.clone())
}

impl Drop for Awake {
    fn drop(&mut self) {
        turn(&self.0, false);
    }
}

/// Holds the page for this line and the ones that follow it soon.
pub(crate) fn for_a_while(page: &Webview) {
    let held = hold(page);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(AFTER_A_LINE).await;
        drop(held);
    });
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn ask(page: &Webview, on: bool) {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    let _ = page.with_webview(move |platform| {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else { return };
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _json| {
            if let Err(e) = result {
                eprintln!("awake: the engine refused {on}: {e}");
            }
            Ok(())
        }));
        let params = HSTRING::from(format!("{{\"enabled\":{on}}}"));
        // SAFETY: as above; the handler is the engine's to keep until it calls it once.
        if let Err(e) = unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from("Emulation.setFocusEmulationEnabled"), &params, &handler) }
        {
            eprintln!("awake: the engine could not be asked: {e}");
        }
    });
}

#[cfg(not(windows))]
fn ask(_page: &Webview, _on: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_is_told_by_the_first_hold_and_the_last_release_of_each_page() {
        let mut held = HashMap::new();
        assert!(count(&mut held, "a", true) && !count(&mut held, "a", true) && count(&mut held, "b", true));
        assert!(!count(&mut held, "a", false) && count(&mut held, "a", false));
        assert_eq!(held.len(), 1);
        assert!(count(&mut held, "a", true), "held again after it was given up");
    }
}
