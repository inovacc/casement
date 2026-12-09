//! Casement's applications on disk (operator, 2026-11-26): "un lugar donde se van a almacenar las aplicaciones, y dentro de ese lugar
//! algo donde se almacenen los scripts que van a cargar y ser inyectados en el momento que la página es cargada".
//!
//! `<app local data>\apps\<app id>\` (under `%LOCALAPPDATA%`, the folder of Casement's identifier) holds `app.json` and
//! `scripts\<file>`. A page of that application runs each `proven` script when it finishes loading, read from disk at that load.
//! The contract, the versions and who may change a script: `docs/designs/app-page-scripts.md`.
//!
//! The skeleton is made at start when it is missing, from `SEEDS` (text in `adjust/<app>/`). An existing script is never
//! overwritten; an `app.json` that does not parse is set aside as `app.json.bad-<time>`, never replaced silently. Every
//! read-change-write of an `app.json` holds [`LOCK`] and writes a temporary file renamed over it.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

fn built_in() -> String {
    "built-in".into()
}
fn proven_state() -> String {
    "proven".into()
}
fn seed_author() -> String {
    "seed".into()
}

/// An earlier version of a script, kept as `<stem>.v<N>.js`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Previous {
    pub version: u32,
    pub file: String,
    pub proven: String,
    /// RFC 3339 UTC, when it was replaced.
    pub replaced: String,
}

/// One script of an application, as `app.json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ScriptEntry {
    /// The file under `scripts\`.
    pub file: String,
    /// `proven` runs; `pending` is a job named but not written, and does not run.
    #[serde(default = "proven_state")]
    pub state: String,
    /// One sentence saying what the script does.
    #[serde(default)]
    pub job: String,
    /// The version that runs; raised by one on every change.
    pub version: u32,
    /// The hosts the script acts on (the script checks its own host too).
    pub hosts: Vec<String>,
    /// When and how this version was proven in the live page.
    #[serde(default)]
    pub proven: String,
    /// `seed`, `web-pages` or `session`.
    #[serde(default = "seed_author")]
    pub changed_by: String,
    /// Every earlier version, oldest first.
    #[serde(default)]
    pub previous: Vec<Previous>,
}

/// `app.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AppFile {
    pub id: String,
    pub name: String,
    /// RFC 3339, UTC.
    pub created: String,
    /// RFC 3339, UTC: the last finished page load of the application.
    pub consulted: Option<String>,
    /// `built-in` or `bootstrap`.
    #[serde(default = "built_in")]
    pub origin: String,
    pub scripts: Vec<ScriptEntry>,
}

/// A script this repository versions, the seed of an application's skeleton.
struct Seed {
    app: &'static str,
    name: &'static str,
    entry: fn() -> ScriptEntry,
    text: &'static str,
}

const SEEDS: &[Seed] = &[Seed {
    app: "agilize",
    name: "Agilize",
    entry: || {
        ScriptEntry {
        file: "sign-in.js".into(),
        state: proven_state(),
        job: "press Entrar once the vault has filled the sign-in form".into(),
        version: 1,
        hosts: vec!["sso.agilizecontabilidade.com.br".into()],
        proven: "2026-11-26: by hand in the live page's DevTools console, in the earlier browser (#kc-login click) and in Casement PID 38688 (this function, the vault having filled the form): signed in".into(),
        changed_by: seed_author(),
        previous: Vec::new(),
    }
    },
    text: include_str!("../../adjust/agilize/sign-in.js"),
}];

/// One read-change-write of an `app.json` at a time, in this process.
static LOCK: Mutex<()> = Mutex::new(());

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Where the applications' folders live (operator, 2026-11-27: on Casement's own disk, beside the mail, "ahí tengo un poco más
/// de control"). Until then they were under `<app local data>\apps`; [`move_old`] brings them over once. Now under the data root
/// (`paths.rs`), `D:\casement` on the operator's machine.
pub(crate) fn root_folder() -> PathBuf {
    crate::paths::data(&["apps"])
}

/// `apps` under the data root (`paths.rs`; `D:\casement\apps` on the operator's machine).
pub(crate) fn root(_app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(root_folder())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<u64> {
    std::fs::create_dir_all(to)?;
    let mut files = 0;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            files += copy_tree(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), &target)?;
            files += 1;
        }
    }
    Ok(files)
}

fn count_files(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { count_files(&e.path()) } else { 1 }).sum()
}

/// Moves the folders kept at `old` to `new` when `new` does not exist yet: copied whole (another disk, so no rename), the copy's
/// file count checked, and `old` renamed to `apps.moved-<time>` beside it, never deleted. `Ok(None)`: nothing to move.
pub(crate) fn move_old(old: &Path, new: &Path) -> Result<Option<u64>, String> {
    if !old.is_dir() || new.exists() {
        return Ok(None);
    }
    let copied = copy_tree(old, new).map_err(|e| format!("copying {} to {}: {e}", old.display(), new.display()))?;
    let there = count_files(new);
    if there != count_files(old) {
        return Err(format!("the copy in {} holds {there} files, the old folder {}", new.display(), count_files(old)));
    }
    let aside = old.with_file_name(format!("apps.moved-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ")));
    std::fs::rename(old, &aside).map_err(|e| format!("setting {} aside: {e}", old.display()))?;
    Ok(Some(copied))
}

/// The move at start-up, from `<app local data>\apps` to [`root_folder`].
pub(crate) fn move_to_disk(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Ok(local) = app.path().app_local_data_dir() else { return };
    let new = root_folder();
    match move_old(&local.join("apps"), &new) {
        Ok(Some(n)) => eprintln!("apps: {n} files moved to {}", new.display()),
        Ok(None) => {}
        Err(e) => eprintln!("apps: not moved to {}: {e}", new.display()),
    }
}

fn app_file(root: &Path, id: &str) -> PathBuf {
    root.join(id).join("app.json")
}

/// `Ok(None)`: no file. `Err`: a file that does not parse (or cannot be read).
fn read(root: &Path, id: &str) -> Result<Option<AppFile>, String> {
    match std::fs::read(app_file(root, id)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes `app.json` to a temporary file and renames it over the old one.
fn write(root: &Path, file: &AppFile) -> std::io::Result<()> {
    let path = app_file(root, &file.id);
    std::fs::create_dir_all(path.parent().unwrap_or(root))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(file).unwrap_or_default())?;
    std::fs::rename(&tmp, &path)
}

/// Makes every seeded application's skeleton that is missing; adds a seeded script an existing `app.json` does not list. Never
/// overwrites a script; an `app.json` that does not parse is renamed `app.json.bad-<time>` first.
pub(crate) fn seed(root: &Path) -> std::io::Result<()> {
    let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    for seed in SEEDS {
        let existing = match read(root, seed.app) {
            Ok(file) => file,
            Err(why) => {
                let aside = app_file(root, seed.app).with_file_name(format!("app.json.bad-{}", now().replace(':', "-")));
                eprintln!("apps: {}\\app.json does not parse ({why}); set aside as {}", seed.app, aside.display());
                std::fs::rename(app_file(root, seed.app), &aside)?;
                None
            }
        };
        let fresh = existing.is_none();
        let mut file = existing.unwrap_or_else(|| AppFile {
            id: seed.app.into(),
            name: seed.name.into(),
            created: now(),
            consulted: None,
            origin: built_in(),
            scripts: Vec::new(),
        });
        let entry = (seed.entry)();
        let script = root.join(seed.app).join("scripts").join(&entry.file);
        if !script.exists() {
            std::fs::create_dir_all(script.parent().unwrap_or(root))?;
            std::fs::write(&script, seed.text)?;
        }
        let missing = !file.scripts.iter().any(|s| s.file == entry.file);
        if missing {
            file.scripts.push(entry);
        }
        if missing || fresh {
            write(root, &file)?;
        }
    }
    Ok(())
}

/// The `proven` scripts of application `id`, read from disk, in `app.json`'s order; the application is marked consulted. An
/// application with no folder has none; an `app.json` that does not parse runs nothing and is left as it is.
pub(crate) fn scripts_for(root: &Path, id: &str) -> Vec<String> {
    let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut file = match read(root, id) {
        Ok(Some(file)) => file,
        Ok(None) => return Vec::new(),
        Err(why) => {
            eprintln!("apps: {id}\\app.json does not parse ({why}); its scripts do not run");
            return Vec::new();
        }
    };
    let texts = file
        .scripts
        .iter()
        .filter(|s| s.state == "proven")
        .filter_map(|s| match std::fs::read_to_string(root.join(id).join("scripts").join(&s.file)) {
            Ok(text) => Some(text),
            Err(e) => {
                eprintln!("apps: {id}\\scripts\\{} could not be read: {e}", s.file);
                None
            }
        })
        .collect();
    file.consulted = Some(now());
    if let Err(e) = write(root, &file) {
        eprintln!("apps: {id}\\app.json could not be written: {e}");
    }
    texts
}

/// Why a write or a rollback was refused: the code of `docs/designs/app-page-scripts.md`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    UnknownApp,
    BadFile,
    NoVersion,
    NoProof,
    Inconsistent,
    Io(String),
}

impl Refusal {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Refusal::UnknownApp => "scripts.unknown_app",
            Refusal::BadFile => "scripts.bad_file",
            Refusal::NoVersion => "scripts.no_version",
            Refusal::NoProof => "scripts.no_proof",
            Refusal::Inconsistent => "scripts.inconsistent",
            Refusal::Io(_) => "scripts.io",
        }
    }
}

impl From<std::io::Error> for Refusal {
    fn from(e: std::io::Error) -> Self {
        Refusal::Io(e.to_string())
    }
}

/// `sign-in.js` → `sign-in`; a name that is not `^[a-z0-9-]+\.js$`, or is an archived `<stem>.v<N>.js`, is refused.
fn stem(file: &str) -> Result<&str, Refusal> {
    let s = file.strip_suffix(".js").ok_or(Refusal::BadFile)?;
    let ok = !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then_some(s).ok_or(Refusal::BadFile)
}

#[cfg_attr(not(test), allow(dead_code))] // phase 2: called by no tool yet (docs/designs/app-page-scripts.md)
fn archived(stem: &str, version: u32) -> String {
    format!("{stem}.v{version}.js")
}

/// Copies `from` to `to` unless `to` already holds the same bytes; another content there is refused (`scripts.inconsistent`).
#[cfg_attr(not(test), allow(dead_code))] // phase 2: called by no tool yet (docs/designs/app-page-scripts.md)
fn archive(from: &Path, to: &Path) -> Result<(), Refusal> {
    let bytes = std::fs::read(from)?;
    match std::fs::read(to) {
        Ok(there) if there == bytes => Ok(()),
        Ok(_) => Err(Refusal::Inconsistent),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(std::fs::write(to, bytes)?),
        Err(e) => Err(e.into()),
    }
}

#[cfg_attr(not(test), allow(dead_code))] // phase 2: called by no tool yet (docs/designs/app-page-scripts.md)
fn replace_text(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("js.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// A new version of script `file` of application `id`: the current text archived as `<stem>.v<C>.js`, the new text written,
/// `version` raised by one, `previous` and `proven` updated. A new `file` needs `hosts` and `job`; a pending entry becomes
/// proven. Answers the new version.
#[cfg_attr(not(test), allow(dead_code))] // phase 2: called by no tool yet (docs/designs/app-page-scripts.md)
pub(crate) fn write_version(
    root: &Path,
    id: &str,
    file: &str,
    text: &str,
    proven: &str,
    new: Option<(Vec<String>, String)>,
    by: &str,
) -> Result<u32, Refusal> {
    let stem = stem(file)?.to_owned();
    if proven.trim().is_empty() {
        return Err(Refusal::NoProof);
    }
    let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut app = read(root, id).map_err(|_| Refusal::UnknownApp)?.ok_or(Refusal::UnknownApp)?;
    let dir = root.join(id).join("scripts");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file);
    let at = match app.scripts.iter().position(|s| s.file == file) {
        Some(i) => i,
        None => {
            let (hosts, job) = new.ok_or(Refusal::NoVersion)?;
            app.scripts.push(ScriptEntry {
                file: file.into(),
                state: "pending".into(),
                job,
                version: 0,
                hosts,
                proven: String::new(),
                changed_by: by.into(),
                previous: Vec::new(),
            });
            app.scripts.len() - 1
        }
    };
    let entry = &mut app.scripts[at];
    if entry.version > 0 {
        let old = archived(&stem, entry.version);
        archive(&path, &dir.join(&old))?;
        entry.previous.push(Previous { version: entry.version, file: old, proven: std::mem::take(&mut entry.proven), replaced: now() });
    }
    replace_text(&path, text.as_bytes())?;
    entry.version += 1;
    entry.proven = proven.into();
    entry.state = "proven".into();
    entry.changed_by = by.into();
    let version = entry.version;
    write(root, &app)?;
    Ok(version)
}

/// Brings back version `back` of script `file`: the current text archived, `<stem>.v<back>.js` copied over the script (the
/// archive stays), recorded as a new version. Nothing is deleted. Answers the new version.
#[cfg_attr(not(test), allow(dead_code))] // phase 2: called by no tool yet (docs/designs/app-page-scripts.md)
pub(crate) fn rollback(root: &Path, id: &str, file: &str, back: u32, by: &str) -> Result<u32, Refusal> {
    let stem = stem(file)?.to_owned();
    let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut app = read(root, id).map_err(|_| Refusal::UnknownApp)?.ok_or(Refusal::UnknownApp)?;
    let dir = root.join(id).join("scripts");
    let entry = app.scripts.iter_mut().find(|s| s.file == file).ok_or(Refusal::NoVersion)?;
    let target = entry.previous.iter().find(|p| p.version == back).cloned().ok_or(Refusal::NoVersion)?;
    let path = dir.join(file);
    let old = archived(&stem, entry.version);
    archive(&path, &dir.join(&old))?;
    let text = std::fs::read(dir.join(&target.file))?;
    entry.previous.push(Previous { version: entry.version, file: old, proven: std::mem::take(&mut entry.proven), replaced: now() });
    replace_text(&path, &text)?;
    entry.version += 1;
    entry.proven = format!("rollback to v{back}: {}", target.proven);
    entry.changed_by = by.into();
    let version = entry.version;
    write(root, &app)?;
    Ok(version)
}

/// The `app.json` of application `id`, when it has one that parses.
pub(crate) fn listed(root: &Path, id: &str) -> Option<AppFile> {
    let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    read(root, id).ok().flatten()
}

/// The version and the text of script `file` of application `id`.
pub(crate) fn text_of(root: &Path, id: &str, file: &str) -> Result<(u32, String), Refusal> {
    stem(file)?;
    let app = listed(root, id).ok_or(Refusal::UnknownApp)?;
    let entry = app.scripts.iter().find(|s| s.file == file && s.state == "proven").ok_or(Refusal::BadFile)?;
    Ok((entry.version, std::fs::read_to_string(root.join(id).join("scripts").join(file))?))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_keeps_every_version_and_a_rollback_deletes_nothing() {
        let root = temp();
        seed(&root).unwrap();
        let dir = root.join("agilize").join("scripts");
        let v1 = std::fs::read_to_string(dir.join("sign-in.js")).unwrap();
        assert_eq!(write_version(&root, "agilize", "sign-in.js", "/* v2 */", "proof v2 a.png", None, "web-pages"), Ok(2));
        assert_eq!(std::fs::read_to_string(dir.join("sign-in.v1.js")).unwrap(), v1, "v1 is kept");
        assert_eq!(scripts_for(&root, "agilize"), ["/* v2 */"], "the new text is what runs");
        assert_eq!(rollback(&root, "agilize", "sign-in.js", 1, "web-pages"), Ok(3));
        assert_eq!(std::fs::read_to_string(dir.join("sign-in.js")).unwrap(), v1, "v1's text runs again");
        assert_eq!(std::fs::read_to_string(dir.join("sign-in.v2.js")).unwrap(), "/* v2 */", "v2 is kept");
        assert!(dir.join("sign-in.v1.js").exists(), "the archive brought back stays");
        let app = read(&root, "agilize").unwrap().unwrap();
        let s = &app.scripts[0];
        assert_eq!((s.version, s.changed_by.as_str()), (3, "web-pages"));
        assert!(s.proven.starts_with("rollback to v1: "));
        assert!(s.previous.iter().all(|p| dir.join(&p.file).exists()), "every earlier version is on disk");
        assert_eq!(s.previous.iter().map(|p| p.version).collect::<Vec<_>>(), [1, 2]);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_write_or_rollback_that_could_lose_text_is_refused() {
        let root = temp();
        seed(&root).unwrap();
        let w = |file: &str, proven: &str| write_version(&root, "agilize", file, "x", proven, None, "web-pages");
        assert_eq!(w("../x.js", "p"), Err(Refusal::BadFile));
        assert_eq!(w("sign-in.v1.js", "p"), Err(Refusal::BadFile));
        assert_eq!(w("sign-in.js", " "), Err(Refusal::NoProof));
        assert_eq!(write_version(&root, "nope", "a.js", "x", "p", None, "web-pages"), Err(Refusal::UnknownApp));
        assert_eq!(w("other.js", "p"), Err(Refusal::NoVersion), "a new script needs its hosts and job");
        assert_eq!(rollback(&root, "agilize", "sign-in.js", 7, "web-pages"), Err(Refusal::NoVersion));
        // A crash left the script ahead of app.json: v1's archive holds other bytes. Nothing is overwritten.
        let dir = root.join("agilize").join("scripts");
        std::fs::write(dir.join("sign-in.v1.js"), "/* the true v1 */").unwrap();
        assert_eq!(w("sign-in.js", "p"), Err(Refusal::Inconsistent));
        assert_eq!(Refusal::Inconsistent.code(), "scripts.inconsistent");
        assert_eq!(std::fs::read_to_string(dir.join("sign-in.v1.js")).unwrap(), "/* the true v1 */");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_new_script_starts_at_version_one() {
        let root = temp();
        seed(&root).unwrap();
        let v = write_version(
            &root,
            "agilize",
            "banner.js",
            "/* b */",
            "p.png",
            Some((vec!["apps.agilizecontabilidade.com.br".into()], "hide it".into())),
            "web-pages",
        );
        assert_eq!(v, Ok(1));
        assert_eq!(scripts_for(&root, "agilize").len(), 2);
        std::fs::remove_dir_all(root).ok();
    }

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casement-apps-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_skeleton_is_made_once_and_what_is_on_disk_is_what_runs() {
        let root = temp();
        seed(&root).unwrap();
        let file = read(&root, "agilize").unwrap().expect("app.json");
        assert_eq!((file.id.as_str(), file.consulted.as_deref(), file.scripts.len()), ("agilize", None, 1));
        assert_eq!(file.scripts[0].hosts, ["sso.agilizecontabilidade.com.br"]);
        let script = root.join("agilize").join("scripts").join("sign-in.js");
        assert!(std::fs::read_to_string(&script).unwrap().contains("#kc-login"));
        // A script changed on disk is kept by the next start, and is what the page gets.
        std::fs::write(&script, "/* changed */").unwrap();
        seed(&root).unwrap();
        assert_eq!(read(&root, "agilize").unwrap().unwrap().created, file.created);
        assert_eq!(scripts_for(&root, "agilize"), ["/* changed */"]);
        assert!(read(&root, "agilize").unwrap().unwrap().consulted.is_some(), "opening the application marks it consulted");
        assert!(scripts_for(&root, "instagram").is_empty(), "an application with no folder has no scripts");
        assert!(!app_file(&root, "agilize").with_extension("json.tmp").exists(), "no temporary file is left");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_app_json_of_the_first_version_still_loads_with_the_defaults() {
        let root = temp();
        let dir = root.join("agilize");
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        // The shape 9e5f7f4 wrote: no origin, state, job, changed_by or previous.
        std::fs::write(
            dir.join("app.json"),
            r#"{"id":"agilize","name":"Agilize","created":"2026-11-26T23:56:01Z","consulted":null,"scripts":[{"file":"sign-in.js","version":1,"hosts":["sso.agilizecontabilidade.com.br"],"proven":"p"}]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("scripts").join("sign-in.js"), "/* v1 */").unwrap();
        let file = read(&root, "agilize").unwrap().unwrap();
        let s = &file.scripts[0];
        assert_eq!((file.origin.as_str(), s.state.as_str(), s.changed_by.as_str(), s.previous.len()), ("built-in", "proven", "seed", 0));
        seed(&root).unwrap();
        assert_eq!(read(&root, "agilize").unwrap().unwrap().created, "2026-11-26T23:56:01Z", "the seed keeps a file that loads");
        assert_eq!(scripts_for(&root, "agilize"), ["/* v1 */"]);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_broken_app_json_is_set_aside_by_the_seed_and_left_alone_by_the_page() {
        let root = temp();
        let dir = root.join("agilize");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.json"), "{ not json").unwrap();
        assert!(scripts_for(&root, "agilize").is_empty());
        assert_eq!(std::fs::read_to_string(dir.join("app.json")).unwrap(), "{ not json", "a page load never replaces it");
        seed(&root).unwrap();
        let aside: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("app.json.bad-"))
            .collect();
        assert_eq!(aside.len(), 1, "set aside, not overwritten");
        assert_eq!(std::fs::read_to_string(aside[0].path()).unwrap(), "{ not json");
        assert!(read(&root, "agilize").unwrap().is_some(), "a fresh skeleton is made");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_pending_script_is_never_read() {
        let root = temp();
        seed(&root).unwrap();
        let mut file = read(&root, "agilize").unwrap().unwrap();
        file.scripts.push(ScriptEntry {
            file: "banner.js".into(),
            state: "pending".into(),
            job: "hide the banner".into(),
            version: 0,
            hosts: vec!["apps.agilizecontabilidade.com.br".into()],
            proven: String::new(),
            changed_by: "web-pages".into(),
            previous: Vec::new(),
        });
        write(&root, &file).unwrap();
        std::fs::write(root.join("agilize").join("scripts").join("banner.js"), "/* must not run */").unwrap();
        let ran = scripts_for(&root, "agilize");
        assert_eq!(ran.len(), 1);
        assert!(!ran[0].contains("must not run"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_old_folder_is_copied_to_the_disk_checked_and_set_aside_never_deleted() {
        let base = std::env::temp_dir().join(format!("casement-move-{}", ulid::Ulid::new()));
        let old = base.join("local").join("apps");
        std::fs::create_dir_all(old.join("agilize").join("sitemap").join("K1").join("screens")).unwrap();
        std::fs::write(old.join("agilize").join("app.json"), "{}").unwrap();
        std::fs::write(old.join("agilize").join("sitemap").join("K1").join("screens").join("a.png"), b"png").unwrap();
        let new = base.join("disk").join("apps");
        assert_eq!(move_old(&old, &new).unwrap(), Some(2));
        assert!(new.join("agilize").join("sitemap").join("K1").join("screens").join("a.png").is_file());
        assert!(!old.exists(), "set aside");
        let aside: Vec<_> =
            std::fs::read_dir(base.join("local")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(aside.iter().any(|n| n.starts_with("apps.moved-")), "{aside:?}");
        // a second start finds the disk's folder and moves nothing
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(move_old(&old, &new).unwrap(), None);
        std::fs::remove_dir_all(base).ok();
    }
}
