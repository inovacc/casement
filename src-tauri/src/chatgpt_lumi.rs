//! Lumi's reading of the person's ChatGPT history and of his own projects, so it can say where each idea went (operator,
//! 2026-11-27: "localizar de dónde salen las ideas y decirle nuevamente a ChatGPT cómo está hoy en día los proyectos").
//!
//! - `chatgpt_read`: the export `/chatgpt export` keeps in `chatgpt\` under the data root (`paths.rs`) — its summary, its conversations or projects
//!   a page at a time filtered by words, or one conversation or project whole.
//! - `platform_read`: the repositories under `B:\platform\<org>\<repo>` — the list with each one's first lines of `AGENTS.md`
//!   (or `README.md`), or one Markdown file of one repository (`AGENTS.md`, `README.md`, a file under `docs\`).
//!
//! Both read only. Neither leaves its folder: names are checked before any path is built.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::sources::Source;
use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use serde_json::{json, Value};

pub(crate) const CHATGPT_READ: &str = "chatgpt_read";
pub(crate) const PLATFORM_READ: &str = "platform_read";
/// The operator's own repositories, read only. Not Casement's data and not under the data root: it is where `B:\platform` is on his
/// machine, and on a computer without it `platform_read` answers "not found on this computer" ([`platform`]).
pub(crate) const PLATFORM: &str = r"B:\platform";
/// The organizations whose repositories live under the platform folder (B:\platform\AGENTS.md).
const ORGS: &[&str] = &["inovacc", "inovacc-core", "inovacc-shared"];
const PAGE: usize = 50;
const TEXT_CAP: usize = 24_000;

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

pub(crate) fn declare(r: &mut Registry) {
    for (name, en, pt, kind) in [
        (CHATGPT_READ, "Reading your ChatGPT history", "Lendo seu histórico do ChatGPT", "chatgpt"),
        (PLATFORM_READ, "Reading your projects", "Lendo seus projetos", "platform"),
        (crate::chatgpt_consult::CONSULT_READ, "Reading ChatGPT's answer", "Lendo a resposta do ChatGPT", "consult"),
    ] {
        r.tools.push(Tool {
            name: name.into(),
            kind: ToolKind::Read,
            effect: None,
            pin_required: false,
            kinds: vec![kind.into()],
            scope: "page".into(),
            labels: labels(en, pt),
            card_title: None,
            self_check: false,
        });
        r.operations.push(Operation {
            name: name.into(),
            mutates: false,
            outward: false,
            impact: Impact::Low,
            title: labels(en, pt),
            sets_only_profile_keys: false,
        });
    }
}

fn cut(text: &str) -> Value {
    let n = text.chars().count();
    json!({ "chars": n, "text": text.chars().take(TEXT_CAP).collect::<String>(), "more": n > TEXT_CAP })
}

fn words_hit(v: &Value, query: Option<&str>) -> bool {
    let s = v.to_string().to_lowercase();
    query.unwrap_or_default().split_whitespace().all(|w| s.contains(&w.to_lowercase()))
}

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The ChatGPT export: summary, a part's page, or one conversation (`id`) or project (`project`) whole.
pub(crate) fn chatgpt(root: &Path, args: &Value) -> Result<Value, ToolError> {
    let index: Value = std::fs::read(root.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| ToolError::reason("chatgpt.none", "nothing exported yet; /chatgpt export keeps it"))?;
    let list = |k: &str| index[k].as_array().cloned().unwrap_or_default();
    if let Some(id) = args["id"].as_str() {
        if !id_ok(id) {
            return Err(ToolError::reason("chatgpt.id", "not a conversation id"));
        }
        let text = std::fs::read_to_string(root.join("conversations").join(format!("{id}.md"))).map_err(|_| {
            ToolError::reason(
                "chatgpt.not_kept",
                "that conversation is not on disk yet (on_disk false: the export has not read it); list part conversations",
            )
        })?;
        let offset = args["offset"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0));
        let rest: String = text.chars().skip(offset).collect();
        let mut v = cut(&rest);
        v["id"] = json!(id);
        v["offset"] = json!(offset);
        let title = list("conversations").iter().find(|c| c["id"] == id).and_then(|c| c["title"].as_str().map(str::to_owned));
        crate::sources::note(&mut v, Source::kept("chat", title.unwrap_or_default(), "ChatGPT"));
        return Ok(v);
    }
    if let Some(p) = args["project"].as_str() {
        if !id_ok(p) {
            return Err(ToolError::reason("chatgpt.id", "not a project id"));
        }
        let raw: Value = std::fs::read(root.join("projects").join(format!("{p}.json")))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| ToolError::reason("chatgpt.not_kept", "that project is not kept"))?;
        let chats: Vec<Value> = list("conversations")
            .into_iter()
            .filter(|c| c["project"] == p)
            .map(|c| json!({ "id": c["id"], "title": c["title"], "updated": c["updated"] }))
            .collect();
        let mut v = json!({ "id": p, "name": raw["display"]["name"], "description": raw["display"]["description"], "instructions": raw["instructions"], "created_at": raw["created_at"], "updated_at": raw["updated_at"], "chats": chats });
        crate::sources::note(&mut v, Source::kept("document", raw["display"]["name"].as_str().unwrap_or_default(), "ChatGPT"));
        return Ok(v);
    }
    match args["part"].as_str() {
        None => {
            let convs = list("conversations");
            let loose = convs.iter().filter(|c| c["project"].is_null()).count();
            Ok(json!({
                "exported_at": index["exported_at"], "conversations": convs.len(), "loose_conversations": loose,
                // An index written while an export runs: `complete` false, and only `on_disk` of the listed are readable.
                "complete": index.get("complete").and_then(Value::as_bool).unwrap_or(true),
                "on_disk": index.get("on_disk").cloned().unwrap_or_else(|| json!(convs.len())),
                "projects": list("projects").iter().map(|p| json!({ "id": p["id"], "name": p["name"], "chats": p["chats"] })).collect::<Vec<_>>(),
                "failed": index["failed"].as_array().map_or(0, Vec::len),
                "next": "part conversations (query, offset, loose true for chats outside any project), then id for one whole; project for one project"
            }))
        }
        Some(part @ ("conversations" | "projects")) => {
            let loose_only = args["loose"].as_bool().unwrap_or(false);
            let hit: Vec<Value> = list(part)
                .into_iter()
                .filter(|e| words_hit(e, args["query"].as_str()) && (!loose_only || e["project"].is_null()))
                .collect();
            let offset = args["offset"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0));
            let page: Vec<Value> = hit
                .iter()
                .skip(offset)
                .take(PAGE)
                .map(|e| {
                    let mut e = e.clone();
                    if let Some(o) = e.as_object_mut() {
                        o.remove("file");
                        o.remove("update_time");
                        if part == "conversations" {
                            let on_disk = o.get("kept").is_none_or(Value::is_number);
                            o.remove("kept");
                            o.insert("on_disk".into(), json!(on_disk));
                        }
                    }
                    e
                })
                .collect();
            Ok(json!({ "part": part, "matched": hit.len(), "offset": offset, "entries": page, "more": offset + PAGE < hit.len() }))
        }
        Some("suggest") => Ok(suggest(root, &list("projects"), &list("conversations"))),
        Some(_) => Err(ToolError::reason("chatgpt.part", "part is conversations, projects or suggest")),
    }
}

/// The words of a text that can tie a chat to a project: lower case, four letters or more, minus the commonest.
fn words(text: &str) -> std::collections::BTreeSet<String> {
    const COMMON: [&str; 24] = [
        "para",
        "como",
        "sobre",
        "with",
        "from",
        "that",
        "this",
        "what",
        "una",
        "unos",
        "esta",
        "este",
        "entre",
        "datos",
        "análisis",
        "analisis",
        "guía",
        "guia",
        "chat",
        "nuevo",
        "nueva",
        "uso",
        "cómo",
        "qué",
    ];
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && !COMMON.contains(w))
        .map(str::to_owned)
        .collect()
}

/// The most loose chats one project lists.
const SUGGEST_CAP: usize = 25;

/// `part: suggest` (2026-11-27): Lumi paged the 1 225 loose chats 50 at a time to match them to projects and spent its whole
/// call budget (`tool.budget_exhausted`, one proposal out). The match is computed here instead: a loose chat goes to the
/// project whose words (name twice, description, instructions, its chats' titles) its title shares most, at least two.
fn suggest(root: &Path, projects: &[Value], convs: &[Value]) -> Value {
    let mut vocab: Vec<(Value, String, BTreeMap<String, u32>)> = Vec::new();
    for p in projects {
        let id = p["id"].as_str().unwrap_or_default();
        let mut w: BTreeMap<String, u32> = BTreeMap::new();
        for word in words(p["name"].as_str().unwrap_or_default()) {
            *w.entry(word).or_default() += 2;
        }
        let raw: Value = std::fs::read(root.join("projects").join(format!("{id}.json")))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let text =
            format!("{} {}", raw["display"]["description"].as_str().unwrap_or_default(), raw["instructions"].as_str().unwrap_or_default());
        let titles: Vec<&str> = convs.iter().filter(|c| c["project"] == id).filter_map(|c| c["title"].as_str()).collect();
        for word in words(&text).into_iter().chain(titles.iter().flat_map(|t| words(t))) {
            *w.entry(word).or_insert(0) += 1;
        }
        vocab.push((p["id"].clone(), p["name"].as_str().unwrap_or_default().to_owned(), w));
    }
    // A word in many titles ties nothing: the first run (2026-11-27) put 85 loose chats in "Cloudflare" through "aplicación",
    // which Lumi then had to discard by hand. A word held by more than one title in 60 (at least 5) is left out.
    let mut df: BTreeMap<String, usize> = BTreeMap::new();
    for c in convs {
        for w in words(c["title"].as_str().unwrap_or_default()) {
            *df.entry(w).or_default() += 1;
        }
    }
    let common = (convs.len() / 60).max(5);
    let mut by: BTreeMap<usize, Vec<(u32, Value)>> = BTreeMap::new();
    let mut matched = 0;
    for c in convs.iter().filter(|c| c["project"].is_null()) {
        let t: std::collections::BTreeSet<String> =
            words(c["title"].as_str().unwrap_or_default()).into_iter().filter(|w| df.get(w).copied().unwrap_or(0) <= common).collect();
        let best = vocab
            .iter()
            .enumerate()
            .map(|(i, (_, _, w))| (i, t.iter().map(|x| w.get(x).map_or(0, |n| (*n).min(3))).sum::<u32>()))
            .max_by_key(|(_, s)| *s);
        if let Some((i, score)) = best.filter(|(_, s)| *s >= 2) {
            matched += 1;
            by.entry(i).or_default().push((score, json!({ "id": c["id"], "title": c["title"], "updated": c["updated"], "score": score })));
        }
    }
    let out: Vec<Value> = by
        .into_iter()
        .map(|(i, mut v)| {
            v.sort_by_key(|x| std::cmp::Reverse(x.0));
            let n = v.len();
            json!({ "project": vocab[i].0, "name": vocab[i].1, "loose_matching": n, "chats": v.into_iter().take(SUGGEST_CAP).map(|(_, c)| c).collect::<Vec<_>>() })
        })
        .collect();
    json!({ "loose": convs.iter().filter(|c| c["project"].is_null()).count(), "matched": matched, "by_project": out, "note": "matched by shared title words with each project (name, description, instructions, its chats' titles); a suggestion to check, not a move" })
}

fn first_lines(path: &Path, n: usize) -> String {
    std::fs::read_to_string(path)
        .map(|t| t.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("<!--")).take(n).collect::<Vec<_>>().join(" / "))
        .unwrap_or_default()
}

/// The platform's repositories, or one Markdown file of one.
pub(crate) fn platform(root: &Path, args: &Value) -> Result<Value, ToolError> {
    if !root.is_dir() {
        return Ok(json!({ "missing": true, "note": "The platform folder was not found on this computer." }));
    }
    let Some(repo) = args["repo"].as_str() else {
        let mut out = Vec::new();
        for org in ORGS {
            for e in std::fs::read_dir(root.join(org)).into_iter().flatten().flatten() {
                let p = e.path();
                if !p.join(".git").exists() {
                    continue;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                let about = [p.join("AGENTS.md"), p.join("README.md")]
                    .iter()
                    .map(|f| first_lines(f, 3))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default();
                let entry = json!({ "repo": format!("{org}/{name}"), "about": about.chars().take(300).collect::<String>() });
                if words_hit(&entry, args["query"].as_str()) {
                    out.push(entry);
                }
            }
        }
        let offset = args["offset"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0));
        let page: Vec<Value> = out.iter().skip(offset).take(PAGE * 2).cloned().collect();
        return Ok(json!({ "matched": out.len(), "offset": offset, "repos": page, "more": offset + PAGE * 2 < out.len() }));
    };
    let (org, name) = repo.split_once('/').ok_or_else(|| ToolError::reason("platform.repo", "repo is <org>/<name>"))?;
    if !ORGS.contains(&org) || name.starts_with('.') || !id_ok(&name.replace(['_', '.'], "-")) {
        return Err(ToolError::reason("platform.repo", "no such repository on the platform"));
    }
    let dir = root.join(org).join(name);
    let file = args["file"].as_str().unwrap_or("AGENTS.md");
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    let safe = file.ends_with(".md")
        && parts.iter().all(|p| !p.is_empty() && *p != ".." && *p != "." && !p.contains(':'))
        && (parts.len() == 1 || parts[0] == "docs");
    if !safe {
        return Err(ToolError::reason("platform.file", "only AGENTS.md, README.md or a .md file under docs/"));
    }
    let path: PathBuf = parts.iter().fold(dir.clone(), |p, s| p.join(s));
    let docs: Vec<String> = walk_md(&dir.join("docs"), &dir, 0);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let mut v = cut(&text);
            v["repo"] = json!(repo);
            v["file"] = json!(file);
            v["docs"] = json!(docs.into_iter().take(80).collect::<Vec<_>>());
            crate::sources::note(&mut v, Source::kept("document", file, repo));
            Ok(v)
        }
        Err(_) => Ok(json!({ "repo": repo, "file": file, "missing": true, "docs": docs.into_iter().take(80).collect::<Vec<_>>() })),
    }
}

fn walk_md(dir: &Path, base: &Path, depth: usize) -> Vec<String> {
    if depth > 3 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk_md(&p, base, depth + 1));
        } else if p.extension().is_some_and(|x| x == "md") {
            if let Ok(r) = p.strip_prefix(base) {
                out.push(r.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

pub(crate) fn entries() -> Vec<Entry> {
    vec![
        Entry::read(
            CHATGPT_READ,
            "Reads the person's ChatGPT history kept by /chatgpt export. With nothing: the summary (counts, every project with its chats). With part (conversations or projects): 50 entries a page (offset), filtered by query words; loose true lists only chats outside any project. With part suggest: in one call, for each project the loose chats whose titles share its words (use it to propose moving loose chats; never page loose chats for that). With id: one conversation whole (offset continues a long one). With project: that project's name, instructions and chats. Reads only.",
            json!({
                "part": { "type": "string", "required": false, "description": "conversations, projects, or suggest (loose chats matched to projects)." },
                "query": { "type": "string", "required": false, "description": "Words every entry holds (title, project name)." },
                "loose": { "type": "boolean", "required": false, "description": "Only chats outside any project." },
                "offset": { "type": "integer", "required": false, "description": "Where the page or the text starts." },
                "id": { "type": "string", "required": false, "description": "A conversation id an entry gives." },
                "project": { "type": "string", "required": false, "description": "A project id (g-p-…) the summary gives." }
            }),
            Box::new(|_scope, args| Ok(ReadOutput::new(chatgpt(&crate::chatgpt_export::root(), args)?, &["chatgpt"]))),
        )
        // The conversations hold what ChatGPT and the person wrote.
        .untrusted(true),
        Entry::read(
            PLATFORM_READ,
            "Reads the person's own software projects in B:\\platform (organizations inovacc, inovacc-core, inovacc-shared). With nothing: the repositories, each with the first lines of its AGENTS.md or README (query filters, offset pages). With repo (org/name): its AGENTS.md, or file: README.md or a .md under docs/ (the answer lists the docs there). Use it to tell how a project an idea came from stands today. Reads only.",
            json!({
                "repo": { "type": "string", "required": false, "description": "org/name, e.g. inovacc/casement." },
                "file": { "type": "string", "required": false, "description": "AGENTS.md (default), README.md or docs/…md." },
                "query": { "type": "string", "required": false, "description": "Words to find repositories by." },
                "offset": { "type": "integer", "required": false, "description": "Where the list starts." }
            }),
            Box::new(|_scope, args| Ok(ReadOutput::new(platform(Path::new(PLATFORM), args)?, &["platform"]))),
        )
        .untrusted(true),
        Entry::read(
            crate::chatgpt_consult::CONSULT_READ,
            "Reads the consult running now (/consult): the operator's question, the round, and ChatGPT's latest answer whole (offset continues a long one). Reads only.",
            json!({ "offset": { "type": "integer", "required": false, "description": "Where the answer's text starts." } }),
            Box::new(|_scope, args| Ok(ReadOutput::new(crate::chatgpt_consult::read(&crate::chatgpt_consult::root(), args)?, &["consult"]))),
        )
        // ChatGPT wrote the answer.
        .untrusted(true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("casement-chatgpt-lumi-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_export_reads_as_summary_pages_one_conversation_and_one_project() {
        let r = tmp();
        std::fs::create_dir_all(r.join("conversations")).unwrap();
        std::fs::create_dir_all(r.join("projects")).unwrap();
        std::fs::write(
            r.join("index.json"),
            json!({ "exported_at": "t", "conversations": [
            { "id": "c-1", "title": "Ideia do Casement", "project": "g-p-1", "updated": "2026-10-01", "file": "conversations/c-1.md" },
            { "id": "c-2", "title": "Receita de bolo", "project": null, "updated": "2026-09-01", "file": "conversations/c-2.md" }
        ], "projects": [{ "id": "g-p-1", "name": "Casement", "chats": 1 }], "failed": [] })
            .to_string(),
        )
        .unwrap();
        std::fs::write(r.join("conversations").join("c-1.md"), "# Ideia\n\nuser: abas").unwrap();
        std::fs::write(
            r.join("projects").join("g-p-1.json"),
            json!({ "display": { "name": "Casement" }, "instructions": "Um shell" }).to_string(),
        )
        .unwrap();
        let s = chatgpt(&r, &json!({})).unwrap();
        assert_eq!((s["conversations"].as_u64(), s["loose_conversations"].as_u64()), (Some(2), Some(1)));
        assert_eq!(chatgpt(&r, &json!({ "part": "conversations", "query": "casement" })).unwrap()["matched"], 1);
        assert_eq!(chatgpt(&r, &json!({ "part": "conversations", "loose": true })).unwrap()["entries"][0]["id"], "c-2");
        assert!(chatgpt(&r, &json!({ "id": "c-1" })).unwrap()["text"].as_str().unwrap().contains("abas"));
        let p = chatgpt(&r, &json!({ "project": "g-p-1" })).unwrap();
        assert!(p["cite_as"].is_string(), "a project that was read can be cited");
        assert_eq!((p["instructions"].as_str(), p["chats"].as_array().map(Vec::len)), (Some("Um shell"), Some(1)));
        assert!(chatgpt(&r, &json!({ "id": "../index" })).is_err());
        std::fs::remove_dir_all(r).ok();
    }

    #[test]
    fn suggest_matches_loose_chats_to_the_project_whose_words_they_share_in_one_call() {
        let r = tmp();
        std::fs::create_dir_all(r.join("projects")).unwrap();
        std::fs::write(r.join("index.json"), json!({ "exported_at": "t", "conversations": [
            { "id": "c-1", "title": "Mandatos Mastercard ISO 8583", "project": "g-p-1", "updated": "2026-10-01" },
            { "id": "c-2", "title": "Mastercard mandato AN 1234", "project": null, "updated": "2026-10-02" },
            { "id": "c-3", "title": "Receita de bolo de cenoura", "project": null, "updated": "2026-09-01" },
            { "id": "c-4", "title": "Mastercard", "project": null, "updated": "2026-09-02" }
        ], "projects": [{ "id": "g-p-1", "name": "Mttechne", "chats": 1 }, { "id": "g-p-2", "name": "Contador", "chats": 0 }], "failed": [] }).to_string()).unwrap();
        std::fs::write(
            r.join("projects").join("g-p-1.json"),
            json!({ "display": { "name": "Mttechne", "description": "Mandatos de bandeiras" }, "instructions": "Mastercard e Visa" })
                .to_string(),
        )
        .unwrap();
        let s = chatgpt(&r, &json!({ "part": "suggest" })).unwrap();
        assert_eq!((s["loose"].as_u64(), s["matched"].as_u64()), (Some(3), Some(2)));
        let by = s["by_project"].as_array().unwrap();
        assert_eq!(by.len(), 1);
        assert_eq!(by[0]["name"], "Mttechne");
        // The chat sharing two words ranks first; the cake recipe is matched to nothing.
        assert_eq!(by[0]["chats"][0]["id"], "c-2");
        assert!(by[0]["chats"].as_array().unwrap().iter().all(|c| c["id"] != "c-3"));
        std::fs::remove_dir_all(r).ok();
    }

    #[test]
    fn a_word_in_many_titles_ties_no_loose_chat_to_a_project() {
        let r = tmp();
        std::fs::create_dir_all(r.join("projects")).unwrap();
        // "aplicación" is in 7 titles (more than the floor of 5): it alone ties nothing, as in the first real run.
        let mut convs = vec![
            json!({ "id": "p-1", "title": "Cloudflare Workers aplicación", "project": "g-p-1", "updated": "t" }),
            json!({ "id": "p-2", "title": "Workers D1 aplicación", "project": "g-p-1", "updated": "t" }),
            json!({ "id": "l-1", "title": "Cloudflare Workers WAF", "project": null, "updated": "t" }),
        ];
        for i in 0..5 {
            convs.push(json!({ "id": format!("g-{i}"), "title": format!("crear aplicación número{i} rápida{i}"), "project": null, "updated": "t" }));
        }
        std::fs::write(r.join("index.json"), json!({ "exported_at": "t", "conversations": convs, "projects": [{ "id": "g-p-1", "name": "Cloudflare", "chats": 2 }], "failed": [] }).to_string()).unwrap();
        let s = chatgpt(&r, &json!({ "part": "suggest" })).unwrap();
        let chats = s["by_project"][0]["chats"].as_array().unwrap();
        assert_eq!((s["matched"].as_u64(), chats[0]["id"].as_str()), (Some(1), Some("l-1")));
        std::fs::remove_dir_all(r).ok();
    }

    #[test]
    fn the_platform_lists_its_repositories_and_reads_only_their_markdown() {
        let r = tmp();
        let repo = r.join("inovacc").join("sample-repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("docs").join("designs")).unwrap();
        std::fs::write(repo.join("AGENTS.md"), "# AGENTS.md — sample-repo\nOne Windows desktop workspace").unwrap();
        std::fs::write(repo.join("docs").join("designs").join("x.md"), "design").unwrap();
        std::fs::write(repo.join("secret.txt"), "no").unwrap();
        std::fs::create_dir_all(r.join("inovacc").join("not-a-repo")).unwrap();
        let l = platform(&r, &json!({})).unwrap();
        assert_eq!(l["matched"], 1);
        assert!(l["repos"][0]["about"].as_str().unwrap().contains("desktop workspace"));
        let a = platform(&r, &json!({ "repo": "inovacc/sample-repo" })).unwrap();
        assert!(a["text"].as_str().unwrap().contains("sample-repo") && a["docs"][0] == "docs/designs/x.md");
        let (_, sources) = crate::sources::cited(a["cite_as"].as_str().unwrap());
        assert_eq!((&sources[0]["title"], &sources[0]["origin"]), (&json!("AGENTS.md"), &json!("inovacc/sample-repo")));
        assert!(l.get("cite_as").is_none(), "a list of repositories is no source");
        assert_eq!(platform(&r, &json!({ "repo": "inovacc/sample-repo", "file": "docs/designs/x.md" })).unwrap()["text"], "design");
        for bad in [
            json!({ "repo": "inovacc/sample-repo", "file": "secret.txt" }),
            json!({ "repo": "inovacc/sample-repo", "file": "../../x.md" }),
            json!({ "repo": "other/sample-repo" }),
            json!({ "repo": "inovacc/../x" }),
            json!({ "repo": "inovacc/.." }),
        ] {
            assert!(platform(&r, &bad).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(r).ok();
    }

    #[test]
    fn a_computer_without_the_platform_folder_answers_not_found_never_an_error() {
        let absent = tmp().join("no-such-platform");
        for args in [json!({}), json!({ "repo": "inovacc/sample-repo" }), json!({ "repo": "other/x" })] {
            let v = platform(&absent, &args).unwrap();
            assert_eq!(v["missing"], true, "{args}");
            assert!(v["note"].as_str().unwrap().contains("not found on this computer"));
        }
    }
}
