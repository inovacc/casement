//! One value of a page's form that the person types in Casement and nobody else sees (docs/BACKLOG.md B-159): a session prepares the
//! page and leaves the password or the one-time code to the person, `/tab ask password <css selector>`.
//!
//! The panel shows a card with fixed words of Casement and the page's host, never a text of whoever asks. What the person writes goes
//! from the card straight into that field ([`put_value`]) and nowhere else: not to the conversation, the model, a file or a log. Nothing
//! is pressed in the page. A request is used once, lasts [`WAIT`], and ends when its page is left.
//!
//! From then until that document is gone, no caller gets the page ([`holds`], asked by `tabs.rs` at every lookup): a page can repeat what
//! was typed in it anywhere. Its calls are kept without what was sent and answered (`calls.rs`), and the address of the document that
//! follows is told without its query, where a form can leave a value ([`bare`]).
//!
//! The person may write it on a paired phone too ([`want`], `companion/`), once `/companion values on` allows it. Asking for a value and putting
//! it are steps of the history, recorded before they happen, with where it was typed and never the value.

use std::collections::BTreeMap;
use std::sync::{mpsc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Emitter, Url, Webview};
use zeroize::Zeroizing;

use crate::companion::Step;

/// How long the person has to write the value.
const WAIT: Duration = Duration::from_secs(300);
/// The longest value taken, in characters, and how a value ends, as the phone page knows them (`inovacc-shared/specs`, 26 section 22.6).
use lumi::companion::{
    MAX_VALUE_CHARS as LONGEST, VALUE_NOT_TAKEN as NOT_TAKEN, VALUE_NOT_WAITED as NOT_WAITED, VALUE_PAGE_CHANGED as PAGE_CHANGED,
};
/// The step could not be recorded, so nothing was written.
const UNRECORDED: &str = crate::history::STEP_UNRECORDED;

/// Why a page is not read ([`holds`]).
pub(crate) const WITHHELD: &str =
    "The person typed a value in this page, so nothing of it is read until the page is left. /tab reload loads it again and loses what was typed.";

const USAGE: &str = "Use /tab ask [@<app>|@<number>] password|code <css selector of the field>, and /tab ask alone to know how it ended. The person writes the value in Casement; it is never answered.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Password,
    Code,
}

impl Kind {
    fn code(self) -> &'static str {
        match self {
            Kind::Password => "password",
            Kind::Code => "one_time_code",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Kind::Password => "password",
            Kind::Code => "one-time code",
        }
    }
}

/// The request the person is shown.
struct Wait {
    id: u64,
    tab: u32,
    /// The page webview's label and the address the field was found at.
    page: String,
    address: String,
    host: String,
    kind: Kind,
    /// The name under which the page's window holds the field itself: another document, or the field made again, does not have it.
    key: String,
    asked: Instant,
}

#[derive(Default)]
struct State {
    wait: Option<Wait>,
    /// How the last one ended, for `/tab ask` alone.
    last: String,
}

static STATE: Mutex<State> = Mutex::new(State { wait: None, last: String::new() });

/// A value written in a tab's page: since when, and when its document was gone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Typed {
    pub at: Instant,
    gone: Option<Instant>,
    /// The document that followed is gone too.
    later: bool,
}

impl Typed {
    pub(crate) fn new(at: Instant) -> Self {
        Self { at, gone: None, later: false }
    }

    /// Another document begins in the tab.
    pub(crate) fn next(&mut self, now: Instant) {
        match self.gone {
            None => self.gone = Some(now),
            Some(_) => self.later = true,
        }
    }

    /// Whether a call that began at `began` was made by the document that holds the value, or took it away.
    pub(crate) fn covers(&self, began: Instant) -> bool {
        began >= self.at && self.gone.is_none_or(|gone| began <= gone)
    }
}

/// By tab. The number of a tab is never used again, so what a closed one leaves here is right for its last calls. The lock of the tabs may
/// be held by who asks: nothing here asks for the tabs while it holds this one.
static TYPED: Mutex<BTreeMap<u32, Typed>> = Mutex::new(BTreeMap::new());

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn typed() -> MutexGuard<'static, BTreeMap<u32, Typed>> {
    TYPED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the document on screen in `tab` holds a value the person typed through Casement: no caller gets that page.
pub(crate) fn holds(tab: u32) -> bool {
    typed().get(&tab).is_some_and(|t| t.gone.is_none())
}

/// Refuses a read of the page webview `label` while it holds such a value.
pub(crate) fn may_read(label: &str) -> Result<(), String> {
    match tab_of(label) {
        Some(tab) if holds(tab) => Err(WITHHELD.to_owned()),
        _ => Ok(()),
    }
}

/// The tab of a page webview, from its label.
fn tab_of(label: &str) -> Option<u32> {
    label.strip_prefix("page-")?.parse().ok()
}

/// Whether the address of the page in `tab` is told without its query: the document that holds the value, and the one after it.
pub(crate) fn bare(tab: u32) -> bool {
    typed().get(&tab).is_some_and(|t| !t.later)
}

/// What was last written in `tab`, for its calls.
pub(crate) fn last_in(tab: u32) -> Option<Typed> {
    typed().get(&tab).copied()
}

/// An address without what follows its path.
pub(crate) fn without_query(address: &str) -> &str {
    address.split(['?', '#']).next().unwrap_or_default()
}

/// The document of `tab` is gone: another begins in it, or the tab closed. A request for a field of it ends.
pub(crate) fn left(app: &AppHandle, tab: u32) {
    if let Some(t) = typed().get_mut(&tab) {
        t.next(Instant::now());
    }
    let ended = {
        let mut state = state();
        match state.wait.take_if(|w| w.tab == tab) {
            Some(wait) => {
                state.last = format!("The {} of {} was not put: the page was left.", wait.kind.words(), wait.host);
                Some(wait.id)
            }
            None => None,
        }
    };
    if let Some(id) = ended {
        tell_ended(app, id);
    }
}

fn tell_ended(app: &AppHandle, id: u64) {
    let _ = app.emit_to("lumi", "page-value-ended", json!({ "id": id.to_string() }));
}

/// Ends the request `id`, when it is still open, for `why`.
fn end(app: &AppHandle, id: u64, why: &str) {
    let was = {
        let mut state = state();
        let was = state.wait.take_if(|w| w.id == id);
        if let Some(w) = &was {
            state.last = format!("The {} of {} was not put: {why}.", w.kind.words(), w.host);
        }
        was.is_some()
    };
    if was {
        tell_ended(app, id);
    }
}

/// Ends the request `id` as soon as its page is locked, left or at another address, or nobody answered it: a lock can close by its own time,
/// and an address can change inside one document, which nothing else here hears.
fn watch(app: AppHandle, id: u64) {
    std::thread::spawn(move || {
        let number = id.to_string();
        while want(&app).is_some_and(|w| w["id"] == number.as_str()) {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// The open request as the paired phone is told it: its number, its kind and the page's host. One whose page is locked, gone or at another
/// address is over. Off the interface thread.
pub(crate) fn want(app: &AppHandle) -> Option<serde_json::Value> {
    let (id, tab, label, address) = {
        let mut state = state();
        end_if_late(&mut state);
        let w = state.wait.as_ref()?;
        (w.id, w.tab, w.page.clone(), w.address.clone())
    };
    let Some(page) = crate::tabs::shown_in(app, tab).filter(|p| p.label() == label) else {
        end(app, id, "its page was locked or closed");
        return None;
    };
    if !page.url().is_ok_and(|url| url.as_str() == address) {
        end(app, id, "the page changed");
        return None;
    }
    state().wait.as_ref().filter(|w| w.id == id).map(|w| json!({ "id": id.to_string(), "kind": w.kind.code(), "site": w.host }))
}

/// Ends the request that nobody answered in [`WAIT`].
fn end_if_late(state: &mut State) {
    if let Some(wait) = state.wait.take_if(|w| w.asked.elapsed() >= WAIT) {
        state.last = format!("The {} of {} was not put: nobody wrote it in {} minutes.", wait.kind.words(), wait.host, WAIT.as_secs() / 60);
    }
}

/// What a `/tab ask` line asks: the page, the kind of value and the field.
fn asked(line: &str) -> Result<(Option<&str>, Kind, &str), String> {
    let usage = || USAGE.to_owned();
    let (target, rest) = match line.trim().strip_prefix('@') {
        Some(named) => {
            let (word, rest) = named.split_once(char::is_whitespace).ok_or_else(usage)?;
            (Some(word), rest.trim_start())
        }
        None => (None, line.trim()),
    };
    let (kind, selector) = rest.split_once(char::is_whitespace).ok_or_else(usage)?;
    let kind = match kind.to_lowercase().as_str() {
        "password" => Kind::Password,
        "code" => Kind::Code,
        _ => return Err(usage()),
    };
    Ok((target, kind, selector.trim()))
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

/// Whether a field can be written: it shows, and the page lets it.
const WRITABLE: &str = r#"var can=function(e){var r=e.getBoundingClientRect();var s=getComputedStyle(e);return e.tagName==="INPUT"&&r.width>0&&r.height>0&&s.visibility!=="hidden"&&s.display!=="none"&&!e.disabled&&!e.readOnly};
var alone=function(e){var all=Array.prototype.slice.call(document.querySelectorAll('input[type=password]')).filter(can);return all.length===1&&all[0]===e};"#;

/// Looks for the field and leaves it under `key` in the page's window. It reads no value and writes none. A password goes in a password
/// field, the only one the page shows; a code goes in one text field, or in a password field that says it is for a code.
fn find_script(address: &str, selector: &str, kind: Kind, key: &str) -> String {
    format!(
        r#"(function(address,selector,kind,key){{var say=function(s){{return JSON.stringify({{said:s}})}};try{{
if(location.href!==address)return say("changed");
{WRITABLE}
var found;try{{found=Array.prototype.slice.call(document.querySelectorAll(selector)).filter(can)}}catch(_){{return say("selector")}}
if(found.length!==1)return say(found.length?"many":"none");
var e=found[0];
if(kind==="password"){{if(e.type!=="password")return say("not_password");if(!alone(e))return say("more_passwords")}}
else if(e.maxLength===1)return say("one_box_each");
else if(e.type==="password"?!(e.autocomplete==="one-time-code"||(e.maxLength>0&&e.maxLength<=10)):!/^(text|tel|number)$/.test(e.type))return say("not_code");
Object.defineProperty(window,key,{{value:e,configurable:true}});
e.scrollIntoView({{block:"center"}});return say("found")}}catch(_){{return say("failed")}}}})({},{},{},{})"#,
        quoted(address),
        quoted(selector),
        quoted(kind.code()),
        quoted(key),
    )
}

/// Writes `value` in the field left under `key`, when the page, its address and the field are still the same, with the field's own setter
/// and the events a page listens for. It answers `put`, `changed` (nothing was written) or `not_taken`, and never a value.
fn put_script(address: &str, kind: Kind, key: &str, value: &str) -> Zeroizing<String> {
    let value = Zeroizing::new(quoted(value));
    Zeroizing::new(format!(
        r#"(function(address,kind,key,v){{var say=function(s){{return JSON.stringify({{said:s}})}};var e;try{{
{WRITABLE}
e=window[key];delete window[key];
if(!e||location.href!==address||e.ownerDocument!==document||!e.isConnected||!can(e)||(kind==="password"&&(e.type!=="password"||!alone(e))))return say("changed")}}catch(_){{return say("changed")}}
try{{e.focus();Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(e,v);
var digits=function(s){{return s.replace(/\D/g,"")}};
var kept=e.value===v||(kind!=="password"&&digits(v)!==""&&digits(e.value)===digits(v));v=null;
e.dispatchEvent(new Event("input",{{bubbles:true}}));e.dispatchEvent(new KeyboardEvent("keyup",{{bubbles:true}}));e.dispatchEvent(new Event("change",{{bubbles:true}}));
return say(kept?"put":"not_taken")}}catch(_){{return say("not_taken")}}}})({},{},{},{})"#,
        quoted(address),
        quoted(kind.code()),
        quoted(key),
        value.as_str(),
    ))
}

/// Why the field was not found, for the session that asked.
fn not_found(said: &str) -> &'static str {
    match said {
        "changed" => "The page changed while the field was looked for. Try again.",
        "selector" => "That is not a CSS selector.",
        "none" => "No field that shows and can be written answers to that selector.",
        "many" => "More than one field answers to that selector. Name one.",
        "not_password" => "That field is not a password field.",
        "more_passwords" => "The page shows more than one password field: which one is meant is the person's to say, in the page.",
        "one_box_each" => "The page asks the code with one box for each digit, which is not written yet.",
        "not_code" => "That field does not take a one-time code: it is a password field, or it is not a text field.",
        _ => "The page did not answer.",
    }
}

/// `/tab ask [@<app>|@<number>] password|code <css selector>`: the person is asked, in Lumi's panel, for the value of that one field.
/// `/tab ask` alone: how the last one ended. Neither ever answers a value.
#[tauri::command]
pub(crate) async fn tab_ask(args: String, app: AppHandle) -> Result<String, String> {
    {
        let mut state = state();
        end_if_late(&mut state);
        if args.trim().is_empty() {
            return Ok(match &state.wait {
                Some(w) => {
                    format!("Waiting for the person: the {} of {}, asked {} s ago.", w.kind.words(), w.host, w.asked.elapsed().as_secs())
                }
                None if state.last.is_empty() => "Nothing was asked.".to_owned(),
                None => state.last.clone(),
            });
        }
        if let Some(w) = &state.wait {
            return Err(format!("The person is already asked for the {} of {}. One at a time.", w.kind.words(), w.host));
        }
    }
    let (target, kind, selector) = asked(&args)?;
    // Also a page that holds a value already: a code is often asked in the document where the password was written.
    let page = crate::tabs::page_for_typed(&app, target).await?;
    let tab = tab_of(page.label()).ok_or(USAGE)?;
    let url: Url = page.url().map_err(|e| e.to_string())?;
    let host = url.host_str().filter(|_| url.scheme() == "https").ok_or("Only a page over https is asked for.")?.to_owned();
    let key = format!("__casement{:016x}", rand::random::<u64>());
    let (address, label) = (url.to_string(), page.label().to_owned());
    let script = find_script(&address, selector, kind, &key);
    let answer =
        tauri::async_runtime::spawn_blocking(move || crate::site_map::run::read(&page, &script)).await.map_err(|e| e.to_string())??;
    let said = answer.get("said").and_then(serde_json::Value::as_str).unwrap_or_default();
    if said != "found" {
        return Err(not_found(said).to_owned());
    }
    let recording = app.clone();
    let step = tauri::async_runtime::spawn_blocking(move || crate::companion::begin(&recording, Step::AskValue))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("The person was not asked: the history could not record it ({e})."))?;
    let id = rand::random::<u64>();
    let busy = {
        let mut state = state();
        let busy = state.wait.is_some();
        if !busy {
            state.wait = Some(Wait { id, tab, page: label, address, host: host.clone(), kind, key, asked: Instant::now() });
        }
        busy
    };
    if busy {
        step(Some("page_value.busy"));
        return Err("The person is already asked for another value. One at a time.".to_owned());
    }
    // The page may have been left between the look and this line: nothing would end the request then, except its time.
    let shown = app.emit_to(
        "lumi",
        "page-value-asked",
        json!({ "id": id.to_string(), "kind": kind.code(), "site": host, "seconds": WAIT.as_secs() }),
    );
    if let Err(e) = shown {
        step(Some("page_value.not_shown"));
        end(&app, id, "the panel could not be told");
        return Err(e.to_string());
    }
    step(None);
    watch(app, id);
    Ok(format!("The person is asked in Lumi's panel for the {} of {host}. /tab ask says how it ended.", kind.words()))
}

/// Writes the value the person typed in the field the request `id` is for. The request is over whatever this answers. `phone`: the paired
/// device it was typed on; none for the panel. Blocks; off the interface thread.
pub(crate) fn put_value(app: &AppHandle, id: u64, value: &str, phone: Option<u64>) -> Result<(), &'static str> {
    let wait = {
        let mut state = state();
        end_if_late(&mut state);
        state.wait.take_if(|w| w.id == id).ok_or(NOT_WAITED)?
    };
    let ended = match crate::companion::begin(app, Step::PutValue(phone)) {
        Ok(step) => {
            let ended = write(app, &wait, value);
            step(ended.err());
            ended
        }
        Err(e) => {
            eprintln!("page value: the step was not recorded: {e}");
            Err(UNRECORDED)
        }
    };
    let (kind, host) = (wait.kind.words(), &wait.host);
    state().last = match ended {
        Ok(()) => format!("The person put the {kind} in the field of {host}. Nothing was pressed."),
        Err(PAGE_CHANGED) => format!("The {kind} of {host} was not put: the page or its field changed."),
        Err(UNRECORDED) => format!("The {kind} of {host} was not put: the history could not record it."),
        Err(_) => format!("The field of {host} did not keep the {kind}."),
    };
    tell_ended(app, id);
    ended
}

fn write(app: &AppHandle, wait: &Wait, value: &str) -> Result<(), &'static str> {
    let page = crate::tabs::shown_in(app, wait.tab).filter(|p| p.label() == wait.page).ok_or(PAGE_CHANGED)?;
    let script = put_script(&wait.address, wait.kind, &wait.key, value);
    // Before the page has it, so no caller reads the page in between.
    let before = last_in(wait.tab);
    let now = before.filter(|b| b.gone.is_none()).unwrap_or_else(|| Typed::new(Instant::now()));
    typed().insert(wait.tab, now);
    let said = said_by(&page, &script);
    if said.as_deref() == Some("changed") {
        // Nothing was written: the page is as it was.
        match before {
            Some(before) => typed().insert(wait.tab, before),
            None => typed().remove(&wait.tab),
        };
        return Err(PAGE_CHANGED);
    }
    if said.as_deref() == Some("put") {
        Ok(())
    } else {
        Err(NOT_TAKEN)
    }
}

/// The word a script of this file answers with; none when the page did not answer.
fn said_by(page: &Webview, script: &str) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    page.eval_with_callback(script, move |json| drop(tx.send(json))).ok()?;
    let raw = rx.recv_timeout(Duration::from_secs(5)).ok()?;
    // The engine gives the script's text as JSON of its own.
    let text = serde_json::from_str::<String>(&raw).ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()?.get("said")?.as_str().map(str::to_owned)
}

/// The card's value. Only the panel's own webview gives one.
#[tauri::command]
pub(crate) async fn page_value_put(webview: Webview, app: AppHandle, id: String, value: String) -> Result<(), String> {
    let value = Zeroizing::new(value);
    if webview.label() != "lumi" {
        return Err("A page's value is taken only from Lumi's panel.".to_owned());
    }
    let id = id.parse::<u64>().map_err(|_| NOT_WAITED.to_owned())?;
    if value.is_empty() || value.chars().count() > LONGEST {
        return Err(format!("Write between 1 and {LONGEST} characters."));
    }
    tauri::async_runtime::spawn_blocking(move || put_value(&app, id, &value, None)).await.map_err(|e| e.to_string())?.map_err(str::to_owned)
}

/// The person does not want to write it, or the card gave way to another.
#[tauri::command]
pub(crate) fn page_value_drop(webview: Webview, id: String) {
    let mut state = state();
    if webview.label() != "lumi" {
        return;
    }
    if let Some(wait) = state.wait.take_if(|w| w.id.to_string() == id) {
        state.last = format!("The {} of {} was not put: the person closed the card.", wait.kind.words(), wait.host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_names_the_page_the_kind_and_the_field_and_has_no_place_for_a_text_of_its_own() {
        assert_eq!(asked("password #pass"), Ok((None, Kind::Password, "#pass")));
        assert_eq!(asked("@12 code form input[name=\"otp\"]"), Ok((Some("12"), Kind::Code, "form input[name=\"otp\"]")));
        assert_eq!(asked(" @gmail Password  input "), Ok((Some("gmail"), Kind::Password, "input")));
        for wrong in ["password", "@12", "@12 code", "pin #a", "#pass"] {
            assert_eq!(asked(wrong), Err(USAGE.to_owned()), "{wrong}");
        }
    }

    #[test]
    fn a_page_is_withheld_until_its_document_is_gone_and_the_next_address_loses_its_query() {
        // A tab number no other test uses: the record is one for the program.
        let tab = 4_000_001;
        assert!(!holds(tab) && !bare(tab));
        let at = Instant::now();
        typed().insert(tab, Typed::new(at));
        assert!(holds(tab) && bare(tab));
        assert_eq!(may_read("page-4000001"), Err(WITHHELD.to_owned()));
        assert_eq!((may_read("page-4000009"), may_read("lumi")), (Ok(()), Ok(())));
        let gone = at + Duration::from_secs(2);
        typed().get_mut(&tab).unwrap().next(gone);
        assert!(!holds(tab) && bare(tab));
        typed().get_mut(&tab).unwrap().next(gone + Duration::from_secs(1));
        assert!(!holds(tab) && !bare(tab));
        // Its calls: from the moment it was written until the document was gone, both ends included, whatever came later.
        let typed = last_in(tab).unwrap();
        assert!(typed.covers(at) && typed.covers(gone));
        assert!(!typed.covers(at - Duration::from_millis(1)) && !typed.covers(gone + Duration::from_millis(1)));
    }

    #[test]
    fn an_address_is_told_up_to_its_path() {
        assert_eq!(without_query("https://site.test/in?code=1#a"), "https://site.test/in");
        assert_eq!(without_query("https://site.test/in#code=1"), "https://site.test/in");
        assert_eq!(without_query("https://site.test/"), "https://site.test/");
        assert_eq!(without_query(""), "");
    }

    #[test]
    fn a_value_goes_to_the_page_as_one_text_whatever_it_holds() {
        let value = "a\"b\\c\n</script>'${x}";
        let script = put_script("https://site.test/", Kind::Password, "__k", value);
        let literal = serde_json::to_string(value).unwrap();
        assert!(script.ends_with(&format!(",{literal})")), "the value is the last argument, one literal");
        assert_eq!(script.matches(&literal).count(), 1);
        assert!(!find_script("https://site.test/", "#a", Kind::Code, "__k").contains(".value"), "the look reads no value");
    }

    #[test]
    fn a_request_nobody_answers_ends_by_its_time_and_says_so() {
        let wait = |asked| Wait {
            id: 7,
            tab: 4_000_002,
            page: "page-4000002".into(),
            address: "https://site.test/".into(),
            host: "site.test".into(),
            kind: Kind::Code,
            key: "__k".into(),
            asked,
        };
        let Some(long_ago) = Instant::now().checked_sub(WAIT) else { return };
        let mut state = State { wait: Some(wait(Instant::now())), last: String::new() };
        end_if_late(&mut state);
        assert!(state.wait.is_some() && state.last.is_empty());
        state.wait = Some(wait(long_ago));
        end_if_late(&mut state);
        assert!(state.wait.is_none());
        assert_eq!(state.last, "The one-time code of site.test was not put: nobody wrote it in 5 minutes.");
    }
}
