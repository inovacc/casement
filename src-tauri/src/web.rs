//! Reading a web page in one of Casement's tabs, for the hunter's web part (operator, 2026-11-25: "la página de la vaga,
//! LinkedIn, perfil de la persona"; "ahí vas a LinkedIn y ves si la información coincide").
//!
//! A LinkedIn address opens in the LinkedIn application's tab, where the person is signed in; any other address in a
//! Browser tab. The tab navigates to the address, the page is left to load and render, and its text and links are read by
//! a script in the page. Whatever the tab showed before is replaced: the person sees each page Casement reads.
//!
//! Opening a LinkedIn profile is seen by LinkedIn and, through "who viewed your profile", by the profile's owner. That is
//! what the operator asked for; it is said here so it is never a surprise.
//!
//! Blocking: never called on the window's thread.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Url, Webview};

/// The characters of a page's text kept.
pub(crate) const TEXT: usize = 12_000;
/// The links of a page kept.
const LINKS: usize = 200;
/// The longest a page is waited for.
const WAIT: Duration = Duration::from_secs(25);
/// How long the text must stay the same to count as rendered.
const SETTLE: Duration = Duration::from_millis(1_500);
const POLL: Duration = Duration::from_millis(500);

/// One page as read.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Page {
    pub requested: String,
    pub url: String,
    pub title: String,
    pub text: String,
    /// `[address, text]` of each link, once per address.
    pub links: Vec<(String, String)>,
    pub read_at: String,
    /// What the caller's own script answered on the rendered page (`read_with`), when one was given and answered.
    pub extra: Option<Value>,
}

pub(crate) fn eval(page: &Webview, script: &str) -> Option<Value> {
    crate::page_value::may_read(page.label()).ok()?;
    let (tx, rx) = mpsc::channel::<String>();
    page.eval_with_callback(script, move |json| {
        let _ = tx.send(json);
    })
    .ok()?;
    let raw = rx.recv_timeout(Duration::from_secs(5)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Opens `url` in the tab it is read in, the tab's webview: LinkedIn's for a LinkedIn address, a Browser tab's for any
/// other (one on its start page included, `tabs::navigate_browser`). A missing tab is opened by Casement itself
/// (`tabs::ensure_app`), never left for someone to open.
fn open(app: &AppHandle, url: &Url) -> Result<Webview, String> {
    if url.host_str().is_some_and(|h| h == "linkedin.com" || h.ends_with(".linkedin.com")) {
        let page = match crate::tabs::page_of(app, &["linkedin"]) {
            Some(page) => page,
            None => {
                crate::tabs::ensure_app(app, "linkedin")?;
                crate::tabs::page_of(app, &["linkedin"]).ok_or("LinkedIn could not be opened in Casement")?
            }
        };
        page.navigate(url.clone()).map_err(|e| e.to_string())?;
        Ok(page)
    } else {
        crate::tabs::navigate_browser(app, url.clone()).or_else(|_| {
            crate::tabs::ensure_app(app, "browser")?;
            crate::tabs::navigate_browser(app, url.clone())
        })
    }
}

const STATE: &str = "[location.href, document.readyState, (document.body && document.body.innerText || '').length]";

fn read_script() -> String {
    format!(
        "(() => {{ const seen = new Set(); const links = []; for (const a of document.querySelectorAll('a[href]')) {{ const h = a.href; if (!h.startsWith('http') || seen.has(h)) continue; seen.add(h); links.push([h, (a.innerText || a.getAttribute('aria-label') || '').trim().replace(/\\s+/g, ' ').slice(0, 200)]); if (links.length >= {LINKS}) break; }} return [location.href, document.title, (document.body && document.body.innerText || '').slice(0, {TEXT}), links]; }})()"
    )
}

/// Opens `address` in its tab and reads it once it has rendered.
///
/// # Errors
/// The address is not a web address, its tab is not open, or the page could not be read in time.
pub(crate) fn read(app: &AppHandle, address: &str) -> Result<Page, String> {
    read_with(app, address, None)
}

/// The longest an asynchronous `extra` is waited for.
const EXTRA_WAIT: Duration = Duration::from_secs(60);

/// What `extra` answered: its value, or, when it answered `{"pending": name}`, what it later leaves in `window[name]`
/// (`{"done": true, "value": …}`), waited for up to [`EXTRA_WAIT`]; an error or no answer in time gives `{"error": …}`.
fn run_extra(page: &Webview, script: &str) -> Option<Value> {
    run_extra_for(page, script, EXTRA_WAIT)
}

/// [`run_extra`], waiting up to `wait`.
pub(crate) fn run_extra_for(page: &Webview, script: &str, wait: Duration) -> Option<Value> {
    let first = eval(page, script)?;
    let Some(slot) = first["pending"].as_str().map(str::to_owned) else { return Some(first) };
    let start = Instant::now();
    while start.elapsed() < wait {
        std::thread::sleep(POLL);
        if let Some(v) = eval(page, &format!("window.{slot} || null")).filter(|v| v["done"] == true) {
            return Some(if v["error"].is_null() { v["value"].clone() } else { serde_json::json!({"error": v["error"]}) });
        }
    }
    Some(serde_json::json!({"error": "the page's reading did not end in time"}))
}

/// [`read`], and `extra` run on the rendered page; its answer is the page's `extra` ([`run_extra`]).
pub(crate) fn read_with(app: &AppHandle, address: &str, extra: Option<&str>) -> Result<Page, String> {
    let page = open_rendered(app, address)?;
    let read = eval(&page, &read_script()).ok_or("the page could not be read")?;
    let links = read[3]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| Some((l[0].as_str()?.to_owned(), l[1].as_str().unwrap_or_default().to_owned())))
        .collect();
    Ok(Page {
        requested: address.to_owned(),
        url: read[0].as_str().unwrap_or_default().to_owned(),
        title: read[1].as_str().unwrap_or_default().to_owned(),
        text: read[2].as_str().unwrap_or_default().to_owned(),
        links,
        read_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        extra: extra.and_then(|script| run_extra(&page, script)),
    })
}

/// Opens `address` in its tab and answers the tab's webview once the page has rendered (complete, and its text the
/// same for [`SETTLE`]), or after [`WAIT`].
///
/// # Errors
/// The address is not a web address, or its tab is not open.
pub(crate) fn open_rendered(app: &AppHandle, address: &str) -> Result<Webview, String> {
    let url = Url::parse(address).map_err(|e| format!("not a web address ({e})"))?;
    if !matches!(url.scheme(), "https" | "http") {
        return Err("only web addresses are read".to_owned());
    }
    let page = open(app, &url)?;
    let start = Instant::now();
    // The old document can still answer for a moment: wait until the navigation has left it.
    std::thread::sleep(POLL);
    let (mut last, mut since) = (usize::MAX, Instant::now());
    loop {
        if start.elapsed() > WAIT {
            break;
        }
        if let Some(state) = eval(&page, STATE) {
            let complete = state[1].as_str() == Some("complete") && state[0].as_str().is_some_and(|h| h.starts_with("http"));
            let length = state[2].as_u64().unwrap_or(0) as usize;
            if !complete || length != last {
                (last, since) = (length, Instant::now());
            } else if length > 0 && since.elapsed() >= SETTLE {
                break;
            }
        }
        std::thread::sleep(POLL);
    }
    Ok(page)
}
