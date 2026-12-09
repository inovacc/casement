//! Each application's own icon, for its Home tile and its tabs (operator, 2026-12-04: "no se muestran los iconos de los apps
//! ni en las pestañas"; 14 of the 46 applications had a mark shipped with Casement, the tabs drew a letter).
//!
//! When a page of a tab finishes loading, the page itself reads its icon: the first `<link rel~=icon>` or `apple-touch-icon`,
//! otherwise `/favicon.ico` of its origin, fetched in the page and handed back as a `data:image/...` address. That script was
//! proven in the live pages on 2026-12-04 before it was written here (`casement --lumi "/tab run ..."`): Jira, a PNG on
//! another host, `data:image/png`, 686 characters, the same after a reload; Gmail `data:image/x-icon`, 36 657; Google
//! Calendar `data:image/x-icon`, 945. The address is kept in `<app data>/icons/<key>.txt`, so Home draws it with no contact
//! to the site. The key is the application's id, or `host-<host>` for a page in the Browser. An icon is read once per key in
//! each run of Casement, which keeps it current without asking a page twice.
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager};
use url::Url;

/// The page's own icon as a data address, or `{ok:false}` with why. 100 KiB is the largest icon read; a data address is a
/// third longer.
const READ: &str = "(async () => { const l = [...document.querySelectorAll('link[rel~=icon],link[rel=apple-touch-icon]')]; \
const href = l.length ? l[0].href : location.origin + '/favicon.ico'; const r = await fetch(href); \
if (!r.ok) return JSON.stringify({ok:false,status:r.status}); const b = await r.blob(); \
if (!b.type.startsWith('image/') || b.size > 102400) return JSON.stringify({ok:false,type:b.type,size:b.size}); \
const d = await new Promise((ok, no) => { const f = new FileReader(); f.onload = () => ok(f.result); f.onerror = no; f.readAsDataURL(b); }); \
return JSON.stringify({ok:true,icon:d}); })()";
const LONGEST: usize = 140_000;

static READ_THIS_RUN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn folder(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("icons"))
}

/// The key of a page: its application's id, or `host-<host>` in the Browser. Only lower-case letters, digits, `.` and `-`.
fn key(application: Option<&str>, url: &Url) -> Option<String> {
    let raw = match application {
        Some(id) if id != "browser" => id.to_owned(),
        _ => format!("host-{}", url.host_str()?.trim_start_matches("www.")),
    };
    let clean = raw.to_ascii_lowercase();
    (!clean.is_empty() && clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).then_some(clean)
}

/// An icon kept only when it is an image data address with base64 text and nothing else. The type may carry parameters:
/// Jira's home page served `data:image/x-icon;charset=utf-8;base64,` (2026-12-04, refused by the first version of this check).
fn acceptable(icon: &str) -> bool {
    let Some(rest) = icon.strip_prefix("data:image/") else { return false };
    let Some((kind, data)) = rest.split_once(";base64,") else { return false };
    icon.len() <= LONGEST
        && !kind.is_empty()
        && !kind.starts_with(';')
        && kind.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | ';' | '='))
        && !data.is_empty()
        && data.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
}

/// Called when a page of tab `tab` has loaded: reads its icon once per key in this run, off the main thread.
pub(crate) fn loaded(app: &AppHandle, tab: u32, page_label: &str, url: &Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    let application = crate::tabs::app_for_page_label(app, page_label);
    let Some(key) = key(application.as_deref(), url) else { return };
    {
        let Ok(mut seen) = READ_THIS_RUN.lock() else { return };
        if !seen.get_or_insert_with(HashSet::new).insert(key.clone()) {
            return;
        }
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(page) = crate::tabs::page_in(&app, tab) else { return };
        let answer = crate::tabs::run_in(&page, READ);
        let read = answer
            .ok()
            .and_then(|v| v.get("value").and_then(|s| s.as_str()).map(str::to_owned))
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
        let icon = read.as_ref().and_then(|v| v.get("icon")).and_then(|i| i.as_str()).filter(|i| acceptable(i));
        let Some(icon) = icon else {
            eprintln!(
                "icons: no icon kept for {key}: {}",
                read.map(|v| v.to_string()).unwrap_or_else(|| "no answer".into()).chars().take(120).collect::<String>()
            );
            if let Ok(mut seen) = READ_THIS_RUN.lock() {
                seen.get_or_insert_with(HashSet::new).remove(&key);
            }
            return;
        };
        let saved = folder(&app).and_then(|dir| {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::write(dir.join(format!("{key}.txt")), icon).map_err(|e| e.to_string())
        });
        match saved {
            Ok(()) => {
                let _ = app.emit("icons-changed", &key);
            }
            Err(e) => eprintln!("icons: the icon of {key} was not kept: {e}"),
        }
    });
}

/// Every icon kept: key to data address.
#[tauri::command]
pub(crate) fn app_icons(app: AppHandle) -> Result<BTreeMap<String, String>, String> {
    let dir = folder(&app)?;
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(out) };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(key) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".txt")) else { continue };
        if let Ok(icon) = std::fs::read_to_string(&path) {
            if acceptable(&icon) {
                out.insert(key.to_owned(), icon);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_keyed_by_its_application_or_its_host() {
        let u = Url::parse("https://www.example.com/a").unwrap();
        assert_eq!(key(Some("gmail"), &u).as_deref(), Some("gmail"));
        assert_eq!(key(Some("browser"), &u).as_deref(), Some("host-example.com"));
        assert_eq!(key(None, &u).as_deref(), Some("host-example.com"));
        assert_eq!(key(Some("a/b"), &u), None);
        assert_eq!(key(Some(""), &u), None);
    }

    #[test]
    fn only_an_image_data_address_is_kept() {
        assert!(acceptable("data:image/png;base64,iVBORw0KGgo="));
        assert!(acceptable("data:image/x-icon;base64,AAAB"));
        assert!(acceptable("data:image/svg+xml;base64,PHN2Zz4="));
        assert!(acceptable("data:image/x-icon;charset=utf-8;base64,AAAB"));
        assert!(!acceptable("data:image/;charset=utf-8;base64,AAAB"));
        assert!(!acceptable("data:image/png;a b;base64,AAAB"));
        assert!(!acceptable("data:text/html;base64,PHNjcmlwdD4="));
        assert!(!acceptable("data:image/png;base64,"));
        assert!(!acceptable("data:image/;base64,AAAA"));
        assert!(!acceptable("data:image/png,<svg onload=x>"));
        assert!(!acceptable("data:image/png;base64,AA\"AA"));
        assert!(!acceptable("https://example.com/i.png"));
        let edge = format!("data:image/png;base64,{}", "A".repeat(LONGEST - "data:image/png;base64,".len()));
        assert!(acceptable(&edge));
        assert!(!acceptable(&format!("{edge}A")));
    }
}
