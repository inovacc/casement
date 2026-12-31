//! `/sitemap <app>`: maps the site of an application's open tab into its folder, `apps\<id>\sitemap\` (operator, 2026-11-27).
//!
//! The crawl is the earlier browser's ([`super::crawl`]); this file is its window: a [`Visit`] over the tab's page webview. It only moves the tab
//! by address (`location.href`) and reads the page's shape with `page_shape.js`. The one control it presses is a box's own, when a
//! box covers the page (`cover.js`): photographed before and after, never a control with a deny word. Each page read is also kept
//! as a screenshot (`Page.captureScreenshot` on the page's own DevTools channel), so the map shows every place it went.
//!
//! Proven in the live page before it was written (desktop hand, Agilize, 2026-11-27): the menu is 74 `<a href>` with `#/` routes and
//! 4 buttons (`ng-click`); `location.hash = '#/impostos'` moves the page and it draws within 4 s; `page_shape.js` returned the
//! page's headings, links by region, forms and tables on `#/reforma-tributaria`, `#/socios/vinculos` and `#/impostos`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Webview};
use url::Url;

use super::crawl::{self, SiteMap, Visit};
use super::domain::registrable_domain;
use super::history;

/// The reader of a page's shape: one expression whose value is the JSON text of the snapshot `crawl::page_entry` reads.
const PAGE_SHAPE: &str = include_str!("page_shape.js");
/// What covers the page (operator, 2026-11-27: "toma una foto donde aparezca un modal. Después presiona el modal y sigue el modal"):
/// the fixed or absolute layer with a z-index of 10 or more under the centre of the window, and its controls. With `__PRESS__`
/// a label, it presses that control of the layer. Proven by hand in Agilize's console (desktop hand, 2026-11-27): "A emissão de notas
/// pelo painel vai mudar" (Fechar, a checkbox, Entendi) and "Bem-vindo!" (Acessar o Financeiro) were found, pressed by name and gone.
const COVER: &str = include_str!("cover.js");
/// How many boxes one page may show one after another before it is read as it is.
const COVERS_PER_PAGE: usize = 3;
/// Words of a control that agrees to something, besides the crawl's own deny words: never pressed.
const NEVER_PRESS: &[&str] =
    &["aceit", "acept", "accept", "agree", "concord", "consent", "autoriz", "authoriz", "assin", "confirm", "não exibir", "nao exibir"];
/// The folder of the map inside the application's folder.
pub(crate) const FOLDER: &str = "sitemap";
/// From the start of one load to the start of the next (the earlier browser's M-8: at least 1.5 s).
const GAP: Duration = Duration::from_millis(1_500);
/// Between two reads of a page that is still drawing.
const RENDER: Duration = Duration::from_millis(700);
/// The reads of one page while it may still change; the first page gets more (the tab may be coming back from a sign-in).
const READS: usize = 7;
const FIRST_READS: usize = 20;
/// the earlier browser's M-8: ten minutes at most.
const LIMIT: Duration = Duration::from_secs(600);

static STOP: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// What the folder's `sitemap.json` holds: the map, and the screenshot of each page read, by the page's address in the map.
#[derive(Serialize)]
struct Saved<'a> {
    #[serde(flatten)]
    map: &'a SiteMap,
    start: String,
    screens: Vec<Screen>,
    /// The boxes that covered a page: what they said, the control pressed and where the page was after it.
    covers: Vec<Cover>,
}

#[derive(Serialize, Clone)]
struct Cover {
    /// The page it covered.
    on: String,
    text: String,
    controls: Vec<String>,
    /// The control pressed; empty when none could be.
    pressed: String,
    /// The page's place in the map after the press (the same as `on` when the box only closed).
    led_to: String,
    /// The screenshot with the box, and the one after the press.
    screen: String,
    after: String,
}

/// Which control of a box is pressed: never one with a deny word; its own action first, the one that only closes last.
pub(crate) fn pick(controls: &[String]) -> Option<String> {
    let fold = |s: &str| s.to_lowercase();
    let allowed: Vec<&String> = controls
        .iter()
        .filter(|c| {
            let c = fold(c);
            !c.is_empty() && !crawl::SKIP_WORDS.iter().any(|w| c.contains(w)) && !NEVER_PRESS.iter().any(|w| c.contains(w))
        })
        .collect();
    let closes = |c: &str| ["fechar", "close", "cerrar", "x", "×"].contains(&fold(c).trim());
    allowed.iter().rev().find(|c| !closes(c)).or_else(|| allowed.iter().find(|c| closes(c))).map(|c| (*c).clone())
}

#[derive(Serialize, Clone)]
struct Screen {
    host: String,
    path: String,
    file: String,
}

struct TabVisit {
    page: Webview,
    dir: PathBuf,
    screens: Vec<Screen>,
    covers: Vec<Cover>,
    last: Option<Instant>,
    began: Instant,
}

/// The JSON a script's value comes back as, read once more when the value is itself a JSON text.
/// What `eval` answers when the page took the script and said nothing in the wait.
pub(crate) const NO_ANSWER: &str = "the page did not answer";

/// A page that holds a value the person typed through Casement answers nothing, also to a caller that had the page in hand before, and an
/// answer that comes after it was typed is not given (`page_value.rs`).
pub(crate) fn eval(page: &Webview, script: &str) -> Result<Value, String> {
    crate::page_value::may_read(page.label())?;
    crate::rest::touch(page.label());
    let answer = read(page, script);
    crate::page_value::may_read(page.label())?;
    answer
}

/// [`eval`] for the look at an unused tab, which is no use of it (`rest.rs`), and for the field the person is asked for: their scripts
/// answer whether something is there, never what.
pub(crate) fn read(page: &Webview, script: &str) -> Result<Value, String> {
    let (tx, rx) = mpsc::channel::<String>();
    page.eval_with_callback(script, move |json| {
        let _ = tx.send(json);
    })
    .map_err(|e| e.to_string())?;
    let raw = rx.recv_timeout(Duration::from_secs(5)).map_err(|_| NO_ANSWER.to_owned())?;
    let value: Value = serde_json::from_str(&raw).map_err(|_| "the page's answer is not readable".to_owned())?;
    match value {
        Value::String(text) => serde_json::from_str(&text).map_err(|_| "the page's snapshot is not readable".to_owned()),
        other => Ok(other),
    }
}

/// A file name for a page's address in the map: its letters and digits, the rest as `-`.
pub(crate) fn screen_name(host: &str, path: &str) -> String {
    let mut s: String =
        format!("{host}{path}").chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-');
    format!("{}.png", &s[..s.len().min(120)])
}

impl TabVisit {
    fn read(&self) -> Result<Value, String> {
        eval(&self.page, PAGE_SHAPE).and_then(|v| if v.is_object() { Ok(v) } else { Err("the page's snapshot is not readable".to_owned()) })
    }

    fn keep_screen(&mut self, snapshot: &Value) {
        let Some(url) = snapshot.get("url").and_then(Value::as_str).and_then(|u| Url::parse(u).ok()) else { return };
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        let path = crawl::redact(&url);
        let file = screen_name(&host, &path);
        if self.shot(&file) {
            self.screens.retain(|s| !(s.host == host && s.path == path));
            self.screens.push(Screen { host, path, file: format!("screens/{file}") });
        }
    }

    /// Writes the page's screenshot as `screens/<file>`; false when none could be taken.
    fn shot(&self, file: &str) -> bool {
        match screenshot(&self.page) {
            Ok(png) => std::fs::write(self.dir.join("screens").join(file), png).is_ok(),
            Err(e) => {
                eprintln!("sitemap: no screenshot {file}: {e}");
                false
            }
        }
    }

    /// The page's place in the map now (host and redacted path), from its address.
    fn place(&self) -> String {
        self.page.url().map(|u| format!("{}{}", u.host_str().unwrap_or_default(), crawl::redact(&u))).unwrap_or_default()
    }

    /// A box over the page: photographed, its control pressed, photographed again, and where the page went kept; up to
    /// [`COVERS_PER_PAGE`] boxes one after another. A layer with no control (a page still loading) is waited for, not kept.
    fn uncover(&mut self) {
        let mut waits = 0;
        let mut kept = 0;
        while kept < COVERS_PER_PAGE {
            let Ok(look) = eval(&self.page, &COVER.replace("__PRESS__", "null")) else { return };
            if look.get("cover").and_then(Value::as_bool) != Some(true) {
                return;
            }
            let controls: Vec<String> = look
                .get("controls")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default();
            if controls.is_empty() {
                waits += 1;
                if waits > 10 {
                    return;
                }
                std::thread::sleep(RENDER);
                continue;
            }
            kept += 1;
            let on = self.place();
            let stem = screen_name(&on, "").trim_end_matches(".png").to_owned();
            let screen = format!("{stem}-box-{kept}.png");
            let screen = if self.shot(&screen) { format!("screens/{screen}") } else { String::new() };
            let text = look.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
            let Some(label) = pick(&controls) else {
                self.covers.push(Cover { on, text, controls, pressed: String::new(), led_to: String::new(), screen, after: String::new() });
                return;
            };
            let arg = serde_json::to_string(&label).unwrap_or_default();
            let pressed = eval(&self.page, &COVER.replace("__PRESS__", &arg)).ok().and_then(|v| v.get("pressed").and_then(Value::as_bool))
                == Some(true);
            std::thread::sleep(RENDER * 2);
            let led_to = self.place();
            let after = format!("{stem}-box-{kept}-after.png");
            let after = if self.shot(&after) { format!("screens/{after}") } else { String::new() };
            eprintln!("sitemap: a box on {on} ({} controls), pressed {label:?}: {pressed}, now on {led_to}", controls.len());
            self.covers.push(Cover { on, text, controls, pressed: if pressed { label } else { String::new() }, led_to, screen, after });
            if !pressed {
                return;
            }
        }
    }
}

impl Visit for TabVisit {
    fn goto(&mut self, url: &Url) -> Result<(), String> {
        self.last = Some(Instant::now());
        let to = serde_json::to_string(url.as_str()).map_err(|e| e.to_string())?;
        eval(&self.page, &format!("(location.href = {to}, true)")).map(|_| ())?;
        std::thread::sleep(RENDER);
        Ok(())
    }

    /// The page once it stopped changing: read again, `RENDER` apart, until three equal reads of a page that shows something.
    fn snapshot(&mut self) -> Result<Value, String> {
        self.uncover();
        let mut last = self.read()?;
        let mut same = 1;
        let reads = if self.last.is_none() { FIRST_READS } else { READS };
        for _ in 1..reads {
            if same >= 3 && !crawl::blank(&last) {
                break;
            }
            std::thread::sleep(RENDER);
            let Ok(next) = self.read() else { break };
            if next == last {
                same += 1;
            } else {
                same = 1;
                last = next;
            }
        }
        if same < 3 {
            if let Some(o) = last.as_object_mut() {
                o.insert("read".to_owned(), Value::String("not_still".to_owned()));
            }
        }
        self.keep_screen(&last);
        Ok(last)
    }

    fn pace(&mut self) {
        if let Some(at) = self.last {
            let since = at.elapsed();
            if since < GAP {
                std::thread::sleep(GAP - since);
            }
        }
    }

    fn stop_requested(&self) -> bool {
        STOP.load(Ordering::SeqCst) || self.began.elapsed() > LIMIT
    }

    fn progress(&mut self, n: usize, of: usize) {
        eprintln!("sitemap: page {n} of at most {of}");
    }
}

/// Writes `sitemap.json` whole (a temporary file renamed over the old one).
fn save(dir: &Path, saved: &Saved<'_>) -> std::io::Result<PathBuf> {
    let file = dir.join("sitemap.json");
    let tmp = dir.join("sitemap.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(saved).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, &file)?;
    Ok(file)
}

/// The sign-in host of an application: a host its page scripts run on that is not the host its site opens on (Agilize's
/// `sign-in.js` runs on its SSO host). A link there is listed, never loaded, and a page landing there ends the map.
fn login_host(root: &Path, id: &str, start: &Url) -> Option<String> {
    let file = crate::app_store::listed(root, id)?;
    let own = start.host_str().unwrap_or_default().to_ascii_lowercase();
    file.scripts.iter().flat_map(|s| s.hosts.iter()).map(|h| h.to_ascii_lowercase()).find(|h| *h != own)
}

pub(crate) fn usage() -> String {
    "Use /sitemap <app> to map the site of that application's open tab into a new version of its folder (apps\\<app>\\sitemap\\<version>\\), /sitemap every <hours>|off <app> to map it by itself, or /sitemap stop.".to_owned()
}

fn find_app(name: &str) -> Option<&'static crate::apps::App> {
    crate::apps::APPS.iter().find(|a| a.id.eq_ignore_ascii_case(name) || a.name.eq_ignore_ascii_case(name))
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `/sitemap <app>`, `/sitemap every <hours>|off <app>` and `/sitemap stop`.
pub(crate) fn run(app: &AppHandle, args: &str) -> String {
    let arg = args.trim();
    if arg.is_empty() {
        return usage();
    }
    if arg.eq_ignore_ascii_case("stop") {
        STOP.store(true, Ordering::SeqCst);
        return "Stopping the site map after the page it is reading.".to_owned();
    }
    let words: Vec<&str> = arg.split_whitespace().collect();
    if words.first().is_some_and(|w| w.eq_ignore_ascii_case("every")) {
        let (Some(every), Some(name)) = (words.get(1), words.get(2..).map(|w| w.join(" "))) else { return usage() };
        let Some(entry) = find_app(&name) else { return format!("I couldn't find “{name}” in Casement's app list. {}", usage()) };
        let hours = if every.eq_ignore_ascii_case("off") {
            0
        } else {
            match every.parse::<u64>() {
                Ok(h) if h > 0 => h,
                _ => return usage(),
            }
        };
        let Ok(root) = crate::app_store::root(app) else { return "The applications' folder could not be found.".to_owned() };
        return match history::set_schedule(&root.join(entry.id).join(FOLDER), history::Schedule { every_hours: hours }) {
            Ok(()) if hours == 0 => format!("The site map of {} no longer runs by itself.", entry.name),
            Ok(()) => format!(
                "The site map of {} runs by itself every {hours} h while its tab is open, and each run is compared with the one before it.",
                entry.name
            ),
            Err(e) => format!("The schedule could not be saved: {e}"),
        };
    }
    let Some(entry) = find_app(arg) else {
        return format!("I couldn't find “{arg}” in Casement's app list. {}", usage());
    };
    map_app(app, entry)
}

/// One run: a new version folder, the crawl, `sitemap.json`, and `delta.json` against the version before it.
fn map_app(app: &AppHandle, entry: &'static crate::apps::App) -> String {
    let Some(page) = crate::tabs::page_of(app, &[entry.id]) else {
        return format!("{} has no open tab. Open it with /app open {} and run /sitemap {} again.", entry.name, entry.name, entry.id);
    };
    let Ok(start) = page.url() else { return format!("The tab of {} has no address to start from.", entry.name) };
    let Some(domain) = start.host_str().and_then(registrable_domain) else {
        return format!("{} is not on a site that can be mapped ({}).", entry.name, start.scheme());
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return "A site map is already running; /sitemap stop ends it.".to_owned();
    }
    STOP.store(false, Ordering::SeqCst);
    let answer = (|| {
        let root = crate::app_store::root(app)?;
        let dir = root.join(entry.id).join(FOLDER);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        history::adopt_flat(&dir).map_err(|e| e.to_string())?;
        let before = history::versions(&dir).last().cloned();
        let now = unix_now();
        let id = history::new_id(now);
        let vdir = dir.join(&id);
        std::fs::create_dir_all(vdir.join("screens")).map_err(|e| e.to_string())?;
        let login = login_host(&root, entry.id, &start);
        // A bank's session lives on the host the person signed in on: its map stays there.
        let home = start.host_str().filter(|_| entry.category == "banking").map(str::to_ascii_lowercase);
        let plan = crawl::Plan { domain: &domain, login_host: login.as_deref(), only_host: home.as_deref(), max_pages: crawl::bounded(None), now };
        let mut visit = TabVisit { page: page.clone(), dir: vdir.clone(), screens: Vec::new(), covers: Vec::new(), last: None, began: Instant::now() };
        let map = crawl::crawl(&mut visit, &start, &plan);
        if crawl::nothing_read(&map) {
            let _ = std::fs::remove_dir_all(&vdir);
            return Ok(format!("The map of {} read nothing (the page had not drawn); nothing was saved.", entry.name));
        }
        let file = save(&vdir, &Saved { map: &map, start: crawl::redact(&start), screens: visit.screens.clone(), covers: visit.covers.clone() }).map_err(|e| e.to_string())?;
        // the tab goes back to where the person had it, and a box that shows there is pressed like any other
        let _ = eval(&page, &format!("(location.href = {}, true)", serde_json::to_string(start.as_str()).unwrap_or_default()));
        std::thread::sleep(RENDER * 4);
        visit.uncover();
        let _ = std::fs::write(dir.join("latest.txt"), &id);
        let compared = match before.as_deref().and_then(|b| history::read(&dir, b).map(|v| (b, v))) {
            Some((was, old)) => {
                let now_map = history::read(&dir, &id).unwrap_or_default();
                let d = history::delta(&old, was, &now_map, &id);
                let _ = std::fs::write(vdir.join("delta.json"), serde_json::to_vec_pretty(&d).unwrap_or_default());
                let n = |k: &str| d[k].as_array().map_or(0, Vec::len);
                if d["same"] == true {
                    format!(" Compared with version {was}: no change.")
                } else {
                    format!(" Compared with version {was}: {} pages added, {} removed, {} changed (delta.json).", n("added"), n("removed"), n("changed"))
                }
            }
            None => " It is the first version.".to_owned(),
        };
        let ended = map.stopped.as_deref().map_or_else(|| "complete".to_owned(), |why| format!("ended early: {why}"));
        Ok::<String, String>(format!(
            "Mapped {} pages of {} ({ended}), {} screenshots, {} boxes over a page ({} pressed); {} links not followed, {} not reached, {} to other sites. Version {id}, {} versions kept, saved in {}.{compared}",
            map.pages.len(),
            map.site,
            visit.screens.len(),
            visit.covers.len(),
            visit.covers.iter().filter(|c| !c.pressed.is_empty()).count(),
            map.skipped.len(),
            map.not_visited,
            map.off_site,
            history::versions(&dir).len(),
            file.display()
        ))
    })()
    .unwrap_or_else(|e| format!("The site map of {} failed: {e}", entry.name));
    RUNNING.store(false, Ordering::SeqCst);
    eprintln!("sitemap: {answer}");
    answer
}

/// The scheduled maps: once a minute, each application whose `schedule.json` is due and whose tab is open is mapped. A map
/// never opens a tab by itself.
pub(crate) fn start_schedule(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(60));
        let Ok(root) = crate::app_store::root(&app) else { continue };
        for entry in crate::apps::APPS {
            let dir = root.join(entry.id).join(FOLDER);
            if !RUNNING.load(Ordering::SeqCst) && history::due(&dir, unix_now()) && crate::tabs::page_of(&app, &[entry.id]).is_some() {
                eprintln!("sitemap: the scheduled map of {} starts", entry.id);
                map_app(&app, entry);
            }
        }
    });
}
#[tauri::command]
pub async fn sitemap_run(args: String, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || run(&app, &args)).await.map_err(|e| e.to_string())
}

/// The page's screenshot as PNG bytes, from its DevTools channel.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn screenshot(page: &Webview) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    crate::page_value::may_read(page.label())?;
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    page.with_webview(move |platform| {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else {
            let _ = tx.send(Err("the page has no engine".to_owned()));
            return;
        };
        let done = tx.clone();
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            let _ = done.send(result.map(|()| json).map_err(|e| e.to_string()));
            Ok(())
        }));
        // SAFETY: as above; the handler is the engine's to keep until it calls it once.
        if let Err(e) = unsafe {
            core.CallDevToolsProtocolMethod(&HSTRING::from("Page.captureScreenshot"), &HSTRING::from(r#"{"format":"png"}"#), &handler)
        } {
            let _ = tx.send(Err(e.to_string()));
        }
    })
    .map_err(|e| e.to_string())?;
    let json = rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the screenshot did not come".to_owned())??;
    crate::page_value::may_read(page.label())?;
    let value: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let data = value.get("data").and_then(Value::as_str).ok_or("the screenshot has no data")?;
    base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub(crate) fn screenshot(_page: &Webview) -> Result<Vec<u8>, String> {
    Err("screenshots are Windows-first".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screenshot_is_named_by_the_page_s_place_in_the_map() {
        assert_eq!(
            screen_name("apps.agilizecontabilidade.com.br", "/cliente/#/socios/vinculos"),
            "apps-agilizecontabilidade-com-br-cliente-socios-vinculos.png"
        );
        assert_eq!(screen_name("apps.example.com", "/cliente/#/notificacao/{id}"), "apps-example-com-cliente-notificacao-id.png");
    }

    #[test]
    fn the_sign_in_host_is_a_script_host_other_than_the_site_s_own() {
        let root = std::env::temp_dir().join(format!("casement-sitemap-{}", ulid::Ulid::new()));
        crate::app_store::seed(&root).unwrap();
        let start = Url::parse("https://apps.agilizecontabilidade.com.br/cliente/#/paineldecontrole").unwrap();
        assert_eq!(login_host(&root, "agilize", &start).as_deref(), Some("sso.agilizecontabilidade.com.br"));
        assert_eq!(login_host(&root, "nope", &start), None);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_reader_is_one_expression_that_reads_no_field_s_value() {
        assert!(PAGE_SHAPE.trim_start().starts_with("(()=>{"));
        assert!(!PAGE_SHAPE.contains(".value"), "a field's value is never read");
        assert!(!PAGE_SHAPE.contains("cookie") && !PAGE_SHAPE.contains("Storage"));
    }

    #[test]
    fn a_box_s_own_action_is_pressed_and_never_one_that_agrees_pays_or_leaves() {
        let v = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(pick(&v(&["Fechar", "Entendi"])).as_deref(), Some("Entendi"));
        assert_eq!(pick(&v(&["Acessar o Financeiro"])).as_deref(), Some("Acessar o Financeiro"));
        assert_eq!(pick(&v(&["Fechar", "Aceito os termos"])).as_deref(), Some("Fechar"), "agreeing is never pressed; closing is");
        assert_eq!(pick(&v(&["Pagar agora", "Sair"])), None);
        assert_eq!(pick(&v(&["Não exibir novamente"])), None, "a setting of the account is never changed");
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn the_box_script_presses_only_through_its_slot() {
        assert!(COVER.contains("__PRESS__") && COVER.contains("elementFromPoint"));
        assert!(!COVER.contains(".value") && !COVER.contains("checkbox"));
    }
}
