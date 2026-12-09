//! Session-scoped access to the desktop hand for Lumi's page-learning mode.
//! The engine is started only when the operator enables `/debug` and is dropped when disabled.

use lumi::host::registry::{Impact, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, State, Webview};

pub(crate) const PAGE_LEARN: &str = "page_learn";
/// Lumi's own hand, its first form: typing words into the open page's search field and sending them.
pub(crate) const PAGE_SEARCH: &str = "page_search";
/// The search field of a page when none is named: proven on 2026-12-02 in the live pages of YouTube (`input[name=search_query]`)
/// and Google (`textarea[name=q]`, role combobox), each counted once by `/learn script`.
pub(crate) const SEARCH_FIELD: &str =
    "input[type=search],[role=searchbox],[name=q],[name=search_query],[name=search],[name=query],[name=keywords]";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum LearningOperation {
    Count { selector: String },
    Inspect { selector: String },
}

#[derive(Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum ReplayStep {
    Click { selector: String, label: String },
    Wait { milliseconds: u64 },
}

#[derive(Clone)]
struct LearnedRecipe {
    tab: u32,
    url: String,
    steps: Vec<ReplayStep>,
}

pub(crate) fn enabled(app: &AppHandle) -> bool {
    app.try_state::<DebugState>().is_some_and(|s| s.0.lock().map(|h| h.is_some()).unwrap_or(false))
}

pub(crate) fn declare(registry: &mut Registry) {
    let labels = BTreeMap::from([
        ("en".to_owned(), "Learning the selected page".to_owned()),
        ("pt-BR".to_owned(), "Aprendendo a página selecionada".to_owned()),
    ]);
    registry.tools.push(Tool {
        name: PAGE_LEARN.into(),
        kind: ToolKind::Read,
        effect: None,
        pin_required: false,
        kinds: vec!["page".into()],
        scope: "page".into(),
        labels: labels.clone(),
        card_title: None,
        self_check: false,
    });
    registry.operations.push(Operation {
        name: PAGE_LEARN.into(),
        mutates: false,
        outward: false,
        impact: Impact::Low,
        title: labels,
        sets_only_profile_keys: false,
    });
    let search = BTreeMap::from([
        ("en".to_owned(), "Searching in the open page".to_owned()),
        ("pt-BR".to_owned(), "Pesquisando na página aberta".to_owned()),
    ]);
    registry.tools.push(Tool {
        name: PAGE_SEARCH.into(),
        kind: ToolKind::Write,
        effect: Some("Types words into the open page's own search field and sends that search".into()),
        pin_required: false,
        kinds: vec!["navigation".into()],
        scope: "page".into(),
        labels: search.clone(),
        card_title: None,
        self_check: false,
    });
    registry.operations.push(Operation {
        name: PAGE_SEARCH.into(),
        mutates: true,
        outward: true,
        impact: Impact::Low,
        title: search,
        sets_only_profile_keys: false,
    });
}

/// Lumi's tool for the hand: the words go into the open page's one visible search field and the search is sent. Nothing else of a
/// page can be typed in or sent with it, and nothing at all in a banking application ([`type_in_page`]).
pub(crate) fn search_entry(app: AppHandle) -> Entry {
    Entry::read(
        PAGE_SEARCH,
        "Types the words into the search field of the page open in Casement and sends the search, with Casement's own hand (no address is built). Only a search field: never a login, a message, a comment or a form. Refused in banking applications. Read the page afterwards to see the results.",
        json!({"words":{"type":"string","required":true,"description":"The words to search for, one line."}}),
        Box::new(move |_scope, args| {
            let words = args["words"].as_str().unwrap_or_default().trim();
            let done = type_in_page(&app, SEARCH_FIELD, words, true).map_err(|why| ToolError::reason("page.search_failed", &why))?;
            if done["status"] != "typed" {
                return Err(ToolError::reason("page.search_refused", done["reason"].as_str().unwrap_or("refused")));
            }
            Ok(ReadOutput::new(json!({"searched": words, "sent": done["sent"], "field": done["field"]}), &["navigation"]))
        }),
    )
}

pub(crate) fn entry(app: AppHandle) -> Entry {
    Entry::read(PAGE_LEARN, "When session debug is on, observes the selected web page using a bounded JSON array of read-only count/inspect operations. Never reads form values, cookies or storage; never runs arbitrary JavaScript.", json!({"recipe":{"type":"string","required":true,"description":"A JSON array of 1-12 {op: count|inspect, selector: CSS selector} operations; at most 8192 bytes."}}), Box::new(move |_scope, args| {
        let state = app.try_state::<DebugState>().ok_or_else(|| ToolError::reason("learning.disabled", "enable session debug with /debug on first"))?;
        let hand = state.0.lock().map_err(|_| ToolError::reason("desktop.unavailable", "The desktop hand's state is unavailable"))?;
        let Some(hand) = hand.as_ref().cloned() else { return Err(ToolError::reason("learning.disabled", "enable session debug with /debug on first")); };
        let mut output = run_recipe(&app, args["recipe"].as_str().unwrap_or_default())?;
        if let Value::Object(map) = &mut output.json { map.insert("hand_state".into(), hand.state()); }
        Ok(output)
    })).untrusted(true)
}

fn run_recipe(app: &AppHandle, recipe: &str) -> Result<ReadOutput, ToolError> {
    if recipe.len() > 8192 {
        return Err(ToolError::reason("learning.too_large", "recipe exceeds 8192 bytes"));
    }
    let steps: Vec<LearningOperation> =
        serde_json::from_str(recipe).map_err(|_| ToolError::reason("learning.invalid", "recipe must be a JSON array"))?;
    if steps.is_empty() || steps.len() > 12 {
        return Err(ToolError::reason("learning.invalid", "recipe must contain 1 to 12 operations"));
    }
    let tab = crate::tabs::active_id(app).ok_or_else(|| ToolError::reason("page.none", "no page is selected"))?;
    let page = crate::tabs::page_in(app, tab).ok_or_else(|| ToolError::reason("page.none", "no page is selected"))?;
    let url = page.url().map_err(|_| ToolError::reason("page.unreadable", "selected page is unavailable"))?.to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(ToolError::reason("learning.scope", "learning runs only on a selected web page"));
    }
    let mut outputs = Vec::new();
    for step in steps {
        let (inspect, selector) = match step {
            LearningOperation::Count { selector } => (false, selector),
            LearningOperation::Inspect { selector } => (true, selector),
        };
        if selector.trim().is_empty() || selector.len() > 256 || selector.contains('\0') {
            return Err(ToolError::reason("learning.invalid", "selector must be 1 to 256 bytes"));
        }
        let encoded = serde_json::to_string(&selector).map_err(|_| ToolError::reason("learning.invalid", "invalid selector"))?;
        let script = if !inspect {
            format!(
                "(() => {{ try {{ return {{count:document.querySelectorAll({encoded}).length}} }} catch {{ return {{error:'invalid_selector'}} }} }})()"
            )
        } else {
            format!(
                "(() => {{ try {{ return Array.from(document.querySelectorAll({encoded})).slice(0,10).map(e => ({{tag:e.tagName.toLowerCase(),id:(e.id||'').slice(0,80),class:typeof e.className==='string'?e.className.slice(0,80):undefined,title:(e.getAttribute('title')||'').slice(0,80),role:e.getAttribute('role'),type:e.getAttribute('type'),name:e.getAttribute('name'),placeholder:e.getAttribute('placeholder'),label:e.getAttribute('aria-label'),text:['BUTTON','A','LABEL'].includes(e.tagName)?(e.innerText||'').slice(0,80):undefined,disabled:!!e.disabled,required:!!e.required}})) }} catch {{ return {{error:'invalid_selector'}} }} }})()"
            )
        };
        let (tx, rx) = std::sync::mpsc::channel();
        page.eval_with_callback(script, move |v| {
            let _ = tx.send(v);
        })
        .map_err(|_| ToolError::reason("page.unreadable", "page observation failed"))?;
        let raw = rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| ToolError::reason("page.unreadable", "page observation timed out"))?;
        outputs.push(serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null));
    }
    let site =
        url::Url::parse(&url).map(|url| format!("{}/…", url.origin().ascii_serialization())).unwrap_or_else(|_| "web page".to_owned());
    Ok(ReadOutput::new(json!({"site":site,"operations":outputs,"read_only":true}), &["page"]))
}

#[derive(Default)]
pub(crate) struct DebugState(Mutex<Option<Arc<hand::Hand>>>, Mutex<HashMap<String, LearnedRecipe>>);

#[tauri::command]
pub(crate) fn lumi_debug_status(webview: Webview, state: State<'_, DebugState>) -> Result<bool, String> {
    if webview.label() != "lumi" {
        return Err("Session debug is controlled only from Lumi.".into());
    }
    Ok(state.0.lock().map(|hand| hand.is_some()).unwrap_or(false))
}

#[tauri::command]
pub(crate) fn lumi_debug_mode(webview: Webview, enabled: Option<bool>, state: State<'_, DebugState>) -> Result<bool, String> {
    if webview.label() != "lumi" {
        return Err("Session debug is controlled only from Lumi.".into());
    }
    let mut hand = state.0.lock().map_err(|_| "Debug mode state is unavailable".to_owned())?;
    if enabled == Some(true) && hand.is_none() {
        *hand = Some(Arc::new(hand::Hand::start().map_err(|e| format!("The desktop hand could not start: {e}"))?));
    } else if enabled == Some(false) {
        *hand = None;
    }
    Ok(hand.is_some())
}

/// One operator-entered desktop-hand action from the Lumi debug console.
#[tauri::command]
pub(crate) async fn lumi_hand_action(
    webview: Webview,
    action: String,
    arguments: Value,
    state: State<'_, DebugState>,
) -> Result<Value, String> {
    if webview.label() != "lumi" {
        return Err("The desktop hand's commands are available only from Lumi.".into());
    }
    let hand = state
        .0
        .lock()
        .map_err(|_| "Debug mode state is unavailable".to_owned())?
        .as_ref()
        .cloned()
        .ok_or_else(|| "Enable session debug first with /debug on.".to_owned())?;
    let number =
        |key: &str| arguments[key].as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(|| "Invalid command arguments.".to_owned());
    match action.as_str() {
        "state" => Ok(hand.state()),
        "click" => Ok(hand.click(number("x")?, number("y")?, hand::Button::Left, None).await),
        "key" => {
            let combo = arguments["combo"]
                .as_str()
                .filter(|v| !v.is_empty() && v.len() <= 64)
                .ok_or_else(|| "Invalid command arguments.".to_owned())?;
            Ok(hand.key(combo, None).await)
        }
        "type" => {
            let text = arguments["text"]
                .as_str()
                .filter(|v| !v.is_empty() && v.len() <= 1024)
                .ok_or_else(|| "Invalid command arguments.".to_owned())?;
            crate::composer_screen(text)?;
            Ok(hand.type_text(text, None).await)
        }
        "scroll" => {
            let dx = number("dx")?;
            let dy = number("dy")?;
            if dx.unsigned_abs() > 40 || dy.unsigned_abs() > 40 {
                return Err("Scroll is limited to 40 notches per axis.".into());
            }
            Ok(hand.scroll(number("x")?, number("y")?, dx, dy, None).await)
        }
        "wait" => {
            let ms = arguments["milliseconds"]
                .as_u64()
                .filter(|n| *n <= 10_000)
                .ok_or_else(|| "Wait is limited to 10000 milliseconds.".to_owned())?;
            Ok(hand.wait(ms).await)
        }
        _ => Err("Use state, click, key, type, scroll or wait.".into()),
    }
}

/// Performs one explicit page-native click on a unique non-submit button in the selected page.
#[tauri::command]
pub(crate) async fn lumi_page_click(
    app: AppHandle,
    webview: Webview,
    selector: String,
    state: State<'_, DebugState>,
) -> Result<Value, String> {
    if webview.label() != "lumi" {
        return Err("Page actions are available only from Lumi.".into());
    }
    let debug = state.0.lock().map_err(|_| "Debug mode state is unavailable".to_owned())?;
    if debug.is_none() {
        return Err("Enable session debug first with /debug on.".into());
    }
    if selector.trim().is_empty() || selector.len() > 256 || selector.contains('\0') {
        return Err("Selector must be 1 to 256 bytes.".into());
    }
    let tab = crate::tabs::active_id(&app).ok_or_else(|| "No page is selected.".to_owned())?;
    let page = crate::tabs::page_in(&app, tab).ok_or_else(|| "No page is selected.".to_owned())?;
    let url = page.url().map_err(|_| "Selected page is unavailable.".to_owned())?.to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("Page actions run only on a selected web page.".into());
    }
    click_page(&page, &selector, None)
}

fn click_page(page: &Webview, selector: &str, expected_label: Option<&str>) -> Result<Value, String> {
    let encoded = serde_json::to_string(selector).map_err(|_| "Invalid selector.".to_owned())?;
    let expected = serde_json::to_string(&expected_label).map_err(|_| "Invalid expected label.".to_owned())?;
    let script = format!(
        "(() => {{ try {{ const a=Array.from(document.querySelectorAll({encoded})); if(a.length!==1)return {{status:'refused',reason:'target_not_unique',matches:a.length}}; const e=a[0]; const role=e.getAttribute('role'); if(e.disabled||e.getAttribute('aria-disabled')==='true'||!e.isConnected||!(e.tagName==='BUTTON'&&e.type==='button')&&role!=='button')return {{status:'refused',reason:'not_an_ordinary_button'}}; const label=(e.getAttribute('aria-label')||e.innerText||'').trim().slice(0,128); if({expected}!==null&&label!=={expected})return {{status:'refused',reason:'target_label_changed'}}; e.click(); return {{status:'clicked',tag:e.tagName.toLowerCase(),role,label}} }} catch {{ return {{status:'refused',reason:'invalid_selector'}} }} }})()"
    );
    let (tx, rx) = std::sync::mpsc::channel();
    page.eval_with_callback(script, move |v| {
        let _ = tx.send(v);
    })
    .map_err(|_| "Page action failed.".to_owned())?;
    let raw = rx.recv_timeout(std::time::Duration::from_secs(3)).map_err(|_| "Page action timed out.".to_owned())?;
    serde_json::from_str(&raw).map_err(|_| "Page action returned an unreadable result.".to_owned())
}

/// The page script that types `text` into the one search field `selector` names and, with `send`, sends that search. Page
/// native: the field's own value setter and its `input` and `change` events, then the form's `requestSubmit`, or an Enter key
/// on a field with no form. It refuses anything that is not a search field: the type `search`, the role `searchbox` or
/// `combobox`, or a name of a search (`q`, `search`, `search_query`, `query`, `keywords`); never a password, a hidden, a
/// read-only or a disabled field. It answers a status and reads no value back.
pub(crate) fn search_script(selector: &str, text: &str, send: bool) -> Result<String, String> {
    let sel = serde_json::to_string(selector).map_err(|_| "Invalid selector.".to_owned())?;
    let txt = serde_json::to_string(text).map_err(|_| "Invalid text.".to_owned())?;
    Ok(format!(
        "(() => {{ try {{ const a=Array.from(document.querySelectorAll({sel})).filter(x=>{{const b=x.getBoundingClientRect();return b.width>0&&b.height>0}}); if(a.length!==1)return {{status:'refused',reason:'target_not_unique',matches:a.length}}; const e=a[0]; const tag=e.tagName; const type=(e.getAttribute('type')||'text').toLowerCase(); const role=e.getAttribute('role'); const name=(e.getAttribute('name')||'').toLowerCase(); const r=e.getBoundingClientRect(); if(!(tag==='INPUT'||tag==='TEXTAREA')||e.disabled||e.readOnly||!e.isConnected||r.width===0||r.height===0||!(type==='search'||type==='text'))return {{status:'refused',reason:'not_a_text_field'}}; if(!(type==='search'||role==='searchbox'||role==='combobox'||['q','search','search_query','query','keywords'].includes(name)))return {{status:'refused',reason:'not_a_search_field'}}; e.focus(); const proto=tag==='INPUT'?HTMLInputElement.prototype:HTMLTextAreaElement.prototype; Object.getOwnPropertyDescriptor(proto,'value').set.call(e,{txt}); e.dispatchEvent(new Event('input',{{bubbles:true}})); e.dispatchEvent(new Event('change',{{bubbles:true}})); let sent='no'; if({send}){{ if(e.form){{HTMLFormElement.prototype.requestSubmit.call(e.form); sent='form'}} else {{ for(const k of ['keydown','keypress','keyup']) e.dispatchEvent(new KeyboardEvent(k,{{key:'Enter',code:'Enter',keyCode:13,which:13,bubbles:true}})); sent='enter_key' }} }} return {{status:'typed',field:name||role||type,sent}} }} catch {{ return {{status:'refused',reason:'failed'}} }} }})()"
    ))
}

/// Types into one search field of the selected page and may send the search (`/learn type`, while `/debug` is on). Refused in a
/// banking application: nothing is typed or sent there by Casement's hand.
// `async`: a command that is not runs on the main thread, where the page's answer can never arrive while it waits for it
// (seen 2026-12-02: `/learn search` answered "Page action timed out." although the page had searched).
#[tauri::command]
pub(crate) async fn lumi_page_type(
    app: AppHandle,
    webview: Webview,
    selector: String,
    text: String,
    send: bool,
    state: State<'_, DebugState>,
) -> Result<Value, String> {
    if webview.label() != "lumi" {
        return Err("Page actions are available only from Lumi.".into());
    }
    if state.0.lock().map_err(|_| "Debug mode state is unavailable".to_owned())?.is_none() {
        return Err("Enable session debug first with /debug on.".into());
    }
    type_in_page(&app, &selector, &text, send)
}

/// The typing itself, for the command above and for Lumi's tool.
pub(crate) fn type_in_page(app: &AppHandle, selector: &str, text: &str, send: bool) -> Result<Value, String> {
    if selector.trim().is_empty() || selector.len() > 256 || selector.contains('\0') {
        return Err("Selector must be 1 to 256 bytes.".into());
    }
    if text.is_empty() || text.len() > 256 || text.contains(['\0', '\n', '\r']) {
        return Err("Text must be one line of 1 to 256 bytes.".into());
    }
    if crate::tabs::active_app(app).as_deref().and_then(crate::apps::find).is_some_and(|a| a.category == "banking") {
        return Err("Casement types nothing in a banking application.".into());
    }
    let tab = crate::tabs::active_id(app).ok_or_else(|| "No page is selected.".to_owned())?;
    let page = crate::tabs::page_in(app, tab).ok_or_else(|| "No page is selected.".to_owned())?;
    let url = page.url().map_err(|_| "Selected page is unavailable.".to_owned())?;
    if url.scheme() != "https" {
        return Err("Page actions run only on a selected https page.".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    page.eval_with_callback(search_script(selector, text, send)?, move |v| {
        let _ = tx.send(v);
    })
    .map_err(|_| "Page action failed.".to_owned())?;
    let raw = rx.recv_timeout(std::time::Duration::from_secs(3)).map_err(|_| "Page action timed out.".to_owned())?;
    serde_json::from_str(&raw).map_err(|_| "Page action returned an unreadable result.".to_owned())
}

fn valid_recipe_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= 40
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Keeps a bounded, session-only page recipe in its original tab and exact URL scope.
#[tauri::command]
pub(crate) fn lumi_learn_save(
    app: AppHandle,
    webview: Webview,
    name: String,
    recipe: String,
    state: State<'_, DebugState>,
) -> Result<Value, String> {
    if webview.label() != "lumi" {
        return Err("Learning recipes are saved only from Lumi.".into());
    }
    let debug = state.0.lock().map_err(|_| "Debug mode state is unavailable".to_owned())?;
    if debug.is_none() {
        return Err("Enable session debug first with /debug on.".into());
    }
    if !valid_recipe_name(&name) {
        return Err("Recipe names start with a lowercase letter and use up to 40 lowercase letters, digits, _ or -.".into());
    }
    if recipe.len() > 8192 {
        return Err("Recipe is limited to 8192 bytes.".into());
    }
    let steps: Vec<ReplayStep> = serde_json::from_str(&recipe).map_err(|_| "Use a JSON array of click/wait steps.".to_owned())?;
    if steps.is_empty() || steps.len() > 12 {
        return Err("A recipe needs 1 to 12 steps.".into());
    }
    for step in &steps {
        match step {
            ReplayStep::Click { selector, label }
                if selector.trim().is_empty()
                    || selector.len() > 256
                    || selector.contains('\0')
                    || label.trim().is_empty()
                    || label.chars().count() > 128 =>
            {
                return Err("Each click needs a 1 to 256 byte selector and its visible label (up to 128 characters).".into())
            }
            ReplayStep::Wait { milliseconds } if *milliseconds > 5_000 => return Err("Each wait is limited to 5000 milliseconds.".into()),
            _ => {}
        }
    }
    let tab = crate::tabs::active_id(&app).ok_or_else(|| "No page is selected.".to_owned())?;
    let page = crate::tabs::page_in(&app, tab).ok_or_else(|| "No page is selected.".to_owned())?;
    let url = page.url().map_err(|_| "Selected page is unavailable.".to_owned())?.to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("Recipes can be saved only for a selected web page.".into());
    }
    let mut recipes = state.1.lock().map_err(|_| "Learning recipe store is unavailable".to_owned())?;
    if !recipes.contains_key(&name) && recipes.len() >= 40 {
        return Err("This session already holds 40 learning recipes.".into());
    }
    recipes.insert(name.clone(), LearnedRecipe { tab, url, steps: steps.clone() });
    Ok(json!({"saved":name,"steps":steps.len(),"scope":"current tab and exact page URL","session_only":true}))
}

#[tauri::command]
pub(crate) fn lumi_learn_recipes(webview: Webview, state: State<'_, DebugState>) -> Result<Value, String> {
    if webview.label() != "lumi" {
        return Err("Learning recipes are listed only from Lumi.".into());
    }
    if state.0.lock().map_err(|_| "Debug mode state is unavailable".to_owned())?.is_none() {
        return Err("Enable session debug first with /debug on.".into());
    }
    let recipes = state.1.lock().map_err(|_| "Learning recipe store is unavailable".to_owned())?;
    let mut names = recipes.iter().map(|(name, recipe)| json!({"name":name,"steps":recipe.steps.len()})).collect::<Vec<_>>();
    names.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"recipes":names,"session_only":true}))
}

/// Replays a saved recipe with page-native button clicks, refusing a changed tab or URL.
#[tauri::command]
pub(crate) async fn lumi_learn_replay(
    app: AppHandle,
    webview: Webview,
    name: String,
    state: State<'_, DebugState>,
) -> Result<Value, String> {
    if webview.label() != "lumi" {
        return Err("Learning recipes replay only from Lumi.".into());
    }
    if !enabled(&app) {
        return Err("Enable session debug first with /debug on.".into());
    }
    let recipe = state
        .1
        .lock()
        .map_err(|_| "Learning recipe store is unavailable".to_owned())?
        .get(&name)
        .cloned()
        .ok_or_else(|| format!("No session recipe named `{name}`."))?;
    if crate::tabs::active_id(&app) != Some(recipe.tab) {
        return Err("Recipe refused: select its original tab first.".into());
    }
    let page = crate::tabs::page_in(&app, recipe.tab).ok_or_else(|| "Recipe refused: original page is unavailable.".to_owned())?;
    let current = page.url().map_err(|_| "Recipe refused: original page is unavailable.".to_owned())?.to_string();
    if current != recipe.url {
        return Err("Recipe refused: the original page URL changed.".into());
    }
    let mut results = Vec::new();
    for (index, step) in recipe.steps.iter().enumerate() {
        if !enabled(&app) {
            return Ok(json!({"status":"stopped","reason":"debug_disabled","completed":results.len(),"steps":results}));
        }
        if crate::tabs::active_id(&app) != Some(recipe.tab)
            || page.url().map_err(|_| "Recipe stopped: page is unavailable.".to_owned())?.as_str() != recipe.url
        {
            return Ok(json!({"status":"stopped","reason":"page_scope_changed","completed":results.len(),"steps":results}));
        }
        match step {
            ReplayStep::Wait { milliseconds } => tokio::time::sleep(std::time::Duration::from_millis(*milliseconds)).await,
            ReplayStep::Click { selector, label } => {
                let result = click_page(&page, selector, Some(label))?;
                if result["status"] != "clicked" {
                    return Ok(
                        json!({"status":"stopped","step":index+1,"reason":result["reason"],"completed":results.len(),"steps":results}),
                    );
                }
                results.push(result);
                if crate::tabs::active_id(&app) != Some(recipe.tab)
                    || page.url().map_err(|_| "Recipe stopped: page is unavailable.".to_owned())?.as_str() != recipe.url
                {
                    return Ok(json!({"status":"stopped","reason":"page_scope_changed","completed":results.len(),"steps":results}));
                }
            }
        }
    }
    Ok(json!({"status":"completed","recipe":name,"steps":results,"scope":"original tab and exact URL"}))
}

/// Executes a bounded read-only learning recipe on the currently selected Casement page.
/// Supported operations deliberately exclude field values, arbitrary JavaScript and navigation.
#[tauri::command]
pub(crate) async fn lumi_learn(
    app: AppHandle,
    webview: Webview,
    recipe: String,
    state: State<'_, DebugState>,
) -> Result<serde_json::Value, String> {
    if webview.label() != "lumi" {
        return Err("Learning is available only from Lumi.".into());
    }
    let hand = state.0.lock().map_err(|_| "Debug mode state is unavailable".to_owned())?;
    if hand.is_none() {
        return Err("Enable session debug first with /debug on.".into());
    }
    run_recipe(&app, &recipe).map(|output| output.json).map_err(|error| format!("{}: {}", error.code, error.detail))
}
