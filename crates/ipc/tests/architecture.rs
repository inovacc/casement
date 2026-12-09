//! The dependency rules of the workspace (`docs/designs/platform-architecture.md`, "Cargo workspace"), checked on what
//! Cargo resolved: for each package of the table, none of the forbidden packages is anywhere in its dependency
//! closure. A new rule is one more line of `RULES`. For the packages of a domain the table also says what they may
//! depend on at all: that is `DIRECT`, each package's own dependencies against its list.
//!
//! The closure is read from `cargo metadata`, which counts normal, build and development dependencies on every
//! platform, so a rule here is stricter than what one build links.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

/// (package, the packages that must not be in its closure).
const RULES: &[(&str, &[&str])] = &[
    // A runtime links no interface framework and no database driver, and never the shell.
    // Nor the configuration file's parser: the shell reads the file and tells a runtime what it needs.
    // Nor the broker or a store crate: what it needs of a store it asks the shell for.
    // Nor the packs: a runtime never holds a script's text (docs/designs/packs-and-page-scripts.md, R-3).
    ("casement-worker", &["tauri", "rusqlite", "libsqlite3-sys", "toml", "casement", "broker", "jobs-store", "packs"]),
    (
        "ipc",
        &["tauri", "rusqlite", "libsqlite3-sys", "casement", "casement-worker", "broker", "jobs", "jobs-store", "jobs-contract", "packs"],
    ),
    // The packs: manifests, scripts and their checks, with no interface framework, no database and no workspace crate.
    (
        "packs",
        &["tauri", "rusqlite", "libsqlite3-sys", "ipc", "broker", "jobs", "jobs-store", "jobs-contract", "casement", "casement-worker"],
    ),
    // The shell starts the worker as a process; it never links it, nor a domain crate: a domain's rules run in its runtime.
    ("casement", &["casement-worker", "jobs"]),
    // A domain crate: no interface framework, no database driver, no broker, no store crate, never the shell.
    ("jobs", &["tauri", "rusqlite", "libsqlite3-sys", "toml", "broker", "jobs-store", "casement", "casement-worker", "packs"]),
    // A contract is types: nothing of the workspace, no input or output.
    (
        "jobs-contract",
        &["tauri", "rusqlite", "libsqlite3-sys", "toml", "ipc", "broker", "jobs", "jobs-store", "casement", "casement-worker", "packs"],
    ),
    // A store crate holds data access: no domain crate, no runtime, no interface framework, and not the broker that runs it.
    ("jobs-store", &["tauri", "ipc", "broker", "jobs", "casement", "casement-worker", "packs"]),
    // The broker knows no domain: the shell hands it each store crate's entry.
    ("broker", &["tauri", "jobs", "jobs-store", "jobs-contract", "casement", "casement-worker", "packs"]),
    // The integrity check of third-party text (ai-job-search's posting guard, 2026-12-02): pure text, no workspace crate.
    (
        "posting-guard",
        &[
            "tauri",
            "rusqlite",
            "libsqlite3-sys",
            "ipc",
            "broker",
            "jobs",
            "jobs-store",
            "jobs-contract",
            "casement",
            "casement-worker",
            "packs",
        ],
    ),
];

/// (package, every package it may depend on directly). A dependency that is not on the list breaks the rule.
const DIRECT: &[(&str, &[&str])] = &[
    ("jobs-contract", &["serde", "serde_json"]),
    ("jobs-store", &["jobs-contract", "rusqlite", "serde_json"]),
    // The domain also computes the canonical posting key (`posting_key.rs`, absorbed from ai-job-search, 2026-12-02): pure
    // text and hash crates, no storage, no interface, no input or output.
    ("jobs", &["jobs-contract", "ipc", "unicode-normalization", "unicode-script", "caseless", "sha1"]),
    ("casement-worker", &["ipc", "jobs"]),
    ("broker", &["ipc", "rusqlite"]),
    ("ipc", &["serde", "serde_json"]),
    ("packs", &["serde", "serde_json", "url", "sha2"]),
    ("posting-guard", &["fancy-regex", "serde"]),
];

struct Graph {
    /// Package id to its name.
    names: BTreeMap<String, String>,
    /// Package id to the ids it depends on.
    edges: BTreeMap<String, Vec<String>>,
    /// Workspace member name to its id.
    members: BTreeMap<String, String>,
}

fn graph() -> Graph {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(&root)
        .output()
        .expect("cargo metadata runs");
    assert!(out.status.success(), "cargo metadata failed: {}", String::from_utf8_lossy(&out.stderr));
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).expect("cargo metadata prints JSON");

    let text = |v: &serde_json::Value| v.as_str().expect("a string").to_owned();
    let names: BTreeMap<String, String> =
        meta["packages"].as_array().expect("packages").iter().map(|p| (text(&p["id"]), text(&p["name"]))).collect();
    let edges = meta["resolve"]["nodes"]
        .as_array()
        .expect("resolve.nodes")
        .iter()
        .map(|n| (text(&n["id"]), n["dependencies"].as_array().expect("dependencies").iter().map(text).collect()))
        .collect();
    let members =
        meta["workspace_members"].as_array().expect("workspace_members").iter().map(text).map(|id| (names[&id].clone(), id)).collect();
    Graph { names, edges, members }
}

/// The names of every package `member` reaches, itself left out.
fn closure(graph: &Graph, member: &str) -> BTreeSet<String> {
    let start = graph.members.get(member).unwrap_or_else(|| panic!("`{member}` is not a member of the workspace"));
    let mut seen = BTreeSet::new();
    let mut todo = vec![start.clone()];
    while let Some(id) = todo.pop() {
        for dep in &graph.edges[&id] {
            if seen.insert(dep.clone()) {
                todo.push(dep.clone());
            }
        }
    }
    seen.iter().map(|id| graph.names[id].clone()).collect()
}

#[test]
fn no_package_reaches_what_its_rule_forbids() {
    let graph = graph();
    let mut broken = Vec::new();
    for (member, forbidden) in RULES {
        let reached = closure(&graph, member);
        for name in *forbidden {
            if reached.contains(*name) {
                broken.push(format!("`{member}` reaches `{name}`"));
            }
        }
    }
    assert!(broken.is_empty(), "dependency rules broken: {}", broken.join("; "));
}

/// The names of the packages `member` depends on itself.
fn direct(graph: &Graph, member: &str) -> BTreeSet<String> {
    let id = graph.members.get(member).unwrap_or_else(|| panic!("`{member}` is not a member of the workspace"));
    graph.edges[id].iter().map(|dep| graph.names[dep].clone()).collect()
}

#[test]
fn no_package_depends_on_what_its_list_does_not_name() {
    let graph = graph();
    let mut broken = Vec::new();
    for (member, allowed) in DIRECT {
        for name in direct(&graph, member) {
            if !allowed.contains(&name.as_str()) {
                broken.push(format!("`{member}` depends on `{name}`"));
            }
        }
    }
    assert!(broken.is_empty(), "dependency lists broken: {}", broken.join("; "));
}

/// The probe itself: the shell does reach the packages the worker must not, so a closure that came back empty or
/// a name that changed would fail here and not pass above.
#[test]
fn the_closure_sees_what_the_shell_links() {
    let graph = graph();
    let reached = closure(&graph, "casement");
    for name in ["tauri", "rusqlite", "libsqlite3-sys", "toml", "broker", "jobs-store", "jobs-contract", "ipc", "packs"] {
        assert!(reached.contains(name), "the shell's closure should hold `{name}`");
    }
    // And the worker does reach its domain crate and that crate's contract, by those names.
    let worker = closure(&graph, "casement-worker");
    for name in ["ipc", "jobs", "jobs-contract", "serde_json"] {
        assert!(worker.contains(name), "the worker's closure should hold `{name}`");
    }
    assert_eq!(
        direct(&graph, "jobs"),
        ["caseless", "ipc", "jobs-contract", "sha1", "unicode-normalization", "unicode-script"].iter().map(|s| (*s).to_owned()).collect()
    );
}

/// (a name of `ipc::runtime` a runtime asks the shell with, the one file of the shell that may import it). The page
/// host is the only code of the shell that answers a runtime's `page` question (slice P5a), and the stores' door the
/// only one that answers `store`: a second file importing the name is a second door, and it breaks this rule.
/// The pack host answers `script` (slice P5b-1); the page host hands it the question.
const ONE_DOOR: &[(&str, &[&str])] =
    &[("PAGE", &["page_host.rs"]), ("STORE", &["page_host.rs", "stores.rs"]), ("SCRIPT", &["page_host.rs", "pack_host.rs"])];

/// Every `.rs` file under `folder`, with its text.
fn sources(folder: &Path, into: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())).flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|x| x == "rs") {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            into.push((name, std::fs::read_to_string(&path).unwrap_or_default()));
        }
    }
}

/// The files of the shell that import `name` from `ipc::runtime` with a `use` line.
fn importers(files: &[(String, String)], name: &str) -> BTreeSet<String> {
    let imports = |line: &str| {
        let line = line.trim_start();
        line.starts_with("use ipc::runtime::") && line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|word| word == name)
    };
    files.iter().filter(|(_, text)| text.lines().any(imports)).map(|(file, _)| file.clone()).collect()
}

#[test]
fn what_a_runtime_asks_the_shell_has_one_door_in_the_shell() {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/src"), &mut files);
    assert!(files.iter().any(|(file, _)| file == "page_host.rs"), "the shell's sources were not found");
    let mut broken = Vec::new();
    for (name, doors) in ONE_DOOR {
        let found = importers(&files, name);
        // The probe itself: the door does import the name, so a pattern that matched nothing would fail here.
        assert!(doors.iter().any(|door| found.contains(*door)), "no door imports `{name}`: the probe matches nothing");
        for file in found {
            if !doors.contains(&file.as_str()) {
                broken.push(format!("`{file}` imports `{name}`"));
            }
        }
    }
    assert!(broken.is_empty(), "a second door for what a runtime asks the shell: {}", broken.join("; "));
}
