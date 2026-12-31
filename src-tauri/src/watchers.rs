//! The permission watchers in the page webview (PROPOSED, `spec/26` section 27.4, Q-26.50, decision H-168).
//!
//! The library's `core/web/page/src/watchers.ts` is compiled with `src/watchers-boot.ts` by `pnpm build:watchers` into
//! `watchers-dist/watchers.js` (not committed, H-163) and embedded here. [`script`] is the document-start script of the page webview: it
//! runs in every frame BEFORE the page's own scripts (`initialization_script_for_all_frames`), installs one watcher per kind of request,
//! and each watcher refuses the request and reports `{kind, origin, at}`.
//!
//! How a report leaves a remote page. The page webview carries remote content and has no IPC (its address is not one the app's
//! capabilities name), so the reporter posts `{kind, origin, at}` with `navigator.sendBeacon` (a `fetch` in no-cors mode when the beacon
//! is refused) to a custom URI scheme of the app, `lumi-watch` (`http://lumi-watch.localhost/report` on Windows). The handler below answers
//! 204, takes the request only from a webview that carries a page, checks that the kind is one of the seven and that the origin is only an
//! origin, rate-limits, and writes one `Permission` measurement with the outcome `Hit` (caught). The page can forge a report, which only
//! raises its own count; it can read none. A page whose Content-Security-Policy forbids the beacon and the fetch (`connect-src`) loses
//! the report, not the refusal. Not run: this is written and not driven.
//!
//! The webviews that carry a page are the ones labelled `page-<number of the tab>`.
//!
//! The `uncaught` outcome (a request the watchers missed, seen by the browser layer, 27.4): [`browser_layer`] is the page webviews'
//! permission handler (`on_permission_request`, WebView2's `PermissionRequested` event on Windows). A request reaches it only when no
//! watcher refused it first, so each one is written as `Uncaught` with its kind and the page's origin, and refused: the host's policy
//! for a page is to refuse every permission, except the kinds its application lists (`apps::App::permissions`, from the reference shell's manifests)
//! asked by the application's own top page (`decide`, B-110 slice 3). Without this handler WebView2 shows its own prompt, and the runtime grants a clipboard read
//! without one. A permission the person already granted or refused in the webview's profile is answered by the profile and never reaches
//! the handler. A new window is not a permission and is not seen here.

use crate::apps::Permission;
use crate::measure;
use lumi::measure::{ActKind, Outcome};
use serde::Deserialize;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use tauri::http::{Request, Response};
use tauri::webview::{PermissionKind, PermissionResponse};
use tauri::{AppHandle, Manager, UriSchemeContext, Webview, Wry};

/// The custom scheme the reporter posts to.
pub const SCHEME: &str = "lumi-watch";

/// The compiled watchers, wrapped in a function so no name of theirs is a global of the page.
const BUILT: &str = include_str!("../watchers-dist/watchers.js");

/// The kinds a report may carry (`core/web/page/src/watchers.ts`, `WATCHER_KINDS`).
const KINDS: [&str; 7] = ["downloads", "camera", "microphone", "position", "notifications", "clipboard", "window"];

/// A report is a few dozen bytes; anything bigger is not one.
const MAX_BODY: usize = 512;
/// At most this many reports are written in one second.
const MAX_PER_SECOND: u32 = 30;

/// The document-start script of the page webview.
pub fn script() -> String {
    format!("(function () {{\n{}\n}})();", BUILT)
}

#[derive(Deserialize)]
struct Report {
    kind: String,
    origin: String,
}

/// What a report is worth: its kind and its origin (none for an opaque origin), when it came from the page webview and is one of the
/// seven kinds. Nothing else of it is kept.
fn accept(webview_label: &str, body: &[u8]) -> Option<(String, Option<String>)> {
    if !carries_pages(webview_label) || body.len() > MAX_BODY {
        return None;
    }
    let report: Report = serde_json::from_slice(body).ok()?;
    if !KINDS.contains(&report.kind.as_str()) {
        return None;
    }
    Some((report.kind, measure::origin(&report.origin)))
}

/// Whether a webview label is one that carries a page: `page-` and the number of its tab (`tabs.rs`).
fn carries_pages(label: &str) -> bool {
    label.strip_prefix("page-").is_some_and(|tab| tab.parse::<u32>().is_ok())
}

/// The kind a browser-layer request is recorded under: the watchers' word where a watcher exists for it, else the request's own name.
fn uncaught_kind(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::Microphone => "microphone",
        PermissionKind::Camera => "camera",
        PermissionKind::Geolocation => "position",
        PermissionKind::Notifications => "notifications",
        PermissionKind::ClipboardRead => "clipboard",
        PermissionKind::AutomaticDownloads => "downloads",
        PermissionKind::DisplayCapture => "display-capture",
        PermissionKind::Midi => "midi",
        PermissionKind::Sensors => "sensors",
        PermissionKind::MediaKeySystemAccess => "media-key-system",
        PermissionKind::LocalFonts => "local-fonts",
        PermissionKind::WindowManagement => "window-management",
        PermissionKind::PointerLock => "pointer-lock",
        PermissionKind::FileSystemAccess => "file-system",
        PermissionKind::Autoplay => "autoplay",
        _ => "other",
    }
}

/// The measurement of one request the watchers missed.
fn uncaught(kind: PermissionKind, page_url: Option<&str>) -> lumi::measure::Measurement {
    let mut m = measure::act(ActKind::Permission, Outcome::Uncaught { kind: uncaught_kind(kind).to_owned() });
    m.origin = page_url.and_then(measure::origin);
    m.counts.insert("refused".to_owned(), 1);
    m
}

/// The answer to a permission request (`decide`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Allow,
    Deny,
}

/// The kind of permission WebView2 reports, as one of the six an application may be granted (`apps::Permission`), or `None` for every
/// other kind. The six are the reference shell's `DECLARABLE` (`crates/os/webview2/src/permissions.rs:49-60`); the rest are its `NEVER` list
/// (`:63-70`: geolocation, clipboard read, local fonts, sensors, MIDI, window management) and whatever WebView2 adds later (`word_of`
/// there answers "unknown"), all refused. `wry` maps `MULTIPLE_AUTOMATIC_DOWNLOADS` to `AutomaticDownloads` and `FILE_READ_WRITE` to
/// `FileSystemAccess` (`wry-0.57.3/src/webview2/mod.rs:586-590`).
pub(crate) fn permission_of(kind: PermissionKind) -> Option<Permission> {
    match kind {
        PermissionKind::Notifications => Some(Permission::Notifications),
        PermissionKind::Microphone => Some(Permission::Microphone),
        PermissionKind::Camera => Some(Permission::Camera),
        PermissionKind::AutomaticDownloads => Some(Permission::Downloads),
        PermissionKind::FileSystemAccess => Some(Permission::Files),
        PermissionKind::Autoplay => Some(Permission::Autoplay),
        _ => None,
    }
}

/// Whether `host` is `domain` or a name under it (`a.slack.com` under `slack.com`; never `notslack.com`): the reference shell's `leaving::under`
/// (`src-tauri/src/leaving.rs:28-35`), the rule its `is_own` uses (`host.rs:713`).
pub(crate) fn under(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

/// `https://host[:port]` of an https URL whose host is one of `own` or under one, lower-cased; `None` for anything else (another
/// scheme, a host that is not the application's, an address with credentials in it, no host). Ported from the reference shell's `own_origin`
/// (`crates/os/webview2/src/permissions.rs:558-568`) with its `is_own` closure being `own.iter().any(|d| under(host, d))`; the port is
/// part of the origin, so `https://h` and `https://h:8443` are two origins.
pub(crate) fn own_origin(url: &str, own: &[&str]) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest[..end].to_ascii_lowercase();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = authority.split(':').next().unwrap_or_default();
    own.iter().any(|domain| under(host, domain)).then(|| format!("https://{authority}"))
}

/// The host of an application's start address (`https://host[/...]`), the domain the application's own pages are under. the reference shell's
/// manifests name `own_hosts` (registrable domains, `services/README.md:31`); Casement has the start address only (see `decide`).
pub(crate) fn start_host(start: &str) -> Option<&str> {
    let rest = start.strip_prefix("https://")?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = authority.split(':').next().filter(|h| !h.is_empty())?;
    Some(host)
}

/// What a page may be granted: the application's manifest list, plus the microphone when the person switched the application's
/// microphone setting on (`preferences.rs`, `site_capability(.., "microphone")`).
///
/// How the two combine: the manifest GRANTS (the reference shell's default, `profiles.rs:182`, is allow for a service that has no decision of its own),
/// and the setting is an explicit grant on top for an application whose manifest lists no microphone (what the setting meant before
/// this slice, and still does). The setting cannot withdraw a manifest's microphone: it has no "off by choice" state (it reads `false`
/// when never set). the reference shell asks the person the first time (`Policy::Ask`, `permissions.rs:77`) and keeps per-account decisions; Casement
/// has no prompt yet, so a listed kind is simply allowed for the application's own top page.
pub(crate) fn granted(permissions: &[Permission], microphone_setting: bool) -> Vec<Permission> {
    let mut list = permissions.to_vec();
    if microphone_setting && !list.contains(&Permission::Microphone) {
        list.push(Permission::Microphone);
    }
    list
}

/// The policy on one request, ported from the reference shell's `verdict` and `decide_request` (`crates/os/webview2/src/permissions.rs:476-538`): a
/// request is allowed only when its kind is one the application may be granted (`granted`) AND it comes from the application's own top
/// page, that is, the request's origin is an own https origin and equals the top-level page's own origin. Anything else is denied: a
/// kind not listed, a foreign origin, a top page on a sign-in or another host, an iframe whose origin differs from the top page's,
/// a non-https page, an address with credentials. `own` are the domains the application's pages live under.
///
/// Deviations from the reference shell, each because Casement's handler sees less: (1) Tauri's `on_permission_request` hands over only the webview
/// and the kind, not the request's URI, so the caller passes the top page's address as `request_url` too; an iframe of the SAME origin
/// as the top page is indistinguishable from the page itself (as it is in the reference shell), but a cross-origin iframe is too, and the reference shell denies
/// it. The engine's own Permissions-Policy still keeps a cross-origin frame from asking for the camera or microphone unless the page
/// delegates it with `allow=`; that is not the reference shell's check and is not tested here. (2) `own` comes from the start address's host, not
/// from a manifest's `own_hosts`, which are wider (`slack.com` for `app.slack.com`, `teams.live.com` beside `teams.microsoft.com`):
/// a page on a host outside the start host's tree is denied here and allowed there. (3) the reference shell's sign-in hosts are never own for
/// permissions either (`is_own` is `own_hosts` only), and the `also` addresses of `apps::also` are sign-in hosts, so they are not
/// passed. (4) There is no `Ask`: the person is not prompted and nothing is logged per grant.
pub(crate) fn decide(granted: &[Permission], kind: Option<Permission>, request_url: &str, top_url: &str, own: &[&str]) -> Decision {
    let Some(kind) = kind else { return Decision::Deny };
    if !granted.contains(&kind) {
        return Decision::Deny;
    }
    let asking = own_origin(request_url, own);
    let top = own_origin(top_url, own);
    if asking.is_some() && asking == top {
        Decision::Allow
    } else {
        Decision::Deny
    }
}

/// The domains an application's pages are own under for a permission: the reference shell's `own_hosts` of its manifest (`apps::own_hosts`,
/// closing deviation (2) of `decide`: `teams.live.com`, `messenger.com`, `slack.com`), plus the application's start host, which
/// Casement's applications that the reference shell does not host (and the `www.` of a start address) still rely on. Never the sign-in hosts.
fn own_domains<'a>(app_id: &str, start_host: &'a str) -> Vec<&'a str> {
    let mut own = vec![start_host];
    own.extend(crate::apps::own_hosts(app_id).iter().copied());
    own
}

/// The answer for one request of the page webview `view`: its tab's application (a site), the person's microphone setting, the top
/// page's address. Unknown tab, a Browser tab, an unreadable address: denied ("what is not known to be allowed is not", the reference shell
/// `permissions.rs:474`).
fn answer(app: &AppHandle, view: &Webview<Wry>, kind: PermissionKind) -> Decision {
    let Some(app_id) = crate::tabs::app_for_page_label(app, view.label()) else { return Decision::Deny };
    // Several files from a page whose files were given a folder, in the Browser too (`/tab downloads to`).
    if kind == PermissionKind::AutomaticDownloads && crate::downloads::lets_several(view) {
        return Decision::Allow;
    }
    if app_id == "browser" {
        return browser_answer(app, view, kind);
    }
    let Some(site) = crate::apps::find(&app_id).filter(|site| site.kind == crate::apps::Kind::Site) else { return Decision::Deny };
    let Some(host) = site.start.and_then(start_host) else { return Decision::Deny };
    let Some(top) = view.url().ok().map(|url| url.to_string()) else { return Decision::Deny };
    let microphone = app
        .try_state::<crate::theme::Store>()
        .and_then(|store| store.0.lock().ok().map(|settings| settings.site_capability(site.id, "microphone")))
        .unwrap_or(false);
    decide(&granted(site.permissions, microphone), permission_of(kind), &top, &top, &own_domains(site.id, host))
}

/// The permission handler of a page webview: a request is allowed only by `decide` (the application's listed kinds, from its own top
/// page); every other request is recorded as uncaught and refused.
///
/// A limit, written so nobody reads more into it: allowing `Notifications` makes WebView2 report the permission as granted, and a
/// page can then create notifications, but Casement shows no toast of its own yet (a later slice: the reference shell's `NotificationReceived` handler,
/// `permissions.rs:312-346`, which hands the title and body to its own toast and marks the notification handled). the reference shell's BUG-013
/// (`docs/BUGS.md:156-188`) found that `Notification.permission` read `denied` on every page even with the grant; its final cause was
/// `tauri-plugin-notification`, whose script replaced `window.Notification` in every webview (fixed by removing the plugin). Casement's
/// `Cargo.toml` has no such plugin, so that cause is absent, but the reference shell also saved the permission in the profile for the origin before
/// any request (`SetPermissionState`, `permissions.rs:251-277`), which is NOT ported: here `Notification.permission` reads `default`
/// until the page asks, and `requestPermission()` is answered by this handler. Not run: this is written and not driven.
pub fn browser_layer(app: AppHandle) -> impl Fn(Webview<Wry>, PermissionKind) -> PermissionResponse + Send + Sync + 'static {
    move |view, kind| {
        if answer(&app, &view, kind) == Decision::Allow {
            return PermissionResponse::Allow;
        }
        if carries_pages(view.label()) && within_rate() {
            let url = view.url().ok().map(|u| u.to_string());
            measure::record(&app, uncaught(kind, url.as_deref()));
            if kind == PermissionKind::AutomaticDownloads {
                crate::downloads::refused(&app, &view);
            }
        }
        PermissionResponse::Deny
    }
}

fn within_rate() -> bool {
    static SECOND: AtomicI64 = AtomicI64::new(0);
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let now = measure::now_ms().div_euclid(1000);
    if SECOND.swap(now, Ordering::SeqCst) != now {
        COUNT.store(0, Ordering::SeqCst);
    }
    COUNT.fetch_add(1, Ordering::SeqCst) < MAX_PER_SECOND
}

/// The handler of the `lumi-watch` scheme.
pub fn handle(ctx: UriSchemeContext<'_, Wry>, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    if let Some((kind, origin)) = accept(ctx.webview_label(), request.body()) {
        if within_rate() {
            let mut m = measure::act(ActKind::Permission, Outcome::Hit);
            m.origin = origin;
            m.counts.insert(kind, 1);
            m.counts.insert("refused".to_owned(), 1);
            measure::record(ctx.app_handle(), m);
        }
    }
    Response::builder().status(204).header("access-control-allow-origin", "*").body(Vec::new()).unwrap_or_default()
}

/// The settings key under which the Browser keeps what the person allowed one host (`/tab allow`, `tabs::tab_allow`).
pub(crate) fn browser_grant_key(host: &str) -> String {
    format!("browser:{}", host.to_ascii_lowercase())
}

/// What the person allowed a host in the Browser: the camera or the microphone, and only those, by `/tab allow`.
fn browser_media(kind: PermissionKind) -> Option<&'static str> {
    match kind {
        PermissionKind::Camera => Some("camera"),
        PermissionKind::Microphone => Some("microphone"),
        _ => None,
    }
}

/// A Browser tab's request: allowed only for the camera or the microphone, from an https top page whose host the person allowed
/// that kind with `/tab allow`. Every other request of a Browser tab is refused, as before.
fn browser_answer(app: &AppHandle, view: &Webview<Wry>, kind: PermissionKind) -> Decision {
    let Some(word) = browser_media(kind) else { return Decision::Deny };
    let Some(url) = view.url().ok() else { return Decision::Deny };
    let Some(host) = url.host_str().filter(|_| url.scheme() == "https") else { return Decision::Deny };
    let allowed = app
        .try_state::<crate::theme::Store>()
        .and_then(|store| store.0.lock().ok().map(|settings| settings.site_capability(&browser_grant_key(host), word)))
        .unwrap_or(false);
    if allowed {
        Decision::Allow
    } else {
        Decision::Deny
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_from_the_page_keeps_its_kind_and_only_the_origin() {
        let body = br#"{"kind":"camera","origin":"https://page.example:8443/not/kept?x=1","at":1}"#;
        assert_eq!(accept("page-7", body), Some(("camera".to_owned(), Some("https://page.example:8443".to_owned()))));
    }

    #[test]
    fn a_report_from_another_webview_or_of_another_kind_or_too_long_is_dropped() {
        let ok = br#"{"kind":"window","origin":"https://page.example","at":1}"#;
        assert!(accept("page-7", ok).is_some());
        assert!(accept("lumi", ok).is_none());
        assert!(accept("page", ok).is_none() && accept("page-", ok).is_none() && accept("page-x", ok).is_none());
        assert!(accept("page-7", br#"{"kind":"files","origin":"https://page.example","at":1}"#).is_none());
        assert!(accept("page-7", b"not json").is_none());
        let long = format!(r#"{{"kind":"window","origin":"https://page.example/{}","at":1}}"#, "a".repeat(600));
        assert!(accept("page-7", long.as_bytes()).is_none());
    }

    #[test]
    fn a_report_from_the_removed_private_view_of_a_stress_run_is_dropped() {
        let ok = br#"{"kind":"camera","origin":"https://page.example","at":1}"#;
        assert!(accept("stress-20261119t225454z", ok).is_none());
        assert!(accept("stress-", ok).is_none());
        assert!(accept("stressed", ok).is_none());
    }

    #[test]
    fn a_request_the_watchers_missed_is_uncaught_with_its_kind_and_only_the_origin() {
        let m = uncaught(PermissionKind::Geolocation, Some("https://page.example/a/b?c=1"));
        assert_eq!(m.outcome, Outcome::Uncaught { kind: "position".to_owned() });
        assert_eq!(m.origin.as_deref(), Some("https://page.example"));
        assert_eq!(m.counts.get("refused"), Some(&1));
        assert!(m.validate().is_ok());
        assert_eq!(uncaught(PermissionKind::ClipboardRead, None).origin, None);
    }

    #[test]
    fn each_uncaught_kind_is_a_plain_word_and_the_six_with_a_watcher_use_its_name() {
        let all = [
            PermissionKind::Microphone,
            PermissionKind::Camera,
            PermissionKind::Geolocation,
            PermissionKind::Notifications,
            PermissionKind::ClipboardRead,
            PermissionKind::DisplayCapture,
            PermissionKind::Midi,
            PermissionKind::Sensors,
            PermissionKind::MediaKeySystemAccess,
            PermissionKind::LocalFonts,
            PermissionKind::WindowManagement,
            PermissionKind::PointerLock,
            PermissionKind::AutomaticDownloads,
            PermissionKind::FileSystemAccess,
            PermissionKind::Autoplay,
            PermissionKind::Other,
        ];
        for kind in all {
            assert!(uncaught(kind, None).validate().is_ok(), "{kind:?}");
        }
        let watched: Vec<_> =
            all.iter().take(5).map(|k| uncaught_kind(*k)).chain([uncaught_kind(PermissionKind::AutomaticDownloads)]).collect();
        for kind in watched {
            assert!(KINDS.contains(&kind), "{kind} is not a watcher's kind");
        }
    }

    const SIX: [Permission; 6] = [
        Permission::Notifications,
        Permission::Microphone,
        Permission::Camera,
        Permission::Downloads,
        Permission::Files,
        Permission::Autoplay,
    ];

    fn ask(granted: &[Permission], kind: Permission, request: &str, top: &str, own: &[&str]) -> Decision {
        decide(granted, Some(kind), request, top, own)
    }

    #[test]
    fn reference_shell_s_own_hosts_widen_what_is_own_and_the_sign_in_hosts_stay_outside() {
        let personal = "https://teams.live.com/v2/";
        let own = own_domains("teams", "teams.microsoft.com");
        assert_eq!(
            ask(&SIX, Permission::Microphone, personal, personal, &own),
            Decision::Allow,
            "Teams personal, which only its start host denied"
        );
        assert_eq!(ask(&SIX, Permission::Microphone, personal, personal, &["teams.microsoft.com"]), Decision::Deny, "the start host alone");
        let slack = own_domains("slack", "app.slack.com");
        assert_eq!(ask(&SIX, Permission::Camera, "https://acme.slack.com/", "https://acme.slack.com/", &slack), Decision::Allow);
        let messenger = own_domains("facebook", "www.facebook.com");
        assert_eq!(
            ask(&SIX, Permission::Camera, "https://www.messenger.com/t/1", "https://www.messenger.com/t/1", &messenger),
            Decision::Allow
        );
        let login = "https://login.microsoftonline.com/";
        assert_eq!(ask(&SIX, Permission::Camera, login, login, &own), Decision::Deny, "a sign-in page is granted nothing");
        let look = "https://evilteams.live.com/";
        assert_eq!(ask(&SIX, Permission::Camera, look, look, &own), Decision::Deny, "a look-alike host");
        let suffix = "https://teams.live.com.evil.example/";
        assert_eq!(ask(&SIX, Permission::Camera, suffix, suffix, &own), Decision::Deny);
        assert_eq!(
            ask(&SIX, Permission::Camera, personal, "https://login.live.com/", &own),
            Decision::Deny,
            "a top page on a sign-in host"
        );
        assert_eq!(ask(&SIX, Permission::Camera, "https://", "https://", &own), Decision::Deny, "an empty host");
        assert_eq!(
            own_domains("jira", "jira.example"),
            ["jira.example"],
            "an application the reference shell does not host keeps its start host"
        );
    }

    #[test]
    fn the_application_s_own_page_is_allowed_a_kind_it_lists() {
        let own = ["web.whatsapp.com"];
        let page = "https://web.whatsapp.com/";
        for kind in SIX {
            assert_eq!(ask(&SIX, kind, page, page, &own), Decision::Allow, "{kind:?}");
        }
        assert_eq!(
            ask(&SIX, Permission::Camera, "https://web.whatsapp.com/a/b?c=1#d", "https://web.whatsapp.com/other", &own),
            Decision::Allow,
            "paths do not matter, origins do"
        );
        assert_eq!(
            ask(&SIX, Permission::Camera, "https://Web.WhatsApp.com:443/", "https://web.whatsapp.com:443/x", &own),
            Decision::Allow,
            "case is folded"
        );
    }

    #[test]
    fn a_kind_the_application_does_not_list_is_denied_even_from_its_own_page() {
        let own = ["discord.com"];
        let page = "https://discord.com/app";
        assert_eq!(ask(&[Permission::Notifications], Permission::Microphone, page, page, &own), Decision::Deny);
        assert_eq!(ask(&[], Permission::Notifications, page, page, &own), Decision::Deny, "an application with no list");
        assert_eq!(decide(&SIX, None, page, page, &own), Decision::Deny, "a kind that is none of the six (geolocation, clipboard...)");
        assert_eq!(ask(&[Permission::Camera], Permission::Camera, page, page, &own), Decision::Allow);
    }

    #[test]
    fn a_foreign_origin_or_a_foreign_top_page_is_denied() {
        let own = ["app.slack.com"];
        let page = "https://app.slack.com/client";
        assert_eq!(
            ask(&SIX, Permission::Microphone, "https://ads.example.com/", page, &own),
            Decision::Deny,
            "a request from another origin"
        );
        assert_eq!(
            ask(&SIX, Permission::Microphone, page, "https://accounts.google.com/", &own),
            Decision::Deny,
            "the top page is a sign-in page"
        );
        assert_eq!(
            ask(&SIX, Permission::Microphone, "https://ads.example.com/", "https://ads.example.com/", &own),
            Decision::Deny,
            "both foreign"
        );
        assert_eq!(
            ask(&SIX, Permission::Microphone, "https://notapp.slack.com/", "https://notapp.slack.com/", &own),
            Decision::Deny,
            "a sibling host, not under the start host"
        );
    }

    #[test]
    fn an_iframe_of_another_origin_than_the_top_page_is_denied() {
        let own = ["slack.com"];
        assert_eq!(
            ask(&SIX, Permission::Camera, "https://files.slack.com/frame", "https://app.slack.com/client", &own),
            Decision::Deny,
            "own, but not the top page's origin"
        );
        assert_eq!(
            ask(&SIX, Permission::Camera, "https://app.slack.com:8443/", "https://app.slack.com/", &own),
            Decision::Deny,
            "the port is part of the origin"
        );
        assert_eq!(
            ask(&SIX, Permission::Camera, "https://app.slack.com/frame", "https://app.slack.com/client", &own),
            Decision::Allow,
            "the same origin"
        );
    }

    #[test]
    fn subdomains_are_under_the_domain_and_a_lookalike_is_not_reference_shell_s_rule() {
        assert!(under("a.slack.com", "slack.com"));
        assert!(under("slack.com", "slack.com"));
        assert!(under("a.b.slack.com", "slack.com"));
        assert!(!under("notslack.com", "slack.com"), "a suffix without the dot");
        assert!(!under("slack.com.evil.test", "slack.com"));
        assert!(!under("slack", "slack.com"));
        assert!(!under("", "slack.com"));
        assert!(!under("slack.com", "a.slack.com"), "a parent is not under its child");
        let own = ["web.whatsapp.com"];
        let sub = "https://x.web.whatsapp.com/";
        assert_eq!(ask(&SIX, Permission::Camera, sub, sub, &own), Decision::Allow, "a subdomain of the start host");
        let top = "https://web.whatsapp.com/";
        assert_eq!(
            ask(&SIX, Permission::Camera, sub, top, &own),
            Decision::Deny,
            "a subdomain frame in the start host's page: another origin"
        );
    }

    #[test]
    fn only_an_https_address_without_credentials_has_an_own_origin() {
        let own = ["web.whatsapp.com"];
        assert_eq!(own_origin("https://web.whatsapp.com/", &own).as_deref(), Some("https://web.whatsapp.com"));
        assert_eq!(own_origin("https://Web.WhatsApp.com:443/a?b#c", &own).as_deref(), Some("https://web.whatsapp.com:443"));
        assert_eq!(own_origin("https://web.whatsapp.com", &own).as_deref(), Some("https://web.whatsapp.com"), "no path");
        assert_eq!(own_origin("https://web.whatsapp.com?x=1", &own).as_deref(), Some("https://web.whatsapp.com"), "a query without a path");
        assert_eq!(own_origin("http://web.whatsapp.com/", &own), None, "plain http");
        assert_eq!(own_origin("HTTPS://web.whatsapp.com/", &own), None, "the scheme is as the engine writes it: lower case");
        assert_eq!(own_origin("https://ads.example.com/", &own), None);
        assert_eq!(own_origin("https://notweb.whatsapp.com/", &own), None);
        assert_eq!(own_origin("https://user@web.whatsapp.com/", &own), None, "credentials");
        assert_eq!(own_origin("https://web.whatsapp.com@evil.test/", &own), None, "credentials that look like a host");
        assert_eq!(own_origin("https://", &own), None);
        assert_eq!(own_origin("https:///path", &own), None);
        assert_eq!(own_origin("about:blank", &own), None);
        assert_eq!(own_origin("", &own), None);
        assert_eq!(own_origin("https://web.whatsapp.com/", &[]), None, "no own domain");
    }

    #[test]
    fn a_request_or_a_top_page_that_cannot_be_read_is_denied() {
        let own = ["web.whatsapp.com"];
        assert_eq!(ask(&SIX, Permission::Camera, "", "https://web.whatsapp.com/", &own), Decision::Deny);
        assert_eq!(ask(&SIX, Permission::Camera, "https://web.whatsapp.com/", "", &own), Decision::Deny);
        assert_eq!(ask(&SIX, Permission::Camera, "", "", &own), Decision::Deny, "two unreadable addresses are not equal origins");
    }

    #[test]
    fn the_six_kinds_map_from_the_engine_s_and_every_other_is_none() {
        assert_eq!(permission_of(PermissionKind::Notifications), Some(Permission::Notifications));
        assert_eq!(permission_of(PermissionKind::Microphone), Some(Permission::Microphone));
        assert_eq!(permission_of(PermissionKind::Camera), Some(Permission::Camera));
        assert_eq!(permission_of(PermissionKind::AutomaticDownloads), Some(Permission::Downloads));
        assert_eq!(permission_of(PermissionKind::FileSystemAccess), Some(Permission::Files));
        assert_eq!(permission_of(PermissionKind::Autoplay), Some(Permission::Autoplay));
        for kind in [
            PermissionKind::Geolocation,
            PermissionKind::ClipboardRead,
            PermissionKind::LocalFonts,
            PermissionKind::Sensors,
            PermissionKind::Midi,
            PermissionKind::WindowManagement,
            PermissionKind::DisplayCapture,
            PermissionKind::MediaKeySystemAccess,
            PermissionKind::PointerLock,
            PermissionKind::Other,
        ] {
            assert_eq!(permission_of(kind), None, "{kind:?}");
        }
    }

    #[test]
    fn the_start_host_is_the_address_s_host_without_port_path_or_scheme_other_than_https() {
        assert_eq!(start_host("https://web.whatsapp.com"), Some("web.whatsapp.com"));
        assert_eq!(start_host("https://app.slack.com/client"), Some("app.slack.com"));
        assert_eq!(start_host("https://app.zoom.us/wc?source=pwa"), Some("app.zoom.us"));
        assert_eq!(start_host("https://x.example:8443/p"), Some("x.example"));
        assert_eq!(start_host("https://x.example?q=1"), Some("x.example"));
        assert_eq!(start_host("http://x.example/"), None);
        assert_eq!(start_host("https://"), None);
        assert_eq!(start_host("https:///p"), None);
        assert_eq!(start_host(""), None);
    }

    #[test]
    fn every_listed_application_has_a_start_host_to_be_own() {
        for app in crate::apps::APPS.iter().filter(|a| !a.permissions.is_empty()) {
            assert!(app.start.and_then(start_host).is_some(), "{}", app.id);
        }
    }

    #[test]
    fn the_microphone_setting_adds_the_microphone_only_when_the_manifest_lacks_it() {
        let no_calls = [Permission::Notifications, Permission::Downloads];
        assert_eq!(granted(&no_calls, false), no_calls);
        assert_eq!(granted(&no_calls, true), [Permission::Notifications, Permission::Downloads, Permission::Microphone]);
        assert_eq!(granted(&SIX, true), SIX, "no second microphone");
        assert_eq!(granted(&SIX, false), SIX, "the setting being off does not withdraw the manifest's");
        assert_eq!(granted(&[], true), [Permission::Microphone], "an application with no list and the setting on: today's behaviour");
        assert!(granted(&[], false).is_empty());
    }

    #[test]
    fn the_setting_alone_still_lets_the_start_origin_ask_for_the_microphone_and_nothing_else() {
        let own = ["chatgpt.com"];
        let page = "https://chatgpt.com/";
        let list = granted(&[], true);
        assert_eq!(ask(&list, Permission::Microphone, page, page, &own), Decision::Allow);
        assert_eq!(ask(&list, Permission::Camera, page, page, &own), Decision::Deny);
        assert_eq!(ask(&list, Permission::Microphone, "https://elsewhere.test/", "https://elsewhere.test/", &own), Decision::Deny);
    }

    #[test]
    fn an_opaque_origin_is_kept_as_none() {
        assert_eq!(accept("page-7", br#"{"kind":"window","origin":"","at":1}"#), Some(("window".to_owned(), None)));
    }

    #[test]
    fn the_kinds_are_the_seven_of_the_watchers_module() {
        let source = include_str!("../../shared/specs/lumi/core/web/page/src/watchers.ts");
        for kind in KINDS {
            assert!(source.contains(&format!("\"{kind}\"")), "watchers.ts does not name {kind}");
        }
    }
}
