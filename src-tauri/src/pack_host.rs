//! The pack host (`docs/designs/packs-and-page-scripts.md`, R-9 to R-19, R-29, R-29a; slice P5b-1): the only code
//! that runs a pack's script in a page for a runtime.
//!
//! A runtime holds no webview and no script. It asks the shell with `script` (`ipc::runtime::SCRIPT`), naming a pack
//! and one of its scripts; the text that is evaluated is the one compiled into the shell (`packs`), never one a
//! runtime sent. The checks of one question, in order ([`answer`]):
//!
//! 1. the domain is the one of the pipe the frame came on, and its registry entry lists `script` (`page_host::asked`);
//! 2. the frame carries a correlation id the shell issued to that domain (`Broker::caused`), and `tools::route`
//!    expected that id for exactly this pack and script, and no run was admitted under it yet;
//! 3. the body is `{pack, script}` or `{pack, script, application}`;
//! 4. an application of the domain names the pack; the pack is loaded and has the script;
//! 5. a tab of such an application shows a page whose live address matches the pack;
//! 6. that tab has no pending run (stalled or busy); the tab is reserved for this run, and only then is its live
//!    address read again and matched, so a navigation that starts from the reservation on is seen;
//! 7. the site ledger admits the run.
//!
//! The correlation id is reserved for one ask at a time before any of 3 to 7, and given back by a refusal before
//! admission: two asks under one id never both run. The text evaluated tests its own document against the pack's
//! patterns before it reads anything (`packs::compose`), so a document that replaced the page between the last
//! check here and the evaluation answers a marker and nothing of itself.
//!
//! From admission on the run has facts, kept by correlation id and taken by `tools::route` when the call ends: the
//! shell's own counts of what ran, and nothing of the page. No lock is held while a webview is waited for.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use broker::Broker;
use ipc::runtime::SCRIPT;
use ipc::{Code, Envelope, ErrorBody};
use serde_json::{json, Value};

use crate::page_host::Pages;
use crate::site_ledger::Ledger;

/// The fixed details of this host's refusals. They are the shell's own words, so they may reach the model (R-27b).
pub(crate) const NO_PAGE: &str = "no page this pack reads is open";
pub(crate) const STALLED: &str = "script.page_stalled";
pub(crate) const TAB_BUSY: &str = "a script is still running in that tab";
pub(crate) const TOO_SOON: &str = "that script ran less than its interval ago";
pub(crate) const LATE: &str = "the page did not answer in time";
pub(crate) const CHANGED: &str = "the page changed under the read";
pub(crate) const CLOSED: &str = "the tab closed during the read";
pub(crate) const UNREADABLE: &str = "the open page could not be read";
/// An `Ok` answer of a script tool whose run the shell did not see end well (R-29).
pub(crate) const NOT_RUN: &str = "script.not_run";

/// One application, as the pack host knows it: its domain, its profile and the packs it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Named {
    pub application: &'static str,
    pub domain: &'static str,
    pub profile: &'static str,
    pub packs: &'static [&'static str],
}

/// How an admitted run ended, as the shell saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Admitted, and not ended yet.
    Admitted,
    /// A checked value: the links seen, the rows the shell counted, the hidden elements left out, the bytes received.
    /// `probe` is why the script saw no link (SP-B R-17a): counts and shapes, kept for the step and for no one else.
    Checked { seen: u64, rows: u64, hidden: u64, bytes: u64, probe: Option<Value> },
    /// The run failed: the code and the fixed detail, and the bytes when a value arrived.
    Failed { code: Code, detail: String, bytes: Option<u64> },
}

/// The facts of one admitted run (R-29): which script ran and how it ended. All of it is the shell's own; none comes
/// from the runtime, and none is the page's address, a title or a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
    pub pack: String,
    pub version: String,
    /// The first 12 characters of the composed text's hash.
    pub hash: String,
    pub name: String,
    pub outcome: Outcome,
}

impl Facts {
    /// Whether the run ended with a checked value.
    pub(crate) fn checked(&self) -> bool {
        matches!(self.outcome, Outcome::Checked { .. })
    }

    /// The hidden elements the script left out of the returned cards.
    pub(crate) fn hidden(&self) -> Option<u64> {
        match self.outcome {
            Outcome::Checked { hidden, .. } => Some(hidden),
            _ => None,
        }
    }

    /// What a checked run listed, as the shell counted it: the postings the script saw and the rows it returned.
    /// A cut of the tool's result is counted from these and from nothing the runtime answered.
    pub(crate) fn listed(&self) -> Option<(u64, u64)> {
        match self.outcome {
            Outcome::Checked { seen, rows, .. } => Some((seen, rows)),
            _ => None,
        }
    }

    /// The `script` member of a step's counts. `read` is the number of items of the result the shell counted, for a
    /// call that ended well; a failed step keeps the script's identity and, when a value arrived, its size.
    pub(crate) fn member(&self, read: Option<u64>) -> Value {
        let mut member = json!({ "pack": self.pack, "version": self.version, "hash": self.hash, "name": self.name });
        match (&self.outcome, read) {
            (Outcome::Checked { seen, rows, hidden, bytes, .. }, Some(read)) => {
                member["seen"] = json!(seen);
                member["rows"] = json!(rows);
                member["dropped"] = json!(rows.saturating_sub(read));
                member["hidden"] = json!(hidden);
                member["bytes"] = json!(bytes);
            }
            (Outcome::Checked { bytes, .. }, None) | (Outcome::Failed { bytes: Some(bytes), .. }, _) => member["bytes"] = json!(bytes),
            _ => {}
        }
        // R-17a: the probe of a read that saw nothing goes to the step, and nowhere else.
        if let Outcome::Checked { probe: Some(probe), .. } = &self.outcome {
            member["probe"] = probe.clone();
        }
        member
    }
}

/// What `tools::route` gets back for a correlation id when its call ends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Taken {
    /// The facts of the run admitted under the id; `None` when none was.
    pub facts: Option<Facts>,
    /// The last refusal the shell itself made for an ask under the id: the only detail of a refusal that is forwarded.
    pub said: Option<ErrorBody>,
}

/// What `route` expects of one correlation id.
struct Expected {
    domain: String,
    script: Option<(&'static str, &'static str)>,
    /// An ask under this id is being answered and was not admitted yet: no other ask under it is heard meanwhile.
    asking: bool,
    facts: Option<Facts>,
    said: Option<ErrorBody>,
}

/// What a waiting run is told.
enum Arrived {
    Value(String),
    /// The tab started a navigation, or closed.
    Left,
}

/// The pending run of a tab (R-15, R-16).
struct Pending {
    run: u64,
    /// Until when the tab is busy; after it, stalled.
    deadline: Instant,
    tell: Sender<Arrived>,
}

/// The pack host: one value, shared.
pub(crate) struct PackHost {
    packs: packs::Table,
    applications: Vec<Named>,
    ledger: Mutex<Ledger>,
    tabs: Arc<Mutex<HashMap<u32, Pending>>>,
    runs: Mutex<HashMap<String, Expected>>,
    next: AtomicU64,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn refusal(code: Code, retryable: bool, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable, detail: detail.into() }
}

impl PackHost {
    /// A host over `packs`, with a pack no application names refused (R-7).
    pub(crate) fn new(mut packs: packs::Table, applications: Vec<Named>) -> Self {
        let named: Vec<&str> = applications.iter().flat_map(|a| a.packs.iter().copied()).collect();
        packs.keep_named(&named);
        Self { packs, applications, ledger: Mutex::default(), tabs: Arc::default(), runs: Mutex::default(), next: AtomicU64::new(0) }
    }

    /// The host of this application: the compiled-in packs and the applications of `apps.rs`.
    pub(crate) fn of_app() -> Self {
        let applications = crate::apps::APPS
            .iter()
            .filter_map(|a| Some(Named { application: a.id, domain: a.domain?, profile: a.profile, packs: a.packs }))
            .collect();
        Self::new(packs::Table::compiled(), applications)
    }

    pub(crate) fn packs(&self) -> &packs::Table {
        &self.packs
    }

    /// `route` is about to send the request of a call: `corr` belongs to `domain`, and may run `script` once.
    pub(crate) fn expect(&self, corr: &str, domain: &str, script: Option<(&'static str, &'static str)>) {
        locked(&self.runs).insert(corr.to_owned(), Expected { domain: domain.to_owned(), script, asking: false, facts: None, said: None });
    }

    /// The call of `corr` ended: what the shell knows of it, removed. A second take finds nothing.
    pub(crate) fn take(&self, corr: &str) -> Taken {
        locked(&self.runs).remove(corr).map(|e| Taken { facts: e.facts, said: e.said }).unwrap_or_default()
    }

    /// The shell refused an ask made under `corr`, with its own words.
    pub(crate) fn said(&self, corr: &str, refused: &ErrorBody) {
        if let Some(expected) = locked(&self.runs).get_mut(corr) {
            expected.said = Some(refused.clone());
        }
    }

    /// The page-load hook's `Started`, and a tab's close: the tab's pending run is over, and a run that still waits
    /// is told its page left.
    pub(crate) fn left(&self, tab: u32) {
        let pending = locked(&self.tabs).remove(&tab);
        if let Some(pending) = pending {
            let _ = pending.tell.send(Arrived::Left);
        }
    }

    fn ended(&self, corr: &str, outcome: Outcome) {
        if let Some(facts) = locked(&self.runs).get_mut(corr).and_then(|e| e.facts.as_mut()) {
            facts.outcome = outcome;
        }
    }

    fn failed(&self, corr: &str, refused: ErrorBody, bytes: Option<u64>) -> ErrorBody {
        self.ended(corr, Outcome::Failed { code: refused.code, detail: refused.detail.clone(), bytes });
        refused
    }

    /// Reserves `corr` for one ask and says which script it may run: under one lock, so of two asks that come
    /// together under one id, one is heard. `None` for an id nobody expected, of another domain, of a tool with no
    /// script, with a run already admitted, or with an ask being answered.
    fn reserve(&self, corr: &str, domain: &str) -> Option<(&'static str, &'static str)> {
        let mut runs = locked(&self.runs);
        let expected = runs.get_mut(corr).filter(|e| e.domain == domain && e.facts.is_none() && !e.asking)?;
        let script = expected.script?;
        expected.asking = true;
        Some(script)
    }

    /// The ask under `corr` was answered. A refusal before admission left no facts, so the id may ask again; an
    /// admitted run left facts, and they refuse every later ask.
    fn answered(&self, corr: &str) {
        if let Some(expected) = locked(&self.runs).get_mut(corr) {
            expected.asking = false;
        }
    }

    /// Gives back the reservation of `tab` made for `run`, and no other run's.
    fn release(&self, tab: u32, run: u64) {
        let mut tabs = locked(&self.tabs);
        if tabs.get(&tab).is_some_and(|p| p.run == run) {
            tabs.remove(&tab);
        }
    }
}

/// The members a `script` question may have.
const PACK: &str = "pack";
const NAME: &str = "script";
const APPLICATION: &str = "application";

/// `(pack, script, application)` of a well-formed body.
fn asked_for(body: &Value) -> Result<(&str, &str, Option<&str>), ErrorBody> {
    let shape =
        || refusal(Code::Invalid, false, format!("the body of `{SCRIPT}` is `{{{PACK}, {NAME}}}`, with an optional `{APPLICATION}`"));
    let members = body.as_object().ok_or_else(shape)?;
    if let Some(extra) = members.keys().find(|k| ![PACK, NAME, APPLICATION].contains(&k.as_str())) {
        return Err(refusal(
            Code::Invalid,
            false,
            format!("`{SCRIPT}` takes a pack, a script and an application's id and nothing else; `{extra}` is not one"),
        ));
    }
    let text = |name: &str| members.get(name).and_then(Value::as_str);
    let (pack, script) = (text(PACK).ok_or_else(shape)?, text(NAME).ok_or_else(shape)?);
    let application = match members.get(APPLICATION) {
        None => None,
        Some(Value::String(id)) => Some(id.as_str()),
        Some(_) => return Err(shape()),
    };
    Ok((pack, script, application))
}

/// The `script` ask (R-9 to R-19): runs one script of a pack in the page one of `domain`'s applications has open and
/// answers `{pack, version, script, output, value}`, the value checked. The page's address is never in the answer.
///
/// # Errors
/// `unrecorded` with no cause the shell issued; `unauthorized` for a cause of another domain, of a call that names
/// no script or another one, or one that already ran, and for a pack none of the domain's applications names;
/// `invalid` for a body of another shape; `not_found` for an unknown pack or script, no matching page, a tab that
/// closed; `busy` for a tab still running a script or a script inside its interval; `deadline` for a page that did
/// not answer; `conflict` for a page that changed under the read; `internal` for a stalled tab, a webview that
/// cannot be read, and a value that fails its checks.
pub(crate) fn answer(host: &PackHost, broker: &Broker, pages: &dyn Pages, domain: &str, frame: &Envelope) -> Result<Value, ErrorBody> {
    broker.caused(domain, frame.corr.as_deref())?;
    let corr = frame.corr.as_deref().unwrap_or_default();
    // The broker knows a domain and no tool: what this id may run is what `route` expected of it. The id is reserved
    // here, before the tab and the ledger are asked, and given back when this ask is answered.
    let Some(expected) = host.reserve(corr, domain) else {
        return Err(refusal(Code::Unauthorized, false, "this call may run no script"));
    };
    let outcome = admitted(host, pages, domain, frame, corr, expected);
    host.answered(corr);
    outcome
}

/// The ask of a reserved id, from its body to its checked value.
fn admitted(
    host: &PackHost,
    pages: &dyn Pages,
    domain: &str,
    frame: &Envelope,
    corr: &str,
    expected: (&'static str, &'static str),
) -> Result<Value, ErrorBody> {
    let (pack_id, script_name, application) = asked_for(&frame.body)?;
    if (pack_id, script_name) != expected {
        return Err(refusal(Code::Unauthorized, false, "this call may not run that script"));
    }
    let mut allowed: Vec<&Named> = host.applications.iter().filter(|a| a.domain == domain && a.packs.contains(&pack_id)).collect();
    if let Some(id) = application {
        allowed.retain(|a| a.application == id);
    }
    if allowed.is_empty() {
        return Err(refusal(Code::Unauthorized, false, "no application of this domain that was named has that pack"));
    }
    let pack = host.packs.pack(pack_id).ok_or_else(|| refusal(Code::NotFound, false, "no pack of that name is loaded"))?;
    let script = pack.script(script_name).ok_or_else(|| refusal(Code::NotFound, false, "that pack has no script of that name"))?;

    // The tab: the most recently active one of an allowed application whose live address the pack reads.
    let ids: Vec<&'static str> = allowed.iter().map(|a| a.application).collect();
    let chosen = pages.shown(&ids).into_iter().find(|(_, _, address)| pack.reads(address));
    let Some((tab, application, _)) = chosen else {
        return Err(refusal(Code::NotFound, false, NO_PAGE));
    };
    let Some(profile) = allowed.iter().find(|a| a.application == application).map(|a| a.profile) else {
        return Err(refusal(Code::NotFound, false, NO_PAGE));
    };

    let facts = |pack: &packs::Pack, script: &packs::Script| {
        if let Some(expected) = locked(&host.runs).get_mut(corr) {
            expected.facts = Some(Facts {
                pack: pack.id.clone(),
                version: pack.version.clone(),
                hash: script.short_hash().to_owned(),
                name: script.name.clone(),
                outcome: Outcome::Admitted,
            });
        }
    };
    match run_in_tab(host, pages, tab, profile, pack, script, &facts) {
        Ok(checked) => {
            host.ended(
                corr,
                Outcome::Checked {
                    seen: checked.seen,
                    rows: checked.rows,
                    hidden: checked.hidden,
                    bytes: checked.bytes,
                    probe: checked.probe,
                },
            );
            Ok(json!({ "pack": pack.id, "version": pack.version, "script": script.name, "output": script.output, "value": checked.value }))
        }
        Err(missed) if missed.admitted => Err(host.failed(corr, missed.refused, missed.bytes)),
        Err(missed) => Err(missed.refused),
    }
}

/// How a run in a tab ended without a checked value: the refusal, the bytes that arrived, and whether the run had
/// been admitted (an admitted run has facts to end; one refused before admission has none).
pub(crate) struct Missed {
    pub refused: ErrorBody,
    pub bytes: Option<u64>,
    pub admitted: bool,
}

/// Runs `script` of `pack` in `tab`, whose application has `profile`: the tab reserved, its live address matched, the
/// site ledger asked, the text evaluated and its value checked (R-14 to R-19). `on_admitted` is called once, when the
/// run is admitted. Shared by a runtime's ask ([`answer`]) and the shell's own read of a loaded page ([`absorb`]).
fn run_in_tab(
    host: &PackHost,
    pages: &dyn Pages,
    tab: u32,
    profile: &str,
    pack: &packs::Pack,
    script: &packs::Script,
    on_admitted: &dyn Fn(&packs::Pack, &packs::Script),
) -> Result<packs::Checked, Missed> {
    let before = |refused: ErrorBody| Missed { refused, bytes: None, admitted: false };
    let after = |refused: ErrorBody, bytes: Option<u64>| Missed { refused, bytes, admitted: true };
    // The tab is reserved for this run before its address is read for admission: from here on a navigation that
    // starts (`left`) ends this run's pending state and is told to `rx`. Every refusal below gives the tab back.
    let wait = Duration::from_millis(script.limits.max_runtime_ms.min(4_000));
    let run = host.next.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, rx) = mpsc::channel::<Arrived>();
    let began = Instant::now();
    {
        let mut tabs = locked(&host.tabs);
        if let Some(pending) = tabs.get(&tab) {
            return Err(before(if began < pending.deadline {
                refusal(Code::Busy, true, TAB_BUSY)
            } else {
                refusal(Code::Internal, false, STALLED)
            }));
        }
        tabs.insert(tab, Pending { run, deadline: began + wait, tell: tx.clone() });
    }
    // The address the run is admitted on: the live one, read now that the tab is reserved.
    let Some(address) = pages.address(tab).filter(|live| pack.reads(live)) else {
        host.release(tab, run);
        return Err(before(refusal(Code::NotFound, false, NO_PAGE)));
    };
    // A navigation that started since the reservation: the page read above may already be leaving.
    if matches!(rx.try_recv(), Ok(Arrived::Left)) {
        return Err(before(refusal(Code::Conflict, true, CHANGED)));
    }
    let interval = Duration::from_millis(script.limits.min_interval_ms);
    if let Err(left) = locked(&host.ledger).admit(profile, &format!("{}/{}", pack.id, script.name), interval, began) {
        host.release(tab, run);
        return Err(before(refusal(Code::Busy, true, format!("{TOO_SOON}: {left} ms left"))));
    }
    on_admitted(pack, script);

    // The evaluation. The callback may come once, late, twice or never: the first one clears this run's pending
    // state (a later run's is never touched) and is sent; any other is ignored.
    let (once, pending) = (Mutex::new(Some(tx)), Arc::clone(&host.tabs));
    let done = Box::new(move |text: String| {
        let Some(tx) = locked(&once).take() else { return };
        {
            let mut tabs = locked(&pending);
            if tabs.get(&tab).is_some_and(|p| p.run == run) {
                tabs.remove(&tab);
            }
        }
        let _ = tx.send(Arrived::Value(text));
    });
    if pages.evaluate(tab, &script.text, done).is_err() {
        host.release(tab, run);
        return Err(after(refusal(Code::Internal, true, UNREADABLE), None));
    }
    let text = match rx.recv_timeout(wait) {
        Ok(Arrived::Value(text)) => text,
        Ok(Arrived::Left) => {
            let gone = pages.address(tab).is_none();
            let refused = if gone { refusal(Code::NotFound, false, CLOSED) } else { refusal(Code::Conflict, true, CHANGED) };
            return Err(after(refused, None));
        }
        // The deadline ends the wait and not the evaluation: the pending run stays, and the tab is stalled until the
        // value arrives late or the tab navigates or closes.
        Err(_) => return Err(after(refusal(Code::Deadline, true, LATE), None)),
    };
    let bytes = text.len() as u64;
    match pages.address(tab) {
        None => return Err(after(refusal(Code::NotFound, false, CLOSED), Some(bytes))),
        Some(now) if now != address => return Err(after(refusal(Code::Conflict, true, CHANGED), Some(bytes))),
        Some(_) => {}
    }
    match packs::check(&text, script.limits.max_output_bytes) {
        Ok(checked) => Ok(checked),
        // The text ran in a document that is not a page of the pack: a navigation got between the checks above and
        // the evaluation. It read nothing there; to the caller the page changed under the read (R-16).
        Err(packs::ELSEWHERE) => Err(after(refusal(Code::Conflict, true, CHANGED), Some(bytes))),
        // The value is dropped whole: the detail is the check's fixed word and nothing of the text.
        Err(detail) => Err(after(refusal(Code::Internal, false, detail), Some(bytes))),
    }
}

/// What the shell read itself of a page that loaded (operator, 2026-11-25: "it only loaded the page; everything Lumi
/// can see at that instant"): the first script of the pack that reads the page's address, run with no runtime and no
/// call, under the same tab reservation, site ledger and checks as a runtime's ask.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Absorbed {
    pub tab: u32,
    pub application: &'static str,
    pub address: String,
    pub pack: String,
    pub version: String,
    pub script: String,
    pub output: String,
    pub checked: packs::Checked,
}

/// Reads the page open in `tab` of `application` with the first script of the first pack of that application that
/// reads its live address. `Ok(None)` when no pack of the application reads the page.
///
/// # Errors
/// The run's refusal, as [`answer`] would give it.
pub(crate) fn absorb(host: &PackHost, pages: &dyn Pages, tab: u32, application: &str) -> Result<Option<Absorbed>, ErrorBody> {
    let Some(named) = host.applications.iter().find(|a| a.application == application) else { return Ok(None) };
    let Some(address) = pages.address(tab) else { return Ok(None) };
    let Some(pack) = named.packs.iter().filter_map(|id| host.packs.pack(id)).find(|p| p.reads(&address)) else { return Ok(None) };
    let Some(script) = pack.scripts.first() else { return Ok(None) };
    match run_in_tab(host, pages, tab, named.profile, pack, script, &|_, _| {}) {
        Ok(checked) => Ok(Some(Absorbed {
            tab,
            application: named.application,
            address: address.as_str().to_owned(),
            pack: pack.id.clone(),
            version: pack.version.clone(),
            script: script.name.clone(),
            output: script.output.clone(),
            checked,
        })),
        Err(missed) => Err(missed.refused),
    }
}

/// `/packs`: one line per pack, loaded or refused (R-23).
pub(crate) fn listed(host: &PackHost) -> Value {
    let loaded: Vec<Value> = host
        .packs()
        .packs()
        .iter()
        .map(|p| json!({ "id": p.id, "version": p.version, "state": "loaded", "scripts": p.scripts.iter().map(|s| json!({ "name": s.name, "hash": s.short_hash() })).collect::<Vec<_>>() }))
        .collect();
    let refused: Vec<Value> = host
        .packs
        .refused()
        .iter()
        .map(|r| json!({ "id": r.pack, "state": "refused", "file": r.file, "reason": r.reason, "line": r.line }))
        .collect();
    json!({ "packs": loaded.into_iter().chain(refused).collect::<Vec<_>>() })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::page_host::Read;
    use crate::stores::{broker_in, TestFolder};
    use ipc::Kind;
    use url::Url;

    pub(crate) const JOBS: &str = "https://www.linkedin.com/jobs/";
    const PACK_ID: &str = "linkedin-jobs";
    const LISTING: (&str, &str) = (PACK_ID, "listing");
    const DOMAIN: &str = "jobs";

    /// A pack with the shortest limits a manifest may ask, so a deadline and an interval cost a quarter of a second.
    const MANIFEST: &str = r#"{"format":1,"id":"linkedin-jobs","version":"9.9.9","title":"Test","match":["https://www.linkedin.com/jobs/","https://www.linkedin.com/jobs/search/*"],"permissions":{"read":["dom"]},"extractors":[{"name":"listing","file":"extract/listing.js","output":"jobs.listing","limits":{"max_runtime_ms":250,"max_output_bytes":400,"min_interval_ms":250}}]}"#;
    const INTERVAL: Duration = Duration::from_millis(260);

    fn table() -> packs::Table {
        packs::Table::load(&[packs::Source {
            id: PACK_ID,
            manifest: MANIFEST,
            files: &[("extract/listing.js", "({\"rows\": [], \"seen\": 0, \"hidden\": 0})\n")],
        }])
    }

    pub(crate) fn jobs_app() -> Named {
        Named { application: "jobs", domain: DOMAIN, profile: "jobs", packs: &[PACK_ID] }
    }

    fn fresh() -> PackHost {
        PackHost::new(table(), vec![jobs_app()])
    }

    pub(crate) fn good() -> String {
        json!({ "rows": [{ "title": "Engineer", "company": "Acme", "place": "", "url": "https://www.linkedin.com/jobs/view/1/" }], "seen": 3, "hidden": 2 }).to_string()
    }

    /// What the played webview does with an evaluation.
    pub(crate) enum Reply {
        Answer(String),
        /// Two callbacks for one evaluation.
        Twice(String, String),
        /// Nothing yet: the callback is kept.
        Silent,
        /// The webview refuses.
        Refuse,
        /// The tab is on another address by the time the value arrives.
        Moved(&'static str, String),
    }

    /// The callbacks a page holds until the test answers them.
    pub(crate) type Held = Vec<Box<dyn Fn(String) + Send + 'static>>;

    /// The pages, played with no webview: tabs in the order given (most recently active first), each on an address.
    pub(crate) struct Stub {
        pub tabs: Mutex<Vec<(u32, &'static str, String)>>,
        pub reply: Mutex<Reply>,
        pub evaluated: Mutex<Vec<(u32, String)>>,
        pub held: Mutex<Held>,
        /// Where the first tab is, once `shown` has answered once: a navigation between the choice of a tab and its
        /// reservation.
        moves_after_shown: Mutex<Option<String>>,
        /// Run once, inside the first `address`: what happens between a tab's reservation and its admission.
        on_address: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        /// The first `shown` says it was entered and waits to be resumed: an ask held before its tab is reserved.
        gate: Mutex<Option<(Sender<()>, mpsc::Receiver<()>)>>,
    }

    impl Stub {
        pub(crate) fn new(tabs: &[(u32, &'static str, &str)], reply: Reply) -> Self {
            Self {
                tabs: Mutex::new(tabs.iter().map(|(id, app, url)| (*id, *app, (*url).to_owned())).collect()),
                reply: Mutex::new(reply),
                evaluated: Mutex::default(),
                held: Mutex::default(),
                moves_after_shown: Mutex::default(),
                on_address: Mutex::default(),
                gate: Mutex::default(),
            }
        }
        pub(crate) fn jobs(reply: Reply) -> Self {
            Self::new(&[(5, "jobs", JOBS)], reply)
        }
        fn evaluations(&self) -> usize {
            locked(&self.evaluated).len()
        }
        fn replies(&self, reply: Reply) {
            *locked(&self.reply) = reply;
        }
        /// Waits until an evaluation is held, then hands its callback over.
        fn held(&self) -> Box<dyn Fn(String) + Send + 'static> {
            for _ in 0..400 {
                if let Some(done) = locked(&self.held).pop() {
                    return done;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no evaluation was held");
        }
    }

    impl Pages for Stub {
        fn read(&self, _applications: &[&'static str]) -> Read {
            Read::None
        }
        fn shown(&self, applications: &[&'static str]) -> Vec<(u32, &'static str, Url)> {
            let found = locked(&self.tabs)
                .iter()
                .filter(|(_, app, _)| applications.contains(app))
                .filter_map(|(id, app, url)| Some((*id, *app, Url::parse(url).ok()?)))
                .collect();
            if let Some(to) = locked(&self.moves_after_shown).take() {
                if let Some(first) = locked(&self.tabs).first_mut() {
                    first.2 = to;
                }
            }
            let gate = locked(&self.gate).take();
            if let Some((entered, resume)) = gate {
                let _ = entered.send(());
                let _ = resume.recv_timeout(Duration::from_secs(5));
            }
            found
        }
        fn evaluate(&self, tab: u32, text: &str, done: Box<dyn Fn(String) + Send + 'static>) -> Result<(), Read> {
            locked(&self.evaluated).push((tab, text.to_owned()));
            match &*locked(&self.reply) {
                Reply::Answer(text) => done(text.clone()),
                Reply::Twice(first, second) => {
                    done(first.clone());
                    done(second.clone());
                }
                Reply::Silent => locked(&self.held).push(done),
                Reply::Refuse => return Err(Read::Unreadable),
                Reply::Moved(to, text) => {
                    if let Some(entry) = locked(&self.tabs).iter_mut().find(|(id, _, _)| *id == tab) {
                        entry.2 = (*to).to_owned();
                    }
                    done(text.clone());
                }
            }
            Ok(())
        }
        fn address(&self, tab: u32) -> Option<Url> {
            let once = locked(&self.on_address).take();
            if let Some(once) = once {
                once();
            }
            locked(&self.tabs).iter().find(|(id, _, _)| *id == tab).and_then(|(_, _, url)| Url::parse(url).ok())
        }
    }

    pub(crate) fn frame(corr: Option<&str>, body: Value) -> Envelope {
        Envelope { name: Some(SCRIPT.to_owned()), corr: corr.map(str::to_owned), body, ..Envelope::new(Kind::Request, 1) }
    }

    fn body() -> Value {
        json!({ "pack": PACK_ID, "script": "listing" })
    }

    /// One ask under a fresh, admitted and expected id.
    fn ask(host: &PackHost, broker: &Broker, pages: &Stub, corr: &str) -> Result<Value, ErrorBody> {
        broker.admit(corr, DOMAIN).unwrap();
        host.expect(corr, DOMAIN, Some(LISTING));
        answer(host, broker, pages, DOMAIN, &frame(Some(corr), body()))
    }

    fn refused(outcome: Result<Value, ErrorBody>) -> (Code, bool, String) {
        let e = outcome.expect_err("a refusal");
        (e.code, e.retryable, e.detail)
    }

    #[test]
    fn a_script_runs_in_the_matching_page_and_the_answer_holds_the_checked_value_and_no_address() {
        let folder = TestFolder::new("pack-host");
        let (host, broker, pages) = (fresh(), broker_in(folder.0.clone()), Stub::jobs(Reply::Answer(good())));
        let got = ask(&host, &broker, &pages, "st-1").unwrap();
        assert_eq!(
            (got["pack"].as_str(), got["version"].as_str(), got["script"].as_str(), got["output"].as_str()),
            (Some(PACK_ID), Some("9.9.9"), Some("listing"), Some("jobs.listing"))
        );
        assert_eq!(got["value"]["rows"][0]["title"], "Engineer");
        assert_eq!(got.as_object().unwrap().len(), 5, "no member of the page");
        assert!(!got.to_string().contains("linkedin.com/jobs/\""), "the page's address is not exported");
        let evaluated = locked(&pages.evaluated).clone();
        let composed = host.packs().pack(PACK_ID).unwrap().script("listing").unwrap().text.clone();
        assert_eq!(evaluated, [(5, composed)], "the text evaluated is the pack's composed text, in the matching tab");
        let taken = host.take("st-1");
        let facts = taken.facts.expect("the run has facts");
        assert_eq!((facts.pack.as_str(), facts.version.as_str(), facts.name.as_str(), facts.hash.len()), (PACK_ID, "9.9.9", "listing", 12));
        assert_eq!(facts.outcome, Outcome::Checked { seen: 3, rows: 1, hidden: 2, bytes: good().len() as u64, probe: None });
        assert_eq!(
            facts.member(Some(1)),
            json!({ "pack": PACK_ID, "version": "9.9.9", "hash": facts.hash, "name": "listing", "seen": 3, "rows": 1, "dropped": 0, "hidden": 2, "bytes": good().len() })
        );
        assert_eq!(host.take("st-1"), Taken::default(), "nothing outlives the id");
        assert!(!folder.0.exists(), "a script opens no store");
    }

    /// SP-B R-17a: the probe of a read that saw nothing is the step's, and is not in what the runtime is answered.
    #[test]
    fn a_probe_goes_to_the_run_s_facts_and_never_into_the_answer() {
        let folder = TestFolder::new("pack-host-probe");
        let probe = json!({ "counts": { "walked": 1, "visited": 2, "anchors": 3, "jobs": 3, "current": 3, "posting": 0, "jobid": 0, "iframes": 0, "shadows": 0, "buttons": 0 }, "shapes": [], "current": ["/jobs/x/"], "others": [], "attrs": [] });
        let text = json!({ "rows": [], "seen": 0, "hidden": 0, "probe": probe }).to_string();
        let (host, broker, pages) = (fresh(), broker_in(folder.0.clone()), Stub::jobs(Reply::Answer(text.clone())));
        let got = ask(&host, &broker, &pages, "st-1").unwrap();
        assert_eq!(got["value"], json!({ "rows": [], "seen": 0, "hidden": 0 }));
        assert!(!got.to_string().contains("probe") && !got.to_string().contains("/jobs/x/"), "the runtime is not handed the probe");
        let facts = host.take("st-1").facts.expect("the run has facts");
        // The step of the refused call (`tools::route` asks for the member with no count): identity, size, probe.
        assert_eq!(
            facts.member(None),
            json!({ "pack": PACK_ID, "version": "9.9.9", "hash": facts.hash, "name": "listing", "bytes": text.len(), "probe": probe })
        );
    }

    /// A-5.
    #[test]
    fn a_script_is_run_only_for_the_call_that_was_expected_to_run_it_once_for_its_own_domain_s_application() {
        let folder = TestFolder::new("pack-host");
        let (broker, pages) = (broker_in(folder.0.clone()), Stub::jobs(Reply::Answer(good())));
        let code = |outcome: Result<Value, ErrorBody>| outcome.expect_err("a refusal").code;
        // No id, an empty one, one nobody issued, one given back: unrecorded.
        let host = fresh();
        for corr in [None, Some(""), Some("st-made-up")] {
            assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(corr, body()))), Code::Unrecorded, "{corr:?}");
        }
        broker.admit("st-0", DOMAIN).unwrap();
        broker.release("st-0");
        assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-0"), body()))), Code::Unrecorded);
        // An id issued to this domain, asked on another domain's pipe.
        broker.admit("st-1", DOMAIN).unwrap();
        host.expect("st-1", DOMAIN, Some(LISTING));
        assert_eq!(code(answer(&host, &broker, &pages, "alpha", &frame(Some("st-1"), body()))), Code::Unauthorized);
        // An id of a call nobody expected, of a tool that names no script, of a tool that names another script.
        broker.admit("st-2", DOMAIN).unwrap();
        assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-2"), body()))), Code::Unauthorized, "not expected");
        host.expect("st-2", DOMAIN, None);
        assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-2"), body()))), Code::Unauthorized, "a tool with no script");
        host.expect("st-2", DOMAIN, Some((PACK_ID, "detail")));
        assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-2"), body()))), Code::Unauthorized, "another script");
        // A body of another shape.
        for bad in [
            json!({ "pack": PACK_ID, "script": "listing", "text": "document.cookie" }),
            json!({ "pack": PACK_ID }),
            json!({ "pack": 5, "script": "listing" }),
            json!({ "pack": PACK_ID, "script": "listing", "application": 7 }),
            Value::Null,
            json!([PACK_ID, "listing"]),
        ] {
            assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-1"), bad.clone()))), Code::Invalid, "{bad}");
        }
        // An application that is not the domain's, or that does not name the pack.
        for application in ["browser", "linkedin", "nowhere"] {
            let named = json!({ "pack": PACK_ID, "script": "listing", "application": application });
            assert_eq!(code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-1"), named))), Code::Unauthorized, "{application}");
        }
        assert_eq!(pages.evaluations(), 0, "nothing was evaluated for a refused question");
        // Expected and well formed: it runs, once. A second ask under the same id is refused.
        assert!(answer(
            &host,
            &broker,
            &pages,
            DOMAIN,
            &frame(Some("st-1"), json!({ "pack": PACK_ID, "script": "listing", "application": "jobs" }))
        )
        .is_ok());
        assert_eq!(
            code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-1"), body()))),
            Code::Unauthorized,
            "a second ask under one id"
        );
        assert_eq!(pages.evaluations(), 1);

        // A pack of another domain's application.
        let other = PackHost::new(table(), vec![Named { application: "jobs", domain: "alpha", profile: "jobs", packs: &[PACK_ID] }]);
        broker.admit("st-3", DOMAIN).unwrap();
        other.expect("st-3", DOMAIN, Some(LISTING));
        assert_eq!(code(answer(&other, &broker, &pages, DOMAIN, &frame(Some("st-3"), body()))), Code::Unauthorized);
        // Two applications of one domain, of which one names the pack: naming the other is refused, naming none runs.
        let two = PackHost::new(table(), vec![jobs_app(), Named { application: "board", domain: DOMAIN, profile: "board", packs: &[] }]);
        two.expect("st-3", DOMAIN, Some(LISTING));
        let board = Stub::new(&[(8, "board", JOBS), (5, "jobs", JOBS)], Reply::Answer(good()));
        assert_eq!(
            code(answer(
                &two,
                &broker,
                &board,
                DOMAIN,
                &frame(Some("st-3"), json!({ "pack": PACK_ID, "script": "listing", "application": "board" }))
            )),
            Code::Unauthorized
        );
        assert!(answer(&two, &broker, &board, DOMAIN, &frame(Some("st-3"), body())).is_ok());
        assert_eq!(locked(&board.evaluated)[0].0, 5, "the tab of the application that names the pack, not the more recent one");
        // An unknown script, and a pack that was refused at load.
        broker.admit("st-4", DOMAIN).unwrap();
        host.expect("st-4", DOMAIN, Some((PACK_ID, "detail")));
        assert_eq!(
            code(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-4"), json!({ "pack": PACK_ID, "script": "detail" })))),
            Code::NotFound
        );
        let unloaded = PackHost::new(packs::Table::load(&[]), vec![jobs_app()]);
        unloaded.expect("st-4", DOMAIN, Some(LISTING));
        assert_eq!(code(answer(&unloaded, &broker, &pages, DOMAIN, &frame(Some("st-4"), body()))), Code::NotFound);
    }

    /// A-6.
    #[test]
    fn the_page_is_chosen_by_its_live_address_and_a_look_alike_is_no_page_of_the_pack() {
        let folder = TestFolder::new("pack-host");
        let broker = broker_in(folder.0.clone());
        for (n, address) in [
            "https://www.linkedin.com.evil.test/jobs/",
            "https://user@www.linkedin.com/jobs/",
            "https://www.linkedin.com:8443/jobs/",
            "https://www.linkedin.com/jobsx/",
            "https://www.linkedin.com/feed/",
        ]
        .into_iter()
        .enumerate()
        {
            let (host, pages) = (fresh(), Stub::new(&[(5, "jobs", address)], Reply::Answer(good())));
            assert_eq!(refused(ask(&host, &broker, &pages, &format!("st-a{n}"))), (Code::NotFound, false, NO_PAGE.to_owned()), "{address}");
            assert_eq!(pages.evaluations(), 0, "{address}");
            assert_eq!(host.take(&format!("st-a{n}")).facts, None, "a refusal before admission has no facts");
        }
        // No tab at all, and a tab of an application that is not allowed.
        assert_eq!(refused(ask(&fresh(), &broker, &Stub::new(&[], Reply::Answer(good())), "st-b")).2, NO_PAGE);
        assert_eq!(refused(ask(&fresh(), &broker, &Stub::new(&[(5, "linkedin", JOBS)], Reply::Answer(good())), "st-c")).2, NO_PAGE);
        // A query takes no part.
        let (host, pages) = (fresh(), Stub::new(&[(5, "jobs", "https://www.linkedin.com/jobs/?currentJobId=1")], Reply::Answer(good())));
        assert!(ask(&host, &broker, &pages, "st-d").is_ok());
        // Two matching tabs: the first of the order the tabs give (the active one, then the most recently active).
        let (host, pages) = (
            fresh(),
            Stub::new(&[(9, "jobs", "https://www.linkedin.com/jobs/search/?keywords=rust"), (5, "jobs", JOBS)], Reply::Answer(good())),
        );
        assert!(ask(&host, &broker, &pages, "st-e").is_ok());
        assert_eq!(locked(&pages.evaluated)[0].0, 9);
        // The more recent tab is on a page the pack does not read: the other one is read.
        let (host, pages) =
            (fresh(), Stub::new(&[(9, "jobs", "https://www.linkedin.com/feed/"), (5, "jobs", JOBS)], Reply::Answer(good())));
        assert!(ask(&host, &broker, &pages, "st-f").is_ok());
        assert_eq!(locked(&pages.evaluated)[0].0, 5);
    }

    /// A-6: the page changed under the read.
    #[test]
    fn a_value_that_arrives_after_the_tab_started_a_navigation_or_on_another_address_is_a_conflict() {
        let folder = TestFolder::new("pack-host");
        let broker = broker_in(folder.0.clone());
        // `Started` during the wait, the tab back on the same address when the value arrives.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Silent));
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| ask(&host, &broker, &pages, "st-1"));
            let done = pages.held();
            host.left(5);
            done(good());
            assert_eq!(refused(waiting.join().unwrap()), (Code::Conflict, true, CHANGED.to_owned()));
        });
        let facts = host.take("st-1").facts.expect("an admitted run");
        assert_eq!(facts.outcome, Outcome::Failed { code: Code::Conflict, detail: CHANGED.to_owned(), bytes: None });
        // The address differs only in its query when the value arrives.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Moved("https://www.linkedin.com/jobs/?currentJobId=2", good())));
        assert_eq!(refused(ask(&host, &broker, &pages, "st-2")), (Code::Conflict, true, CHANGED.to_owned()));
        assert_eq!(
            host.take("st-2").facts.unwrap().member(None)["bytes"],
            good().len(),
            "a value arrived and was dropped: its size is kept"
        );
        // The tab closed during the wait.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Silent));
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| ask(&host, &broker, &pages, "st-3"));
            let _done = pages.held();
            locked(&pages.tabs).clear();
            host.left(5);
            assert_eq!(refused(waiting.join().unwrap()), (Code::NotFound, false, CLOSED.to_owned()));
        });
        // A webview that refuses.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Refuse));
        assert_eq!(refused(ask(&host, &broker, &pages, "st-4")), (Code::Internal, true, UNREADABLE.to_owned()));
        pages.replies(Reply::Answer(good()));
        std::thread::sleep(INTERVAL);
        assert!(ask(&host, &broker, &pages, "st-5").is_ok(), "a refused evaluation leaves no pending run");
    }

    /// A-6, R-10 and R-16: the tab is reserved before its address is read for admission, so a navigation from then
    /// on is seen; and a text that ran in another document says so and nothing else.
    #[test]
    fn a_navigation_between_the_choice_of_a_tab_and_the_evaluation_runs_nothing_or_is_a_conflict() {
        let folder = TestFolder::new("pack-host");
        let broker = broker_in(folder.0.clone());
        // The tab left the pack's site after it was chosen and before it was reserved: its live address, read once
        // the tab is reserved, is no page of the pack. Nothing is evaluated, and nothing is left behind.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Answer(good())));
        *locked(&pages.moves_after_shown) = Some("https://www.linkedin.com.evil.test/jobs/".to_owned());
        assert_eq!(refused(ask(&host, &broker, &pages, "st-1")), (Code::NotFound, false, NO_PAGE.to_owned()));
        assert_eq!((pages.evaluations(), host.take("st-1").facts), (0, None));
        assert!(locked(&host.tabs).is_empty(), "the reservation was given back");
        locked(&pages.tabs)[0].2 = JOBS.to_owned();
        assert!(ask(&host, &broker, &pages, "st-2").is_ok(), "no pending run and no interval was left by the refusal");

        // `Started` fires after the reservation and before the evaluation, and the tab is on a page of the pack again
        // by the time its address is read: the run is not admitted, and nothing is evaluated.
        let (host, pages) = (Arc::new(fresh()), Stub::jobs(Reply::Answer(good())));
        let navigating = Arc::clone(&host);
        *locked(&pages.on_address) = Some(Box::new(move || navigating.left(5)));
        assert_eq!(refused(ask(&host, &broker, &pages, "st-3")), (Code::Conflict, true, CHANGED.to_owned()));
        assert_eq!((pages.evaluations(), host.take("st-3").facts), (0, None));
        assert!(locked(&host.tabs).is_empty());
        assert!(ask(&host, &broker, &pages, "st-4").is_ok(), "the next ask reads the page that is there now");

        // The text was evaluated in a document that is not a page of the pack and answered its marker: a conflict,
        // with the run's facts and its place in the interval, and nothing of that document.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Answer("{\"elsewhere\":true}".to_owned())));
        assert_eq!(refused(ask(&host, &broker, &pages, "st-5")), (Code::Conflict, true, CHANGED.to_owned()));
        assert_eq!(
            host.take("st-5").facts.expect("an admitted run").outcome,
            Outcome::Failed { code: Code::Conflict, detail: CHANGED.to_owned(), bytes: Some(18) }
        );
        pages.replies(Reply::Answer(good()));
        assert!(refused(ask(&host, &broker, &pages, "st-6")).2.starts_with(TOO_SOON), "the run counted for the interval");
        // The text every run evaluates carries the test of its document.
        let text = locked(&pages.evaluated)[0].1.clone();
        assert!(
            text.contains("window.location.origin")
                && text.contains("(o === \"https://www.linkedin.com\" && p === \"/jobs/\")")
                && text.contains("return {\"elsewhere\": true};")
        );
    }

    /// R-29: one admitted run per correlation id, also when two asks under it come together.
    #[test]
    fn of_two_asks_that_come_together_under_one_id_one_is_heard() {
        let folder = TestFolder::new("pack-host");
        let broker = broker_in(folder.0.clone());
        let (host, pages) =
            (fresh(), Stub::new(&[(9, "jobs", "https://www.linkedin.com/jobs/search/"), (5, "jobs", JOBS)], Reply::Answer(good())));
        let (entered_tx, entered) = mpsc::channel::<()>();
        let (resume, resume_rx) = mpsc::channel::<()>();
        *locked(&pages.gate) = Some((entered_tx, resume_rx));
        broker.admit("st-1", DOMAIN).unwrap();
        host.expect("st-1", DOMAIN, Some(LISTING));
        std::thread::scope(|scope| {
            // The first ask is held after its id was reserved and before its tab is.
            let first = scope.spawn(|| answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-1"), body())));
            entered.recv_timeout(Duration::from_secs(5)).expect("the first ask reached the tabs");
            // The second names the other tab, so no tab and no interval would stop it: only the id does.
            let second = answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-1"), body()));
            assert_eq!(refused(second).0, Code::Unauthorized);
            assert_eq!(pages.evaluations(), 0);
            resume.send(()).unwrap();
            assert!(first.join().unwrap().is_ok());
        });
        assert_eq!(pages.evaluations(), 1, "one run under one id");
        // A refusal before admission gives the id back: the same id asks again and runs.
        let (host, pages) = (fresh(), Stub::new(&[], Reply::Answer(good())));
        assert_eq!(refused(ask(&host, &broker, &pages, "st-2")).2, NO_PAGE);
        locked(&pages.tabs).push((5, "jobs", JOBS.to_owned()));
        assert!(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-2"), body())).is_ok());
        assert_eq!(refused(answer(&host, &broker, &pages, DOMAIN, &frame(Some("st-2"), body()))).0, Code::Unauthorized, "and then no more");
    }

    /// A-7.
    #[test]
    fn a_value_that_fails_a_check_is_dropped_whole_with_its_fixed_detail() {
        let folder = TestFolder::new("pack-host");
        let broker = broker_in(folder.0.clone());
        let row = |text: String| json!({ "rows": [{ "a": text }], "seen": 1, "hidden": 0 }).to_string();
        let cases: Vec<(String, &str)> = vec![
            (json!({ "rows": [{ "title": "t".repeat(160), "company": "c".repeat(160), "place": "p".repeat(160) }], "seen": 1, "hidden": 0 }).to_string(), packs::TOO_LARGE),
            ("the page says hello".to_owned(), packs::MALFORMED),
            (String::new(), packs::MALFORMED),
            (json!({ "rows": [{ "a": { "b": "c" } }], "seen": 1, "hidden": 0 }).to_string(), packs::MALFORMED),
            (json!({ "rows": [], "hidden": 0 }).to_string(), packs::MALFORMED),
            (json!({ "rows": (0..21).map(|_| json!({})).collect::<Vec<_>>(), "seen": 21, "hidden": 0 }).to_string(), packs::MALFORMED),
            (json!({ "rows": [7], "seen": 1, "hidden": 0 }).to_string(), packs::MALFORMED),
            (row("x".repeat(161)), packs::MALFORMED),
            ("{\"failed\":true}".to_owned(), packs::FAILED),
        ];
        for (n, (text, detail)) in cases.into_iter().enumerate() {
            let (host, pages, corr) = (fresh(), Stub::jobs(Reply::Answer(text.clone())), format!("st-{n}"));
            let e = ask(&host, &broker, &pages, &corr).expect_err("dropped");
            assert_eq!((e.code, e.retryable, e.detail.as_str()), (Code::Internal, false, detail), "{text}");
            let facts = host.take(&corr).facts.expect("an admitted run");
            assert_eq!(facts.outcome, Outcome::Failed { code: Code::Internal, detail: detail.to_owned(), bytes: Some(text.len() as u64) });
            assert!(!facts.checked());
        }
        // A second callback is ignored: the first value is the answer.
        let second = json!({ "rows": [{ "title": "Second" }], "seen": 9, "hidden": 0 }).to_string();
        let (host, pages) = (fresh(), Stub::jobs(Reply::Twice(good(), second)));
        assert_eq!(ask(&host, &broker, &pages, "st-twice").unwrap()["value"]["seen"], 3);
        // A control character becomes a space; an invisible one is left for the library's fence to remove and count.
        let dirty = json!({ "rows": [{ "title": "a\nb\u{1b}c\u{202e}d" }], "seen": 1, "hidden": 0 }).to_string();
        let (host, pages) = (fresh(), Stub::jobs(Reply::Answer(dirty)));
        assert_eq!(ask(&host, &broker, &pages, "st-ctl").unwrap()["value"]["rows"][0]["title"], "a b c\u{202e}d");
    }

    /// A-8.
    #[test]
    fn a_script_is_paced_by_its_interval_and_a_tab_runs_one_script_at_a_time() {
        let folder = TestFolder::new("pack-host");
        let broker = broker_in(folder.0.clone());
        // A second run inside the interval is refused with the time left, and evaluates nothing.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Answer(good())));
        assert!(ask(&host, &broker, &pages, "st-1").is_ok());
        let (code, retryable, detail) = refused(ask(&host, &broker, &pages, "st-2"));
        assert_eq!((code, retryable), (Code::Busy, true));
        let left: u64 = detail
            .strip_prefix(&format!("{TOO_SOON}: "))
            .and_then(|d| d.strip_suffix(" ms left"))
            .and_then(|ms| ms.parse().ok())
            .expect("the interval's detail with the time left");
        assert!((1..=250).contains(&left), "{detail}");
        assert_eq!((pages.evaluations(), host.take("st-2").facts), (1, None));
        std::thread::sleep(INTERVAL);
        assert!(ask(&host, &broker, &pages, "st-3").is_ok(), "after the interval it runs again");

        // A tab whose run is inside its deadline is busy; nothing is evaluated behind it.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Silent));
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| ask(&host, &broker, &pages, "st-4"));
            let done = pages.held();
            assert_eq!(refused(ask(&host, &broker, &pages, "st-5")), (Code::Busy, true, TAB_BUSY.to_owned()));
            assert_eq!(pages.evaluations(), 1);
            // The run ends `deadline`; the page never answered, so the tab is stalled, not "ask again".
            assert_eq!(refused(waiting.join().unwrap()), (Code::Deadline, true, LATE.to_owned()));
            assert_eq!(refused(ask(&host, &broker, &pages, "st-6")), (Code::Internal, false, STALLED.to_owned()));
            assert_eq!(pages.evaluations(), 1, "a stalled tab evaluates nothing");
            // The late value clears it. The run that ended `deadline` counted for the interval.
            done(good());
            let (code, _, detail) = refused(ask(&host, &broker, &pages, "st-7"));
            assert!(code == Code::Busy && detail.starts_with(TOO_SOON) || code == Code::Deadline, "{detail}");
        });
        assert_eq!(
            host.take("st-4").facts.unwrap().outcome,
            Outcome::Failed { code: Code::Deadline, detail: LATE.to_owned(), bytes: None }
        );

        // A run that ended `deadline` counts for the interval, and `Started` clears a stalled tab.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Silent));
        let began = Instant::now();
        assert_eq!(refused(ask(&host, &broker, &pages, "st-8")).0, Code::Deadline);
        assert_eq!(refused(ask(&host, &broker, &pages, "st-9")).2, STALLED);
        host.left(5);
        pages.replies(Reply::Answer(good()));
        let after = ask(&host, &broker, &pages, "st-10");
        if began.elapsed() < Duration::from_millis(500) {
            // Started 250 ms ago and waited 250 ms: the interval is over or about to be; never stalled again.
            assert!(after.is_ok() || refused(after).2.starts_with(TOO_SOON));
        }
        std::thread::sleep(INTERVAL);
        assert!(ask(&host, &broker, &pages, "st-11").is_ok(), "the tab is no longer stalled");
        // A late callback of an older run does not clear a newer run's pending state.
        let (host, pages) = (fresh(), Stub::jobs(Reply::Silent));
        assert_eq!(refused(ask(&host, &broker, &pages, "st-12")).0, Code::Deadline);
        let old = pages.held();
        host.left(5);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| ask(&host, &broker, &pages, "st-13"));
            let newer = pages.held();
            old(good());
            assert_eq!(
                refused(ask(&host, &broker, &pages, "st-14")),
                (Code::Busy, true, TAB_BUSY.to_owned()),
                "the newer run is still pending"
            );
            newer(good());
            assert!(waiting.join().unwrap().is_ok());
        });
    }

    #[test]
    fn the_shell_s_own_refusal_of_an_ask_is_kept_beside_the_facts_and_a_pack_nobody_names_is_not_loaded() {
        let host = fresh();
        host.expect("st-1", DOMAIN, Some(LISTING));
        let no = refusal(Code::NotFound, false, NO_PAGE);
        host.said("st-1", &no);
        host.said("st-unknown", &no);
        assert_eq!(host.take("st-1"), Taken { facts: None, said: Some(no) });
        assert_eq!(host.take("st-unknown"), Taken::default());
        // The application's own host: the compiled-in pack is loaded, named by Job Search.
        let app = PackHost::of_app();
        let listed = listed(&app);
        assert_eq!(listed["packs"][0]["id"], "linkedin-jobs");
        assert_eq!(
            (listed["packs"][0]["state"].as_str(), listed["packs"][0]["scripts"][0]["name"].as_str()),
            (Some("loaded"), Some("listing"))
        );
        assert_eq!(listed["packs"][0]["scripts"][0]["hash"].as_str().map(str::len), Some(12));
        assert!(app.applications.iter().any(|a| a.application == "jobs" && a.domain == DOMAIN && a.packs == ["linkedin-jobs"]));
        // Nobody names it: refused at start, and said by `/packs`.
        let unnamed = PackHost::new(table(), vec![Named { application: "jobs", domain: DOMAIN, profile: "jobs", packs: &[] }]);
        let listed = super::listed(&unnamed);
        assert_eq!(
            (listed["packs"][0]["state"].as_str(), listed["packs"][0]["reason"].as_str()),
            (Some("refused"), Some("no application names this pack"))
        );
    }
}
