//! The versions of an application's site map (operator, 2026-11-27): each run of `/sitemap` is a folder `sitemap\<KSUID>\` (its
//! time and a random part, so the names sort by time) holding its `sitemap.json` and `screens\`; at least [`KEEP`] versions are
//! kept, and none is deleted here. Each run is compared with the one before it and the difference is `delta.json` in the new
//! folder, every changed page with the screenshot of both versions. A run may also start by itself every so many hours
//! (`schedule.json`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use svix_ksuid::{Ksuid, KsuidLike};

/// The fewest versions the folder keeps (the operator's "por lo menos 50"); nothing here deletes one.
#[allow(dead_code, reason = "the history's policy, named in its documentation; nothing deletes a version yet")]
pub(crate) const KEEP: usize = 50;
/// The parts of a page whose change is a change of the page.
const PARTS: &[&str] = &["title", "headings", "sections", "forms", "tables"];

/// A new version's folder name, from the time of the run.
pub(crate) fn new_id(seconds: u64) -> String {
    Ksuid::from_seconds(i64::try_from(seconds).ok(), None).to_string()
}

/// The versions in `dir`, oldest first: the folders whose name is a KSUID.
pub(crate) fn versions(dir: &Path) -> Vec<String> {
    let mut ids: Vec<(i64, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            Ksuid::from_str(&name).ok().map(|k| (k.timestamp_seconds(), name))
        })
        .collect();
    ids.sort();
    ids.into_iter().map(|(_, n)| n).collect()
}

/// A map written before there were versions (`sitemap\sitemap.json` and `sitemap\screens\`) becomes the first version, moved
/// into a folder named from its own `mapped_at`. Nothing is removed: the files are moved.
pub(crate) fn adopt_flat(dir: &Path) -> std::io::Result<Option<String>> {
    let flat = dir.join("sitemap.json");
    if !flat.is_file() {
        return Ok(None);
    }
    let at =
        std::fs::read(&flat).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["mapped_at"].as_u64()).unwrap_or(0);
    let id = new_id(at);
    let to = dir.join(&id);
    std::fs::create_dir_all(&to)?;
    std::fs::rename(&flat, to.join("sitemap.json"))?;
    if dir.join("screens").is_dir() {
        std::fs::rename(dir.join("screens"), to.join("screens"))?;
    }
    Ok(Some(id))
}

pub(crate) fn read(dir: &Path, id: &str) -> Option<Value> {
    std::fs::read(dir.join(id).join("sitemap.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

fn place(page: &Value) -> String {
    format!("{}{}", page["host"].as_str().unwrap_or_default(), page["path"].as_str().unwrap_or_default())
}

fn screen_of(map: &Value, page: &Value) -> Option<String> {
    map["screens"]
        .as_array()?
        .iter()
        .find(|s| s["host"] == page["host"] && s["path"] == page["path"])
        .and_then(|s| s["file"].as_str())
        .map(str::to_owned)
}

/// What changed from version `before` (id `was`) to `now` (id `is`): pages added, removed, and changed with the parts that
/// differ; every page with its screenshot in each version, as a path relative to the `sitemap` folder.
pub(crate) fn delta(before: &Value, was: &str, now: &Value, is: &str) -> Value {
    let pages =
        |m: &Value| -> BTreeMap<String, Value> { m["pages"].as_array().into_iter().flatten().map(|p| (place(p), p.clone())).collect() };
    let (old, new) = (pages(before), pages(now));
    let shot = |m: &Value, id: &str, p: &Value| screen_of(m, p).map(|f| format!("{id}/{f}"));
    let added: Vec<Value> = new
        .iter()
        .filter(|(k, _)| !old.contains_key(*k))
        .map(|(k, p)| json!({ "page": k, "title": p["title"], "screen": shot(now, is, p) }))
        .collect();
    let removed: Vec<Value> = old
        .iter()
        .filter(|(k, _)| !new.contains_key(*k))
        .map(|(k, p)| json!({ "page": k, "title": p["title"], "screen": shot(before, was, p) }))
        .collect();
    let changed: Vec<Value> = new
        .iter()
        .filter_map(|(k, p)| {
            let o = old.get(k)?;
            let parts: Vec<&str> = PARTS.iter().copied().filter(|part| o[*part] != p[*part]).collect();
            (!parts.is_empty()).then(|| json!({ "page": k, "parts": parts, "before": shot(before, was, o), "after": shot(now, is, p) }))
        })
        .collect();
    let boxes = |m: &Value| m["covers"].as_array().map_or(0, Vec::len);
    json!({
        "before": was,
        "after": is,
        "same": added.is_empty() && removed.is_empty() && changed.is_empty(),
        "added": added,
        "removed": removed,
        "changed": changed,
        "boxes": { "before": boxes(before), "after": boxes(now) },
    })
}

/// How often a map of the application starts by itself; absent or `every_hours: 0`, never.
#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Schedule {
    pub every_hours: u64,
}

fn schedule_file(dir: &Path) -> PathBuf {
    dir.join("schedule.json")
}

pub(crate) fn schedule(dir: &Path) -> Schedule {
    std::fs::read(schedule_file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(crate) fn set_schedule(dir: &Path, s: Schedule) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(schedule_file(dir), serde_json::to_vec_pretty(&s).map_err(std::io::Error::other)?)
}

/// Whether a scheduled map is due at `now` (Unix seconds): a schedule is set and the newest version is older than it.
pub(crate) fn due(dir: &Path, now: u64) -> bool {
    let s = schedule(dir);
    if s.every_hours == 0 {
        return false;
    }
    let last =
        versions(dir).last().and_then(|id| Ksuid::from_str(id).ok()).map_or(0, |k| u64::try_from(k.timestamp_seconds()).unwrap_or(0));
    now.saturating_sub(last) >= s.every_hours * 3600
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("casement-sitemap-history-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn versions_sort_by_time_and_a_flat_map_becomes_the_first() {
        let d = tmp();
        std::fs::write(d.join("sitemap.json"), r#"{"mapped_at": 1795000000, "pages": []}"#).unwrap();
        std::fs::create_dir_all(d.join("screens")).unwrap();
        std::fs::write(d.join("screens").join("a.png"), b"png").unwrap();
        let first = adopt_flat(&d).unwrap().unwrap();
        assert!(d.join(&first).join("sitemap.json").is_file() && d.join(&first).join("screens").join("a.png").is_file());
        assert!(!d.join("sitemap.json").exists(), "moved, not copied");
        std::fs::create_dir_all(d.join(new_id(1795009999))).unwrap();
        std::fs::create_dir_all(d.join("not-a-version")).unwrap();
        let v = versions(&d);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], first, "oldest first");
        assert_eq!(adopt_flat(&d).unwrap(), None);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn the_delta_names_what_was_added_removed_and_changed_with_both_screens() {
        let page = |path: &str, title: &str| json!({ "host": "h", "path": path, "title": title, "headings": [], "sections": [], "forms": [], "tables": [] });
        let shots =
            |paths: &[&str]| paths.iter().map(|p| json!({ "host": "h", "path": p, "file": format!("screens{p}.png") })).collect::<Vec<_>>();
        let before = json!({ "pages": [page("/a", "A"), page("/b", "B")], "screens": shots(&["/a", "/b"]) });
        let now = json!({ "pages": [page("/a", "A2"), page("/c", "C")], "screens": shots(&["/a", "/c"]), "covers": [{}] });
        let d = delta(&before, "OLD", &now, "NEW");
        assert_eq!(d["same"], false);
        assert_eq!(d["added"][0]["page"], "h/c");
        assert_eq!(d["removed"][0]["page"], "h/b");
        assert_eq!(d["changed"][0]["parts"], json!(["title"]));
        assert_eq!(d["changed"][0]["before"], "OLD/screens/a.png");
        assert_eq!(d["changed"][0]["after"], "NEW/screens/a.png");
        assert_eq!(d["boxes"]["after"], 1);
        assert_eq!(delta(&before, "x", &before, "y")["same"], true);
    }

    #[test]
    fn a_schedule_is_due_only_when_set_and_the_newest_version_is_older_than_it() {
        let d = tmp();
        assert!(!due(&d, 1_795_100_000), "no schedule");
        set_schedule(&d, Schedule { every_hours: 24 }).unwrap();
        assert!(due(&d, 1_795_100_000), "no version yet");
        std::fs::create_dir_all(d.join(new_id(1_795_100_000))).unwrap();
        assert!(!due(&d, 1_795_100_000 + 3600));
        assert!(due(&d, 1_795_100_000 + 24 * 3600));
        set_schedule(&d, Schedule { every_hours: 0 }).unwrap();
        assert!(!due(&d, 1_795_200_000));
        std::fs::remove_dir_all(d).ok();
    }
}
