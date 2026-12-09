//! `/jira import <PROJECT> <folder>` (operator, 2026-12-04: "crea un épico por cada uno, historias, ítems de esa historia … y
//! dejarlo publicado"). Each Markdown file of the folder that opens with `# EPIC — <title>` becomes one epic of the Jira project,
//! each `## STORY S<n> — <title>` under it a story (issue type `História`) whose parent is the epic, and each
//! `### SUB-IMP|SUB-TEST|SUB-TASK — <title>` under a story a sub-task of that story. Everything else is the card's description,
//! turned from Markdown into Jira's wiki markup, which the version 2 issue API renders (a card written in Markdown shows its
//! marks raw, as the client's own card MDT-201 does with `h2.`).
//!
//! The cards are created by the signed-in Jira page itself (`tabs::run_in`), so no token is made or kept: the active tab must be
//! on the person's `<site>.atlassian.net`. Proven in that page first (2026-12-04): `fetch("/rest/api/3/myself")` → 200,
//! `POST /rest/api/3/project` → 201 (project INV), the project's issue types Epic, História, Subtask.
//!
//! Every card created is written at once to `jira-created.json` in the folder (`<file>#epic`, `<file>#S1`, `<file>#S1/0` → key),
//! and a card already there is not created again: a run that stops half way is run again as it is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::AppHandle;

const USAGE: &str = "Use /jira import <PROJECT> <folder>: with the Jira site open in the active tab, every file of the folder that \
                     starts with `# EPIC — ` becomes an epic with its stories and sub-tasks.";
/// Jira's limit for a summary, in characters.
const SUMMARY_MAX: usize = 255;
/// Between two cards, so the site sees a person's pace rather than a burst.
const PACE: Duration = Duration::from_millis(400);
const LEDGER: &str = "jira-created.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Epic,
    Story,
    Sub,
}

impl Kind {
    fn issue_type(self) -> &'static str {
        match self {
            Kind::Epic => "Epic",
            Kind::Story => "História",
            Kind::Sub => "Subtask",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Card {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    pub children: Vec<Card>,
}

/// The epic a file describes, or none when it does not open with `# EPIC — `.
pub(crate) fn parse(md: &str) -> Option<Card> {
    let mut lines = md.lines();
    let first = lines.find(|l| !l.trim().is_empty())?;
    let title = first.strip_prefix("# EPIC — ")?.trim().to_owned();
    let mut epic = Card { kind: Kind::Epic, title, body: String::new(), children: Vec::new() };
    for line in lines {
        if let Some(rest) = line.strip_prefix("## STORY ") {
            // `S1 — <title>`: the card's title is what follows the story's number
            let title = rest.split_once(" — ").map_or(rest, |(_, t)| t).trim().to_owned();
            epic.children.push(Card { kind: Kind::Story, title, body: String::new(), children: Vec::new() });
        } else if let (Some(rest), Some(story)) = (line.strip_prefix("### "), epic.children.last_mut()) {
            if rest.starts_with("SUB-") {
                story.children.push(Card { kind: Kind::Sub, title: rest.trim().to_owned(), body: String::new(), children: Vec::new() });
            } else {
                push_line(current(&mut epic), line);
            }
        } else {
            push_line(current(&mut epic), line);
        }
    }
    trim_bodies(&mut epic);
    Some(epic)
}

/// The card the next line belongs to: the last sub-task of the last story, else the last story, else the epic.
fn current(epic: &mut Card) -> &mut Card {
    let Some(s) = epic.children.len().checked_sub(1) else { return epic };
    match epic.children[s].children.len().checked_sub(1) {
        None => &mut epic.children[s],
        Some(n) => &mut epic.children[s].children[n],
    }
}

fn push_line(card: &mut Card, line: &str) {
    card.body.push_str(line);
    card.body.push('\n');
}

fn trim_bodies(card: &mut Card) {
    card.body = card.body.trim().trim_end_matches("---").trim().to_owned();
    card.children.iter_mut().for_each(trim_bodies);
}

/// A summary Jira accepts: at most [`SUMMARY_MAX`] characters, cut with `…`.
pub(crate) fn summary(title: &str) -> String {
    if title.chars().count() <= SUMMARY_MAX {
        return title.to_owned();
    }
    let mut cut: String = title.chars().take(SUMMARY_MAX - 1).collect();
    cut.push('…');
    cut
}

/// Markdown as Jira's wiki markup: headings `h1.`–`h6.`, bullets `*`/`**`, numbered `#`, `**bold**` → `*bold*`, `*it*` → `_it_`,
/// `` `code` `` → `{{code}}`. `[` and `{` are escaped, since the wiki reads them as a link and a macro.
pub(crate) fn wiki(md: &str) -> String {
    let mut out = String::new();
    for line in md.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let depth = indent / 2 + 1;
        let converted = if let Some((level, rest)) = heading(trimmed) {
            format!("h{level}. {}", inline(rest))
        } else if let Some(rest) = trimmed.strip_prefix("- [ ] ").or_else(|| trimmed.strip_prefix("- [x] ")) {
            format!("{} (?) {}", "*".repeat(depth), inline(rest))
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            format!("{} {}", "*".repeat(depth), inline(rest))
        } else if let Some(rest) = numbered(trimmed) {
            format!("{} {}", "#".repeat(depth), inline(rest))
        } else if trimmed == "---" {
            "----".to_owned()
        } else {
            inline(line)
        };
        out.push_str(&converted);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    (1..=6).contains(&level).then(|| line[level..].strip_prefix(' ')).flatten().map(|rest| (level, rest))
}

/// `12. text` → `text`.
fn numbered(line: &str) -> Option<&str> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| line[digits..].strip_prefix(". ")).flatten()
}

fn escape(text: &str) -> String {
    text.replace('[', "\\[").replace('{', "\\{")
}

fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                out.push_str(&format!("{{{{{}}}}}", escape(&after[..end])));
                rest = &after[end + 1..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = after.find("**").filter(|&e| e > 0) {
                out.push_str(&format!("*{}*", escape(&after[..end])));
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('*') {
            if let Some(end) = after.find('*').filter(|&e| e > 0 && !after.starts_with(' ')) {
                out.push_str(&format!("_{}_", escape(&after[..end])));
                rest = &after[end + 1..];
                continue;
            }
        }
        let next = rest.char_indices().nth(1).map_or(rest.len(), |(i, _)| i);
        out.push_str(&escape(&rest[..next]));
        rest = &rest[next..];
    }
    out
}

/// The issue API's body for one card.
fn payload(project: &str, card: &Card, parent: Option<&str>) -> Value {
    let mut fields = json!({
        "project": { "key": project },
        "issuetype": { "name": card.kind.issue_type() },
        "summary": summary(&card.title),
        "description": wiki(&card.body),
    });
    if let Some(key) = parent {
        fields["parent"] = json!({ "key": key });
    }
    json!({ "fields": fields })
}

/// The line the page runs to create one card: its status and the new key, or Jira's refusal.
fn create_line(body: &Value) -> String {
    let literal = serde_json::to_string(&body.to_string()).unwrap_or_default();
    format!(
        "fetch(\"/rest/api/2/issue\", {{ method: \"POST\", headers: {{ \"Content-Type\": \"application/json\", \"Accept\": \"application/json\" }}, \
         body: {literal} }}).then(async r => {{ const t = await r.text(); let j = {{}}; try {{ j = JSON.parse(t); }} catch (e) {{}} \
         return {{ status: r.status, key: j.key || null, refused: r.ok ? null : t.slice(0, 400) }}; }})"
    )
}

#[tauri::command]
pub(crate) async fn jira_run(args: String, app: AppHandle) -> Result<String, String> {
    if let Some(rest) = args.trim_start().strip_prefix("record ") {
        return crate::jira_record::jira_record(rest.to_owned(), app).await;
    }
    let mut words = args.split_whitespace();
    if words.next() != Some("import") {
        return Err(USAGE.to_owned());
    }
    let project = words.next().filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())).ok_or(USAGE)?;
    let folder = PathBuf::from(words.collect::<Vec<_>>().join(" "));
    if !folder.is_dir() {
        return Err(format!("{} is not a folder. {USAGE}", folder.display()));
    }
    let page = crate::tabs::active_page(&app).ok_or_else(|| crate::tabs::NO_PAGE.to_owned())?;
    let on_jira = page.url().ok().and_then(|u| u.host_str().map(|h| h.ends_with(".atlassian.net"))).unwrap_or(false);
    if !on_jira {
        return Err(
            "Open the Jira site (<name>.atlassian.net) in the active tab first: the cards are created by its signed-in page.".to_owned()
        );
    }
    let project = project.to_owned();
    tauri::async_runtime::spawn_blocking(move || import(&page, &project, &folder)).await.map_err(|e| e.to_string())?
}

fn import(page: &tauri::Webview, project: &str, folder: &Path) -> Result<String, String> {
    let ledger_file = folder.join(LEDGER);
    let mut ledger: BTreeMap<String, String> =
        std::fs::read(&ledger_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    files.sort();
    let (mut made, mut kept, mut refused) = ([0usize; 3], 0usize, Vec::new());
    let mut create = |id: String, card: &Card, parent: Option<&str>, ledger: &mut BTreeMap<String, String>| -> Option<String> {
        if let Some(key) = ledger.get(&id) {
            kept += 1;
            return Some(key.clone());
        }
        std::thread::sleep(PACE);
        let answer = crate::tabs::run_in(page, &create_line(&payload(project, card, parent)));
        let key = answer.as_ref().ok().and_then(|a| a["value"]["key"].as_str()).map(str::to_owned);
        match &key {
            Some(key) => {
                ledger.insert(id, key.clone());
                let _ = std::fs::write(&ledger_file, serde_json::to_vec_pretty(&*ledger).unwrap_or_default());
                made[card.kind as usize] += 1;
            }
            None => refused.push(format!("{id}: {}", answer.map_or_else(|e| e, |a| a.to_string()))),
        }
        key
    };
    let mut epics = 0;
    for file in &files {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(epic) = std::fs::read_to_string(file).ok().as_deref().and_then(parse) else { continue };
        epics += 1;
        let Some(epic_key) = create(format!("{name}#epic"), &epic, None, &mut ledger) else { continue };
        for (s, story) in epic.children.iter().enumerate() {
            let story_id = format!("{name}#S{}", s + 1);
            let Some(story_key) = create(story_id.clone(), story, Some(&epic_key), &mut ledger) else { continue };
            for (n, sub) in story.children.iter().enumerate() {
                create(format!("{story_id}/{n}"), sub, Some(&story_key), &mut ledger);
            }
        }
    }
    let mut report = format!(
        "{epics} epic files in {}. Created in {project}: {} epics, {} stories, {} sub-tasks; {kept} were there from before ({LEDGER}).",
        folder.display(),
        made[Kind::Epic as usize],
        made[Kind::Story as usize],
        made[Kind::Sub as usize]
    );
    if !refused.is_empty() {
        report.push_str(&format!("\nRefused ({}):\n{}", refused.len(), refused.join("\n")));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# EPIC — [INOVACC] [Alpha] Integração\n\n## Objetivo\n- um\n\n---\n\n## STORY S1 — [INOVACC] [Alpha] [Back] Remover\n\n### 1. História de Usuário\n*Como* PM,\n\n### SUB-IMP — Remover constante\nLinha da sub.\n\n### SUB-TEST — Testes\nOutra.\n\n## STORY S2 — Segunda\ncorpo\n";

    #[test]
    fn a_file_becomes_an_epic_with_its_stories_and_their_sub_tasks() {
        let epic = parse(SAMPLE).expect("an epic");
        assert_eq!(epic.title, "[INOVACC] [Alpha] Integração");
        assert_eq!(epic.body, "## Objetivo\n- um");
        assert_eq!(epic.children.len(), 2);
        let s1 = &epic.children[0];
        assert_eq!((s1.kind, s1.title.as_str()), (Kind::Story, "[INOVACC] [Alpha] [Back] Remover"));
        assert_eq!(s1.body, "### 1. História de Usuário\n*Como* PM,", "a numbered section stays in the story");
        assert_eq!(
            s1.children.iter().map(|c| (c.kind, c.title.as_str(), c.body.as_str())).collect::<Vec<_>>(),
            [(Kind::Sub, "SUB-IMP — Remover constante", "Linha da sub."), (Kind::Sub, "SUB-TEST — Testes", "Outra.")]
        );
        assert_eq!((epic.children[1].title.as_str(), epic.children[1].body.as_str()), ("Segunda", "corpo"));
        // a file that is not an epic: the style guide, an empty file
        assert_eq!(parse("# Jira writing style\n"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("\n\n"), None);
    }

    #[test]
    fn markdown_becomes_jira_wiki_markup() {
        assert_eq!(wiki("### 1. História"), "h3. 1. História");
        assert_eq!(
            wiki("- **RF01 — Nome [Regra Inovacc]:** texto `crates/x.rs`"),
            "* *RF01 — Nome \\[Regra Inovacc]:* texto {{crates/x.rs}}"
        );
        assert_eq!(wiki("  - *Dado* que,"), "** _Dado_ que,");
        assert_eq!(wiki("1. Passo\n12. Outro"), "# Passo\n# Outro");
        assert_eq!(wiki("- [ ] Print"), "* (?) Print");
        assert_eq!(wiki("a {b} * c"), "a \\{b} * c", "a lone star is text, a brace is not a macro");
        assert_eq!(wiki("**"), "**");
        assert_eq!(wiki("`"), "`");
        assert_eq!(wiki(""), "");
    }

    #[test]
    fn a_summary_is_cut_at_jiras_limit_and_not_before() {
        let at = "a".repeat(SUMMARY_MAX);
        assert_eq!(summary(&at), at);
        let over = "é".repeat(SUMMARY_MAX + 1);
        let cut = summary(&over);
        assert_eq!(cut.chars().count(), SUMMARY_MAX);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn a_card_is_created_under_its_parent_with_its_type() {
        let sub = Card { kind: Kind::Sub, title: "SUB-IMP — x".into(), body: "**b**".into(), children: vec![] };
        let body = payload("INV", &sub, Some("INV-2"));
        assert_eq!(body["fields"]["issuetype"]["name"], "Subtask");
        assert_eq!(body["fields"]["parent"]["key"], "INV-2");
        assert_eq!(body["fields"]["description"], "*b*");
        assert!(payload("INV", &Card { kind: Kind::Epic, ..sub.clone() }, None)["fields"].get("parent").is_none());
        let line = create_line(&body);
        assert!(line.starts_with("fetch(\"/rest/api/2/issue\"") && line.contains("\\\"INV-2\\\""), "{line}");
    }
}
