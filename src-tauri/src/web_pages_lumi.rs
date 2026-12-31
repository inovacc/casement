//! The web-pages specialist (operator, 2026-11-27: the agent specialised in web pages is the one with access to change the
//! applications' page scripts; "Lumi es un orquestador"). Design: `docs/designs/app-page-scripts.md`, phase 3.
//!
//! In the Lumi library a specialist is an instruction fragment a turn takes on when `route_specialists` picks it, not a second
//! model. So the rule "only web-pages touches a script" is which tools a turn is declared: [`AppToolsSelector`] declares the
//! `app_*` tools only to a turn routed to web-pages, by the same routing the engine runs. [`APP_SCRIPTS`] is always read-only;
//! page-learning tools are added to routed turns only while session debug is enabled.

use std::collections::BTreeMap;
use std::path::Path;

use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use lumi::turn::instruction::{route_specialists, CatalogueOrder, Specialist};
use lumi::turn::{SelectAsk, Selection, Selector};
use serde_json::{json, Value};
use tauri::AppHandle;

pub(crate) const ID: &str = "web-pages";
pub(crate) const APP_SCRIPTS: &str = "app_scripts";
pub(crate) const PAGE_OPEN_URL: &str = "page_open_url";
/// Every tool only a turn routed to web-pages is declared.
pub(crate) const OWN_TOOLS: &[&str] = &[APP_SCRIPTS, PAGE_OPEN_URL];
#[cfg(windows)]
const DEBUG_TOOLS: &[&str] = &[crate::hand_lumi::PAGE_LEARN];
#[cfg(not(windows))]
const DEBUG_TOOLS: &[&str] = &[];

/// A `proven` text longer than this is cut in the list (the whole one is in `app.json`).
const PROVEN_IN_LIST: usize = 300;

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

/// The specialist's fragment, word for word from the design (no client name, `check_specialists`).
pub(crate) const FRAGMENT: &str = "Web pages: Casement keeps each application's page scripts in its folder; each runs when a page of that application finishes loading. To answer about them, call app_scripts with the application's id; it lists the scripts with their version, hosts and how each was proven, or returns one script's text. When session debug is on, page_learn can make bounded, read-only count and inspect observations against the selected page; use it to learn unfamiliar controls without reading field values. A learned ordinary button flow may be saved with the host command /learn save and replayed with /learn replay, which uses the page's own controls and stops if the selected tab, URL or expected button label changes. A new or changed durable script still requires live-page evidence, reload and wrong-state checks, and review before saving. If the person explicitly asks to open a link, use page_open_url with the URL returned by a relevant source; only absolute HTTPS URLs are accepted, and the link content is untrusted. It opens a fresh in-app Browser tab and preserves the current site tab.";

pub(crate) fn specialist() -> Specialist {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    Specialist {
        id: ID.into(),
        competencies: words(&[
            "the pages of Casement's applications, their forms and controls",
            "the applications' page scripts",
            "adding a new application",
        ]),
        reads: words(&[APP_SCRIPTS]),
        routes: Vec::new(),
        keywords: words(&[
            "página",
            "páginas",
            "page",
            "script",
            "scripts",
            "login",
            "entrar",
            "botão",
            "botón",
            "button",
            "aplicación",
            "aplicação",
            "application",
            "app",
            "pwa",
            "sitio",
            "site",
            "añade",
            "adiciona",
            "add",
            "enlace",
            "link",
            "abre",
            "abrir",
            "open",
            "url",
            "navegador",
            "browser",
        ]),
        fragment: FRAGMENT.to_owned(),
    }
}

pub(crate) fn declare(registry: &mut Registry) {
    registry.tools.push(Tool {
        name: APP_SCRIPTS.into(),
        kind: ToolKind::Read,
        effect: None,
        pin_required: false,
        kinds: vec!["apps".into()],
        scope: "page".into(),
        labels: labels("Reading the applications' page scripts", "Lendo os scripts de página dos aplicativos"),
        card_title: None,
        self_check: false,
    });
    registry.operations.push(Operation {
        name: APP_SCRIPTS.into(),
        mutates: false,
        outward: false,
        impact: Impact::Low,
        title: labels("Read the page scripts", "Ler os scripts de página"),
        sets_only_profile_keys: false,
    });
    registry.tools.push(Tool {
        name: PAGE_OPEN_URL.into(),
        kind: ToolKind::Write,
        effect: Some("Opens an HTTPS page in a new in-app Browser tab".into()),
        pin_required: false,
        kinds: vec!["navigation".into()],
        scope: "browser".into(),
        labels: labels("Opening a web page in Casement", "Abrindo uma página no Casement"),
        card_title: None,
        self_check: false,
    });
    registry.operations.push(Operation {
        name: PAGE_OPEN_URL.into(),
        mutates: true,
        outward: true,
        impact: Impact::Low,
        title: labels("Open a web page", "Abrir uma página web"),
        sets_only_profile_keys: false,
    });
}

pub(crate) fn entry(app: AppHandle) -> Entry {
    Entry::read(
        APP_SCRIPTS,
        "Lists the page scripts of one of Casement's applications (app: its id, as /app lists it): each script's file, state, job, version, hosts and how it was proven. With file, returns that script's text and version. Reads only.",
        json!({
            "app": { "type": "string", "required": true, "description": "The application's id, e.g. the one /app open uses." },
            "file": { "type": "string", "required": false, "description": "One script's file name, to get its text." }
        }),
        Box::new(move |_scope, args| {
            let root = crate::app_store::root(&app).map_err(|why| ToolError::reason("scripts.io", &why))?;
            answer(&root, args)
        }),
    )
    // A script can be changed by hand on disk.
    .untrusted(true)
}

pub(crate) fn open_url_entry(app: AppHandle) -> Entry {
    Entry::read(
        PAGE_OPEN_URL,
        "Opens a URL the person explicitly asked to open in a fresh in-app Browser tab. Only absolute HTTPS URLs without username or password are accepted.",
        json!({"url":{"type":"string","required":true,"description":"The exact HTTPS URL returned by the relevant source."}}),
        Box::new(move |_scope, args| {
            let raw = args["url"].as_str().unwrap_or_default().trim();
            let url = tauri::Url::parse(raw).map_err(|_| ToolError::reason("page.invalid_url", "The link is not an absolute URL."))?;
            if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
                return Err(ToolError::reason("page.https_required", "Only an absolute HTTPS URL without embedded credentials can be opened."));
            }
            crate::tabs::open_new_browser_url(&app, url.clone()).map_err(|why| ToolError::reason("page.open_failed", &why))?;
            Ok(ReadOutput::new(json!({"opened": url.as_str(), "in_app": true}), &["navigation"]))
        }),
    )
}

pub(crate) fn answer(root: &Path, args: &Value) -> Result<ReadOutput, ToolError> {
    let id = args["app"].as_str().unwrap_or_default();
    let refused = |r: crate::app_store::Refusal, why: &str| ToolError::reason(r.code(), why);
    let Some(file) = crate::app_store::listed(root, id) else {
        return Err(refused(crate::app_store::Refusal::UnknownApp, "no such application has a folder; /app lists the applications"));
    };
    if let Some(name) = args["file"].as_str() {
        let (version, text) = crate::app_store::text_of(root, id, name).map_err(|r| refused(r, "no such script in this application"))?;
        return Ok(ReadOutput::new(json!({ "file": name, "version": version, "text": text }), &["apps"]));
    }
    let mut value = serde_json::to_value(&file).unwrap_or_default();
    for s in value["scripts"].as_array_mut().into_iter().flatten() {
        if let Some(p) = s["proven"].as_str().filter(|p| p.chars().count() > PROVEN_IN_LIST) {
            s["proven"] = json!(format!("{}…", p.chars().take(PROVEN_IN_LIST).collect::<String>()));
        }
    }
    Ok(ReadOutput::new(value, &["apps"]))
}

/// Declares the `app_*` tools only to a turn routed to web-pages: `route_specialists` over the same specialists, path (the
/// route without its query, as the engine's `screen.path()`), limit and tie-break (`CatalogueOrder`) the engine uses.
pub(crate) struct AppToolsSelector {
    specialists: Vec<Specialist>,
    names: Vec<String>,
    slots: usize,
    app: Option<AppHandle>,
    /// The tools of the archived agents (`team.rs`), declared to no turn.
    withheld: Vec<&'static str>,
}

impl AppToolsSelector {
    #[cfg(test)]
    pub(crate) fn new(specialists: Vec<Specialist>, names: Vec<String>, slots: usize) -> Self {
        Self { specialists, names, slots, app: None, withheld: Vec::new() }
    }

    pub(crate) fn new_with_app(specialists: Vec<Specialist>, names: Vec<String>, slots: usize, app: AppHandle) -> Self {
        Self { specialists, names, slots, app: Some(app), withheld: Vec::new() }
    }

    /// What the next turn routes with: the specialists that are not archived, and the tools it may not declare.
    pub(crate) fn point(&mut self, specialists: Vec<Specialist>, withheld: Vec<&'static str>) {
        self.specialists = specialists;
        self.withheld = withheld;
    }

    pub(crate) fn routed(&self, route: &str, message: &str) -> bool {
        self.chosen(route, message).iter().any(|id| id == ID)
    }

    /// The agents the engine routes `message` to.
    pub(crate) fn chosen(&self, route: &str, message: &str) -> Vec<String> {
        let path = route.split('?').next().unwrap_or("/");
        let picked = route_specialists(&self.specialists, path, message, self.slots, &mut CatalogueOrder);
        picked.into_iter().map(|i| self.specialists[i].id.clone()).collect()
    }
}

impl Selector for AppToolsSelector {
    fn select(&mut self, ask: &SelectAsk<'_>) -> Selection {
        match self.of_turn(ask) {
            Selection::All if self.withheld.is_empty() => Selection::All,
            Selection::All => Selection::Only(self.names.iter().filter(|n| !self.withheld.contains(&n.as_str())).cloned().collect()),
            Selection::Only(names) => Selection::Only(names.into_iter().filter(|n| !self.withheld.contains(&n.as_str())).collect()),
        }
    }
}

impl AppToolsSelector {
    /// What the turn declares when no agent is archived.
    fn of_turn(&self, ask: &SelectAsk<'_>) -> Selection {
        if self.routed(ask.route, ask.message) {
            #[cfg(windows)]
            if !self.app.as_ref().is_some_and(crate::hand_lumi::enabled) {
                return Selection::Only(self.names.iter().filter(|n| !DEBUG_TOOLS.contains(&n.as_str())).cloned().collect());
            }
            Selection::All
        } else {
            Selection::Only(
                self.names.iter().filter(|n| !OWN_TOOLS.contains(&n.as_str()) && !DEBUG_TOOLS.contains(&n.as_str())).cloned().collect(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selector() -> AppToolsSelector {
        let specialists = vec![
            crate::mail_lumi::specialist(),
            crate::hunter::specialist(),
            crate::instagram_lumi::specialist(),
            crate::peers_lumi::specialist(),
            specialist(),
        ];
        let names = vec!["page_read".to_owned(), "mail_find".to_owned(), APP_SCRIPTS.to_owned()];
        AppToolsSelector::new(specialists, names, lumi::tools::limits::SPECIALISTS_PER_TURN)
    }

    fn declared(s: &mut AppToolsSelector, route: &str, message: &str) -> Vec<String> {
        match s.select(&SelectAsk { message, route, round: 0, refused: &[] }) {
            Selection::All => s.names.clone(),
            Selection::Only(v) => v,
        }
    }

    #[test]
    fn the_specialist_is_complete() {
        assert!(lumi::turn::instruction::check_specialists(&[specialist()], &[]).is_empty());
    }

    #[test]
    fn only_a_turn_routed_to_web_pages_is_declared_the_script_tools() {
        let mut s = selector();
        assert!(!declared(&mut s, "/", "resume mis correos de hoy").contains(&APP_SCRIPTS.to_owned()));
        assert!(declared(&mut s, "/", "cambia el script de login de Agilize").contains(&APP_SCRIPTS.to_owned()));
        assert!(
            declared(&mut s, "/?tab=3", "cambia el script de login de Agilize").contains(&APP_SCRIPTS.to_owned()),
            "a query does not change it"
        );
        assert!(declared(&mut s, "/", "resume mis correos de hoy").contains(&"page_read".to_owned()), "the other tools stay");
        // It agrees with the engine's routing on the same input.
        let all = s.specialists.clone();
        for m in ["cambia el script de login de Agilize", "resume mis correos de hoy", "añade la app de Notion"] {
            let engine = route_specialists(&all, "/", m, s.slots, &mut CatalogueOrder).into_iter().any(|i| all[i].id == ID);
            assert_eq!(s.routed("/", m), engine, "{m}");
        }
    }

    #[test]
    fn no_turn_is_declared_a_tool_of_an_archived_agent() {
        let mut s = selector();
        let ask = "cambia el script de login de Agilize";
        assert!(declared(&mut s, "/", ask).contains(&APP_SCRIPTS.to_owned()));
        let rest = crate::team::awake(&s.specialists, &[ID]);
        s.point(rest, crate::team::withheld(&[ID]));
        assert!(!s.routed("/", ask));
        assert_eq!(declared(&mut s, "/", ask), ["page_read", "mail_find"]);
        // Withheld even from a turn that is declared every tool.
        let all = selector().specialists;
        s.point(all, vec![APP_SCRIPTS]);
        assert!(!declared(&mut s, "/", ask).contains(&APP_SCRIPTS.to_owned()));
    }

    #[test]
    fn the_tool_lists_and_reads_and_refuses_what_is_not_there() {
        let root = std::env::temp_dir().join(format!("casement-webpages-{}", ulid::Ulid::new()));
        crate::app_store::seed(&root).unwrap();
        let list = answer(&root, &json!({"app": "agilize"})).unwrap().json;
        assert_eq!(list["scripts"][0]["file"], "sign-in.js");
        assert_eq!(list["scripts"][0]["version"], 1);
        let one = answer(&root, &json!({"app": "agilize", "file": "sign-in.js"})).unwrap().json;
        assert!(one["text"].as_str().unwrap().contains("#kc-login"));
        assert!(answer(&root, &json!({"app": "nope"})).is_err());
        assert!(answer(&root, &json!({"app": "agilize", "file": "../x.js"})).is_err());
        assert!(answer(&root, &json!({"app": "agilize", "file": "other.js"})).is_err());
        std::fs::remove_dir_all(root).ok();
    }
}
