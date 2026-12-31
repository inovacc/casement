//! Lumi browser host example: one window, two sides. On the left a browser (a bar drawn by the main webview and the page in
//! a child webview), on the right Lumi's panel (its own child webview). The page starts empty (`about:blank`). A turn sent
//! from the panel runs through the library's engine (`engine.rs`) and may read the open page through one host tool.
//!
//! The window has a `main` webview (the tab strip, Home, the Browser's bar and start page; under the others), one `page-<tab id>`
//! webview per tab that has opened a page (`tabs.rs`) and `lumi`. A page is a native view, so it
//! covers whatever the main webview draws below it; that is why the panel is a webview of its own, above the page, and why
//! it shrinks to the size of its edge tab when collapsed instead of hiding under the page (`spec/13` R-13.3, C-13.3-2).
//! Peers and agent sessions are not part of this example.

mod accounts;
mod action;
mod adjust;
mod agent_lumi;
mod answer_pipe;
mod app_state;
mod app_store;
mod approvals;
mod apps;
mod awake;
mod badge;
mod boletos;
mod calibration;
mod calls;
mod chat2chat;
mod chatgpt_consult;
mod chatgpt_export;
mod chatgpt_lumi;
mod chatgpt_open;
mod chatgpt_save;
mod cli;
mod companion;
mod consent;
mod control;
mod conversations;
mod credential;
mod deep_links;
mod devtools;
mod diagnose;
mod dial;
mod dossier;
mod downloads;
mod engine;
mod engine_args;
mod extensions;
mod first_start;
mod gmail_page;
mod google_command;
mod guard;
#[cfg(windows)]
mod hand_lumi;
mod held;
mod history;
mod https;
mod hunter;
mod icons;
mod identity;
mod images;
mod instagram;
mod instagram_lumi;
mod instagram_meaning;
mod instagram_watch;
mod jira_import;
mod jira_record;
mod jira_rovo;
mod job_sources;
mod kb_files;
mod knowledge;
mod linkedin_inbox;
mod linkedin_people;
mod lock;
mod mail;
mod mail_inventory;
mod mail_lumi;
mod mail_search;
mod map_command;
mod meaning;
mod measure;
mod motus_bin;
mod observer;
mod outbound;
mod outlook_list;
mod outlook_range;
mod outlook_save;
mod pack_host;
mod page_clean;
mod page_context;
mod page_dom;
mod page_download;
mod page_file;
mod page_host;
mod page_images;
mod page_look;
mod page_menu;
mod page_notify;
mod page_value;
mod paths;
mod peers_host;
mod peers_lumi;
mod platform_command;
mod platform_config;
mod platform_setup;
mod postings;
mod preferences;
mod progress;
mod protocol;
mod quote;
mod recruiters;
mod refine;
mod refine_story;
mod registry;
mod release_manifest;
mod rest;
mod schedule;
mod sealed;
mod seam;
mod secret_rules;
mod serve;
mod shell;
mod site_ledger;
mod site_map;
mod sitemap_host;
mod sources;
mod splash;
mod stores;
mod supervisor;
mod tabs;
mod team;
mod team_live;
mod teams_read;
mod theme;
mod toast;
mod tools;
mod unread;
mod updates;
mod vault;
mod video_kb;
mod voice;
mod watchers;
mod web;
mod web_pages_lumi;

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use tauri::webview::{Color, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, Url, Webview, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent,
};

/// The tab strip's height (the window's only chrome), the bar's height (inside a Browser tab, under the strip), the panel's
/// width open (`--lumi-panel-width`) and the edge tab's size closed (`--lumi-edge-tab-width`), in logical pixels.
const TABS: f64 = 36.0;
const BAR: f64 = 40.0;
const PANEL_WIDTH: f64 = 416.0;
const TAB_WIDTH: f64 = 28.0;
/// The library's edge tab is at least 120 px high (`core/web/panel/src/panel.scss`, `.lumi-edge-tab`); the collapsed
/// webview is exactly that, so no band of the webview shows above or below the tab and none of it is dead to a click.
const TAB_HEIGHT: f64 = 120.0;

/// The window's pieces, kept to lay them out again when the panel collapses or the window resizes.
struct Panes {
    window: Window,
    lumi: Webview,
    collapsed: AtomicBool,
}

impl Panes {
    /// The active tab's page webview: none at Home, in a Browser tab that still shows its start page, or in a tab with no page yet.
    /// The tabs (`tabs.rs`) own the webviews; the panes only ask.
    pub(crate) fn page(&self) -> Option<Webview> {
        tabs::active_page(self.window.app_handle())
    }
}

/// The answer of the `/map` command when the active tab shows no page.
pub(crate) const NO_PAGE: &str = "No page is open in this tab.";

/// What the main webview needs to place what it draws under the tab strip: whether the active tab is at Home, and how much of
/// the right edge the panel covers (the bar and the start page end where the panel begins).
#[derive(Clone, Serialize)]
struct HomeLayout {
    shown: bool,
    right: f64,
}

fn home_layout(p: &Panes) -> HomeLayout {
    let collapsed = p.collapsed.load(Ordering::SeqCst);
    let shown = tabs::active_kind(p.window.app_handle()) == tabs::TabKind::Home;
    HomeLayout { shown, right: if collapsed { 0.0 } else { PANEL_WIDTH } }
}

/// The channel to the engine thread.
struct Link(Mutex<mpsc::Sender<engine::Job>>);

/// What the first start did about the platform credential: the product it was copied from, never a value. (`platform.json` is copied beside it
/// and read at each turn; nothing about it is kept.)
struct PlatformAdoption {
    credential: credential::Adoption,
}

/// What the panel and the doctor may know about the platform setup. No value, no key prefix, no length (`spec/20` L13: the route's
/// own id is not shown either, only that the infer role has one).
#[derive(Serialize)]
struct PlatformStatus {
    /// `present`, `absent` or `unreadable`.
    credential: &'static str,
    /// The product the credential was copied from at first start, or `null`.
    adopted_from: Option<String>,
    /// `infer` when `platform.json` names an inference route, else `null`.
    route: Option<&'static str>,
}

/// The panel's `PanelHost.status`, and the doctor's read: whether the platform credential and the inference route are in place.
#[tauri::command]
async fn lumi_platform_status(app: AppHandle) -> PlatformStatus {
    // The route written in `platform.json`, else the one `/v1/models` lists for the stored key, asked off the UI thread
    // when it was never read (`platform_setup.rs`).
    let asking = app.clone();
    let route = tauri::async_runtime::spawn_blocking(move || platform_setup::route(&asking)).await.ok().flatten().map(|_| "infer");
    let adoption = app.state::<PlatformAdoption>();
    PlatformStatus {
        credential: credential::PlatformCredential::new().state().word(),
        adopted_from: adoption.credential.product().map(str::to_owned),
        route,
    }
}

#[tauri::command]
fn platform_run(app: AppHandle, args: String) -> String {
    platform_command::platform_run(app, args)
}

/// Over at the end of setup (`cli::Ready`), once the panes and the start page's store are managed: the bar's webview loads before
/// that and waits for it (`host_ready`, the event `host-ready`).
#[tauri::command]
fn host_ready(ready: State<'_, cli::Ready>) -> bool {
    ready.over()
}

fn window_size(p: &Panes) -> tauri::Result<(f64, f64)> {
    let scale = p.window.scale_factor()?;
    let size = p.window.inner_size()?.to_logical::<f64>(scale);
    Ok((size.width, size.height))
}

/// Where a page webview whose top is `top` pixels below the window's top goes: from the left edge to where the panel begins.
/// Collapsed, the panel's 28 px edge tab floats at the right edge, so the page ends before it.
///
/// A deviation from the original example, whose page reached the window's edge under the floating tab: here the page webviews
/// are made after the `lumi` webview, so they are drawn above it and would cover the edge tab.
pub(crate) fn page_area(p: &Panes, top: f64) -> tauri::Result<(LogicalPosition<f64>, LogicalSize<f64>)> {
    let (w, h) = window_size(p)?;
    let width = if p.collapsed.load(Ordering::SeqCst) { w - TAB_WIDTH } else { w - PANEL_WIDTH };
    Ok((LogicalPosition::new(0.0, top), LogicalSize::new(width.max(0.0), (h - top).max(0.0))))
}

/// The window's chrome is the tab strip alone. Under it the active tab has the whole area: Home and the Browser's bar and start page
/// are drawn by the main webview; a Browser tab's page starts below its bar (`TABS + BAR`), a site's page right under the strip
/// (`TABS`). Only the active tab's webview has an area; every other one is 0 by 0. Open: the page ends where the panel begins.
/// Closed: the panel's webview is only its tab, floating at the edge (`spec/13` R-13.3, R-10.44), and the page ends before it.
/// The panel starts under the strip in every state: the bar is inside the tab, not across the window.
pub(crate) fn layout(p: &Panes) -> tauri::Result<()> {
    let (w, h) = window_size(p)?;
    let collapsed = p.collapsed.load(Ordering::SeqCst);
    let views = tabs::views(p.window.app_handle());
    for hidden in &views.hidden {
        // A webview already closed answers with an error; it has no area to take back.
        let _ = hidden.set_size(LogicalSize::new(0.0, 0.0));
    }
    if let Some(page) = &views.shown {
        let top = if views.kind == tabs::TabKind::Browser { TABS + BAR } else { TABS };
        let (at, size) = page_area(p, top)?;
        page.set_position(at)?;
        page.set_size(size)?;
    }
    p.window.emit_to("main", "home-layout", home_layout(p))?;
    let body = (h - TABS).max(0.0);
    if collapsed {
        p.lumi.set_position(LogicalPosition::new(w - TAB_WIDTH, TABS + ((body - TAB_HEIGHT) / 2.0).max(0.0)))?;
        p.lumi.set_size(LogicalSize::new(TAB_WIDTH, TAB_HEIGHT))?;
    } else {
        p.lumi.set_position(LogicalPosition::new(w - PANEL_WIDTH, TABS))?;
        p.lumi.set_size(LogicalSize::new(PANEL_WIDTH, body))?;
    }
    Ok(())
}

/// `https://` is added when the person typed no scheme; only web addresses and `about:` pages are opened.
pub(crate) fn normalize(address: &str) -> Result<Url, String> {
    let typed = address.trim();
    if typed.is_empty() {
        return Err("Type an address.".into());
    }
    let full = if typed.starts_with("about:") || typed.contains("://") { typed.to_owned() } else { format!("https://{typed}") };
    let url = Url::parse(&full).map_err(|e| format!("Not an address: {e}"))?;
    match url.scheme() {
        "http" | "https" | "about" => Ok(url),
        other => Err(format!("The scheme {other} is not opened here.")),
    }
}

/// Navigates the active Browser tab's page (making its webview at the first navigation) and leaves its start page. A tab that is
/// not the Browser application answers `This tab is not a browser.`
pub(crate) fn open_in_page(app: &AppHandle, url: Url) -> Result<(), String> {
    tabs::open_url(app, url)
}

#[tauri::command]
async fn browser_go(address: String, app: AppHandle) -> Result<(), String> {
    let url = normalize(&address)?;
    open_in_page(&app, url)
}

// Back, forward and reload act on the active Browser tab's page; with its start page shown there is no page to act on.
#[tauri::command]
async fn browser_back(app: AppHandle) -> Result<(), String> {
    match tabs::browser_page(&app)? {
        Some(page) => page.eval("history.back()").map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

#[tauri::command]
async fn browser_forward(app: AppHandle) -> Result<(), String> {
    match tabs::browser_page(&app)? {
        Some(page) => page.eval("history.forward()").map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

#[tauri::command]
async fn browser_reload(app: AppHandle) -> Result<(), String> {
    match tabs::browser_page(&app)? {
        Some(page) => page.reload().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// What the main webview needs at start, before the first `home-layout` event it can hear.
#[tauri::command]
async fn home_state(panes: State<'_, Panes>) -> Result<HomeLayout, String> {
    Ok(home_layout(&panes))
}

/// A tile is opened: the active Browser tab's page navigates to its address.
#[tauri::command]
async fn dial_open(id: String, app: AppHandle, store: State<'_, dial::Store>) -> Result<(), String> {
    if tabs::active_kind(&app) != tabs::TabKind::Browser {
        return Err(tabs::NOT_A_BROWSER.to_owned());
    }
    let address = store.0.lock().map_err(|_| "The start page is unavailable.".to_owned())?.tile_url(&id)?;
    open_in_page(&app, dial::admit(&address)?)
}

/// The search box: a typed web address is opened as it is, anything else goes to the chosen engine's results page.
#[tauri::command]
async fn dial_search(engine: String, query: String, app: AppHandle, store: State<'_, dial::Store>) -> Result<(), String> {
    if tabs::active_kind(&app) != tabs::TabKind::Browser {
        return Err(tabs::NOT_A_BROWSER.to_owned());
    }
    let typed = query.trim();
    if typed.is_empty() {
        return Err("Type something to search for.".into());
    }
    let engine = match engine.as_str() {
        "" => store.0.lock().map_err(|_| "The start page is unavailable.".to_owned())?.engine(),
        name => dial::Engine::parse(name)?,
    };
    let looks_like_address = !typed.contains(char::is_whitespace) && (typed.contains("://") || typed.contains('.'));
    match looks_like_address.then(|| dial::admit(typed)) {
        Some(Ok(url)) => open_in_page(&app, url),
        _ => open_in_page(&app, engine.search_url(typed)),
    }
}

/// The panel's `PanelHost.setCollapsed`.
#[tauri::command]
async fn lumi_collapse(collapsed: bool, panes: State<'_, Panes>) -> Result<(), String> {
    panes.collapsed.store(collapsed, Ordering::SeqCst);
    layout(&panes).map_err(|e| e.to_string())
}

/// The panel's `PanelHost.send`: one turn of the library's engine, posted to the model platform (`engine.rs`). The answer is the panel's
/// `TurnAnswer`.
#[tauri::command]
async fn lumi_send(
    text: String,
    image: Option<String>,
    quote: Option<quote::Quote>,
    webview: Webview,
    app: AppHandle,
    link: State<'_, Link>,
) -> Result<serde_json::Value, String> {
    // The secret filter reads the person's message before anything else does (spec/10 R-10.58 to R-10.61): a finding holds it on this
    // computer, and nothing is sent or measured as a turn. This example has no vault and no choice card, so hold is its one outcome
    // (a distance from R-10.61, which also offers redact).
    // The panel puts the question and its image back in the box for these two codes, and only for them.
    if let Some(code) = held_code(&text) {
        return Ok(serde_json::json!({"kind": "failure", "code": code}));
    }
    if webview.label() == "lumi" && image.is_none() && quote.is_none() && vault::fill::requested_by(&text) {
        if app.try_state::<shell::Shell>().is_some_and(|shell| shell.quitting()) {
            return Err("Casement is closing: nothing was sent.".to_owned());
        }
        let outcome =
            tauri::async_runtime::spawn_blocking(move || vault::fill::sign_in_active(&app)).await.map_err(|error| error.to_string())?;
        return Ok(serde_json::json!({"kind": "text", "text": outcome.unwrap_or_else(|error| error)}));
    }
    // An order to look for work is computed by the application, not sent to a model (`job_sources.rs`).
    if webview.label() == "lumi" && image.is_none() && quote.is_none() {
        if let Some(words) = job_sources::find_words(&text) {
            let outcome =
                tauri::async_runtime::spawn_blocking(move || job_sources::find(&app, &words)).await.map_err(|error| error.to_string())?;
            return Ok(serde_json::json!({"kind": "text", "text": outcome.unwrap_or_else(|error| error)}));
        }
    }
    let attached = image.as_deref().map(|id| app.state::<images::Images>().get(id)).transpose()?;
    // While the companion page is on, the person's message and the answer also go to its memory-only mirror, which a paired phone reads.
    if let Some(companion) = app.try_state::<companion::Companion>() {
        companion.person(&text);
    }
    // A quit that is under way takes no new work (`shell.rs`).
    if app.try_state::<shell::Shell>().is_some_and(|shell| shell.quitting()) {
        return Err("Casement is closing: nothing was sent.".to_owned());
    }
    // Every turn is measured (spec/26 section 27.1, H-168): from this call to the answer, whatever the answer is.
    let started = std::time::Instant::now();
    let outcome = send_turn(text, attached, quote, &app, &link).await;
    if let Some(id) = &image {
        app.state::<images::Images>().settle(id, &outcome);
    }
    measure::turn_done(&app, started, &outcome);
    if let Some(companion) = app.try_state::<companion::Companion>() {
        companion.finished(&outcome, false);
    }
    outcome
}

/// A message typed on the companion page: the same turn as the panel's own send (`send_turn`: one engine job channel, one measurement), started
/// by the companion's wiring after the secret filter passed the text. The mirror already holds the message (marked as from the phone); the
/// answer goes to the mirror and, as a note, to the panel.
pub(crate) async fn phone_turn(app: &AppHandle, text: String) {
    let started = std::time::Instant::now();
    let outcome = if app.try_state::<shell::Shell>().is_some_and(|shell| shell.quitting()) {
        Err("Casement is closing: nothing was sent.".to_owned())
    } else {
        let link = app.state::<Link>();
        send_turn(text, None, None, app, &link).await
    };
    measure::turn_done(app, started, &outcome);
    if let Some(companion) = app.try_state::<companion::Companion>() {
        companion.finished(&outcome, true);
    }
}

/// The code of a question the secret filter holds, `None` for one that may go.
fn held_code(text: &str) -> Option<&'static str> {
    use lumi::host::error::{SECRET_FILTER_FAILED, SECRET_HELD};
    use lumi::host::secret_filter::{Screened, VaultState};
    match secret_rules::filter().screen_message(text, VaultState::Unavailable) {
        Ok(Screened::Clean(_)) => None,
        Ok(Screened::Held(_)) => Some(SECRET_HELD),
        Err(_) => Some(SECRET_FILTER_FAILED),
    }
}

/// The composer's message through the library's secret filter: `Ok` when clean; an error naming only the kinds found (never a value) when
/// held, and the line of the first one in a text of several, or when the filter could not read it.
pub(crate) fn composer_screen(text: &str) -> Result<(), String> {
    use lumi::host::secret_filter::{Screened, VaultState};
    let filter = secret_rules::filter();
    match filter.screen_message(text, VaultState::Unavailable) {
        Ok(Screened::Clean(_)) => Ok(()),
        Ok(Screened::Held(held)) => {
            let kinds: Vec<String> = held.kinds().iter().map(|k| k.as_str().to_owned()).collect();
            let first = filter.scan(text).ok().and_then(|found| found.first().map(|f| text[..f.span.start].matches('\n').count() + 1));
            let line = first.filter(|_| text.contains('\n')).map(|n| format!(", line {n}")).unwrap_or_default();
            Err(format!("The message was held on this computer: it contains a secret ({}{line}). Nothing was sent.", kinds.join(", ")))
        }
        Err(_) => Err("The message was held on this computer: the secret filter could not read it. Nothing was sent.".to_owned()),
    }
}

async fn send_turn(
    text: String,
    image: Option<lumi::turn::Attachment>,
    quote: Option<quote::Quote>,
    _app: &AppHandle,
    link: &State<'_, Link>,
) -> Result<serde_json::Value, String> {
    let (reply, answer) = mpsc::channel();
    // Every turn goes to the engine, and from there to the model platform.
    link.0
        .lock()
        .map_err(|_| "the engine is unavailable".to_owned())?
        .send(engine::Job { work: engine::Work::Turn(text, image, quote), reply })
        .map_err(|_| "the engine is unavailable".to_owned())?;
    // The turn can take seconds (the page read waits on the page webview), so it is waited for off the async workers.
    tauri::async_runtime::spawn_blocking(move || answer.recv()).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
}

/// The panel's webview runs the same first-paint script as the windows (`theme::init_script`).
fn with_theme_script<R: tauri::Runtime>(builder: WebviewBuilder<R>, choice: theme::Theme) -> WebviewBuilder<R> {
    match theme::init_script(choice) {
        Some(script) => builder.initialization_script(script),
        None => builder,
    }
}

fn announce_url(app: &AppHandle, url: &Url) {
    let _ = app.emit_to("main", "browser-url", url.as_str());
}

/// What a second start asks, done once the first one's start is over (`cli::Ready`). `raise` is false for one kept while Casement
/// started with its window: that start shows the window itself, when its splash is done.
fn second_start(app: &AppHandle, start: &cli::SecondStart, raise: bool) {
    let args = &start.args;
    // `casement refine <file or text>` (`refine.rs`): the second start's working folder resolves a relative file; the window is not raised.
    if refine::command_line(app, args.iter().skip(1), std::path::Path::new(&start.folder)) {
        return;
    }
    if raise {
        shell::open_window(app);
    }
    // A `casement://` link given to a second start (`deep_links.rs`).
    if let Some(link) = deep_links::in_args(args.iter().skip(1)) {
        deep_links::handle(app, &link);
    }
    if let Some(file) = shell::mail_imports(args.iter().skip(1)) {
        mail::import_from_args(app, file);
    }
    if let Some(id) = shell::opens(args.iter().skip(1)) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = tabs::app_open(id, None, None, app).await;
        });
    }
}

/// A second start as the single-instance plugin hands it over. It runs on a thread of its own (`run`), never on the interface
/// thread: the plugin's message is also delivered while that thread waits for a page to close (the splash, at the end of the
/// start), when Tauri's list of windows is held for writing, and any window call made there ends Casement with "RefCell already
/// mutably borrowed" (tauri issue 16811; docs/BUGS.md B-line-during-the-splash-close-ends-casement). From another thread
/// the same calls are queued to the interface thread and run after it.
fn second_instance(app: &AppHandle, args: Vec<String>, folder: String) {
    // A line for Lumi from a program of this user (`agent_lumi.rs`): handed to the panel; the window is not raised.
    // Taken before the start is over too: the line waits in `Pending` and the panel reads it when it listens, so a line
    // sent while Casement starts is answered, not dropped (B-start-aborts-before-the-tabs-exist b, wave 2 item 2.1).
    if let Some((line, reply)) = agent_lumi::asked(args.iter().skip(1)) {
        if let Err(e) = agent_lumi::deliver(app, &line, reply.as_deref()) {
            eprintln!("casement --lumi: {e}");
        }
        return;
    }
    if shell::starts_hidden(args.iter().skip(1)) {
        return;
    }
    match app.state::<cli::Ready>().arrive(cli::SecondStart { args, folder }) {
        cli::Arrival::Now(start) => second_start(app, &start, true),
        cli::Arrival::Kept => {}
        // No argument is printed: one may hold a path or a link.
        cli::Arrival::Full => eprintln!("second start: Casement is still starting and keeps no more requests; send it again"),
    }
}

pub fn run() {
    // `--help`, `--version` and a word Casement does not know are answered here, before anything else (`cli.rs`).
    if let Some(code) = cli::command_line(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // `--platform-key-export` and `--platform-key-import` move the platform key through a pipe and end here, before any window (`credential.rs`).
    if let Some(code) = credential::command_line(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // `--lumi "<line>" --lumi-print`: waits for the answer, prints it and ends, before any window; no file holds it (`answer_pipe.rs`).
    if let Some(code) = answer_pipe::command_line(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // A `--lumi` line this start can already refuse (size, broken characters, reply name) is answered here and ends with 2
    // (`agent_lumi.rs`); a line that is taken goes on to the running instance.
    if let Some(code) = agent_lumi::command_line(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // `release-manifest` writes the updater's `latest.json` and ends here, before any window (`release_manifest.rs`).
    if let Some(code) = release_manifest::command_line(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // A start that carries a command is a client: it hands the command to the Casement that serves, starts `casement serve` when
    // none does, and ends here (`serve.rs`, BACKLOG B-150).
    if let Some(code) = serve::ensure(std::env::args().skip(1)) {
        std::process::exit(code);
    }
    // From here until its pipe is there, no client starts another one (`serve.rs`).
    let mark = serve::starting(std::env::args().skip(1));
    // This run's clock starts here, and whether it was started to show no window (`shell.rs`).
    let started = std::time::Instant::now();
    let hidden = shell::starts_hidden(std::env::args().skip(1));
    // One thread takes the second starts, in the order they arrive (`second_instance`).
    let (arrived, arrivals) = std::sync::mpsc::channel::<(AppHandle, Vec<String>, String)>();
    std::thread::spawn(move || arrivals.into_iter().for_each(|(app, args, folder)| second_instance(&app, args, folder)));
    let lines = arrived.clone();
    tauri::Builder::default()
        // One instance (registered first, as the plugin asks): a second start hands its arguments to the first and ends
        // without making a window. The first shows its main window, hidden to the tray or not, takes it out of the taskbar
        // and gives it the focus; while it is still starting, the second start is kept and done when the start is over. A
        // second start that itself asks for no window (the start with Windows, while one already runs) shows nothing.
        .plugin(tauri_plugin_single_instance::init(move |app, args, folder| {
            if arrived.send((app.clone(), args, folder)).is_err() {
                eprintln!("second start: the thread that takes it has ended");
            }
        }))
        // The start with Windows (`shell.rs`): registered only when the person asks with `/startup on`, and then with the
        // argument that shows no window.
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![shell::HIDDEN_ARG])))
        // The permission watchers' reports from the page webview (spec/26 section 27.4): see `watchers.rs`.
        .register_uri_scheme_protocol(watchers::SCHEME, watchers::handle)
        .manage(cli::Ready::default())
        .manage(agent_lumi::Pending::default())
        .manage(held::HeldMessages::default())
        .manage(images::Images::default())
        // The stop signal of each recording whose words are awaited (`voice.rs`).
        .manage(voice::Voices::default())
        // The calibration lab (`calibration/`, B-140): empty until the person types `/calibrate on`; nothing starts at launch.
        .manage(calibration::Lab::default())
        // The companion page (`companion/`): empty until the person types `/companion on`; nothing starts at launch.
        .manage(companion::Companion::default())
        // The splash's safety-net timer (spec/04 R-4.3): managed empty here so `app_ready` finds it, armed in `setup`.
        .manage(splash::SafetyNet::default())
        // The startup update gate (spec/04 R-4.4): what the reveal of the main window waits for.
        .manage(splash::Gate::default())
        // The update (spec/06, `updates.rs`): the updater plugin, set by `plugins.updater` (GitHub endpoint); the process
        // plugin relaunches after an install.
        .plugin_boxed(updates::plugin())
        .plugin(tauri_plugin_process::init())
        .on_window_event(|window, event| {
            match event {
                WindowEvent::Resized(_) => {
                    if let Some(panes) = window.try_state::<Panes>() {
                        let _ = layout(&panes);
                    }
                }
                // The operating system changed its mode: with `system` chosen, the frame's colour follows (the pages' tokens follow
                // `prefers-color-scheme` by themselves).
                WindowEvent::ThemeChanged(_) => theme::paint(window.app_handle()),
                // Closing the main window never destroys it: it is hidden to the tray, or a quit in its one order is started
                // (`shell.rs`). The splash closes as before.
                WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                    api.prevent_close();
                    shell::close_requested(window.app_handle());
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            host_ready,
            vault::vault_run,
            vault::vault_form_save,
            vault::vault_login_save,
            vault::vault_bank_save,
            conversations::conversations_run,
            conversations::sessions_current,
            conversations::sessions_list,
            conversations::sessions_open,
            sources::source_open,
            images::image_read,
            images::image_dropped,
            images::image_forget,
            voice::voice_words,
            voice::voice_cancel,
            approvals::approvals_list,
            approvals::approvals_decide,
            approvals::approvals_decline,
            conversations::sessions_create,
            splash::app_ready,
            splash::update_outcome,
            splash::update_installing,
            updates::update_check,
            updates::update_run,
            action::action_sources,
            action::action_run,
            icons::app_icons,
            browser_go,
            browser_back,
            browser_forward,
            browser_reload,
            tabs::browser_start,
            tabs::tabs_list,
            tabs::tab_url,
            tabs::tab_run,
            tabs::tab_list,
            tabs::tab_rest,
            tabs::tab_text,
            tabs::tab_allow,
            tabs::tab_reload,
            page_dom::tab_dom,
            page_file::tab_file,
            downloads::tab_downloads,
            page_images::tab_images,
            page_images::images_run,
            knowledge::kb_knowledge,
            jira_import::jira_run,
            jira_rovo::jira_rovo,
            video_kb::kb_run,
            page_look::tab_look,
            tabs::tab_new,
            tabs::tab_select,
            tabs::tab_close,
            tabs::tab_end,
            page_value::tab_ask,
            page_value::page_value_put,
            page_value::page_value_drop,
            tabs::app_open,
            tabs::app_close,
            apps::app_list,
            home_state,
            dial::dial_list,
            dial::dial_add,
            dial::dial_edit,
            dial::dial_remove,
            dial::dial_move,
            dial::dial_settings,
            dial_open,
            dial_search,
            lumi_collapse,
            lumi_send,
            #[cfg(windows)]
            hand_lumi::lumi_debug_status,
            #[cfg(windows)]
            hand_lumi::lumi_debug_mode,
            #[cfg(windows)]
            hand_lumi::lumi_hand_action,
            hand_lumi::lumi_page_type,
            agent_lumi::agent_reply,
            calibration::calibrate_start,
            calibration::calibrate_stop,
            calibration::calibrate_status,
            agent_lumi::agent_take,
            agent_lumi::agent_waiting,
            #[cfg(windows)]
            hand_lumi::lumi_page_click,
            #[cfg(windows)]
            hand_lumi::lumi_learn,
            #[cfg(windows)]
            hand_lumi::lumi_learn_save,
            #[cfg(windows)]
            hand_lumi::lumi_learn_recipes,
            #[cfg(windows)]
            hand_lumi::lumi_learn_replay,
            lumi_platform_status,
            held::lumi_secret_read,
            held::lumi_secret_choose,
            platform_setup::lumi_platform_setup,
            platform_run,
            // The vault's and the profiles' commands answer "not ready" until the start's two works have put their state in place.
            first_start::first_start_status,
            first_start::ready_vault_status,
            first_start::ready_vault_import_with_hello,
            first_start::ready_vault_transfer_run,
            first_start::ready_vault_transfers,
            first_start::ready_vault_recovery_check,
            first_start::ready_vault_recovery_words_once,
            theme::theme_get,
            theme::theme_set,
            theme::theme_run,
            preferences::preferences_get,
            preferences::preferences_set_single_instance,
            preferences::preferences_set_lumi_3,
            preferences::preferences_set_lumi_locale,
            preferences::preferences_set_content_protection,
            preferences::preferences_set_site_capability,
            map_command::map_run,
            site_map::run::sitemap_run,
            job_sources::sources_run,
            dossier::dossier_run,
            chatgpt_export::chatgpt_run,
            chatgpt_consult::consult_run,
            refine::refine_run,
            control::control_run,
            calls::calls_run,
            shell::window_run,
            devtools::pagelog_run,
            diagnose::diagnose_run,
            diagnose::diagnose_begin,
            diagnose::diagnose_end,
            devtools::devtools_open,
            page_context::seen_run,
            mail::mail_run,
            teams_read::teams_run,
            google_command::google_run,
            google_command::boletos_run,
            hunter::hunter_run,
            consent::consent_recent,
            outbound::outbound,
            linkedin_inbox::linkedin_run,
            instagram::instagram_run,
            extensions::extension_run,
            accounts::accounts_run,
            // The PIN lock of an application's account (`lock.rs`, B-111 S3): the PIN reaches these only from the panel's form and the lock panel.
            lock::lock_status,
            lock::lock_set_pin,
            lock::lock_clear_pin,
            lock::lock_mark,
            lock::lock_off,
            lock::lock_unlock,
            lock::lock_list,
            app_state::app_state_run,
            schedule::schedule_run,
            team::team_run,
            team_live::team_states,
            team_live::team_history,
            team_live::team_archive,
            app_state::jobs_untold,
            app_state::jobs_told,
            measure::measure_summary,
            history::history_list,
            supervisor::runtimes_list,
            supervisor::runtimes_start,
            supervisor::runtimes_stop,
            supervisor::runtimes_stress,
            supervisor::runtimes_warnings,
            postings::postings_list,
            shell::startup_run,
            shell::shell_numbers,
            identity::identity_status,
            tools::tools_list,
            tools::tools_call,
            tools::packs_list,
            chat2chat::chatgpt_chat2chat,
            peers_host::peers_run,
            peers_host::links_run,
            // Registered 2026-11-27 (operator, away from the computer: pair the phone and keep a site login in the vault from it).
            companion::companion_run
        ])
        .setup(move |app| {
            // A `--lumi` line reaches here only when no Casement was running (a running one takes it through the single-instance
            // plugin and this process ends there): the line is refused with why, and no application starts on an agent's
            // behalf (B-lumi-say-becomes-the-application, wave 2 decision 1).
            if let Some(code) = agent_lumi::no_instance(std::env::args().skip(1)) {
                std::process::exit(code);
            }
            // This is the first instance: its clients are told from here that it is starting, and "serve ok" only once the
            // start is over (`serve.rs`). The lines they hand over join the second starts, in the order they arrive.
            let handle = app.handle().clone();
            serve::listen(mark, move |args| {
                let args = std::iter::once(String::new()).chain(args).collect();
                lines.send((handle.clone(), args, String::new())).is_ok()
            });
            // The desktop hand is lazy: its process-wide input hooks exist only during Lumi session debug.
            #[cfg(windows)]
            app.manage(hand_lumi::DebugState::default());
            // The person's theme, read before any window exists (R-13.47): both windows of `tauri.conf.json` are declared with
            // `create: false` and built here from that declaration, so each gets its first-frame colour and the script that sets
            // `data-lumi-theme` before its page paints. The window frame is not asked to be dark (see `theme.rs`, R-13.49).
            let settings = theme::Settings::load(&app.path().app_data_dir()?);
            let choice = settings.theme();
            let content_protection = settings.content_protection();
            // The site map (PROPOSED, spec/26 sections 29.6, 29.7): empty until the person types `/map start`; its debug setting is read here.
            app.manage(map_command::MapState::new(map_command::debug_setting(&settings)));
            app.manage(theme::Store(Mutex::new(settings)));
            let first = theme::resolve(choice, None);
            let declared = app.config().app.windows.clone();
            for config in &declared {
                let mut builder = WebviewWindowBuilder::from_config(app.handle(), config)?
                    .additional_browser_args(crate::engine_args::ENGINE_ARGS)
                    .background_color(theme::panel_of(first));
                if config.label == "main" {
                    builder = builder.content_protected(content_protection);
                }
                if let Some(script) = theme::init_script(choice) {
                    builder = builder.initialization_script(script);
                }
                builder.build()?;
            }
            // `system` needs the window to ask the operating system; the windows are still hidden.
            theme::paint(app.handle());

            // The runtimes' supervisor: it knows the domains and starts none until an application of one opens.
            // A domain that enters or leaves quarantine is told to Lumi's panel, which shows or takes away a note of the app.
            let panel = app.handle().clone();
            let quarantine: supervisor::QuarantineChanged = Box::new(move |domain| {
                let _ = panel.emit_to("lumi", supervisor::QUARANTINE_EVENT, domain);
            });
            // Its numbers, and the shell's own settings, come from `casement.toml` in the configuration folder, when a person put
            // one there; nothing writes it.
            let config = app.path().app_config_dir()?.join(supervisor::config::FILE);
            let supervisor = supervisor::Supervisor::for_app(app.path().app_local_data_dir()?.join("logs"), &config, quarantine);
            // The shell's life (`shell.rs`), in place before anything can show the window: a start with `--hidden` shows none,
            // and its splash is closed before its page can show it.
            app.manage(shell::Shell::new(supervisor.shell(), hidden, started));
            // The domains' stores (`stores.rs`): the broker is the only opener of `<app data>/data/<domain>.sqlite`, and it
            // opens none until something is asked. What a runtime asks the shell is answered there, with the domain of the
            // pipe the question came on.
            let broker = Arc::new(stores::broker_of(app.handle())?);
            // A runtime's `page` question is answered by the page host (`page_host.rs`), the only code that reads a
            // tab's webview for a runtime; the registry says which of the two a domain may ask for at all.
            let (for_runtimes, pages, asks) = (Arc::clone(&broker), page_host::OfTabs(app.handle().clone()), registry::Domains::of_app());
            // The packs (`pack_host.rs`): loaded and guarded here, before any tab opens. A runtime's `script` question
            // is answered by the pack host, the only code that evaluates a pack's script in a page; the tabs tell it
            // when a page leaves, and a tool call binds its id to the one script it may run.
            let packs = Arc::new(pack_host::PackHost::of_app());
            let for_scripts = Arc::clone(&packs);
            supervisor
                .answer_with(Box::new(move |domain, frame| page_host::asked(&asks, &for_runtimes, &pages, &for_scripts, domain, frame)));
            app.manage(packs);
            // What Lumi sees of a page as it loads (`page_context.rs`): read by the shell itself, with the packs above.
            app.manage(page_context::Seen::default());
            app.manage(broker);
            app.manage(supervisor);
            shell::tray(app.handle())?;
            // The identity Windows shows a toast under (`toast.rs`): Casement's name and icon, declared at every start.
            toast::declare_to_windows(app.handle());
            if hidden {
                if let Some(splash) = app.get_window("splashscreen") {
                    let _ = splash.close();
                }
            }

            let main = app.get_webview_window("main").ok_or("the main window is missing")?;
            // The main window is created hidden; this timer shows it if the bar never calls `app_ready` (spec/04 R-4.3).
            app.state::<splash::SafetyNet>().start(app.handle().clone());
            let window = AsRef::<Webview>::as_ref(&main).window();
            // The engine's own user agent, read from this window's webview before any page is made: the Chrome-presented applications'
            // tabs derive theirs from it (`apps::user_agent_for`, B-110 slice 4).
            tabs::remember_engine_agent(AsRef::<Webview>::as_ref(&main));

            // The measurement of every act (spec/26 section 27, H-168): opened first, so the page's first load is measured.
            measure::start(app.handle())?;

            // The start's long work runs on its own thread, so this thread goes on and the window shows at once (`first_start.rs`).
            // Home is told each change and says what is being brought.
            //
            // This application's own vault is made (no prompt, no screen) and every entry of the vaults a person configured as import
            // sources (`vault/transfer.rs`, `transfers.json`) is copied into it (`vault/donor.rs`). The sources' files and Credential
            // Manager entries are only read; a source sealed with Windows Hello is reported `needs-hello` and waits for the person
            // (`vault_import_with_hello`). What happened is kept as counts and outcome words (`vault_status`); the 24 recovery words of
            // a vault made now wait in memory for the one command that hands them to the `main` webview (`vault_recovery_words_once`).
            let told = app.handle().clone();
            let works = first_start::FirstStart::new(Box::new(move |state| {
                let _ = told.emit_to("main", first_start::EVENT, first_start::View::of(state));
            }));
            app.manage(Arc::clone(&works));
            let for_vault = app.handle().clone();
            // A thread that cannot be made leaves the work failed with that reason; the application starts all the same.
            let _ = first_start::run(&works, move || {
                first_start::hold_for_watching();
                let (vaults, words) = vault::start(&for_vault);
                for_vault.manage(vaults);
                for_vault.manage(words);
                first_start::of_vault(&vault::vault_status(for_vault.state::<vault::Vaults>()))
            });

            // The tabs: one at Home. No page webview exists yet; each is made when its tab first needs one (`tabs.rs`), after the
            // panel, so a page is drawn above the panel's webview (`layout` keeps the page off the panel's area).
            // The PIN lock (`lock.rs`): read from the accounts' rows before the tabs exist, so every locked account is closed from the
            // first moment a tab is made, and every one starts closed (nothing is unlocked at start).
            app.manage(lock::LockState::load(app.handle()));
            app.manage(tabs::Tabs::new());
            // The page contexts' thread reads the tabs on its first tick (one second): started before they exist, a slow start (the
            // tray, the toast identity, the measurement store) let that tick ask for them first, and the release build aborted
            // ("state() called before manage() for casement_lib::tabs::Tabs", published 0.3.9 portable, 2026-12-12).
            page_context::start(app.handle().clone());
            // The calls every page makes, kept with their answers, always (`calls.rs`); in place before a tab can make a page.
            app.manage(calls::Calls::start(app.handle()));
            // The page log (`devtools.rs`): on in a development build; every page webview made from here on is tapped.
            app.manage(devtools::PageLog::start(app.path().app_data_dir()?.join("logs")));
            let lumi = window.add_child(
                // Transparent (alpha 0, honoured by WebView2 on Windows 8 and newer): where the panel draws nothing, the
                // content below shows through instead of the webview's own background.
                with_theme_script(
                    WebviewBuilder::new("lumi", WebviewUrl::App("lumi.html".into()))
                        .additional_browser_args(crate::engine_args::ENGINE_ARGS)
                        .background_color(Color(0, 0, 0, 0)),
                    choice,
                ),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(1.0, 1.0),
            )?;

            let panes = Panes { window, lumi, collapsed: AtomicBool::new(false) };
            layout(&panes)?;
            app.manage(panes);

            // The start page's list: loaded from the app's data directory now, written after each change.
            app.manage(dial::Store(Mutex::new(dial::Dial::load(app.path().app_data_dir()?))));

            // First start: this application "already has" Lumi's credential when the person listed a source for it in
            // `credential-transfers.json` (`credential.rs` `adopt`): a copy that never overwrites what this application has; what
            // happened is kept as the source's name only, before the engine thread can answer a turn.
            app.manage(PlatformAdoption { credential: credential::adopt(vault::credential_transfers_file(app.handle()).as_deref()) });
            // The audit history, opened before the engine thread can answer a turn; a failure is kept and every turn then refuses.
            app.manage(history::start(app.handle()));
            site_map::run::start_schedule(app.handle().clone());
            // The applications' folders and their page scripts (`app_store.rs`): a missing skeleton is made, nothing is overwritten.
            app_store::move_to_disk(app.handle());
            match app_store::root(app.handle()).map(|root| app_store::seed(&root)) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("apps: the skeletons could not be made: {e}"),
                Err(e) => eprintln!("apps: no folder: {e}"),
            }
            // The conversations, kept in a journal in the profile and replayed here, before the engine can answer a turn (`conversations.rs`).
            let store = app
                .path()
                .app_local_data_dir()
                .ok()
                .and_then(|d| conversations::Journaled::open(&conversations::path_in(&d)).ok())
                .unwrap_or_else(conversations::Journaled::in_memory);
            let current = conversations::Current::latest(&store);
            app.manage(conversations::Conversations { store, current });
            let (jobs, queue) = mpsc::channel();
            app.manage(Link(Mutex::new(jobs)));
            let handle = app.handle().clone();
            std::thread::Builder::new().name("lumi-engine".into()).spawn(move || engine::run(handle, queue))?;
            // Every window, and so every application's page, is told the person's theme (`theme::frame`).
            if let Ok(settings) = app.state::<theme::Store>().0.lock() {
                theme::frame(app.handle(), settings.theme());
            }
            if let Some(file) = shell::mail_imports(std::env::args().skip(1)) {
                mail::import_from_args(app.handle(), file);
            }
            // The kept mail is indexed by meaning in the background from the start, on its own thread, going on from where
            // an earlier run stopped; nothing waits on it (operator, 2026-11-25).
            meaning::start(app.handle(), true);
            // The scheduler runs the jobs the `schedule` table holds: the rows marked at start once, the interval rows when due.
            // Instagram's collect, when set up here, is the row the table starts with (`schedule.rs`).
            schedule::start(app.handle());
            // What Lumi's agents do, told to her panel as it changes.
            team_live::start(app.handle());
            // The videos the platform was still processing when Casement closed.
            video_kb::take_up(app.handle());
            // `casement refine <file or text>` on this first start: the same run a second start hands in (`refine.rs`).
            if let Ok(cwd) = std::env::current_dir() {
                refine::command_line(app.handle(), std::env::args().skip(1), &cwd);
            }
            // `--open <app id>` on this first start opens that application once the shell is ready, as a second start does.
            if let Some(id) = shell::opens(std::env::args().skip(1)) {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = tabs::app_open(id, None, None, handle).await;
                });
            }
            // A `casement://` link on this first start, handled once the shell is ready, as a second start's is.
            if let Some(link) = deep_links::in_args(std::env::args().skip(1)) {
                deep_links::handle(app.handle(), &link);
            }
            if let Err(e) = peers_host::start(app.handle()) {
                eprintln!("peers: {e}");
            }
            // Ideas another program leaves in B:\casement\consults\inbox are worked over by Lumi and ChatGPT (`chatgpt_consult.rs`).
            chatgpt_consult::watch_inbox(app.handle().clone());
            // Tabs nobody uses rest (`rest.rs`).
            tabs::watch_rest(app.handle().clone());
            // The second starts that arrived meanwhile, in order; when none is left the start is over, and only then does the
            // health pipe say so.
            while let Some(start) = app.state::<cli::Ready>().next_kept() {
                second_start(app.handle(), &start, hidden);
            }
            serve::started();
            let _ = app.emit_to("main", "host-ready", ());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Casement")
        .run(|app, event| match event {
            // An end nobody ordered through the quit (no code: the last window went away) is turned into the quit in its one
            // order; the end that order asks for at its last step carries a code and passes.
            tauri::RunEvent::ExitRequested { api, code: None, .. } => {
                api.prevent_exit();
                shell::quit_now(app, "the last window went away");
            }
            tauri::RunEvent::Exit => {
                // The quit's order has already done these two; done again they find nothing, and an end that came another
                // way still leaves no runtime behind.
                map_command::stop_at_exit(app);
                companion::stop_at_exit(app);
                peers_host::stop(app);
                if let Some(supervisor) = app.try_state::<supervisor::Supervisor>() {
                    supervisor.shutdown();
                }
                app.state::<splash::SafetyNet>().join();
            }
            _ => {}
        });
}

#[cfg(test)]
mod composer_tests {
    use super::{composer_screen, held_code};

    #[test]
    fn a_clean_message_passes_the_composer_filter() {
        assert_eq!(composer_screen("what is on this page?"), Ok(()));
        assert_eq!(held_code("what is on this page?"), None);
    }

    #[test]
    fn a_message_with_a_card_number_is_held_and_the_error_names_only_the_kind() {
        // Built at run time: no credential-shaped literal in the source.
        let card = format!("4{}", "1".repeat(15));
        assert_eq!(held_code(&format!("my card is {card}, pay with it")), Some("host.secret_held"));
        let err = composer_screen(&format!("my card is {card}, pay with it")).unwrap_err();
        assert!(err.contains("Nothing was sent"), "{err}");
        assert!(!err.contains(&card), "the value must not appear in the error");
    }

    /// Until 2026-12-23 a token passed: the filter knew two kinds only. In a text of several lines the person is told where to look.
    #[test]
    fn a_message_with_a_token_is_held_and_the_error_says_the_line_and_not_the_value() {
        let token = format!("gh{}{}", "p_", "aB3xK9mQ2zLp7WvR4tYn8Cd5Hf6GjS1eU0oI");
        let err = composer_screen(&format!("read this:\n\nmy key is {token}")).unwrap_err();
        assert_eq!(err, "The message was held on this computer: it contains a secret (credential, line 3). Nothing was sent.");
    }
}
