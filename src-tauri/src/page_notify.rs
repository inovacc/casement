//! What a page's own notification needs from the engine (docs/BACKLOG.md B-110, slice 6), brought from the reference shell's
//! `crates/os/webview2/src/permissions.rs`: the Notifications permission saved in the profile for the application's own origin, so the page
//! reads `Notification.permission` as `granted` (`:6-9`, `:251-277`, `save_state`), and the engine's `NotificationReceived` (`:312-346`),
//! which hands the notification's title and body to Casement's own toast (`toast.rs`) and marks it handled so the engine shows none.
//!
//! **Why `Notification.permission` read `denied` in Casement (observed 2026-12-09 on `/tab run @whatsapp Notification.permission`).**
//! `watchers.rs` `decide` allows Notifications for an application whose `App.permissions` lists it, but only when a page ASKS
//! (`PermissionRequested`): `Notification.permission` is not an ask, it reads the profile's saved state, and a profile that once saved a
//! refusal for the origin keeps answering `denied` until something saves another state. Before B-110's third slice the handler refused
//! Notifications (and the engine saves a refusal of a request in the profile unless told not to), so every application's profile that
//! was opened then holds `deny` for its origin. the reference shell saves the state itself, `SetPermissionState` allow, for the service's origin at
//! the start and at each move of the top page to another of its own hosts (`permissions.rs:251-277`, `SourceChanged` `:279-296`), which
//! overrides a saved refusal; Casement did not. [`attach`] does the same. the reference shell's final cause of BUG-013 (a plugin whose script replaced
//! `window.Notification`, `docs/BUGS.md:156-188`) is absent here: Casement has no `tauri-plugin-notification` (`Cargo.toml`). Whether the
//! saved state is the whole cause, and not only the first, is not proven until `Notification.permission` is read `granted` in a build
//! with this file (docs/BUGS.md).
//!
//! What differs from the reference shell:
//! - the origin is the application's start host and the reference shell's `own_hosts` for it (`apps::own_hosts`, `watchers::own_origin`);
//! - the state is always allow for an application that lists Notifications: the reference shell's `Policy` (allow, deny, ask, kept per account in its
//!   settings, `permissions.rs:77`) has no counterpart here, as in `watchers.rs`;
//! - nothing is removed when the tab closes: the handlers die with the webview (the reference shell's `PagePermissions::drop` removes them, `:360-370`,
//!   because its owner outlives the webview).

use tauri::{AppHandle, Webview};

use crate::apps::{self, Permission};

/// Whether `app` is one whose page may show notifications: it lists them among its permissions and has a start host to own them.
pub(crate) fn wants_notifications(app: &apps::App) -> bool {
    app.kind == apps::Kind::Site
        && app.permissions.contains(&Permission::Notifications)
        && app.start.and_then(crate::watchers::start_host).is_some()
}

/// The toast for a notification page of tab `tab_id` showed, under the rules of `unread.rs`: none while the person looks at the tab, a
/// generic line for a locked tab. The title and body are used for the toast and kept nowhere. `key` is what tells the page its
/// notification was clicked.
pub(crate) fn announce(app: &AppHandle, tab_id: u32, (title, body, tag): (String, String, String), key: u64) {
    let front = crate::unread::window_in_front(app);
    let Some(note) = crate::tabs::page_noted(app, tab_id, front) else { return };
    if !crate::unread::shows_page_notification(note.attended) {
        return;
    }
    let text = crate::unread::page_toast(note.app_name, note.account_name.as_deref(), &title, &body, note.locked);
    // A locked tab's page tag is page content; its toasts share one tag.
    let tag = if note.locked || tag.is_empty() { "page" } else { tag.as_str() };
    crate::toast::show(app, tab_id, &text, tag, Some(key));
}

/// Registers, on `view`'s webview, the saved Notifications permission for the application's origin and the engine's notification event.
/// Queued to the webview's own thread. Only for an application that lists Notifications ([`wants_notifications`]).
#[cfg(windows)]
pub(crate) fn attach(app: &AppHandle, view: &Webview, tab_id: u32, def: &'static apps::App) {
    if !wants_notifications(def) {
        return;
    }
    let Some(start) = def.start else { return };
    let app = app.clone();
    let start = start.to_owned();
    let id = def.id;
    let _ = view.with_webview(move |platform| imp::attach(&app, &platform, tab_id, &start, id));
}

#[cfg(not(windows))]
pub(crate) fn attach(_app: &AppHandle, _view: &Webview, _tab_id: u32, _def: &'static apps::App) {}

/// Tells the page that showed notification `key` that the person clicked it, so it opens what it was about. Call on the UI thread.
#[cfg(windows)]
pub(crate) fn report_clicked(key: u64) {
    imp::report_clicked(key);
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::collections::{HashSet, VecDeque};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use tauri::webview::PlatformWebview;
    use tauri::AppHandle;
    use webview2_com::take_pwstr;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2Notification, ICoreWebView2Profile4, ICoreWebView2_13, ICoreWebView2_24,
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::{NotificationReceivedEventHandler, SetPermissionStateCompletedHandler, SourceChangedEventHandler};
    use windows::core::{Interface, HSTRING, PWSTR};

    /// How many shown notifications are kept for a click: the oldest goes first (the reference shell `permissions.rs:145`).
    const KEPT_FOR_A_CLICK: usize = 256;

    thread_local! {
        /// The notifications shown lately, by key, on the UI thread (they are WebView2 objects of that thread), so a click on the
        /// toast can be reported to the page that showed it (the reference shell `permissions.rs:147-150`).
        static SHOWN: RefCell<VecDeque<(u64, ICoreWebView2Notification)>> = const { RefCell::new(VecDeque::new()) };
    }

    static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

    /// the reference shell's `report_clicked` (`permissions.rs:157-169`).
    pub(super) fn report_clicked(key: u64) {
        let notification = SHOWN.with(|shown| {
            let mut shown = shown.borrow_mut();
            let at = shown.iter().position(|(k, _)| *k == key)?;
            shown.remove(at).map(|(_, n)| n)
        });
        let Some(notification) = notification else { return };
        // SAFETY: `notification` is a live interface of this (the UI) thread, kept since it was shown.
        if let Err(e) = unsafe { notification.ReportClicked() } {
            eprintln!("page notification: the click was not reported to the page: {e}");
        }
    }

    /// Keeps `notification` for a click under a new key and tells the page it was shown (its `show` event); the reference shell's `keep_shown`
    /// (`permissions.rs:171-183`).
    fn keep_shown(notification: &ICoreWebView2Notification) -> u64 {
        let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        SHOWN.with(|shown| {
            let mut shown = shown.borrow_mut();
            if shown.len() >= KEPT_FOR_A_CLICK {
                shown.pop_front();
            }
            shown.push_back((key, notification.clone()));
        });
        // SAFETY: `notification` is live for the call; WebView2 raises the page's `show` event.
        let _ = unsafe { notification.ReportShown() };
        key
    }

    /// One of the notification's strings; empty when it cannot be read.
    fn text(notification: &ICoreWebView2Notification, field: Field) -> String {
        let mut value = PWSTR::null();
        // SAFETY: `notification` is live; `&mut value` is an out-parameter that is a `CoTaskMemAlloc`ed string on success (copied and
        // freed once by `take_pwstr`) and left null on failure.
        let read = unsafe {
            match field {
                Field::Title => notification.Title(&mut value),
                Field::Body => notification.Body(&mut value),
                Field::Tag => notification.Tag(&mut value),
            }
        };
        if read.is_err() {
            return String::new();
        }
        take_pwstr(value)
    }

    #[derive(Clone, Copy)]
    enum Field {
        Title,
        Body,
        Tag,
    }

    /// The webview's top-level page address.
    fn top_url(webview: &ICoreWebView2) -> Option<String> {
        let mut source = PWSTR::null();
        // SAFETY: `webview` is live; `source` is a `CoTaskMemAlloc`ed string on success (copied and freed once by `take_pwstr`), left
        // null on failure.
        unsafe { webview.Source(&mut source) }.ok()?;
        Some(take_pwstr(source))
    }

    /// The webview's profile, at the version that sets a permission (the reference shell `profile_of`, `permissions.rs:395-415`).
    fn profile_of(core: &ICoreWebView2) -> Option<ICoreWebView2Profile4> {
        let v13 = core.cast::<ICoreWebView2_13>().ok()?;
        // SAFETY: `v13` is a live interface; `Profile` takes no pointer argument and returns an owned reference.
        let profile = unsafe { v13.Profile() }.ok()?;
        profile.cast::<ICoreWebView2Profile4>().ok()
    }

    /// The UI thread's half of [`super::attach`].
    pub(super) fn attach(app: &AppHandle, platform: &PlatformWebview, tab_id: u32, start: &str, app_id: &str) {
        let host = match crate::watchers::start_host(start) {
            Some(host) => host.to_owned(),
            None => return,
        };
        // The application's own domains: its start host and the reference shell's `own_hosts` (`apps::own_hosts`), as `watchers::decide` uses.
        let domains: Vec<String> =
            std::iter::once(host.clone()).chain(crate::apps::own_hosts(app_id).iter().map(|d| (*d).to_owned())).collect();
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else { return };
        if let Some(profile) = profile_of(&core) {
            let granted: Rc<RefCell<HashSet<String>>> = Rc::default();
            let own = domains.clone();
            // Saves Notifications as allowed for `url`'s origin when it is the application's own and was not saved yet this run: what a
            // refusal saved by an earlier build left in the profile is replaced (the reference shell `permissions.rs:251-277`).
            let grant: Rc<dyn Fn(&str)> = Rc::new(move |url: &str| {
                let own: Vec<&str> = own.iter().map(String::as_str).collect();
                let Some(origin) = crate::watchers::own_origin(url, &own) else { return };
                if !granted.borrow_mut().insert(origin.clone()) {
                    return;
                }
                let done = SetPermissionStateCompletedHandler::create(Box::new(move |result| {
                    if let Err(e) = result {
                        eprintln!("page notification: Notifications were not saved as allowed for {origin}: {e}");
                    }
                    Ok(())
                }));
                // SAFETY: `profile` is live; the origin is an `HSTRING` that outlives the call, which copies it; WebView2 keeps its own
                // reference to `done`.
                let called = unsafe {
                    profile.SetPermissionState(
                        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
                        &HSTRING::from(origin_of(url).as_str()),
                        COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                        &done,
                    )
                };
                if let Err(e) = called {
                    eprintln!("page notification: the profile refused Notifications for the application's origin: {e}");
                }
            });
            grant(start);
            let on_move = Rc::clone(&grant);
            let source_handler = SourceChangedEventHandler::create(Box::new(move |sender, _args| {
                if let Some(url) = sender.as_ref().and_then(top_url) {
                    on_move(&url);
                }
                Ok(())
            }));
            let mut source_token = 0_i64;
            // SAFETY: `core` is a live interface. WebView2 takes its own reference to the handler, so the closure and what it owns live
            // until the webview is destroyed. `&mut source_token` is a valid out-parameter.
            if let Err(e) = unsafe { core.add_SourceChanged(&source_handler, &mut source_token) } {
                eprintln!("page notification: the top page's moves are not followed: {e}");
            }
        } else {
            eprintln!("page notification: this runtime has no profile interface that saves a permission");
        }
        let Ok(v24) = core.cast::<ICoreWebView2_24>() else {
            // An older runtime: the page's notifications stay the engine's own.
            return;
        };
        let reporting = app.clone();
        let handler = NotificationReceivedEventHandler::create(Box::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                // Handled first: Casement shows its own toast, or none; the engine's would bypass the lock and the person looking at the
                // tab, and one from another origin is not the application's (the reference shell `permissions.rs:316-325`).
                // SAFETY: `args` is live for the duration of the handler.
                let _ = unsafe { args.SetHandled(true) };
                let mut origin = PWSTR::null();
                // SAFETY: `args` is live; on success `origin` is a `CoTaskMemAlloc`ed string, copied and freed once by `take_pwstr`; on
                // failure it is left null.
                let own = unsafe { args.SenderOrigin(&mut origin) }.is_ok()
                    && crate::watchers::own_origin(
                        &format!("{}/", take_pwstr(origin)),
                        &domains.iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                    .is_some();
                if !own {
                    return Ok(());
                }
                // SAFETY: `args` is live; `Notification` takes no pointer argument and returns an owned reference.
                if let Ok(notification) = unsafe { args.Notification() } {
                    let words = (text(&notification, Field::Title), text(&notification, Field::Body), text(&notification, Field::Tag));
                    super::announce(&reporting, tab_id, words, keep_shown(&notification));
                }
            }
            Ok(())
        }));
        let mut token = 0_i64;
        // SAFETY: as for `add_SourceChanged` above.
        if let Err(e) = unsafe { v24.add_NotificationReceived(&handler, &mut token) } {
            eprintln!("page notification: the page's notifications are not received: {e}");
        }
    }

    /// `scheme://host[:port]` of `url` (an https address of the application, already checked by `own_origin`).
    fn origin_of(url: &str) -> String {
        match url.split_once("://") {
            Some((scheme, rest)) => format!("{scheme}://{}", rest.split(['/', '?', '#']).next().unwrap_or(rest)),
            None => url.to_owned(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::origin_of;

        #[test]
        fn the_origin_is_the_scheme_and_the_authority_and_nothing_after() {
            assert_eq!(origin_of("https://web.whatsapp.com/path?q=1#f"), "https://web.whatsapp.com");
            assert_eq!(origin_of("https://web.whatsapp.com"), "https://web.whatsapp.com");
            assert_eq!(origin_of("https://h:8443/x"), "https://h:8443");
            assert_eq!(origin_of("no scheme"), "no scheme");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_site_that_lists_notifications_and_has_a_start_host_wants_them() {
        let wants: Vec<&str> = apps::APPS.iter().filter(|a| wants_notifications(a)).map(|a| a.id).collect();
        assert!(wants.contains(&"whatsapp") && wants.contains(&"slack") && wants.contains(&"gmail"));
        for id in ["browser", "b3-investidor", "status-invest", "indeed", "bb"] {
            assert!(!wants.contains(&id), "{id}");
        }
        for app in apps::APPS {
            assert_eq!(
                wants_notifications(app),
                app.kind == apps::Kind::Site && app.permissions.contains(&Permission::Notifications),
                "{}",
                app.id
            );
        }
    }

    #[test]
    fn the_saved_origin_is_the_application_s_own_and_never_another_host() {
        use crate::watchers::own_origin;
        let own = ["web.whatsapp.com"];
        assert_eq!(own_origin("https://web.whatsapp.com/", &own).as_deref(), Some("https://web.whatsapp.com"));
        assert_eq!(own_origin("https://evil.example/", &own), None);
        assert_eq!(own_origin("https://notweb.whatsapp.com/", &own), None);
        assert_eq!(own_origin("http://web.whatsapp.com/", &own), None);
    }
}
