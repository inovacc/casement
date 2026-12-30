//! What Lumi proposes and the person approves (Lumi `spec/19`, drawn by the panel's 3.0 look).
//!
//! Lumi changes nothing by itself: a tool that writes only prepares a card, and the card waits in the conversation until the person
//! approves it with the PIN of `/lock pin` or declines it. This file holds the first act that can be proposed, a change of the
//! schedule (`schedule_change`); what the library's gate, decision and execution need of Casement; and the panel's commands.
//!
//! A decision runs on the engine's thread ([`decide`]), because the library lends the records and the catalogue from there: one asked
//! while Lumi is answering waits for that answer.
//!
//! In the database (`apps`): `approval_gate` (wrong PINs in a row and when the last came, so a restart does not forget them),
//! `approval_snapshot` (how the schedule was before each approved change) and `approval_event` (each try and each decision, never a
//! value). The state of the gate is not kept: it is read from the PIN's verifier each time (`lock.rs`), which is where the PIN is set
//! and removed. That differs from the library's own flow, where setting the PIN is a transition of the gate with its event; here
//! `/lock pin` leaves none.

use std::sync::{mpsc, Arc};

use broker::Broker;
use chrono::Utc;
use lumi::gate::{CredentialStore, Gate, GateRecord, GateState, GateStore, Origin, Refusal, SecurityEvent, VerifierStatus};
use lumi::host::registry::{Impact, Operation, Registry, Tool, ToolKind};
use lumi::records::{ActionRow, ActionStatus, Change, Id, Store, Time};
use lumi::tools::decide::{Credential, SafeguardFailed, SnapshotFailed, SnapshotTaken};
use lumi::tools::{
    before_digest, AuthorizationTuple, Card, Challenge, DecisionError, DecisionEvent, Desk, Entry, ExecutionFailed, Executor, Observation,
    PrepareError, Prepared, Presented, Scoped, Seams, WriteTool,
};
use lumi::turn::Engine;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter, Manager, Webview};
use zeroize::Zeroizing;

use crate::app_state::DOMAIN;
use crate::conversations::{Conversations, Journaled};
use crate::schedule::{self, Request};

/// The tool that proposes a change of the schedule.
pub(crate) const SCHEDULE_CHANGE: &str = "schedule_change";
/// Told to the panel when a card may have changed; it carries nothing.
pub(crate) const CHANGED: &str = "approvals-changed";
/// The version of the host's manifest, the one the engine's turns carry.
pub(crate) const MANIFEST: u64 = 1;
/// Wrong PINs in a row before the gate makes each further try wait (`spec/19` R-19.46).
const FREE_TRIES: u32 = 5;
const PANEL: &str = "lumi";

/// What the panel asks of a card.
pub(crate) enum Ask {
    Confirm { id: Id, version: String, credential: Option<Zeroizing<String>> },
    Decline { id: Id },
}

// ---- the act: a change of the schedule ---------------------------------------------------------------------------------------

/// How one job stands on the schedule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Plan {
    every_minutes: Option<i64>,
    at_start: bool,
    on: bool,
}

/// A change with its names checked and the job's state before and after it; `None` is a job that is not on the schedule.
struct Resolved {
    request: Request,
    arguments: Value,
    item: String,
    row: Option<i64>,
    before: Option<Plan>,
    after: Option<Plan>,
}

/// The job's row and state now.
fn standing(broker: &Broker, application: &str, command: &str) -> Result<Option<(i64, Plan)>, String> {
    Ok(schedule::jobs(broker)?
        .into_iter()
        .find(|j| j.application == application && j.command == command)
        .map(|j| (j.id, Plan { every_minutes: j.every_minutes, at_start: j.at_start, on: j.enabled })))
}

/// Reads the arguments, the model's or the ones a card kept: the same ones resolve to the same change.
fn resolve(broker: &Broker, raw: &Value) -> Result<Resolved, String> {
    let word = |name: &str| raw[name].as_str().map(|s| s.trim().trim_start_matches('@').to_lowercase()).unwrap_or_default();
    let (change, application, command) = (word("change"), word("application"), word("command"));
    if !schedule::allowed(&application, &command) {
        return Err(schedule::refusal(&application, &command));
    }
    let minutes = raw["minutes"].as_i64().filter(|_| change == "every");
    let found = standing(broker, &application, &command)?;
    let (row, before) = found.map_or((None, None), |(id, plan)| (Some(id), Some(plan)));
    let verb = if change == "at_start" { "at-start" } else { change.as_str() };
    if !["every", "at-start", "on", "off", "remove"].contains(&verb) {
        return Err("change is every, at_start, on, off or remove".to_owned());
    }
    if row.is_none() && ["on", "off", "remove"].contains(&verb) {
        return Err(format!("@{application} {command} is not on the schedule."));
    }
    let request = schedule::request_of(verb, row, minutes, Some(application.clone()), Some(command.clone()))?;
    let (every_minutes, at_start) = before.as_ref().map_or((None, false), |p| (p.every_minutes, p.at_start));
    let after = match verb {
        "every" => Some(Plan { every_minutes: minutes, at_start, on: true }),
        "at-start" => Some(Plan { every_minutes, at_start: true, on: true }),
        "remove" => None,
        _ => Some(Plan { every_minutes, at_start, on: verb == "on" }),
    };
    Ok(Resolved {
        request,
        arguments: json!({ "change": change, "application": application, "command": command, "minutes": minutes }),
        item: format!("@{application} {command}"),
        row,
        before,
        after,
    })
}

/// `schedule_change`: prepares the card and changes nothing.
struct ScheduleChange(Box<dyn Fn() -> Option<Arc<Broker>>>);

impl WriteTool for ScheduleChange {
    fn prepare(&self, _scope: &Scoped<'_>, raw: &Value) -> Result<Prepared, PrepareError> {
        let broker = (self.0)().ok_or_else(|| PrepareError::Invalid("the database is not available".to_owned()))?;
        let r = resolve(&broker, raw).map_err(PrepareError::Invalid)?;
        let line = Change { field: "schedule".to_owned(), item: r.item.clone(), from: json!(r.before), to: json!(r.after) };
        let mut prepared = Prepared::new(r.arguments, vec![line], json!({ "row": r.row, "plan": r.before }));
        prepared.target = Some(r.item);
        Ok(prepared)
    }
}

fn entry_with(broker: impl Fn() -> Option<Arc<Broker>> + 'static) -> Entry {
    let jobs = schedule::ALLOWED
        .iter()
        .map(|(a, c)| format!("{a} {c} (at least {} minutes apart)", schedule::own_wait(a, c).unwrap_or(schedule::MIN_EVERY)))
        .collect::<Vec<_>>()
        .join(", ");
    Entry::write(
        SCHEDULE_CHANGE,
        &format!(
            "Proposes a change to what the application runs by itself. It changes nothing: a card shows the person how the job stands and how it would stand, and only their approval applies it, so say it was proposed and never that it was done. The jobs, as application command: {jobs}."
        ),
        json!({
            "change": { "type": "string", "required": true, "description": "every (with minutes), at_start, on, off or remove." },
            "application": { "type": "string", "required": true, "description": "The application of the job, e.g. gmail." },
            "command": { "type": "string", "required": true, "description": "The command of the job, e.g. new-mail." },
            "minutes": { "type": "integer", "required": false, "description": "Minutes between two runs, for every; at most 10080." }
        }),
        Box::new(ScheduleChange(Box::new(broker))),
    )
    .untrusted(false)
}

pub(crate) fn entry(app: AppHandle) -> Entry {
    entry_with(move || app.try_state::<Arc<Broker>>().map(|b| b.inner().clone()))
}

pub(crate) fn declare(r: &mut Registry) {
    let title = crate::engine::labels("Change the schedule", "Mudar a programação");
    r.tools.push(Tool {
        name: SCHEDULE_CHANGE.into(),
        kind: ToolKind::Write,
        effect: Some("data".into()),
        pin_required: true,
        kinds: vec!["schedule".into()],
        scope: "page".into(),
        labels: crate::engine::labels("Preparing a change of the schedule", "Preparando uma mudança da programação"),
        card_title: Some(title.clone()),
        self_check: false,
    });
    r.operations.push(Operation {
        name: SCHEDULE_CHANGE.into(),
        mutates: true,
        outward: false,
        impact: Impact::High,
        title,
        sets_only_profile_keys: false,
    });
}

/// Runs an approved change once, with the arguments its card kept, and looks at the schedule afterwards.
struct Runner<'a> {
    broker: &'a Broker,
    /// How the job must stand once the change ran.
    expected: Option<(String, String, Option<Plan>)>,
}

impl Executor for Runner<'_> {
    fn execute(&mut self, _operation: &str, arguments: &Value) -> Result<Map<String, Value>, ExecutionFailed> {
        let failed = |why: String| {
            eprintln!("approvals: the change did not run: {why}");
            ExecutionFailed { code: None }
        };
        let r = resolve(self.broker, arguments).map_err(failed)?;
        schedule::apply(self.broker, &r.request, Utc::now(), *chrono::Local::now().offset()).map_err(failed)?;
        let name = |key: &str| r.arguments[key].as_str().unwrap_or_default().to_owned();
        self.expected = Some((name("application"), name("command"), r.after.clone()));
        Ok(Map::from_iter([("plan".to_owned(), json!(r.after))]))
    }

    fn observe(&mut self, _operation: &str, _arguments: &Value) -> Observation {
        let Some((application, command, after)) = &self.expected else { return Observation::Unreadable };
        match standing(self.broker, application, command) {
            Ok(now) if now.as_ref().map(|(_, plan)| plan) == after.as_ref() => Observation::Present,
            Ok(_) => Observation::Absent,
            Err(_) => Observation::Unreadable,
        }
    }
}

/// Keeps how the job stood before the change. No act of Casement's sends anything yet, so there is no send to check.
struct Before<'a> {
    broker: &'a Broker,
    now: Time,
}

impl Seams for Before<'_> {
    fn snapshot(&mut self, row: &ActionRow) -> Result<SnapshotTaken, SnapshotFailed> {
        let r = resolve(self.broker, &row.arguments).map_err(|_| SnapshotFailed)?;
        let id = format!("schedule-{}", row.id);
        let state = json!({ "item": r.item, "row": r.row, "plan": r.before }).to_string();
        let (action, at) = (i64::try_from(row.id).map_err(|_| SnapshotFailed)?, self.now.0);
        self.broker
            .shell_write(DOMAIN, &format!("approval-{action}"), "approval.snapshot", |conn| {
                conn.execute(
                    "INSERT INTO approval_snapshot(id, action_id, taken_at, state) VALUES (?1, ?2, ?3, ?4)",
                    params![id, action, at, state],
                )
                .map(|n| ((), n as u64))
                .map_err(|e| e.to_string())
            })
            .map_err(|_| SnapshotFailed)?;
        Ok(SnapshotTaken { id, file: None, taken_at: self.now })
    }

    fn safeguard(&mut self, _row: &ActionRow) -> Result<(), SafeguardFailed> {
        Err(SafeguardFailed)
    }
}

// ---- the gate ----------------------------------------------------------------------------------------------------------------

/// The PIN's verifier as the gate reads it. It is set and removed only by the lock's own form, never through the gate.
pub(crate) struct Pin {
    state: GateState,
    verifier: Option<Zeroizing<String>>,
}

impl CredentialStore for Pin {
    fn status(&self) -> VerifierStatus {
        match self.state {
            GateState::Active => VerifierStatus::Present,
            GateState::RecoveryRequired => VerifierStatus::Unreadable,
            _ => VerifierStatus::Missing,
        }
    }
    fn enroll(&mut self, _value: &str) -> bool {
        false
    }
    fn verify(&self, value: &str) -> bool {
        self.verifier.as_ref().is_some_and(|v| crate::lock::matches(v, value))
    }
    fn remove(&mut self) {}
}

/// The gate's record: the state the PIN gives, and the wrong tries of the database.
pub(crate) struct Tries<'a> {
    broker: &'a Broker,
    state: GateState,
}

impl GateStore for Tries<'_> {
    fn load(&self) -> GateRecord {
        self.load_checked().unwrap_or_default()
    }

    fn load_checked(&self) -> Option<GateRecord> {
        let kept = self.broker.shell_read(DOMAIN, |conn| {
            conn.query_row("SELECT failures, last_failure_at FROM approval_gate WHERE id = 1", [], |r| {
                Ok((r.get::<_, u32>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .optional()
            .map_err(|e| e.to_string())
        });
        let (failures, last) = kept.ok()?.unwrap_or((0, None));
        Some(GateRecord {
            state: Some(self.state),
            enrollment_marker: (self.state != GateState::InitializationPending).then_some(0),
            failures,
            last_failure_at: last.and_then(|at| u64::try_from(at).ok()),
            ..GateRecord::default()
        })
    }

    fn save(&mut self, record: &GateRecord) {
        let last = record.last_failure_at.and_then(|at| i64::try_from(at).ok());
        let kept = self.broker.shell_write(DOMAIN, "approval-gate", "approval.tries", |conn| {
            conn.execute(
                "INSERT INTO approval_gate(id, failures, last_failure_at) VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET failures = excluded.failures, last_failure_at = excluded.last_failure_at",
                params![record.failures, last],
            )
            .map(|n| ((), n as u64))
            .map_err(|e| e.to_string())
        });
        if let Err(e) = kept {
            eprintln!("approvals: the count of wrong PINs was not kept: {e}");
        }
    }
}

/// The gate for one decision.
fn gate_with(broker: &Broker, state: GateState, verifier: Option<Zeroizing<String>>) -> Gate<Pin, Tries<'_>> {
    Gate::start(Pin { state, verifier }, Tries { broker, state })
}

/// Writes what the gate and the decision left, without any value (`spec/19` section 5.5).
fn keep_events(broker: &Broker, tried: &[SecurityEvent], decided: &[DecisionEvent]) {
    let row = |at: u64, actor: String, outcome: &'static str, action: Option<Id>, counter: Option<u32>, form: Option<&'static str>| {
        (i64::try_from(at).unwrap_or(i64::MAX), actor, outcome, action.and_then(|a| i64::try_from(a).ok()), counter, form)
    };
    let rows: Vec<_> = tried
        .iter()
        .map(|e| row(e.at, e.actor.as_text(), e.outcome.as_text(), e.action_id, e.counter, e.form))
        .chain(decided.iter().map(|e| row(e.at, e.actor.as_text(), "decided", Some(e.action_id), None, Some(e.form))))
        .collect();
    if rows.is_empty() {
        return;
    }
    let kept = broker.shell_write(DOMAIN, "approval-events", "approval.events", |conn| {
        for (at, actor, outcome, action, counter, form) in &rows {
            conn.execute(
                "INSERT INTO approval_event(at, actor, outcome, action_id, counter, form) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![at, actor, outcome, action, counter, form],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(((), rows.len() as u64))
    });
    if let Err(e) = kept {
        eprintln!("approvals: the decision's record was not kept: {e}");
    }
}

// ---- the decision ------------------------------------------------------------------------------------------------------------

/// Another text whenever anything the decision is bound to changes; it tells nothing of what that is.
fn version(row: &ActionRow) -> String {
    before_digest(&json!([row.id, row.tool, row.arguments, row.before_digest, row.context_id, row.manifest_version]))
}

/// The card the library checks the row against. The untrusted mark is read from the row by the library, never from here.
fn card_of(row: &ActionRow) -> Card {
    Card {
        action_id: row.id,
        operation: row.tool.clone(),
        title: String::new(),
        impact: "high".to_owned(),
        challenge: Challenge::Credential,
        changes: Vec::new(),
        notes: row.notes.clone(),
        proposed_by: row.proposed_by.clone(),
        target: None,
        status: row.status.clone(),
        labelled: row.untrusted.unwrap_or(true),
        labelled_by: Vec::new(),
        notice: None,
        tuple: AuthorizationTuple {
            action_id: row.id,
            operation: row.tool.clone(),
            arguments: row.arguments.clone(),
            before_digest: row.before_digest.clone().unwrap_or_default(),
            context_id: row.context_id,
            manifest_version: row.manifest_version,
        },
    }
}

fn act<St: Store>(
    desk: &mut Desk<'_, Pin, Tries<'_>, St>,
    broker: &Broker,
    ask: &Ask,
    audit: &mut Vec<DecisionEvent>,
) -> Result<(), DecisionError> {
    let (id, seen, credential) = match ask {
        Ask::Decline { id } => return desk.decline(*id, &Origin::Person),
        Ask::Confirm { id, version, credential } => (*id, version, credential),
    };
    let row = desk.records.store().try_actions()?.into_iter().find(|r| r.id == id).ok_or(DecisionError::ActionNotPending)?;
    // The person decided on what they had in front, before the PIN is even looked at (R-19.66).
    if version(&row) != *seen {
        return Err(DecisionError::ActionInvalid);
    }
    let presented = credential.as_ref().map_or(Presented::Press, |c| Presented::Credential(Credential::new(c)));
    let now = desk.now;
    let cleared = desk.confirm(id, &Origin::Person, presented, &card_of(&row), &mut Before { broker, now })?;
    desk.execute(cleared, &mut Runner { broker, expected: None }, audit).map(|_| ())
}

/// The panel's `Decision`. `ok` says only that the decision was taken: what became of the change is in the row.
fn answer<St: Store>(desk: &mut Desk<'_, Pin, Tries<'_>, St>, broker: &Broker, ask: &Ask) -> Value {
    let mut audit = Vec::new();
    let done = act(desk, broker, ask, &mut audit);
    keep_events(broker, desk.gate.events(), &audit);
    let Err(error) = done else { return json!({ "ok": true }) };
    let mut said = json!({ "ok": false, "code": error.code().unwrap_or("records.write_failed") });
    if matches!(error, DecisionError::Gate(Refusal::Wrong | Refusal::Throttled { .. })) {
        said["attemptsLeft"] = json!(FREE_TRIES.saturating_sub(desk.gate.failures()));
        let wait = desk.gate.retry_after(u64::try_from(desk.now.0).unwrap_or(0));
        if wait > 0 {
            said["retryAfterS"] = json!(wait);
        }
    }
    said
}

/// Decides a card, on the engine's thread.
pub(crate) fn decide(app: &AppHandle, engine: &mut Engine<Journaled>, registry: &Registry, ask: &Ask) -> Value {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return json!({ "ok": false, "code": "records.read_failed" }) };
    let (state, verifier) = crate::lock::approval_pin(app);
    let mut gate = gate_with(&broker, state, verifier);
    let mut refusals = Vec::new();
    let mut desk = engine.desk(&mut gate, registry, MANIFEST, Time(Utc::now().timestamp()), &mut refusals);
    let said = answer(&mut desk, &broker, ask);
    let _ = app.emit_to(PANEL, CHANGED, ());
    said
}

// ---- the panel's commands ----------------------------------------------------------------------------------------------------

/// One card as the panel's side turns it into words (`src/approvals.ts`). `blocked` says why it cannot be approved now.
fn view(row: &ActionRow, gate: GateState) -> Value {
    let time = |t: Time| chrono::DateTime::from_timestamp(t.0, 0).map(|d| d.to_rfc3339());
    let line = row.changes.first();
    let blocked = match gate {
        _ if row.status != ActionStatus::Proposed => None,
        GateState::Active => None,
        GateState::RecoveryRequired => Some("unreadable"),
        _ => Some("no_pin"),
    };
    json!({
        "id": row.id.to_string(),
        "version": version(row),
        "change": row.arguments["change"],
        "target": line.map(|c| c.item.clone()),
        "from": line.map(|c| c.from.clone()),
        "to": line.map(|c| c.to.clone()),
        "status": row.status,
        "blocked": blocked,
        "decidedAt": row.decided_at.and_then(time),
        "code": row.error_code,
        "untrusted": row.untrusted.unwrap_or(true),
    })
}

fn from_panel(webview: &Webview) -> Result<(), String> {
    if webview.label() == PANEL {
        Ok(())
    } else {
        Err("Approvals are decided only in Lumi's panel.".to_owned())
    }
}

/// The cards of the open conversation, oldest first.
#[tauri::command]
pub(crate) async fn approvals_list(webview: Webview, app: AppHandle) -> Result<Vec<Value>, String> {
    from_panel(&webview)?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(c) = app.try_state::<Conversations>() else { return Vec::new() };
        let Some(session) = c.current.get() else { return Vec::new() };
        let mut rows: Vec<ActionRow> = c.store.actions();
        rows.retain(|r| r.session_id == session && r.tool == SCHEDULE_CHANGE && !r.is_reduced());
        rows.sort_by_key(|r| r.id);
        let waiting = rows.iter().any(|r| r.status == ActionStatus::Proposed);
        let gate = if waiting { crate::lock::gate_state(&app) } else { GateState::Active };
        rows.iter().map(|r| view(r, gate)).collect()
    })
    .await
    .map_err(|e| e.to_string())
}

async fn ask_engine(app: AppHandle, ask: Ask) -> Result<Value, String> {
    let unavailable = || "the engine is unavailable".to_owned();
    let (reply, answer) = mpsc::channel();
    let link = app.try_state::<crate::Link>().ok_or_else(unavailable)?;
    link.0
        .lock()
        .map_err(|_| unavailable())?
        .send(crate::engine::Job { work: crate::engine::Work::Decide(ask), reply })
        .map_err(|_| unavailable())?;
    let said = tauri::async_runtime::spawn_blocking(move || answer.recv()).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    // An engine that could not start answers every job as a failed turn.
    Ok(if said["ok"].is_boolean() { said } else { json!({ "ok": false, "code": said["code"] }) })
}

/// Approves a card. The PIN goes to the gate and nowhere else.
#[tauri::command]
pub(crate) async fn approvals_decide(
    webview: Webview,
    app: AppHandle,
    id: String,
    version: String,
    credential: Option<String>,
) -> Result<Value, String> {
    let credential = credential.map(Zeroizing::new);
    from_panel(&webview)?;
    let id = id.parse().map_err(|_| "not a card's id".to_owned())?;
    ask_engine(app, Ask::Confirm { id, version, credential }).await
}

/// "Not now": no PIN.
#[tauri::command]
pub(crate) async fn approvals_decline(webview: Webview, app: AppHandle, id: String) -> Result<Value, String> {
    from_panel(&webview)?;
    let id = id.parse().map_err(|_| "not a card's id".to_owned())?;
    ask_engine(app, Ask::Decline { id }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};
    use lumi::records::{Effect, MemoryStore, NewAction, PersonInput, Records, Target};
    use lumi::tools::{Catalogue, HostData, RefusalEvent};

    const PIN: &str = "135790";
    const NOW: i64 = 1_798_000_000;

    /// The parts a decision reads, over a database of its own whose schedule holds the jobs of a new installation.
    struct Rig {
        broker: Arc<Broker>,
        records: Records<MemoryStore>,
        catalogue: Catalogue,
        registry: Registry,
        data: HostData,
        refusals: Vec<RefusalEvent>,
        session: Id,
        now: i64,
        _folder: TestFolder,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let folder = TestFolder::new(name);
            let broker = Arc::new(broker_in(folder.0.clone()));
            let mut catalogue = Catalogue::new();
            let given = broker.clone();
            catalogue.add(entry_with(move || Some(given.clone()))).unwrap();
            let mut registry = Registry::new("browser-host", "Casement", "0.1.0", &["en", "pt-BR"]);
            declare(&mut registry);
            let mut records = Records::start(MemoryStore::new(), Time(NOW)).unwrap();
            records.open_context(1);
            let input = PersonInput { text: "x".into(), route: Some("/".into()), focus: None, untrusted: Some(false) };
            let session =
                records.append_person_message(Target::New { context_id: 1 }, input, "platform", "r", Time(NOW)).unwrap().session_id;
            let (data, refusals) = (HostData::new(), Vec::new());
            Self { broker, records, catalogue, registry, data, refusals, session, now: NOW, _folder: folder }
        }

        /// Proposes a change, as the dispatch writes one, and gives its row.
        fn propose(&mut self, arguments: Value) -> ActionRow {
            let broker = self.broker.clone();
            let tool = ScheduleChange(Box::new(move || Some(broker.clone())));
            let p = tool.prepare(&self.data.scope(1, lumi::records::visibility::Reader::Model), &arguments).unwrap();
            let action = NewAction {
                session_id: self.session,
                question_message_id: None,
                tool: SCHEDULE_CHANGE.into(),
                effect: Effect::Data,
                arguments: p.arguments,
                changes: p.changes,
                notes: p.notes,
                before_digest: before_digest(&p.current),
                proposed_by: "person".into(),
                manifest_version: MANIFEST,
                untrusted: false,
            };
            let id = self.records.propose_action(action, Time(self.now)).unwrap();
            self.row(id)
        }

        fn row(&self, id: Id) -> ActionRow {
            self.records.store().actions().into_iter().find(|r| r.id == id).unwrap()
        }

        fn ask(&mut self, ask: Ask) -> Value {
            let verifier = crate::lock::verifier(PIN, &[7; 16]).map(Zeroizing::new);
            let mut gate = gate_with(&self.broker, GateState::Active, verifier);
            let mut desk = Desk {
                gate: &mut gate,
                records: &mut self.records,
                catalogue: &self.catalogue,
                registry: &self.registry,
                data: &self.data,
                manifest_version: MANIFEST,
                now: Time(self.now),
                refusals: &mut self.refusals,
            };
            answer(&mut desk, &self.broker, &ask)
        }

        fn confirm(&mut self, row: &ActionRow, pin: Option<&str>) -> Value {
            self.ask(Ask::Confirm { id: row.id, version: version(row), credential: pin.map(|p| Zeroizing::new(p.to_owned())) })
        }

        fn mail_job(&self) -> Option<Plan> {
            standing(&self.broker, "gmail", "new-mail").unwrap().map(|(_, plan)| plan)
        }

        fn count(&self, table: &str) -> i64 {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            self.broker.shell_read(DOMAIN, |c| c.query_row(&sql, [], |r| r.get(0)).map_err(|e| e.to_string())).unwrap()
        }
    }

    fn hourly() -> Value {
        json!({ "change": "every", "application": "@Gmail", "command": "new-mail", "minutes": 60 })
    }

    fn plan(minutes: i64) -> Option<Plan> {
        Some(Plan { every_minutes: Some(minutes), at_start: false, on: true })
    }

    #[test]
    fn a_proposal_changes_nothing_and_the_right_pin_applies_it_once() {
        let mut rig = Rig::new("approve");
        let row = rig.propose(hourly());
        assert_eq!(rig.mail_job(), plan(15), "a card only waits");
        assert_eq!(rig.confirm(&row, Some(PIN)), json!({ "ok": true }));
        assert_eq!(rig.mail_job(), plan(60));
        let done = rig.row(row.id);
        assert_eq!((done.status, done.verified), (ActionStatus::Applied, Some(true)));
        assert_eq!((rig.count("approval_snapshot"), rig.count("approval_event") > 0), (1, true));
        assert_eq!(rig.confirm(&row, Some(PIN))["code"], "gate.action_not_pending", "one card, one change");
    }

    #[test]
    fn a_wrong_pin_changes_nothing_is_counted_across_a_restart_and_the_sixth_try_waits() {
        let mut rig = Rig::new("wrong");
        let row = rig.propose(hourly());
        for left in (0..FREE_TRIES).rev() {
            let said = rig.confirm(&row, Some("000000"));
            assert_eq!((said["code"].as_str(), said["attemptsLeft"].as_u64()), (Some("gate.wrong"), Some(u64::from(left))));
        }
        // Each try builds its gate again, as a restart does: the count is the database's.
        let said = rig.confirm(&row, Some(PIN));
        assert_eq!(said["code"], "gate.throttled");
        let wait = said["retryAfterS"].as_i64().unwrap();
        assert!(wait > 0);
        assert_eq!((rig.mail_job(), rig.row(row.id).status), (plan(15), ActionStatus::Proposed));
        rig.now += wait;
        assert_eq!(rig.confirm(&row, Some(PIN)), json!({ "ok": true }));
        assert_eq!(rig.mail_job(), plan(60));
    }

    #[test]
    fn a_press_without_the_pin_and_a_card_that_is_not_the_one_seen_are_refused() {
        let mut rig = Rig::new("press");
        let row = rig.propose(hourly());
        assert_eq!(rig.confirm(&row, None)["code"], "gate.required");
        let ask = Ask::Confirm { id: row.id, version: "another".into(), credential: Some(Zeroizing::new(PIN.to_owned())) };
        assert_eq!(rig.ask(ask)["code"], "gate.action_invalid");
        assert_eq!((rig.mail_job(), rig.row(row.id).status), (plan(15), ActionStatus::Proposed));
    }

    #[test]
    fn a_card_older_than_the_schedule_it_was_drawn_from_is_refused() {
        let mut rig = Rig::new("stale");
        let row = rig.propose(hourly());
        let by_hand = Request::Every { minutes: 30, application: "gmail".into(), command: "new-mail".into() };
        schedule::apply(&rig.broker, &by_hand, Utc::now(), chrono::FixedOffset::east_opt(0).unwrap()).unwrap();
        assert_eq!(rig.confirm(&row, Some(PIN))["code"], "gate.action_stale");
        assert_eq!((rig.mail_job(), rig.row(row.id).status), (plan(30), ActionStatus::Refused));
    }

    #[test]
    fn a_declined_card_needs_no_pin_and_leaves_the_schedule_as_it_was() {
        let mut rig = Rig::new("decline");
        let row = rig.propose(json!({ "change": "remove", "application": "gmail", "command": "new-mail" }));
        assert_eq!(rig.ask(Ask::Decline { id: row.id }), json!({ "ok": true }));
        assert_eq!(rig.mail_job(), plan(15));
        assert_eq!(rig.confirm(&row, Some(PIN))["code"], "gate.action_not_pending");
    }

    #[test]
    fn only_the_jobs_that_may_run_unattended_can_be_proposed() {
        let rig = Rig::new("allowed");
        let refused = |raw: Value| resolve(&rig.broker, &raw).err().unwrap();
        assert!(refused(json!({ "change": "every", "application": "gmail", "command": "archive", "minutes": 60 }))
            .contains("cannot be scheduled"));
        assert!(refused(json!({ "change": "every", "application": "gmail", "command": "new-mail", "minutes": 14 })).contains("15"));
        assert!(refused(json!({ "change": "run", "application": "gmail", "command": "new-mail" })).starts_with("change is"));
    }

    #[test]
    fn a_waiting_card_says_when_no_pin_can_approve_it() {
        let mut rig = Rig::new("view");
        let row = rig.propose(hourly());
        assert_eq!(view(&row, GateState::InitializationPending)["blocked"], "no_pin");
        assert_eq!(view(&row, GateState::RecoveryRequired)["blocked"], "unreadable");
        assert_eq!(view(&row, GateState::Active)["blocked"], Value::Null);
        assert_eq!(view(&row, GateState::Active)["to"]["every_minutes"], 60);
    }
}
