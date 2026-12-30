//! Lumi's side of the site map (the earlier browser's M-15 `site_knowledge`, here two tools): `site_pages` reads the newest version of an
//! application's map, and `site_open` moves that application's tab to one page the map lists and reads it. Asked on 2026-11-27,
//! when Lumi answered twice that it could not open Agilize's Pendências or Cobrança, only read the tab as it stood.
//!
//! `site_open` goes only to an address the map holds (host and path, a `#` route included), never to one with a query or a
//! record's `{id}`, and only by address, as the map's crawl does (`location.href`, proven in Agilize's live console). It presses
//! nothing and reads no field's value.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use serde_json::{json, Value};
use tauri::AppHandle;

use super::history;
use super::run::{eval, FOLDER};

pub(crate) const SITE_PAGES: &str = "site_pages";
pub(crate) const SITE_OPEN: &str = "site_open";
/// The most pages `site_pages` lists with their parts; past it, only addresses and titles.
const DETAILED: usize = 12;
/// The visible text `site_open` gives back.
const TEXT: usize = 6000;

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

pub(crate) fn declare(r: &mut Registry) {
    for (name, en, pt, title_en, title_pt) in [
        (SITE_PAGES, "Reading the site map", "Lendo o mapa do site", "Read the site map", "Ler o mapa do site"),
        (SITE_OPEN, "Opening a page of the site", "Abrindo uma página do site", "Open a mapped page", "Abrir uma página mapeada"),
    ] {
        r.tools.push(Tool {
            name: name.into(),
            kind: ToolKind::Read,
            effect: None,
            pin_required: false,
            kinds: vec!["page".into()],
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
            title: labels(title_en, title_pt),
            sets_only_profile_keys: false,
        });
    }
}

fn app_of(args: &Value) -> Result<&'static crate::apps::App, ToolError> {
    let name = args["app"].as_str().unwrap_or_default();
    crate::apps::APPS
        .iter()
        .find(|a| a.id.eq_ignore_ascii_case(name) || a.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| ToolError::reason("site.unknown_app", "no such application; /app lists them"))
}

/// The newest map of an application, with its version id.
fn newest(root: &Path, id: &str) -> Result<(String, Value), ToolError> {
    let dir = root.join(id).join(FOLDER);
    let version = history::versions(&dir)
        .pop()
        .ok_or_else(|| ToolError::reason("site.no_map", "this application has no site map yet; /sitemap <app> makes one"))?;
    let map = history::read(&dir, &version).ok_or_else(|| ToolError::reason("site.no_map", "the newest site map cannot be read"))?;
    Ok((version, map))
}

fn words(s: &str) -> String {
    s.to_lowercase()
}

/// The pages of `map` that match `query` (every word in the page's address, title, headings or sections), else all.
pub(crate) fn pages(version: &str, map: &Value, query: Option<&str>) -> Value {
    let all = map["pages"].as_array().cloned().unwrap_or_default();
    let terms: Vec<String> = query.unwrap_or_default().split_whitespace().map(words).collect();
    let hay = |p: &Value| words(&format!("{} {} {} {}", p["path"], p["title"], p["headings"], p["sections"]));
    let hit: Vec<&Value> = all.iter().filter(|p| terms.iter().all(|t| hay(p).contains(t.as_str()))).collect();
    let list: Vec<Value> = hit
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut e = json!({ "host": p["host"], "path": p["path"], "title": p["title"], "openable": openable(p["path"].as_str().unwrap_or_default()) });
            if i < DETAILED {
                e["headings"] = p["headings"].clone();
                e["tables"] = p["tables"].clone();
                e["forms"] = json!(p["forms"].as_array().map_or(0, Vec::len));
            }
            e
        })
        .collect();
    json!({ "version": version, "mapped_at": map["mapped_at"], "pages_in_map": all.len(), "matched": list.len(), "pages": list })
}

/// Whether a page's place in the map can be opened by address: no query and no record's `{id}`.
pub(crate) fn openable(path: &str) -> bool {
    !path.contains('?') && !path.contains("{id}")
}

pub(crate) fn entries(app: AppHandle) -> Vec<Entry> {
    let pages_app = app.clone();
    vec![
        Entry::read(
            SITE_PAGES,
            "Lists the pages of an application's site as its newest site map holds them (app: its id or name; query: optional words to match in the address, title or headings): each page's address and # route, title, headings, tables and forms. Call it before saying where something is on the site; never make up an address. Reads only the map on disk.",
            json!({
                "app": { "type": "string", "required": true, "description": "The application, e.g. agilize." },
                "query": { "type": "string", "required": false, "description": "Words to find a page by, e.g. pendências, cobrança, impostos." }
            }),
            Box::new(move |_scope, args| {
                let entry = app_of(args)?;
                let root = crate::app_store::root(&pages_app).map_err(|e| ToolError::reason("site.io", &e))?;
                let (version, map) = newest(&root, entry.id)?;
                Ok(ReadOutput::new(pages(&version, &map, args["query"].as_str()), &["page"]))
            }),
        )
        // The titles and headings were written by whoever owns the site.
        .untrusted(true),
        Entry::read(
            SITE_OPEN,
            "Opens one page of an application's site in that application's tab and reads it: the page's address, title, headings, tables and its visible text. Only a page site_pages lists as openable (host and path exactly as listed). It moves the tab by address only and presses nothing.",
            json!({
                "app": { "type": "string", "required": true, "description": "The application, e.g. agilize." },
                "host": { "type": "string", "required": true, "description": "The page's host, as site_pages lists it." },
                "path": { "type": "string", "required": true, "description": "The page's path with its # route, as site_pages lists it, e.g. /cliente/#/pendencias." }
            }),
            Box::new(move |_scope, args| {
                let entry = app_of(args)?;
                let root = crate::app_store::root(&app).map_err(|e| ToolError::reason("site.io", &e))?;
                let (_, map) = newest(&root, entry.id)?;
                let (host, path) = (args["host"].as_str().unwrap_or_default(), args["path"].as_str().unwrap_or_default());
                let listed = map["pages"].as_array().into_iter().flatten().any(|p| p["host"] == host && p["path"] == path);
                if !listed || !openable(path) {
                    return Err(ToolError::reason("site.not_mapped", "that page is not an openable page of the site map; call site_pages"));
                }
                let page = crate::tabs::page_of(&app, &[entry.id]).ok_or_else(|| ToolError::reason("site.no_tab", "the application has no open tab; /app open it first"))?;
                let to = serde_json::to_string(&format!("https://{host}{path}")).unwrap_or_default();
                eval(&page, &format!("(location.href = {to}, true)")).map_err(|e| ToolError::reason("site.unreadable", &e))?;
                std::thread::sleep(Duration::from_secs(4));
                let read = eval(&page, &format!("JSON.stringify([location.href, document.title, ((document.body && document.body.innerText) || '').replace(/[ \\t]+/g, ' ').replace(/\\n\\s*\\n+/g, '\\n').trim().slice(0, {TEXT})])"))
                    .map_err(|e| ToolError::reason("site.unreadable", &e))?;
                let mut value = json!({ "address": read[0], "title": read[1], "text": read[2] });
                crate::sources::note(&mut value, crate::sources::Source::kept("page", read[1].as_str().unwrap_or_default(), host));
                Ok(ReadOutput::new(value, &["page"]))
            }),
        )
        .untrusted(true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_are_found_by_their_words_and_only_a_plain_route_opens() {
        let map = json!({ "mapped_at": 1, "pages": [
            { "host": "h", "path": "/cliente/#/pendencias", "title": "Agilize", "headings": [{"level": 1, "text": "Outras pendências"}], "sections": [], "tables": [], "forms": [] },
            { "host": "h", "path": "/cliente/#/impostos", "title": "Agilize", "headings": [{"level": 1, "text": "Impostos"}], "sections": [], "tables": [], "forms": [{}] },
            { "host": "h", "path": "/cliente/#/notificacao/{id}", "title": "Agilize", "headings": [], "sections": [], "tables": [], "forms": [] }
        ]});
        let all = pages("V", &map, None);
        assert_eq!(all["pages_in_map"], 3);
        let hit = pages("V", &map, Some("Pendências"));
        assert_eq!(hit["matched"], 1);
        assert_eq!(hit["pages"][0]["path"], "/cliente/#/pendencias");
        assert_eq!(pages("V", &map, Some("impostos"))["pages"][0]["forms"], 1);
        assert!(openable("/cliente/#/pendencias"));
        assert!(!openable("/cliente/#/notificacao/{id}") && !openable("/cliente/#/cobranca?metodo"));
    }
}
