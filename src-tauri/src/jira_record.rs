//! `/jira record <KEY>… <folder>` (backlog B-93, 2026-12-04): Jira issues as evidence records of the contract `acquisition/1`
//! (inovacc-shared/specs `acquisition/schema/evidence-record.v1.schema.json`), one file `<KEY>.json` each, for the repository tool's
//! the evidence importer. Read from the signed-in Jira page through the site's own issue API (`tabs::run_in`), the
//! fields copied as the site returns them; nothing is read off the screen and nothing is written to Jira.
//!
//! The record's text is what the repository tool asked for (2026-12-04): key, type, status, summary, assignee, parent, labels, components,
//! links, sub-tasks, the description and every comment with its author and time. The locator starts with the key.

use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::AppHandle;

const USAGE: &str = "Use /jira record <KEY> [KEY…] <folder>: with the Jira site open in the active tab, each issue is written to \
                     <folder>\\<KEY>.json as an acquisition/1 evidence record.";
pub(crate) const FIELDS: &str =
    "summary,issuetype,status,assignee,reporter,parent,description,labels,components,issuelinks,subtasks,comment,created,updated,project";

/// `INV-80`: capital letters (a digit may follow the first), a dash, digits.
pub(crate) fn is_key(word: &str) -> bool {
    let Some((project, number)) = word.split_once('-') else { return false };
    let mut letters = project.bytes();
    letters.next().is_some_and(|b| b.is_ascii_uppercase())
        && letters.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

/// The issues Jira itself relates to this one, each once, in order: its parent, its sub-tasks, its links. Never keys
/// quoted in the text, which name standards and criteria as often as issues (`PSR-18`, `CA-01`; the repository tool, 2026-12-04).
pub(crate) fn related_keys(issue: &Value) -> Vec<String> {
    let f = &issue["fields"];
    let own = issue["key"].as_str().unwrap_or_default();
    let mut found: Vec<&str> = Vec::new();
    found.extend(f["parent"]["key"].as_str());
    found.extend(f["subtasks"].as_array().into_iter().flatten().filter_map(|s| s["key"].as_str()));
    for link in f["issuelinks"].as_array().into_iter().flatten() {
        found.extend(link["outwardIssue"]["key"].as_str().or_else(|| link["inwardIssue"]["key"].as_str()));
    }
    let mut seen: Vec<String> = Vec::new();
    for key in found {
        if key != own && is_key(key) && !seen.iter().any(|s| s == key) {
            seen.push(key.to_owned());
        }
    }
    seen
}

/// The repositories of the three inovacc organizations a text names (`inovacc/some-repository`, `inovacc-core/ai`), each once.
pub(crate) fn repositories_in(text: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))) {
        let word = word.trim_end_matches(['.', '/']);
        let Some((org, repo)) = word.split_once('/') else { continue };
        let named = matches!(org, "inovacc" | "inovacc-core" | "inovacc-shared")
            && !repo.is_empty()
            && !repo.contains('/')
            && repo.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if named && !seen.iter().any(|s| s == word) {
            seen.push(word.to_owned());
        }
    }
    seen
}

/// Jira's time (`2026-12-04T05:31:07.123-0300`) in RFC 3339 (`2026-12-04T05:31:07-03:00`).
pub(crate) fn rfc3339(jira: &str) -> Option<String> {
    DateTime::parse_from_str(jira, "%Y-%m-%dT%H:%M:%S%.f%z").ok().map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, false))
}

/// A random identifier in the UUID shape the contract asks for (version 4 and its variant bits set).
pub(crate) fn uuid() -> String {
    let n = (ulid::Ulid::new().0 & !(0xf << 76) | (0x4 << 76)) & !(0x3 << 62) | (0x2 << 62);
    let h = format!("{n:032x}");
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn name(person: &Value) -> Option<&str> {
    person["displayName"].as_str().filter(|n| !n.is_empty())
}

/// The record's text, as the site returned the issue.
pub(crate) fn issue_text(issue: &Value) -> String {
    let f = &issue["fields"];
    let list = |v: &Value, key: &str| {
        v.as_array().map(|a| a.iter().filter_map(|x| x[key].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default()
    };
    let mut lines = vec![
        format!("Key: {}", issue["key"].as_str().unwrap_or_default()),
        format!("Type: {}", f["issuetype"]["name"].as_str().unwrap_or_default()),
        format!("Status: {}", f["status"]["name"].as_str().unwrap_or_default()),
        format!("Summary: {}", f["summary"].as_str().unwrap_or_default()),
        format!("Assignee: {}", name(&f["assignee"]).unwrap_or("unassigned")),
    ];
    if let Some(parent) = f["parent"]["key"].as_str() {
        lines.push(format!("Parent: {parent} {}", f["parent"]["fields"]["summary"].as_str().unwrap_or_default()));
    }
    lines.push(format!(
        "Labels: {}",
        f["labels"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()
    ));
    lines.push(format!("Components: {}", list(&f["components"], "name")));
    let links: Vec<String> = f["issuelinks"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|l| {
                    let (how, other) =
                        if l["outwardIssue"].is_object() { ("outward", &l["outwardIssue"]) } else { ("inward", &l["inwardIssue"]) };
                    Some(format!("{} {}", l["type"][how].as_str()?, other["key"].as_str()?))
                })
                .collect()
        })
        .unwrap_or_default();
    lines.push(format!("Links: {}", links.join("; ")));
    let subtasks: Vec<String> = f["subtasks"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| Some(format!("{} {}", s["key"].as_str()?, s["fields"]["summary"].as_str().unwrap_or_default())))
                .collect()
        })
        .unwrap_or_default();
    lines.push(format!("Sub-tasks: {}", subtasks.join("; ")));
    lines.push(String::new());
    lines.push("Description:".to_owned());
    lines.push(f["description"].as_str().unwrap_or_default().to_owned());
    let comments = f["comment"]["comments"].as_array().cloned().unwrap_or_default();
    if !comments.is_empty() {
        lines.push(String::new());
        lines.push("Comments:".to_owned());
        for c in &comments {
            lines.push(format!(
                "- {} {}: {}",
                name(&c["author"]).unwrap_or("?"),
                c["created"].as_str().unwrap_or_default(),
                c["body"].as_str().unwrap_or_default()
            ));
        }
    }
    lines.join("\n")
}

/// One issue as an `acquisition/1` evidence record.
pub(crate) fn record(issue: &Value, site: &str, request_id: &str, execution_id: &str, acquired_at: &str) -> Value {
    let f = &issue["fields"];
    let key = issue["key"].as_str().unwrap_or_default();
    let kind = f["issuetype"]["name"].as_str().unwrap_or_default();
    let summary = f["summary"].as_str().unwrap_or_default();
    let text = issue_text(issue);
    let sha = Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut related: Vec<Value> = related_keys(issue).into_iter().map(|k| json!({ "kind": "jira_issue", "value": k })).collect();
    related.extend(repositories_in(&text).into_iter().map(|r| json!({ "kind": "repository", "value": r })));
    let mut participants: Vec<Value> = Vec::new();
    for person in
        [&f["assignee"], &f["reporter"]].into_iter().chain(f["comment"]["comments"].as_array().into_iter().flatten().map(|c| &c["author"]))
    {
        if let Some(n) = name(person) {
            if !participants.iter().any(|p| p["display_name"] == n) {
                participants.push(json!({ "display_name": n }));
            }
        }
    }
    let mut out = json!({
        "protocol_version": "acquisition/1",
        "evidence_id": uuid(),
        "request_id": request_id,
        "execution_id": execution_id,
        "source": "jira",
        "source_locator": format!("{key} ({kind}) {summary} — {site}/browse/{key}"),
        "event_at": f["updated"].as_str().and_then(rfc3339),
        "acquired_at": acquired_at,
        "title": summary,
        "participants": participants,
        "project_context": f["project"]["key"].as_str().unwrap_or_default(),
        "content": { "kind": "text", "text": text, "media_type": "text/plain" },
        "content_sha256": sha,
        "acquisition_method": "ui_download",
        "related_entities": related,
        "provenance": {
            "acquirer": "casement",
            "acquirer_version": env!("CARGO_PKG_VERSION"),
            "steps": [
                format!("Opened the Jira site {site} in Casement's Jira tab, signed in as the person"),
                format!("Read {key} through the site's own issue API in that page (GET /rest/api/2/issue/{key})"),
                "Copied the fields as the site returned them; nothing read off the screen".to_owned(),
            ],
        },
        "sensitivity": "internal",
        "completeness": "complete",
        "limitations": [],
    });
    if let Some(reporter) = name(&f["reporter"]) {
        out["author"] = json!({ "display_name": reporter });
    }
    out
}

pub(crate) async fn jira_record(args: String, app: AppHandle) -> Result<String, String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let keys: Vec<String> = words.iter().take_while(|w| is_key(w)).map(|w| (*w).to_owned()).collect();
    let folder = PathBuf::from(words[keys.len()..].join(" "));
    if keys.is_empty() || !folder.is_dir() {
        return Err(USAGE.to_owned());
    }
    let page = crate::tabs::active_page(&app).ok_or_else(|| crate::tabs::NO_PAGE.to_owned())?;
    let site =
        page.url().ok().filter(|u| u.host_str().is_some_and(|h| h.ends_with(".atlassian.net"))).map(|u| u.origin().ascii_serialization());
    let Some(site) = site else {
        return Err(
            "Open the Jira site (<name>.atlassian.net) in the active tab first: the issues are read by its signed-in page.".to_owned()
        );
    };
    tauri::async_runtime::spawn_blocking(move || write_all(&page, &site, &keys, &folder)).await.map_err(|e| e.to_string())?
}

fn write_all(page: &tauri::Webview, site: &str, keys: &[String], folder: &Path) -> Result<String, String> {
    let (request_id, execution_id) = (uuid(), format!("casement-{}", ulid::Ulid::new()));
    let acquired_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let mut written = Vec::new();
    let mut refused = Vec::new();
    for key in keys {
        let line = format!("fetch(\"/rest/api/2/issue/{key}?fields={FIELDS}\").then(r => r.ok ? r.json() : {{ refused: r.status }})");
        let issue = match crate::tabs::run_in(page, &line) {
            Ok(answer) if answer["value"]["key"].is_string() => answer["value"].clone(),
            Ok(answer) => {
                refused.push(format!("{key}: {answer}"));
                continue;
            }
            Err(why) => {
                refused.push(format!("{key}: {why}"));
                continue;
            }
        };
        let file = folder.join(format!("{key}.json"));
        let body = serde_json::to_vec_pretty(&record(&issue, site, &request_id, &execution_id, &acquired_at)).map_err(|e| e.to_string())?;
        std::fs::write(&file, body).map_err(|e| format!("{}: {e}", file.display()))?;
        written.push(file.display().to_string());
    }
    let mut report = format!("{} records written:\n{}", written.len(), written.join("\n"));
    if !refused.is_empty() {
        report.push_str(&format!("\nNot read ({}):\n{}", refused.len(), refused.join("\n")));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_keys_and_repositories_are_found_in_text() {
        assert!(is_key("INV-80") && is_key("PAY101-7") && is_key("A-1"));
        for not in ["", "-", "INV-", "-80", "inv-80", "INV80", "INV-8a", "1NV-80"] {
            assert!(!is_key(not), "{not}");
        }
        let issue = json!({ "key": "INV-80", "fields": {
            "description": "PSR-18, CA-01 and CT-01 are quoted here, not related",
            "parent": { "key": "INV-79" },
            "subtasks": [{ "key": "INV-81" }, { "key": "INV-79" }],
            "issuelinks": [{ "outwardIssue": { "key": "PAY-7" } }, { "inwardIssue": { "key": "INV-80" } }, { "inwardIssue": { "key": "nope" } }]
        } });
        assert_eq!(related_keys(&issue), ["INV-79", "INV-81", "PAY-7"]);
        assert_eq!(related_keys(&json!({ "key": "INV-1", "fields": {} })), Vec::<String>::new());
        assert_eq!(
            repositories_in("`inovacc/inovacc-php` and inovacc-core/ai/apps/x.yaml, github.com/other/x, inovacc/sdk."),
            ["inovacc/inovacc-php", "inovacc/sdk"]
        );
    }

    #[test]
    fn jira_time_becomes_rfc_3339() {
        assert_eq!(rfc3339("2026-12-04T05:31:07.123-0300").as_deref(), Some("2026-12-04T05:31:07-03:00"));
        assert_eq!(rfc3339("2026-12-04T05:31:07.000+0000").as_deref(), Some("2026-12-04T05:31:07+00:00"));
        assert_eq!(rfc3339(""), None);
        assert_eq!(rfc3339("2026-12-04"), None);
    }

    #[test]
    fn an_issue_becomes_a_record_whose_locator_starts_with_its_key() {
        let issue = json!({
            "key": "INV-80",
            "fields": {
                "summary": "Atualizar os contratos", "issuetype": { "name": "História" }, "status": { "name": "Tarefas pendentes" },
                "assignee": null, "reporter": { "displayName": "Pessoa" }, "project": { "key": "INV" },
                "parent": { "key": "INV-79", "fields": { "summary": "Épico" } },
                "description": "h3. 1. História\n* em inovacc/inovacc-php", "labels": [], "components": [], "issuelinks": [],
                "subtasks": [{ "key": "INV-81", "fields": { "summary": "SUB-IMP — a" } }],
                "comment": { "comments": [] }, "updated": "2026-12-04T05:31:07.123-0300"
            }
        });
        let r = record(&issue, "https://x.atlassian.net", "6f1c2a7e-4b8d-4c3e-9a51-0d2f7b6e8c14", "casement-1", "2026-12-04T09:00:00Z");
        assert!(r["source_locator"].as_str().unwrap_or_default().starts_with("INV-80 (História) Atualizar os contratos"), "{r}");
        assert_eq!(r["event_at"], "2026-12-04T05:31:07-03:00");
        let text = r["content"]["text"].as_str().unwrap_or_default();
        let sha: String = Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(r["content_sha256"], sha.as_str());
        assert!(text.contains("Parent: INV-79 Épico") && text.contains("Sub-tasks: INV-81 SUB-IMP — a"), "{text}");
        assert_eq!(
            r["related_entities"],
            json!([
                { "kind": "jira_issue", "value": "INV-79" }, { "kind": "jira_issue", "value": "INV-81" },
                { "kind": "repository", "value": "inovacc/inovacc-php" }
            ])
        );
        assert_eq!(r["author"]["display_name"], "Pessoa");
        let id = r["evidence_id"].as_str().unwrap_or_default();
        assert_eq!((id.len(), id.as_bytes()[14], id.matches('-').count()), (36, b'4', 4), "{id}");
        // every field the schema requires is there
        for field in [
            "protocol_version",
            "evidence_id",
            "request_id",
            "execution_id",
            "source",
            "source_locator",
            "event_at",
            "acquired_at",
            "content",
            "content_sha256",
            "acquisition_method",
            "provenance",
            "sensitivity",
            "completeness",
            "limitations",
        ] {
            assert!(r.get(field).is_some(), "{field}");
        }
    }
}
