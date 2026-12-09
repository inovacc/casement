//! `/extension fetch <id>…` and `/extension list`: official browser-extension packages brought from the Chrome Web Store by
//! id and kept on disk for later study, each one recorded in the `extension` table of the `apps` store (operator,
//! 2026-12-08: "Tengo una serie de extensiones. Quiero que las descargues todas … para descargarlas en alguna carpeta en el
//! disco D de Casement, para después hacer una lógica y subirla a como código de negocio de Casement.").
//!
//! The folder is outside every WebView2 extension root, so nothing fetched here is ever loaded or run by the application.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use broker::Broker;
use rusqlite::params;
use tauri::{AppHandle, Manager};

use crate::app_state::DOMAIN;

/// Where the packages are kept: `<folder>\<id>\<version>`, `extensions` under the data root (`paths.rs`; `D:\casement\extensions` on
/// the operator's machine). `fetch_one` creates it with the package's own folder.
fn folder() -> PathBuf {
    crate::paths::data(&["extensions"])
}

/// One request, then a pause: the store is a real site.
const PACE: Duration = Duration::from_secs(3);

/// What the store accepts as an extension id: 32 letters, `a` to `p`.
pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// The browser version the store is asked as when the installed engine's own cannot be read: the one `jira_rovo::STORE_URL`
/// asks as, which the store answered with Rovo's package on 2026-12-08.
const FALLBACK_PRODUCT_VERSION: &str = "131.0.0.0";

/// The browser version the store is asked as: the installed web engine's `read` when it is only digits and dots (it goes into
/// an address, so nothing else may pass), else [`FALLBACK_PRODUCT_VERSION`]. The second value is true for the fallback.
fn product_version(read: Option<String>) -> (String, bool) {
    match read {
        Some(version) if !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit() || b == b'.') => (version, false),
        _ => (FALLBACK_PRODUCT_VERSION.to_owned(), true),
    }
}

/// The store's package address (the one `jira_rovo::STORE_URL` holds for Rovo) for `id`, asked as the browser version
/// `product_version`: the store offers the package that version accepts, and answers HTTP 204 when it has none.
fn store_url(id: &str, product_version: &str) -> String {
    format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={product_version}\
         &acceptformat=crx2,crx3&x=id%3D{id}%26uc"
    )
}

/// The id in what the person typed: an id as it is, or the last path segment of a store address, before any `?`.
fn id_of(argument: &str) -> &str {
    let path = argument.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    path.rsplit('/').next().unwrap_or_default()
}

/// A manifest's version becomes a folder name, so it must not be able to name anything else.
fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && version != ".."
        && version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// What one fetch did: the package was written, or that version was already on disk.
struct Fetched {
    already: bool,
}

/// What the store's HTTP 204 means: it answered, with no package and no content type.
const NO_PACKAGE: &str = "The Chrome Web Store has no package for this id (HTTP 204): it is not offered to this browser version, \
                          or the store no longer lists it.";

/// Why a reply that is not a package is refused: its HTTP `status`, and its content type `kind` as it came. A 204 is the store
/// saying it has nothing for this id and browser version (2026-12-08: two ids were answered with an empty content type).
fn refusal(status: u16, kind: &str) -> String {
    if status == 204 {
        return NO_PACKAGE.to_owned();
    }
    format!("The Chrome Web Store answered HTTP {status} with something that is not an extension package (content type {kind:?}).")
}

fn fetch_one(broker: &Broker, id: &str, product_version: &str) -> Result<Fetched, String> {
    if !valid_id(id) {
        return Err("Not an extension id: it is 32 letters from a to p.".to_owned());
    }
    let url = store_url(id, product_version);
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).https_only(true).max_redirects(3).build().into();
    let mut reply = agent.get(&url).call().map_err(|e| format!("The Chrome Web Store did not answer: {e}"))?;
    let status = reply.status().as_u16();
    let kind = reply.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    if !kind.starts_with("application/x-chrome-extension") {
        return Err(refusal(status, &kind));
    }
    let bytes = reply
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("The extension package could not be read (limit 64 MiB): {e}"))?;
    let payload = crate::jira_rovo::crx_payload(&bytes)?;

    let home: PathBuf = folder().join(id);
    let incoming = home.join("incoming");
    if incoming.exists() {
        std::fs::remove_dir_all(&incoming).map_err(|e| format!("Could not clear the previous download: {e}"))?;
    }
    std::fs::create_dir_all(&incoming).map_err(|e| e.to_string())?;
    let read = crate::jira_rovo::unpack(payload, &incoming).and_then(|()| crate::jira_rovo::name_and_version(&incoming));
    let (name, version) = match read {
        Ok(found) => found,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&incoming);
            return Err(e);
        }
    };
    if !valid_version(&version) {
        let _ = std::fs::remove_dir_all(&incoming);
        return Err(format!("The package's version ({version:?}) cannot be used as a folder name."));
    }
    let target = home.join(&version);
    if target.exists() {
        let _ = std::fs::remove_dir_all(&incoming);
        return Ok(Fetched { already: true });
    }
    std::fs::rename(&incoming, &target).map_err(|e| format!("Could not place the package in {}: {e}", target.display()))?;
    let sha256 = crate::jira_rovo::package_sha256(&target)?;
    let size = i64::try_from(bytes.len()).map_err(|e| e.to_string())?;
    let at = crate::app_state::stamp_now();
    let folder = target.to_string_lossy().into_owned();
    broker.shell_write(DOMAIN, &format!("extension-{id}-{at}"), "extension.fetched", |conn| {
        conn.execute(
            "INSERT INTO extension(id, name, version, fetched_at, bytes, sha256, folder, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, version = excluded.version, fetched_at = excluded.fetched_at,
                 bytes = excluded.bytes, sha256 = excluded.sha256, folder = excluded.folder, source = excluded.source",
            params![id, name, version, at, size, sha256, folder, url],
        )
        .map_err(|e| e.to_string())?;
        Ok(((), 1))
    })?;
    Ok(Fetched { already: false })
}

fn fetch_run(app: &AppHandle, ids: Vec<String>) -> String {
    let started = crate::app_state::stamp_now();
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return "The database is not available.".to_owned() };
    // Read once for the whole run: the store is asked as the engine this application runs on.
    let (version, fallback) = product_version(tauri::webview_version().ok());
    let mut unique: Vec<String> = Vec::new();
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    let total = unique.len();
    let (mut fetched, mut already) = (0usize, 0usize);
    let mut failures: Vec<String> = Vec::new();
    for (n, id) in unique.iter().enumerate() {
        crate::progress::step(app, "extension", format!("Fetching {} of {total}: {id}", n + 1));
        match fetch_one(&broker, id, &version) {
            Ok(done) if done.already => already += 1,
            Ok(_) => fetched += 1,
            Err(e) => failures.push(format!("{id}: {e}")),
        }
        if n + 1 < total {
            std::thread::sleep(PACE);
        }
    }
    let mut summary = format!("Extensions: {fetched} fetched, {already} already here, {} failed.", failures.len());
    if fallback {
        summary.push_str(&format!(" The web engine's version could not be read: the store was asked as browser version {version}."));
    }
    for failure in &failures {
        summary.push('\n');
        summary.push_str(failure);
    }
    crate::app_state::note_ran(app, "extensions", "fetch", &started, &summary);
    summary
}

fn list_run(app: &AppHandle) -> String {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return "The database is not available.".to_owned() };
    let rows = broker.shell_read(DOMAIN, |conn| {
        let mut statement = conn.prepare("SELECT name, version, id, fetched_at FROM extension ORDER BY name").map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    });
    match rows {
        Err(e) => format!("Could not read the extension list: {e}"),
        Ok(rows) if rows.is_empty() => "No extension has been fetched yet.".to_owned(),
        Ok(rows) => {
            let mut text = format!("{} extensions kept in {}:", rows.len(), folder().display());
            for (name, version, id, at) in rows {
                text.push_str(&format!("\n{name} {version}  {id}  {at}"));
            }
            text
        }
    }
}

/// `/extension fetch <id | store address>…`, `/extension list`.
#[tauri::command]
pub(crate) async fn extension_run(app: AppHandle, args: Option<String>) -> String {
    let original = args.unwrap_or_default();
    let mut words = original.split_whitespace();
    let usage = "Usage: /extension fetch <id | store address>… | /extension list".to_owned();
    match words.next().map(str::to_lowercase).as_deref() {
        Some("list") => tauri::async_runtime::spawn_blocking(move || list_run(&app)).await.unwrap_or_else(|e| e.to_string()),
        Some("fetch") => {
            let ids: Vec<String> = words.map(|w| id_of(w).to_owned()).collect();
            if ids.is_empty() {
                return usage;
            }
            tauri::async_runtime::spawn_blocking(move || fetch_run(&app, ids)).await.unwrap_or_else(|e| e.to_string())
        }
        _ => usage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "npbjhobkibekbklkghlhfhieggcggpdb";

    #[test]
    fn an_id_is_exactly_32_letters_from_a_to_p() {
        assert!(valid_id(ID));
        assert!(!valid_id(&ID[..31]));
        assert!(!valid_id(&format!("{ID}a")));
        assert!(!valid_id(&format!("q{}", &ID[1..])));
        assert!(!valid_id(&ID.to_uppercase()));
        assert!(!valid_id(""));
    }

    #[test]
    fn the_store_address_carries_the_id_and_the_browser_version_in_its_query() {
        let url = store_url(ID, "143.0.3650.96");
        assert!(url.contains(&format!("id%3D{ID}%26uc")));
        assert!(url.contains("acceptformat=crx2,crx3"));
        assert!(url.contains("&prodversion=143.0.3650.96&acceptformat="), "{url}");
        assert!(store_url(ID, FALLBACK_PRODUCT_VERSION).contains("&prodversion=131.0.0.0&acceptformat="));
    }

    #[test]
    fn the_engines_version_is_what_the_store_is_asked_as_when_it_is_only_digits_and_dots() {
        assert_eq!(product_version(Some("143.0.3650.96".to_owned())), ("143.0.3650.96".to_owned(), false));
        let fallback = FALLBACK_PRODUCT_VERSION.to_owned();
        assert_eq!(product_version(Some(fallback.clone())), (fallback, false), "the fallback is itself an acceptable version");
    }

    #[test]
    fn a_version_that_could_not_be_read_or_is_not_one_falls_back_and_says_so() {
        let fallback = (FALLBACK_PRODUCT_VERSION.to_owned(), true);
        assert_eq!(product_version(None), fallback);
        assert_eq!(product_version(Some(String::new())), fallback);
        assert_eq!(product_version(Some("143.0 beta".to_owned())), fallback);
        // text that would end the version and add a parameter to the address, or a stray line break
        assert_eq!(product_version(Some("143.0&acceptformat=crx3".to_owned())), fallback);
        assert_eq!(product_version(Some("143.0.3650.96\n".to_owned())), fallback);
    }

    #[test]
    fn a_version_is_a_folder_name_only_when_it_cannot_name_anything_else() {
        assert!(valid_version("1.2.3"));
        assert!(valid_version("2.10.1_0"));
        assert!(!valid_version(""));
        assert!(!valid_version(".."));
        assert!(!valid_version("1/2"));
        assert!(!valid_version(r"1\2"));
        assert!(valid_version(&"1".repeat(64)));
        assert!(!valid_version(&"1".repeat(65)));
    }

    #[test]
    fn an_id_is_taken_from_a_store_address_or_as_typed() {
        assert_eq!(id_of(ID), ID);
        assert_eq!(id_of(&format!("https://chromewebstore.google.com/detail/atlassian-rovo/{ID}")), ID);
        assert_eq!(id_of(&format!("https://chromewebstore.google.com/detail/atlassian-rovo/{ID}?hl=en")), ID);
        assert_eq!(id_of(&format!("https://chromewebstore.google.com/detail/x/{ID}/")), ID);
    }

    #[test]
    fn a_204_says_the_store_has_no_package_for_the_id() {
        assert_eq!(
            refusal(204, ""),
            "The Chrome Web Store has no package for this id (HTTP 204): it is not offered to this browser version, or the store no longer lists it."
        );
    }

    #[test]
    fn any_other_reply_that_is_not_a_package_says_its_status_and_content_type() {
        assert_eq!(
            refusal(200, "text/html"),
            "The Chrome Web Store answered HTTP 200 with something that is not an extension package (content type \"text/html\")."
        );
        assert_eq!(
            refusal(200, ""),
            "The Chrome Web Store answered HTTP 200 with something that is not an extension package (content type \"\")."
        );
    }
}
