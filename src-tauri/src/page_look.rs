//! `/tab look`: what the active tab's page measures over three seconds, and two screenshots of it (operator, 2026-12-03: "cuando se
//! abre la página Gupy, ella está toda descalibrada. Se ve que se mueve como intentando ajustarse"). Until this existed a page that
//! would not settle could only be seen through the global desktop hand; this is the application looking at its own tab.
//!
//! Six samples half a second apart: the webview's size and place as the host has them, and the page's own numbers (viewport, document
//! width and height, scroll, zoom, the layout shifts the engine counted since the first sample, the document's age and how it was reached, what the cookie script pressed). Then the hosts of the page's frames
//! and scripts. Read-only: numbers and host names, never a text, a value or a cookie.

use serde_json::{json, Value};
use std::time::Duration;
use tauri::AppHandle;

/// The page's numbers. The first call starts counting layout shifts (with the ones the engine buffered); later calls read the count.
pub(crate) const PROBE: &str = r#"(() => { try {
const d = document.documentElement; if (!d) return JSON.stringify({ document: 'not made yet' }); const b = document.body || d, v = window.visualViewport;
if (!window.__casementLook) { const k = window.__casementLook = { n: 0, sum: 0 }; try { new PerformanceObserver((l) => { for (const e of l.getEntries()) { k.n += 1; k.sum += e.value; } }).observe({ type: 'layout-shift', buffered: true }); } catch (e) { k.n = -1; } }
const k = window.__casementLook, m = document.querySelector('main, [role=main], h1'), r = m ? m.getBoundingClientRect() : null;
return JSON.stringify({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio, cw: d.clientWidth, sw: d.scrollWidth, sh: d.scrollHeight, bw: b.scrollWidth, x: Math.round(scrollX), y: Math.round(scrollY), scale: v ? v.scale : null, zoom: getComputedStyle(d).zoom || null, shifts: k.n, shifted: Math.round(k.sum * 1000) / 1000, nodes: document.getElementsByTagName('*').length, age: Math.round(performance.now()), kept: { cookies_on: navigator.cookieEnabled, cookie_chars: (() => { try { return document.cookie.length; } catch (e) { return 'refused'; } })(), local: (() => { try { return localStorage.length; } catch (e) { return 'refused'; } })(), session: (() => { try { return sessionStorage.length; } catch (e) { return 'refused'; } })() }, refresh: !!document.querySelector('meta[http-equiv="refresh" i]'), lang: navigator.language, worker: !!(navigator.serviceWorker && navigator.serviceWorker.controller), nav: (performance.getEntriesByType('navigation')[0] || {}).type || null, cookies: window.__casementCookies ? window.__casementCookies.status.clicked.map((c) => c.how + ':' + c.label).concat((window.__casementCookies.status.skipped || []).map((c) => 'left:' + c.label)) : null, main: r ? [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)] : null });
} catch (e) { return JSON.stringify({ error: String(e && e.message || e).slice(0, 120) }); } })()"#;

/// The hosts the page's frames and scripts come from, each once with its count, and how many frames are drawn.
pub(crate) const HOSTS: &str = r#"(() => { try {
const count = (list) => { const o = {}; for (const e of list) { let h = '(inline)'; try { if (e.src) h = new URL(e.src, location.href).hostname; } catch (x) { h = '(unreadable)'; } o[h] = (o[h] || 0) + 1; } return o; };
const frames = Array.from(document.querySelectorAll('iframe'));
return JSON.stringify({ host: location.hostname, frames: count(frames), frames_drawn: frames.filter((f) => { const r = f.getBoundingClientRect(); return r.width > 1 && r.height > 1; }).length, scripts: count(document.querySelectorAll('script[src]')) });
} catch (e) { return JSON.stringify({ error: String(e && e.message || e).slice(0, 120) }); } })()"#;

/// `/tab find <text>`: where the page keeps the elements whose whole text is `text` (letter case and outer spaces aside), at most
/// three: each one's tag, id, class, role, whether it is drawn, the shadow roots and frames it sits in, and its ancestors up to
/// eight with the position each has. The names of the page's structure, never another text of it.
pub(crate) fn find_script(text: &str) -> String {
    let wanted = serde_json::to_string(&text.trim().to_lowercase()).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        r#"(() => {{ try {{
const wanted = {wanted}, out = [];
const name = (e) => e.tagName.toLowerCase() + (e.id ? '#' + String(e.id).slice(0, 40) : '') + (typeof e.className === 'string' && e.className ? '.' + e.className.trim().split(/\s+/).slice(0, 3).join('.').slice(0, 60) : '');
const walk = (root, depth) => {{
  for (const e of root.querySelectorAll('*')) {{
    if (e.shadowRoot) walk(e.shadowRoot, depth + 1);
    if (out.length >= 3 || e.children.length > 2) continue;
    const own = Array.from(e.childNodes).filter((n) => n.nodeType === 3).map((n) => n.nodeValue).join(' ').replace(/\s+/g, ' ').trim().toLowerCase();
    if (own !== wanted) continue;
    const r = e.getBoundingClientRect(), up = [];
    for (let a = e.parentElement || (e.getRootNode().host || null), n = 0; a && n < 8; a = a.parentElement || (a.getRootNode().host || null), n += 1) up.push(name(a) + ':' + getComputedStyle(a).position);
    out.push({{ is: name(e), role: e.getAttribute('role'), drawn: r.width > 1 && r.height > 1, shadows: depth, up }});
  }}
}};
walk(document, 0);
return JSON.stringify({{ found: out.length, frames: document.querySelectorAll('iframe').length, top: window === window.top, rows: out }});
}} catch (e) {{ return JSON.stringify({{ error: String(e && e.message || e).slice(0, 120) }}); }} }})()"#
    )
}

const SAMPLES: u32 = 6;
const EVERY: Duration = Duration::from_millis(500);
/// Samples in a row the page may leave unanswered before the look stops. Each waits 5 s (`site_map::run::eval`): on Catho's busy page
/// (2026-12-03) six of them and the hosts held the agent's line queue about 40 s (`B-tab-look-holds-the-agent-queue`).
const MISSES: u32 = 2;

/// Whether the look goes on after a sample, given how many samples in a row the page has left unanswered.
pub(crate) fn goes_on(misses_in_a_row: u32) -> bool {
    misses_in_a_row < MISSES
}

fn look(app: &AppHandle) -> Result<String, String> {
    let page = crate::tabs::active_page(app).ok_or("The active tab shows no page.")?;
    let stamp = ulid::Ulid::new().to_string();
    let folder = crate::agent_lumi::folder();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let shot = |name: &str| -> Option<String> {
        let path = folder.join(format!("look-{stamp}-{name}.png"));
        crate::site_map::run::screenshot(&page).ok().and_then(|png| std::fs::write(&path, png).ok()).map(|()| path.display().to_string())
    };
    let first = shot("a");
    let mut samples = Vec::new();
    let mut misses = 0u32;
    for n in 0..SAMPLES {
        if n > 0 {
            std::thread::sleep(EVERY);
        }
        let host = json!({ "size": page.size().ok().map(|s| [s.width, s.height]), "at": page.position().ok().map(|p| [p.x, p.y]) });
        let inside = crate::site_map::run::eval(&page, PROBE).unwrap_or_else(|e| {
            misses += 1;
            json!({ "error": e })
        });
        if inside.get("error").is_none() {
            misses = 0;
        }
        samples.push(json!({ "host": host, "page": inside }));
        if !goes_on(misses) {
            break;
        }
    }
    let stopped = !goes_on(misses);
    // a page that left two samples in a row unanswered is not asked for its hosts either
    let hosts = if stopped {
        json!({ "error": "not asked: the page did not answer" })
    } else {
        crate::site_map::run::eval(&page, HOSTS).unwrap_or_else(|e| json!({ "error": e }))
    };
    let last = shot("b");
    let address = page.url().map(|u| format!("{}{}", u.host_str().unwrap_or_default(), u.path())).unwrap_or_default();
    let taken = u32::try_from(samples.len()).unwrap_or(SAMPLES);
    let mut lines = vec![if stopped {
        format!("Looked at {address}: stopped after {taken} of {SAMPLES} samples, the page did not answer {MISSES} in a row.")
    } else {
        format!("Looked at {address} for {} ms.", EVERY.as_millis() * u128::from(SAMPLES - 1))
    }];
    lines.extend(samples.iter().map(Value::to_string));
    lines.push(hosts.to_string());
    lines.push(format!("Screenshots: {} · {}", first.as_deref().unwrap_or("none"), last.as_deref().unwrap_or("none")));
    Ok(lines.join("\n"))
}

fn find(app: &AppHandle, text: &str) -> Result<String, String> {
    if text.trim().is_empty() || text.len() > 80 {
        return Err("Use /tab find <the whole text of a control, at most 80 characters>.".to_owned());
    }
    let page = crate::tabs::active_page(app).ok_or("The active tab shows no page.")?;
    crate::site_map::run::eval(&page, &find_script(text)).map(|v| v.to_string())
}

#[tauri::command]
pub(crate) async fn tab_look(find_text: Option<String>, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || match find_text {
        Some(text) => find(&app, &text),
        None => look(&app),
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_reads_numbers_and_host_names_and_never_a_text_a_value_or_a_cookie() {
        let finder = find_script("Aceitar \"x\"");
        assert!(finder.contains(r#"const wanted = "aceitar \"x\"","#), "the text goes in as a JSON string, lower case");
        for script in [PROBE, HOSTS, finder.as_str()] {
            // what the page keeps is only counted: the length of its cookie text and the number of its storage entries
            for banned in [
                "document.cookie;",
                "document.cookie)",
                "getItem",
                ".key(",
                ".value,",
                "fetch(",
                "XMLHttpRequest",
                ".click(",
                "innerHTML",
                "innerText",
                "textContent",
            ] {
                assert!(!script.contains(banned), "{banned}");
            }
        }
    }

    #[test]
    fn the_look_stops_once_the_page_left_two_samples_in_a_row_unanswered() {
        assert!(goes_on(0) && goes_on(1));
        assert!(!goes_on(2) && !goes_on(3));
    }
}
