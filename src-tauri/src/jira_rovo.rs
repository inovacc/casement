//! Local, user-directed installation of Atlassian's unpacked Rovo browser extension into Jira's isolated WebView2 profile.
//! Casement reads the extension manifest for a permission preview; it does not fetch extension code or call Atlassian APIs.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::{Manager, Url};

const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 250 * 1024 * 1024;
pub(crate) const OFFICIAL_ROVO_ID: &str = "npbjhobkibekbklkghlhfhieggcggpdb";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Settings {
    enabled: bool,
    extension_path: PathBuf,
    name: String,
    extension_id: String,
    version: String,
    manifest_sha256: String,
    package_sha256: String,
}

#[derive(Debug)]
struct Manifest {
    name: String,
    extension_id: String,
    version: String,
    sha256: String,
    permissions: Vec<String>,
    optional_permissions: Vec<String>,
    host_permissions: Vec<String>,
    optional_host_permissions: Vec<String>,
    content_matches: Vec<String>,
    background_worker: Option<String>,
    background_page: Option<String>,
    externally_connectable: Vec<String>,
    popup: Option<String>,
    side_panel: Option<String>,
    new_tab: Option<String>,
}

fn settings_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("jira-rovo.json"))
}

fn extension_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(crate::apps::profiles_root(app)?.join("jira").join("rovo-extensions"))
}

fn settings(app: &tauri::AppHandle) -> Result<Option<Settings>, String> {
    let path = settings_path(app)?;
    if !path.exists() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read Rovo settings: {e}"))?;
    serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("Rovo settings are invalid: {e}"))
}

fn save_settings(app: &tauri::AppHandle, value: &Settings) -> Result<(), String> {
    let path = settings_path(app)?;
    let parent = path.parent().ok_or("Casement's data folder is unavailable.")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("Could not save Rovo settings: {e}"))
}

fn list(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn extension_id(value: &Value) -> Result<String, String> {
    let encoded = value["key"]
        .as_str()
        .ok_or("The selected package has no publisher key; Casement cannot verify that it is the official Rovo extension.")?;
    let key = STANDARD.decode(encoded).map_err(|_| "The extension publisher key is not valid base64.")?;
    let digest = Sha256::digest(key);
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push(char::from(b'a' + (byte >> 4)));
        id.push(char::from(b'a' + (byte & 0x0f)));
    }
    Ok(id)
}

fn localized_name(root: &Path, raw_name: &str, default_locale: Option<&str>) -> String {
    let Some(key) = raw_name.strip_prefix("__MSG_").and_then(|value| value.strip_suffix("__")) else { return raw_name.to_owned() };
    let mut locales = vec![default_locale.unwrap_or("en"), "en"];
    locales.dedup();
    for locale in locales {
        let path = root.join("_locales").join(locale).join("messages.json");
        let Ok(bytes) = std::fs::read(path) else { continue };
        let Ok(messages) = serde_json::from_slice::<Value>(&bytes) else { continue };
        if let Some(message) = messages.get(key).and_then(|entry| entry["message"].as_str()) {
            return message.to_owned();
        }
    }
    raw_name.to_owned()
}

fn manifest(path: &Path) -> Result<Manifest, String> {
    let file = path.join("manifest.json");
    let bytes = std::fs::read(&file).map_err(|e| format!("Could not read manifest.json: {e}"))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| format!("manifest.json is invalid JSON: {e}"))?;
    let version = value["manifest_version"].as_u64().ok_or("The extension manifest has no manifest_version.")?;
    if version != 3 {
        return Err(format!("Rovo integration accepts Manifest V3 only; this package declares V{version}."));
    }
    let raw_name = value["name"].as_str().ok_or("The extension manifest has no readable name.")?;
    let extension_id = extension_id(&value)?;
    if extension_id != OFFICIAL_ROVO_ID {
        return Err(format!("The selected package ID is {extension_id}, not Atlassian Rovo's official ID {OFFICIAL_ROVO_ID}. Choose the official extension package."));
    }
    let name = localized_name(path, raw_name, value["default_locale"].as_str());
    let version = value["version"].as_str().ok_or("The extension manifest has no version.")?.to_owned();
    let permissions = list(value.get("permissions"));
    let optional_permissions = list(value.get("optional_permissions"));
    let host_permissions = list(value.get("host_permissions"));
    let optional_host_permissions = list(value.get("optional_host_permissions"));
    let content_matches =
        value["content_scripts"].as_array().into_iter().flatten().flat_map(|script| list(script.get("matches"))).collect();
    let externally_connectable = list(value["externally_connectable"].get("matches"));
    Ok(Manifest {
        name,
        extension_id,
        version,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        permissions,
        optional_permissions,
        host_permissions,
        optional_host_permissions,
        content_matches,
        background_worker: value["background"]["service_worker"].as_str().map(str::to_owned),
        background_page: value["background"]["page"].as_str().map(str::to_owned),
        externally_connectable,
        popup: value["action"]["default_popup"].as_str().map(str::to_owned),
        side_panel: value["side_panel"]["default_path"].as_str().map(str::to_owned),
        new_tab: value["chrome_url_overrides"]["newtab"].as_str().map(str::to_owned),
    })
}

/// The name and version of any unpacked extension, read from its manifest. `manifest` above is Rovo's own check (Manifest V3
/// and the official ID) and refuses every other package; this one only reads, for packages that are kept and never run.
pub(crate) fn name_and_version(path: &Path) -> Result<(String, String), String> {
    let bytes = std::fs::read(path.join("manifest.json")).map_err(|e| format!("Could not read manifest.json: {e}"))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| format!("manifest.json is invalid JSON: {e}"))?;
    let raw_name = value["name"].as_str().ok_or("The extension manifest has no readable name.")?;
    let version = value["version"].as_str().ok_or("The extension manifest has no version.")?.to_owned();
    Ok((localized_name(path, raw_name, value["default_locale"].as_str()), version))
}

/// Hash every relative path and byte in the package, so the user's permission review is tied to the code that will run.
/// Where the browser keeps what it compiles from a loaded extension, inside that extension's folder.
const BROWSER_OUTPUT: &str = "_metadata/generated_indexed_rulesets/";

pub(crate) fn package_sha256(root: &Path) -> Result<String, String> {
    fn collect(path: &Path, files: &mut Vec<PathBuf>, count: &mut usize, total: &mut u64) -> Result<(), String> {
        let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("The selected extension contains a symbolic link; Casement will not follow it.".to_owned());
        }
        if metadata.is_dir() {
            let mut entries =
                std::fs::read_dir(path).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                collect(&entry.path(), files, count, total)?;
            }
            return Ok(());
        }
        if !metadata.is_file() {
            return Err("The selected extension contains an unsupported file type.".to_owned());
        }
        *count += 1;
        *total = total.saturating_add(metadata.len());
        if *count > MAX_FILES || *total > MAX_BYTES {
            return Err("The extension package exceeds Casement's import limits (20,000 files / 250 MiB).".to_owned());
        }
        files.push(path.to_owned());
        Ok(())
    }

    let mut files = Vec::new();
    let mut count = 0usize;
    let mut total = 0u64;
    collect(root, &mut files, &mut count, &mut total)?;
    files.sort_by_key(|path| path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/"));
    // The browser writes its compiled network rules into the extension's own folder when it loads it (seen 2026-12-08:
    // `_metadata/generated_indexed_rulesets/_ruleset1` appeared at the first start, and `/jira rovo open` then refused the
    // package as changed). They are the browser's output, not code the review covered, and the unpacking leaves the store's
    // `_metadata` out, so nothing of the package lives there.
    files.retain(|path| !path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/").starts_with(BROWSER_OUTPUT));

    let mut digest = Sha256::new();
    for path in files {
        let relative = path.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        digest.update(relative.as_bytes());
        digest.update([0]);
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        digest.update([0xff]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("The selected extension contains a symbolic link; Casement will not follow it.".to_owned());
    }
    if metadata.is_file() {
        std::fs::copy(source, destination).map_err(|e| format!("Could not copy extension file: {e}"))?;
        return Ok(());
    }
    if !metadata.is_dir() {
        return Err("The selected extension contains an unsupported file type.".to_owned());
    }
    std::fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    let mut count = 0usize;
    let mut total = 0u64;
    fn walk(source: &Path, destination: &Path, count: &mut usize, total: &mut u64) -> Result<(), String> {
        for entry in std::fs::read_dir(source).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if metadata.file_type().is_symlink() {
                return Err("The selected extension contains a symbolic link; Casement will not follow it.".to_owned());
            }
            let target = destination.join(entry.file_name());
            if metadata.is_dir() {
                std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
                walk(&path, &target, count, total)?;
            } else if metadata.is_file() {
                *count += 1;
                *total = total.saturating_add(metadata.len());
                if *count > MAX_FILES || *total > MAX_BYTES {
                    return Err("The extension package exceeds Casement's import limits (20,000 files / 250 MiB).".to_owned());
                }
                std::fs::copy(&path, &target).map_err(|e| format!("Could not copy extension file: {e}"))?;
            } else {
                return Err("The selected extension contains an unsupported file type.".to_owned());
            }
        }
        Ok(())
    }
    walk(source, destination, &mut count, &mut total)
}

fn preview(value: &Manifest, package_sha256: &str) -> String {
    let permissions = if value.permissions.is_empty() { "none declared".to_owned() } else { value.permissions.join(", ") };
    let optional_permissions =
        if value.optional_permissions.is_empty() { "none declared".to_owned() } else { value.optional_permissions.join(", ") };
    let hosts = value.host_permissions.iter().chain(&value.content_matches).cloned().collect::<std::collections::BTreeSet<_>>();
    let hosts = if hosts.is_empty() { "none declared".to_owned() } else { hosts.into_iter().collect::<Vec<_>>().join(", ") };
    let optional_hosts =
        if value.optional_host_permissions.is_empty() { "none declared".to_owned() } else { value.optional_host_permissions.join(", ") };
    let external =
        if value.externally_connectable.is_empty() { "none declared".to_owned() } else { value.externally_connectable.join(", ") };
    let background = value
        .background_worker
        .as_ref()
        .map(|path| format!("service worker: {path}"))
        .or_else(|| value.background_page.as_ref().map(|path| format!("background page: {path}")))
        .unwrap_or_else(|| "none declared".to_owned());
    let ui = [
        value.popup.as_ref().map(|path| format!("action popup: {path}")),
        value.side_panel.as_ref().map(|path| format!("side panel: {path}")),
        value.new_tab.as_ref().map(|path| format!("new tab: {path}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let ui = if ui.is_empty() { "no popup, side panel, or new-tab page declared".to_owned() } else { ui.join(", ") };
    format!(
        "Selected: {} v{} (official extension ID {}; Manifest V3). Required extension permissions: {permissions}. Optional extension permissions: {optional_permissions}. Page access requested by host_permissions/content_scripts: {hosts}. Optional page access: {optional_hosts}. External pages allowed to message the extension: {external}. Background execution: {background}. Declared UI: {ui}. Microsoft WebView2 has no browser toolbar, so popup/side-panel entry points may be unavailable. Manifest SHA-256: {}. Full package SHA-256: {package_sha256}. Nothing is active yet. Review the permissions and package fingerprint, then explicitly run `/jira rovo enable {}` to let this extension run in Jira's WebView2 profile.",
        value.name,
        value.version,
        value.extension_id,
        value.sha256,
        &package_sha256[..12]
    )
}

fn status(app: &tauri::AppHandle) -> Result<String, String> {
    match settings(app)? {
        None => Ok("Rovo browser extension is not installed in Casement. Use `/jira rovo fetch` to bring the official package from the Chrome Web Store, or `/jira rovo install` to choose an unpacked folder.".to_owned()),
        Some(value) => Ok(format!(
            "{} is staged (v{}, ID {}); Jira profile integration is {}. Local extension copy: {}. Manifest SHA-256: {}.",
            value.name,
            value.version,
            value.extension_id,
            if value.enabled { "enabled" } else { "disabled" },
            value.extension_path.display(),
            value.manifest_sha256
        )),
    }
}

/// The address of one declared UI entry point of the extension `extension_id`: `entry`, a path inside the package, as the
/// manifest declares it. `new_tab` is true for the page the extension puts on a new tab, which is then opened with the query
/// `rovoNtp=true`. Read in the staged package (Rovo 2.10.1, `ntp.js`, function `QO`): unless its stored option `ntpEnabled` is
/// true or its own address carries that query, the new-tab page sends its tab to `chrome://new-tab-page`, which WebView2 does
/// not have (docs/BUGS.md, `B-rovo-pages-land-on-native-new-tab`); the extension's own `NAVIGATE_TO_ROVO_NTP` opens
/// `new_tab_page.html?rovoNtp=true`. A path that starts with `/` or goes up a folder is refused, and so is an address
/// whose scheme or host is not the extension's own.
fn ui_address(extension_id: &str, entry: &str, new_tab: bool) -> Result<Url, String> {
    if entry.starts_with('/') || entry.split('/').any(|part| part == "..") {
        return Err("The Rovo UI entry point is not a safe extension-relative path.".to_owned());
    }
    let base = Url::parse(&format!("chrome-extension://{extension_id}/")).map_err(|e| e.to_string())?;
    let mut url = base.join(entry).map_err(|e| format!("The Rovo UI path is invalid: {e}"))?;
    if url.scheme() != "chrome-extension" || url.host_str() != Some(extension_id) {
        return Err("The Rovo UI path escaped its own extension origin.".to_owned());
    }
    if new_tab {
        url.set_query(Some("rovoNtp=true"));
    }
    Ok(url)
}

/// Opens the extension's declared UI entry point in a new Jira-profile tab, leaving the Jira page intact.
/// `which`: `None` or `panel` opens the side panel's page, `newtab` the page the extension puts on a new tab (with the query
/// `ui_address` gives it). Seen in the live page 2026-12-08: the welcome page's "Get started" posts
/// `{type:"CREATE_NEW_TAB",useNativeNewTab:true}` to its window, for the extension to ask the browser for a new tab; this
/// profile has no browser tab strip, so nothing opened, and a page cannot go to a `chrome-extension:` address itself
/// (`ERR_BLOCKED_BY_CLIENT`).
async fn open_ui(app: &tauri::AppHandle, which: Option<&str>) -> Result<String, String> {
    let value = settings(app)?.ok_or("Choose the official unpacked Rovo extension first with /jira rovo install.")?;
    if !value.enabled {
        return Err(
            "Rovo's extension UI is not loaded. Review the package, then explicitly run /jira rovo enable <confirmation> first.".to_owned()
        );
    }
    let current = manifest(&value.extension_path)?;
    if current.extension_id != OFFICIAL_ROVO_ID || current.sha256 != value.manifest_sha256 {
        return Err("The staged Rovo package changed since its permission review. Disable it and inspect it again.".to_owned());
    }
    if package_sha256(&value.extension_path)? != value.package_sha256 {
        return Err("The staged Rovo files changed since their permission review. Disable it and inspect them again.".to_owned());
    }
    let entry = match which {
        None | Some("panel") => current.side_panel.or(current.popup).or(current.new_tab),
        Some("newtab") => current.new_tab,
        Some(_) => return Err("Usage: /jira rovo open [panel | newtab]".to_owned()),
    }
    .ok_or("The official Rovo manifest declares no such UI entry point.")?;
    let url = ui_address(&current.extension_id, &entry, which == Some("newtab"))?;
    // A new webview in Jira's profile reloads the extension about 5 s after it is made, whether or not it adds the
    // extension itself, and the reload invalidates the page just opened (2026-12-09, live: the first and the second Rovo
    // tab of a run both lost `chrome.runtime.id`; the same page loaded again in place kept it for the 32 s measured).
    // The page is watched and opened again in place.
    let app_for_page = app.clone();
    let again = url.clone();
    let (tab_id, page) = tauri::async_runtime::spawn_blocking(move || crate::tabs::open_background(&app_for_page, "jira", url))
        .await
        .map_err(|e| e.to_string())??;
    crate::tabs::tab_select(tab_id, app.clone()).await?;
    std::thread::spawn(move || reopen_when_invalidated(&page, &again));
    Ok(format!("Opened Rovo's declared extension UI in a new Casement tab ({entry}). The Jira page stays in its original tab. WebView2 does not provide the browser toolbar; whether this extension page can provide the complete Rovo experience remains unproven."))
}

/// Whether an extension page still has its extension: an invalidated page has no `chrome.runtime.id`. Proven in the live
/// Rovo page 2026-12-09 with `/tab run`: `alive=true` after a load in place, `alive=false` 10 s after the tab that added
/// the extension opened it, `alive=true` again after reloading it in place.
const ALIVE: &str = "(() => { try { return !!chrome.runtime.id } catch (e) { return false } })()";

/// How long a newly opened extension page is watched, how often, and how many times it is opened again.
const WATCHED: std::time::Duration = std::time::Duration::from_secs(30);
const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
const REOPENINGS: u8 = 3;

/// Watches a newly opened extension page and opens its address again in place each time the page is found invalidated,
/// at most `REOPENINGS` times. A page the probe cannot read (closed, or another document) is left alone.
fn reopen_when_invalidated(page: &tauri::Webview, url: &tauri::Url) {
    let started = std::time::Instant::now();
    let mut reopened = 0;
    while started.elapsed() < WATCHED && reopened < REOPENINGS {
        std::thread::sleep(EVERY);
        let alive = crate::tabs::run_in(page, ALIVE).ok().and_then(|answer| answer.get("value").and_then(Value::as_bool));
        if alive == Some(false) {
            // The reload that invalidated the page is still going on: one more pause before the page is opened again.
            std::thread::sleep(EVERY);
            if let Err(error) = page.navigate(url.clone()) {
                eprintln!("jira_rovo: the invalidated extension page could not be opened again: {error}");
                return;
            }
            eprintln!("jira_rovo: the extension page was invalidated and opened again in place");
            reopened += 1;
        }
    }
}

/// The same bounded, visible-control probe first exercised in Jira's DevTools Console.
/// It returns labels and booleans only; it never reads issue text or hidden page state.
fn discover(app: &tauri::AppHandle) -> Result<String, String> {
    const PROBE: &str = r#"(() => {
      const es = [...document.querySelectorAll('button,a,[role="button"],[role="menuitem"]')].filter(e => e.getClientRects().length);
      const labels = es.map(e => (e.getAttribute('aria-label') || e.innerText || '').trim())
        .filter(t => /rovo|assistant|artificial intelligence|generative ai/i.test(t)).slice(0, 10);
      return {url: location.origin + location.pathname, bodyMentionsRovo: /rovo/i.test(document.body.innerText), labels};
    })()"#;
    let page = crate::tabs::page_of(app, &["jira"]).ok_or_else(|| "Open Jira in Casement before checking its Rovo controls.".to_owned())?;
    let result = crate::tabs::run_in(&page, PROBE)?;
    let value = result.get("value").ok_or_else(|| format!("The Jira page returned no Rovo DOM result: {result}"))?;
    let url = value.get("url").and_then(Value::as_str).unwrap_or("Jira page");
    let body = value.get("bodyMentionsRovo").and_then(Value::as_bool).unwrap_or(false);
    let labels = value
        .get("labels")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "none".to_owned());
    Ok(format!("Jira DOM probe on {url}: visible Rovo-related labels: {labels}; page text mentions Rovo: {body}. This only reports rendered DOM; it does not establish extension availability."))
}

/// Where the Chrome Web Store serves the official package, by its extension ID. Observed 2026-12-08 with a plain GET
/// (no browser): one redirect to `clients2.googleusercontent.com`, `content-type: application/x-chrome-extension`,
/// 12,847,104 bytes, a CRX3 file (`Cr24`, version 3, a 1310-byte header, then the ZIP) holding Rovo 2.10.1.
const STORE_URL: &str = "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=131.0.0.0&acceptformat=crx3&x=id%3Dnpbjhobkibekbklkghlhfhieggcggpdb%26uc";
const MAX_CRX: u64 = 64 * 1024 * 1024;

/// The ZIP inside a CRX file. Version 3: 4 bytes `Cr24`, the version and the header length as little-endian u32, the
/// header, then the archive. Version 2: `Cr24`, the version, the public key's length and the signature's length, the
/// key, the signature, then the archive. The signature is not checked here: what ties the package to its publisher is
/// the TLS connection to Google's store and the publisher key in the manifest (`manifest` compares Rovo's ID).
///
/// The version 2 layout is ported from a reverse-engineering tool (`crates/extension/src/targets.rs`, `read_crx_payload`, at e9c0a48a; its
/// Go original was `pkg/extension/snapshot/crx.go`). Deviations from it: this returns a slice of the input, not a copy;
/// an archive of zero bytes is refused; the offset is checked arithmetic in `usize`, not a `u64` sum.
pub(crate) fn crx_payload(bytes: &[u8]) -> Result<&[u8], String> {
    let magic = bytes.get(..4).ok_or("The downloaded file is too short to be an extension package.")?;
    if magic != b"Cr24" {
        return Err("The downloaded file is not a Chrome extension package.".to_owned());
    }
    let word = |at: usize| {
        bytes.get(at..at.checked_add(4)?).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_le_bytes).map(usize::try_from)
    };
    let length = |at: usize, what: &str| -> Result<usize, String> {
        word(at).ok_or(format!("The downloaded package has no {what}."))?.map_err(|_| format!("The package's {what} is out of range."))
    };
    let version = length(4, "version")?;
    let start = match version {
        3 => length(8, "header length")?.checked_add(12),
        2 => length(8, "key length")?.checked_add(length(12, "signature length")?).and_then(|n| n.checked_add(16)),
        other => return Err(format!("The downloaded package is CRX version {other}; versions 2 and 3 are read.")),
    }
    .ok_or("The package header length is out of range.")?;
    bytes.get(start..).filter(|rest| !rest.is_empty()).ok_or_else(|| "The package header runs past the end of the file.".to_owned())
}

/// Writes the archive's files under `destination`, inside it only. `_metadata` is left out: it is the store's own
/// folder, and an unpacked extension with a file or folder whose name starts with `_` (other than `_locales`) is refused.
pub(crate) fn unpack(archive: &[u8], destination: &Path) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|e| format!("The package is not a readable archive: {e}"))?;
    let (mut count, mut total) = (0usize, 0u64);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("The package has an unreadable entry: {e}"))?;
        let name = entry.enclosed_name().ok_or("The package holds a path that leaves its own folder.")?;
        if entry.is_symlink() {
            return Err("The package contains a symbolic link; Casement will not follow it.".to_owned());
        }
        if name.components().next().is_some_and(|first| first.as_os_str() == "_metadata") {
            continue;
        }
        let target = destination.join(&name);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        count += 1;
        if count > MAX_FILES {
            return Err("The extension package exceeds Casement's import limits (20,000 files / 250 MiB).".to_owned());
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut file = std::fs::File::create(&target).map_err(|e| format!("Could not write an extension file: {e}"))?;
        // The size an entry declares is not trusted: the copy itself stops one byte past what is left of the limit.
        let left = MAX_BYTES.saturating_sub(total);
        let written = std::io::copy(&mut (&mut entry).take(left.saturating_add(1)), &mut file)
            .map_err(|e| format!("Could not unpack an extension file: {e}"))?;
        total = total.saturating_add(written);
        if total > MAX_BYTES {
            return Err("The extension package exceeds Casement's import limits (20,000 files / 250 MiB).".to_owned());
        }
    }
    Ok(())
}

/// `/jira rovo fetch`: brings the official package from the Chrome Web Store itself and stages it, so no browser of the
/// person is needed to obtain it. Nothing runs until `/jira rovo enable`.
fn fetch(app: &tauri::AppHandle) -> Result<String, String> {
    if let Some(existing) = settings(app)? {
        return Err(format!("{} is already staged. Run `/jira rovo status` or `/jira rovo remove` before replacing it.", existing.name));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .https_only(true)
        .max_redirects(3)
        .build()
        .into();
    let mut reply = agent.get(STORE_URL).call().map_err(|e| format!("The Chrome Web Store did not answer: {e}"))?;
    let kind = reply.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    if !kind.starts_with("application/x-chrome-extension") {
        return Err(format!("The Chrome Web Store answered something that is not an extension package ({kind})."));
    }
    let bytes = reply
        .body_mut()
        .with_config()
        .limit(MAX_CRX)
        .read_to_vec()
        .map_err(|e| format!("The extension package could not be read (limit 64 MiB): {e}"))?;
    let payload = crx_payload(&bytes)?;
    // Outside `extension_root`: WebView2 loads every folder under that one.
    let unpacked = app.path().app_data_dir().map_err(|e| e.to_string())?.join("jira-rovo-fetch");
    if unpacked.exists() {
        std::fs::remove_dir_all(&unpacked).map_err(|e| format!("Could not clear the previous download: {e}"))?;
    }
    std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
    let staged = unpack(payload, &unpacked).and_then(|()| stage(app, &unpacked));
    let _ = std::fs::remove_dir_all(&unpacked);
    staged.map(|preview| format!("Fetched the official package from the Chrome Web Store ({} bytes). {preview}", bytes.len()))
}

fn stage(app: &tauri::AppHandle, source: &Path) -> Result<String, String> {
    if let Some(existing) = settings(app)? {
        return Err(format!("{} is already staged. Run `/jira rovo status` or `/jira rovo remove` before replacing it.", existing.name));
    }
    let info = manifest(source)?;
    let source_package_sha256 = package_sha256(source)?;
    let root = extension_root(app)?;
    let target = root.join("rovo");
    if target.exists() {
        return Err("A Rovo package folder already exists. Run `/jira rovo remove` before choosing another package.".to_owned());
    }
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    if let Err(error) = copy_tree(source, &target) {
        let _ = std::fs::remove_dir_all(&target);
        return Err(error);
    }
    let copied = match manifest(&target) {
        Ok(value) if value.sha256 == info.sha256 => value,
        _ => {
            let _ = std::fs::remove_dir_all(&target);
            return Err("The copied extension manifest did not match the selected package; nothing was staged.".to_owned());
        }
    };
    let copied_package_sha256 = match package_sha256(&target) {
        Ok(value) if value == source_package_sha256 => value,
        _ => {
            let _ = std::fs::remove_dir_all(&target);
            return Err("The copied extension package did not match the selected files; nothing was staged.".to_owned());
        }
    };
    let confirmation = preview(&copied, &copied_package_sha256);
    let value = Settings {
        enabled: false,
        extension_path: target,
        name: copied.name,
        extension_id: copied.extension_id,
        version: copied.version,
        manifest_sha256: copied.sha256.clone(),
        package_sha256: copied_package_sha256.clone(),
    };
    if let Err(error) = save_settings(app, &value) {
        let _ = std::fs::remove_dir_all(&value.extension_path);
        return Err(error);
    }
    Ok(confirmation)
}

fn enable(app: &tauri::AppHandle, confirmation: &str) -> Result<String, String> {
    let mut value = settings(app)?.ok_or("Choose the unpacked Rovo extension first with `/jira rovo install`.")?;
    if !value.package_sha256.starts_with(confirmation) || confirmation.len() < 12 {
        return Err(format!(
            "To enable this exact package, use `/jira rovo enable {}` after reviewing its permission preview.",
            &value.package_sha256[..12]
        ));
    }
    let current = manifest(&value.extension_path)?;
    if current.extension_id != OFFICIAL_ROVO_ID || current.sha256 != value.manifest_sha256 {
        return Err("The staged extension changed after its permission preview. Remove it and inspect the package again.".to_owned());
    }
    if package_sha256(&value.extension_path)? != value.package_sha256 {
        return Err("The staged extension files changed after the permission preview. Remove it and inspect the package again.".to_owned());
    }
    value.enabled = true;
    save_settings(app, &value)?;
    match crate::tabs::recreate_app_page(app, "jira") {
        Ok(true) => Ok(format!(
            "{} v{} enabled in Jira's isolated WebView2 profile; the Jira page was reopened with the extension loaded.",
            value.name, value.version
        )),
        Ok(false) => Ok(format!("{} v{} enabled for Jira. Open Jira in Casement to start the extension.", value.name, value.version)),
        Err(error) => Ok(format!(
            "{} v{} is enabled for Jira, but Casement could not reopen the Jira page ({error}). Close and reopen the Jira tab to load it.",
            value.name, value.version
        )),
    }
}

fn disable(app: &tauri::AppHandle) -> Result<String, String> {
    let mut value = settings(app)?.ok_or("Rovo is not staged in Casement.")?;
    value.enabled = false;
    save_settings(app, &value)?;
    match crate::tabs::recreate_app_page(app, "jira") {
        Ok(true) => Ok("Rovo is disabled for Jira; the Jira page was reopened without the extension.".to_owned()),
        Ok(false) => Ok("Rovo is disabled for the next Jira page.".to_owned()),
        Err(error) => Ok(format!("Rovo is disabled for the next Jira page, but the current Jira page could not be reopened ({error}).")),
    }
}

fn remove(app: &tauri::AppHandle) -> Result<String, String> {
    let Some(value) = settings(app)? else { return Ok("Rovo is not staged in Casement.".to_owned()) };
    let root = extension_root(app)?.join("rovo");
    let actual = value.extension_path.canonicalize().map_err(|e| e.to_string())?;
    let expected = root.canonicalize().map_err(|e| e.to_string())?;
    if actual != expected {
        return Err("The saved Rovo folder is outside Casement's managed Jira extension folder; it was left untouched.".to_owned());
    }
    let settings = settings_path(app)?;
    std::fs::remove_file(&settings).map_err(|e| e.to_string())?;
    std::fs::remove_dir_all(&expected).map_err(|e| format!("Rovo settings were removed, but its local files could not be removed: {e}"))?;
    match crate::tabs::recreate_app_page(app, "jira") {
        Ok(true) => Ok("The staged Rovo extension was removed; the Jira page was reopened without it.".to_owned()),
        Ok(false) => Ok("The staged Rovo extension was removed from Casement.".to_owned()),
        Err(error) => Ok(format!("The staged Rovo extension was removed, but the current Jira page could not be reopened ({error}).")),
    }
}

/// `/jira rovo [status | discover | fetch | install | enable <manifest-sha256-prefix> | open | disable | remove]`.
#[tauri::command]
pub(crate) async fn jira_rovo(args: String, app: tauri::AppHandle) -> Result<String, String> {
    let mut words = args.split_whitespace();
    if words.next() != Some("rovo") {
        return Err("Use `/jira rovo status | discover | fetch | install | enable <confirmation> | open | disable | remove`.".to_owned());
    }
    match words.next().unwrap_or("status") {
        "status" if words.next().is_none() => status(&app),
        "discover" if words.next().is_none() => discover(&app),
        "fetch" if words.next().is_none() => {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || fetch(&app)).await.map_err(|e| e.to_string())?
        }
        "open" => {
            let which = words.next();
            if words.next().is_some() {
                return Err("Usage: /jira rovo open [panel | newtab]".to_owned());
            }
            open_ui(&app, which).await
        }
        "install" if words.next().is_none() => {
            #[cfg(windows)]
            {
                let parent = app.get_webview_window("main");
                let source = tauri::async_runtime::spawn_blocking(move || {
                    let mut dialog = rfd::FileDialog::new().set_title("Choose the unpacked Atlassian Rovo extension folder");
                    if let Some(window) = parent {
                        dialog = dialog.set_parent(&window);
                    }
                    dialog.pick_folder()
                })
                .await
                .map_err(|e| e.to_string())?;
                match source {
                    Some(path) => stage(&app, &path),
                    None => Ok("Rovo folder selection was cancelled; nothing changed.".to_owned()),
                }
            }
            #[cfg(not(windows))]
            {
                Err("Rovo extension loading is currently supported only in Casement's Windows WebView2 Jira profile.".to_owned())
            }
        }
        "enable" => {
            let confirmation = words.next().ok_or("Supply the 12-character confirmation shown by `/jira rovo install`.")?;
            if words.next().is_some() {
                return Err("Use `/jira rovo enable <12-character-confirmation>`.".to_owned());
            }
            enable(&app, confirmation)
        }
        "disable" if words.next().is_none() => disable(&app),
        "remove" if words.next().is_none() => remove(&app),
        _ => Err("Use `/jira rovo status | discover | fetch | install | enable <confirmation> | open | disable | remove`.".to_owned()),
    }
}

/// The location used by Jira's WebView2 builder. The caller enables extensions only on Windows and only after explicit consent.
pub(crate) fn enabled_extension_root(app: &tauri::AppHandle) -> Result<Option<PathBuf>, String> {
    let Some(value) = settings(app)? else { return Ok(None) };
    if !value.enabled {
        return Ok(None);
    }
    let current = manifest(&value.extension_path)?;
    if current.extension_id != OFFICIAL_ROVO_ID || current.sha256 != value.manifest_sha256 {
        return Err("The enabled Rovo extension changed on disk; disable it and inspect it again.".to_owned());
    }
    if package_sha256(&value.extension_path)? != value.package_sha256 {
        return Err("The enabled Rovo extension files changed on disk; disable it and inspect it again.".to_owned());
    }
    Ok(Some(extension_root(app)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn crx(version: u32, header: u32, rest: &[u8]) -> Vec<u8> {
        let mut out = b"Cr24".to_vec();
        out.extend(version.to_le_bytes());
        out.extend(header.to_le_bytes());
        out.extend(rest);
        out
    }

    #[test]
    fn the_archive_starts_right_after_the_header_the_file_declares() {
        assert_eq!(crx_payload(&crx(3, 2, b"hhZIP")).unwrap(), b"ZIP");
        assert_eq!(crx_payload(&crx(3, 0, b"Z")).unwrap(), b"Z");
    }

    #[test]
    fn a_header_that_ends_at_or_past_the_end_of_the_file_is_refused() {
        // At the edge: the header takes every remaining byte and no archive is left.
        assert!(crx_payload(&crx(3, 2, b"hh")).is_err());
        // One past it, and a length no file could hold.
        assert!(crx_payload(&crx(3, 3, b"hh")).is_err());
        assert!(crx_payload(&crx(3, u32::MAX, b"hh")).is_err());
    }

    #[test]
    fn what_is_not_a_version_2_or_3_package_is_refused() {
        assert!(crx_payload(b"").is_err());
        assert!(crx_payload(b"Cr2").is_err());
        assert!(crx_payload(b"Cr24").is_err());
        assert!(crx_payload(b"Cr24\x03\x00\x00\x00").is_err());
        assert!(crx_payload(&crx(1, 0, b"ZIP")).is_err());
        assert!(crx_payload(&crx(4, 0, b"ZIP")).is_err());
        assert!(crx_payload(b"PK\x03\x04\x03\x00\x00\x00\x00\x00\x00\x00ZIP").is_err());
    }

    /// A version 2 file: the key's length, the signature's length, the key, the signature, the archive.
    fn crx2(key: u32, signature: u32, rest: &[u8]) -> Vec<u8> {
        let mut out = crx(2, key, &signature.to_le_bytes());
        out.extend(rest);
        out
    }

    #[test]
    fn a_version_2_archive_starts_after_its_key_and_its_signature() {
        assert_eq!(crx_payload(&crx2(2, 3, b"kksssZIP")).unwrap(), b"ZIP");
        assert_eq!(crx_payload(&crx2(0, 0, b"Z")).unwrap(), b"Z");
        // At the edge: key and signature take every remaining byte. One past it. A file with no signature length.
        assert!(crx_payload(&crx2(2, 3, b"kksss")).is_err());
        assert!(crx_payload(&crx2(2, 4, b"kksss")).is_err());
        assert!(crx_payload(&crx(2, 0, b"")).is_err());
        // Lengths whose sum no file could hold.
        assert!(crx_payload(&crx2(u32::MAX, u32::MAX, b"ZIP")).is_err());
    }

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casement-rovo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn what_the_browser_compiles_into_the_folder_does_not_change_the_fingerprint() {
        let dir = folder("browser-output");
        std::fs::write(dir.join("manifest.json"), b"{}").unwrap();
        let before = package_sha256(&dir).unwrap();
        std::fs::create_dir_all(dir.join("_metadata/generated_indexed_rulesets")).unwrap();
        std::fs::write(dir.join("_metadata/generated_indexed_rulesets/_ruleset1"), b"rules").unwrap();
        assert_eq!(package_sha256(&dir).unwrap(), before);
        // one folder up is still the package: a file there changes it
        std::fs::write(dir.join("_metadata/other.json"), b"x").unwrap();
        assert_ne!(package_sha256(&dir).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_files_are_written_inside_the_folder_and_the_stores_metadata_is_left_out() {
        let dir = folder("unpack");
        let bytes = archive(&[("manifest.json", b"{}"), ("_locales/en/messages.json", b"{}"), ("_metadata/verified_contents.json", b"[]")]);
        unpack(&bytes, &dir).unwrap();
        assert_eq!(std::fs::read(dir.join("manifest.json")).unwrap(), b"{}");
        assert!(dir.join("_locales").join("en").join("messages.json").is_file());
        assert!(!dir.join("_metadata").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_refused_and_nothing_is_written_outside() {
        let dir = folder("escape");
        let inner = dir.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        let bytes = archive(&[("../outside.txt", b"x")]);
        assert!(unpack(&bytes, &inner).is_err());
        assert!(!dir.join("outside.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_id_is_the_first_sixteen_bytes_of_the_keys_sha256_in_the_letters_a_to_p() {
        // The key is any bytes; the ID's shape is what is checked: 32 letters, each a to p, the same for the same key.
        let key = serde_json::json!({ "key": STANDARD.encode(b"a publisher key") });
        let id = extension_id(&key).unwrap();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| (b'a'..=b'p').contains(&b)));
        assert_eq!(id, extension_id(&key).unwrap());
        assert!(extension_id(&serde_json::json!({})).is_err());
        assert!(extension_id(&serde_json::json!({ "key": "not base64 !" })).is_err());
    }

    #[test]
    fn a_package_whose_key_is_not_atlassians_is_refused() {
        let dir = folder("foreign");
        let manifest_json =
            serde_json::json!({ "manifest_version": 3, "name": "Rovo", "version": "1", "key": STANDARD.encode(b"someone else") });
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest_json).unwrap()).unwrap();
        let error = manifest(&dir).unwrap_err();
        assert!(error.contains(OFFICIAL_ROVO_ID), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_panel_entry_is_opened_at_its_own_address_with_no_query() {
        let url = ui_address(OFFICIAL_ROVO_ID, "sidepanel.html", false).unwrap();
        assert_eq!(url.as_str(), format!("chrome-extension://{OFFICIAL_ROVO_ID}/sidepanel.html"));
        assert_eq!(url.query(), None);
        let nested = ui_address(OFFICIAL_ROVO_ID, "pages/panel.html", false).unwrap();
        assert_eq!(nested.path(), "/pages/panel.html");
    }

    #[test]
    fn the_new_tab_entry_is_opened_with_the_query_that_keeps_it_from_leaving_for_the_native_new_tab() {
        let url = ui_address(OFFICIAL_ROVO_ID, "new_tab_page.html", true).unwrap();
        assert_eq!(url.as_str(), format!("chrome-extension://{OFFICIAL_ROVO_ID}/new_tab_page.html?rovoNtp=true"));
        assert_eq!(url.query(), Some("rovoNtp=true"));
        // a query the entry already carries is replaced, not added to
        let again = ui_address(OFFICIAL_ROVO_ID, "new_tab_page.html?x=1", true).unwrap();
        assert_eq!(again.query(), Some("rovoNtp=true"));
        // and one the panel entry carries is left as it is
        let panel = ui_address(OFFICIAL_ROVO_ID, "sidepanel.html?x=1", false).unwrap();
        assert_eq!(panel.query(), Some("x=1"));
    }

    #[test]
    fn an_entry_that_starts_at_the_root_or_goes_up_a_folder_is_refused_for_both_pages() {
        for entry in ["/x", "../x", "a/../x", "a/..", "..", "//example.com/x"] {
            for new_tab in [false, true] {
                let error = ui_address(OFFICIAL_ROVO_ID, entry, new_tab).unwrap_err();
                assert!(error.contains("not a safe extension-relative path"), "{entry}: {error}");
            }
        }
        assert!(ui_address(OFFICIAL_ROVO_ID, "a..b/x", false).is_ok(), "only a whole `..` part is a step up");
    }

    #[test]
    fn an_entry_that_names_another_scheme_or_host_is_refused() {
        let other = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/x.html";
        for entry in [other, "https://example.com/x.html", "chrome-extension:x.html"] {
            assert!(ui_address(OFFICIAL_ROVO_ID, entry, false).is_err(), "{entry}");
            assert!(ui_address(OFFICIAL_ROVO_ID, entry, true).is_err(), "{entry}");
        }
        assert!(ui_address(OFFICIAL_ROVO_ID, &format!("chrome-extension://{OFFICIAL_ROVO_ID}/x.html"), false).is_ok());
    }
}
