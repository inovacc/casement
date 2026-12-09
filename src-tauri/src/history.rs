//! The audit history (slice A1 of `docs/designs/agenda-agent-and-audit.md`): every step Lumi makes is stored on disk before it starts,
//! and a step that cannot be stored is not started (Lumi `spec/22` R-22.58, L30). The file is `history\history.sqlite` under the
//! application's local data folder, a file of its own so no other store's write delays a step.
//!
//! Three tables. `episode` and `step` have the shapes of `spec/22` sections 6.2 and 6.1. `step_host` is the host's own record beside the
//! step, keyed by the step's id: who acted, when the step ended, the kind of object and the counts of a reading list (section 6.5). The
//! actor and the end time are kept beside the step and not in it: the specification's text that would put them in the step (H-188,
//! R-22.64, R-22.65) is PROPOSED.
//!
//! The mechanism is ported from the earlier application (`crates/lumi/src/episodes.rs`: one transaction before the act, one write at the end, counts
//! only; `src-tauri/src/host_steps.rs`: a begin that fails closed). Not ported: its journal, its per-person retarget, and its
//! `reconcile`, which wrote the restart time as the end of an interrupted step. Here a step left `running` by a dead process keeps an
//! empty end and its episode becomes `interrupted` (R-22.24: nothing is inferred).
//!
//! What is never stored: an argument, a result, a prompt, page text, an address or a title. A row holds ids, times, the tool's id, the
//! tool's label from the host's table, a kind, a status, a code and counts.

use chrono::{DateTime, Duration as Days, Local, SecondsFormat, Utc};
use lumi::host::presence::{Ending, ReadingList, StepHandle, StepRecorder, StepStart, StepUnrecorded};
use lumi::host::progress::StepStatus;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tauri::{AppHandle, Manager, State};

/// The code a turn answers with when its step cannot be recorded (`spec/22` section 8).
pub const STEP_UNRECORDED: &str = "presence.step_unrecorded";

/// How long a write waits for the file before the step counts as not recorded.
const BUSY: std::time::Duration = std::time::Duration::from_millis(250);

/// Days an episode is kept (category `episode`; the earlier application's declared value).
pub const RETENTION_DAYS: i64 = 30;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS episode (
    id         TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    origin     TEXT NOT NULL,
    title_key  TEXT NOT NULL,
    state      TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at   TEXT,
    outcome    TEXT,
    code       TEXT,
    session    INTEGER,
    day        TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS step (
    id          TEXT PRIMARY KEY,
    episode     TEXT NOT NULL REFERENCES episode(id),
    seq         INTEGER NOT NULL,
    at          TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    direction   TEXT NOT NULL,
    kind        TEXT NOT NULL,
    label       TEXT NOT NULL,
    status      TEXT NOT NULL,
    bytes       INTEGER,
    code        TEXT,
    basis       TEXT NOT NULL,
    fold_count  INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS step_host (
    step_id            TEXT PRIMARY KEY REFERENCES step(id),
    actor_kind         TEXT NOT NULL,
    actor_id           TEXT NOT NULL,
    actor_name         TEXT NOT NULL,
    agent_role_id      TEXT,
    agent_role_version INTEGER,
    ended_at           TEXT,
    parent_step        TEXT,
    object_kind        TEXT,
    label_text         TEXT NOT NULL,
    counts             TEXT
);
CREATE TABLE IF NOT EXISTS next_id (
    name TEXT PRIMARY KEY,
    next INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS step_by_episode ON step(episode, seq);
CREATE INDEX IF NOT EXISTS episode_by_day ON episode(day, started_at);
";

/// A time as it is stored: UTC, RFC 3339, milliseconds.
pub fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn local_day(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%Y-%m-%d").to_string()
}

fn text(e: &rusqlite::Error) -> String {
    e.to_string()
}

/// Who acted, as the host's record held it when the step was recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub kind: String,
    pub id: String,
    pub name: String,
}

impl Actor {
    /// Lumi itself: the actor of every tool call of a turn in this slice.
    pub fn lumi() -> Self {
        Self { kind: "lumi".into(), id: "lumi".into(), name: "Lumi".into() }
    }
}

/// What `begin` stores for one step. It has no member for an argument or a result.
pub struct NewStep<'a> {
    pub episode: &'a str,
    /// The tool's id: the label KEY of the host's table.
    pub label_key: &'a str,
    /// The label as the host's table rendered it at that moment.
    pub label_text: &'a str,
    pub actor: &'a Actor,
    pub object_kind: Option<&'a str>,
}

/// The store.
pub struct History {
    conn: Mutex<Connection>,
}

impl History {
    /// Opens (or makes) the file, marks what a dead process left running as interrupted, and prunes what is older than the retention.
    ///
    /// # Errors
    /// Why the file cannot be opened or its tables cannot be made.
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_at(path, Utc::now())
    }

    /// [`History::open`] at a given time (tests).
    pub fn open_at(path: &Path, now: DateTime<Utc>) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(path).map_err(|e| text(&e))?;
        conn.busy_timeout(BUSY).map_err(|e| text(&e))?;
        // Recorded before the operation starts: the write is on disk when `begin` returns.
        conn.execute_batch("PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;").map_err(|e| text(&e))?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).map_err(|e| text(&e))?;
        conn.execute_batch(SCHEMA).map_err(|e| text(&e))?;
        let history = Self { conn: Mutex::new(conn) };
        history.mark_interrupted()?;
        history.prune(now)?;
        Ok(history)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A start: an episode with no end whose process is gone becomes `interrupted`. Its running steps are left as they are: no end time
    /// and no status is written for them (R-22.24).
    fn mark_interrupted(&self) -> Result<(), String> {
        self.lock()
            .execute("UPDATE episode SET state = 'interrupted' WHERE ended_at IS NULL AND state <> 'interrupted'", [])
            .map(|_| ())
            .map_err(|e| text(&e))
    }

    /// Removes the episodes that started more than [`RETENTION_DAYS`] before `now`, with their steps.
    fn prune(&self, now: DateTime<Utc>) -> Result<(), String> {
        let limit = stamp(now - Days::days(RETENTION_DAYS));
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| text(&e))?;
        tx.execute(
            "DELETE FROM step_host WHERE step_id IN (SELECT s.id FROM step s JOIN episode e ON e.id = s.episode WHERE e.started_at < ?1)",
            params![limit],
        )
        .map_err(|e| text(&e))?;
        tx.execute("DELETE FROM step WHERE episode IN (SELECT id FROM episode WHERE started_at < ?1)", params![limit])
            .map_err(|e| text(&e))?;
        tx.execute("DELETE FROM episode WHERE started_at < ?1", params![limit]).map_err(|e| text(&e))?;
        tx.commit().map_err(|e| text(&e))
    }

    /// The next id of a kind (`ep`, `st`), kept in the file so an id is never used twice, a restart included.
    fn mint(tx: &rusqlite::Transaction<'_>, name: &str) -> Result<String, rusqlite::Error> {
        tx.execute("INSERT INTO next_id (name, next) VALUES (?1, 1) ON CONFLICT(name) DO NOTHING", params![name])?;
        let n: i64 = tx.query_row("SELECT next FROM next_id WHERE name = ?1", params![name], |r| r.get(0))?;
        tx.execute("UPDATE next_id SET next = ?2 WHERE name = ?1", params![name, n + 1])?;
        Ok(format!("{name}-{n}"))
    }

    /// Opens an episode, `shown`, and returns its id.
    ///
    /// # Errors
    /// Why it was not recorded; nothing of the episode may then start.
    pub fn open_episode(&self, kind: &str, origin: &str, title_key: &str, now: DateTime<Utc>) -> Result<String, String> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| text(&e))?;
        let id = Self::mint(&tx, "ep").map_err(|e| text(&e))?;
        tx.execute(
            "INSERT INTO episode (id, kind, origin, title_key, state, started_at, day) VALUES (?1, ?2, ?3, ?4, 'shown', ?5, ?6)",
            params![id, kind, origin, title_key, stamp(now), local_day(now)],
        )
        .map_err(|e| text(&e))?;
        tx.commit().map_err(|e| text(&e))?;
        Ok(id)
    }

    /// Ends an episode: `outcome` is `done`, `failed`, `stopped` or `cancelled`; `code` is the code of a failed end.
    ///
    /// # Errors
    /// Why the end was not recorded.
    pub fn close_episode(
        &self,
        id: &str,
        outcome: &str,
        code: Option<&str>,
        session: Option<u64>,
        now: DateTime<Utc>,
    ) -> Result<(), String> {
        self.lock()
            .execute(
                "UPDATE episode SET state = 'ended', ended_at = ?2, outcome = ?3, code = ?4, session = ?5 WHERE id = ?1 AND ended_at IS NULL",
                params![id, stamp(now), outcome, code, session.map(|s| s as i64)],
            )
            .map(|_| ())
            .map_err(|e| text(&e))
    }

    /// The first write of a step: `running`, with its host record, in one transaction, before the operation starts.
    ///
    /// # Errors
    /// Why the step was not recorded; the operation must then not start.
    pub fn begin_step(&self, step: &NewStep<'_>, now: DateTime<Utc>) -> Result<String, String> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| text(&e))?;
        let id = Self::mint(&tx, "st").map_err(|e| text(&e))?;
        let seq: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM step WHERE episode = ?1", params![step.episode], |r| r.get(0))
            .map_err(|e| text(&e))?;
        let at = stamp(now);
        tx.execute(
            "INSERT INTO step (id, episode, seq, at, recorded_at, direction, kind, label, status, basis) VALUES (?1, ?2, ?3, ?4, ?4, 'local', 'tool', ?5, 'running', 'event')",
            params![id, step.episode, seq, at, step.label_key],
        )
        .map_err(|e| text(&e))?;
        tx.execute(
            "INSERT INTO step_host (step_id, actor_kind, actor_id, actor_name, object_kind, label_text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, step.actor.kind, step.actor.id, step.actor.name, step.object_kind, step.label_text],
        )
        .map_err(|e| text(&e))?;
        tx.commit().map_err(|e| text(&e))?;
        Ok(id)
    }

    /// The second and last write of a step: its status, its code, its end time and, for a read of the person's data, the counts. A step
    /// that already ended is not written again.
    ///
    /// # Errors
    /// Why the end was not recorded; the step then stays `running` with no end.
    pub fn end_step(&self, id: &str, status: &str, code: Option<&str>, counts: Option<&Value>, now: DateTime<Utc>) -> Result<(), String> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| text(&e))?;
        let changed = tx
            .execute("UPDATE step SET status = ?2, code = ?3 WHERE id = ?1 AND status = 'running'", params![id, status, code])
            .map_err(|e| text(&e))?;
        if changed == 1 {
            tx.execute(
                "UPDATE step_host SET ended_at = ?2, counts = ?3 WHERE step_id = ?1 AND ended_at IS NULL",
                params![id, stamp(now), counts.map(Value::to_string)],
            )
            .map_err(|e| text(&e))?;
        }
        tx.commit().map_err(|e| text(&e))
    }

    /// The local days that hold an episode, newest first.
    fn days(conn: &Connection) -> Vec<String> {
        let Ok(mut stmt) = conn.prepare("SELECT DISTINCT day FROM episode ORDER BY day DESC") else { return Vec::new() };
        stmt.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    /// The episodes of one local day, newest first, each with its steps in order. Reading it writes nothing.
    ///
    /// # Errors
    /// Why the file could not be read.
    pub fn list(&self, day: &str) -> Result<Value, String> {
        let conn = self.lock();
        let mut episodes = Vec::new();
        let mut stmt = conn
            .prepare("SELECT id, kind, origin, title_key, state, started_at, ended_at, outcome, code FROM episode WHERE day = ?1 ORDER BY started_at DESC, id DESC")
            .map_err(|e| text(&e))?;
        let rows = stmt
            .query_map(params![day], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                ))
            })
            .map_err(|e| text(&e))?;
        for row in rows {
            let (id, kind, origin, title_key, state, started_at, ended_at, outcome, code) = row.map_err(|e| text(&e))?;
            let interrupted = state == "interrupted";
            let mut steps = Vec::new();
            let mut st = conn
                .prepare(
                    "SELECT s.id, s.seq, s.at, s.kind, s.label, s.status, s.bytes, s.code, h.actor_kind, h.actor_id, h.actor_name, h.ended_at, h.object_kind, h.label_text, h.counts \
                     FROM step s JOIN step_host h ON h.step_id = s.id WHERE s.episode = ?1 ORDER BY s.seq",
                )
                .map_err(|e| text(&e))?;
            let found = st
                .query_map(params![id], |r| {
                    let status: String = r.get(5)?;
                    let counts: Option<String> = r.get(14)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "seq": r.get::<_, i64>(1)?,
                        "at": r.get::<_, String>(2)?,
                        "kind": r.get::<_, String>(3)?,
                        "label_key": r.get::<_, String>(4)?,
                        "interrupted": interrupted && status == "running",
                        "status": status,
                        "bytes": r.get::<_, Option<i64>>(6)?,
                        "code": r.get::<_, Option<String>>(7)?,
                        "actor": {"kind": r.get::<_, String>(8)?, "id": r.get::<_, String>(9)?, "name": r.get::<_, String>(10)?},
                        "ended_at": r.get::<_, Option<String>>(11)?,
                        "object_kind": r.get::<_, Option<String>>(12)?,
                        "label": r.get::<_, String>(13)?,
                        "counts": counts.and_then(|c| serde_json::from_str::<Value>(&c).ok()),
                    }))
                })
                .map_err(|e| text(&e))?;
            for step in found {
                steps.push(step.map_err(|e| text(&e))?);
            }
            episodes.push(json!({
                "id": id, "kind": kind, "origin": origin, "title_key": title_key, "state": state, "started_at": started_at,
                "ended_at": ended_at, "outcome": outcome, "code": code, "steps": steps,
            }));
        }
        Ok(json!({"day": day, "days": Self::days(&conn), "episodes": episodes}))
    }
}

/// The step seam of the library over the store, for the steps of one episode (R-22.56, R-22.58).
pub struct Recorder {
    history: Arc<History>,
    episode: String,
    actor: Actor,
    /// The kind of object each tool acts on, from the registry's declared kinds.
    objects: BTreeMap<String, String>,
    /// Where the id of the step that is running is shown to the tool that runs under it (slice P4): a tool routed to
    /// a domain's runtime sends it as the request's correlation id.
    running: Option<Running>,
    /// Where a tool that ran a pack's script leaves the `script` member of its step's counts (slice P5b-1).
    script: Option<Scripted>,
}

/// The id of the step a tool is running under, between its begin and its end; `None` outside a step.
pub type Running = Arc<Mutex<Option<String>>>;

/// The `script` member of the running step's counts (`pack_host::Facts::member`): which script of which pack ran,
/// and the shell's counts of it. A tool's read function fills it before it returns; the recorder takes it when it
/// ends that step. Calls are serial, so one cell is enough. It never holds anything of a page.
pub type Scripted = Arc<Mutex<Option<Value>>>;

/// Leaves for the step that is running what its tool counted beside the reading list: the `script` member and the
/// `removed` member (what was taken out of the result's outside text, a count per kind and never the text; the Lumi
/// specification, R-02.93). With neither, it clears what an earlier call left.
pub fn left(slot: &Scripted, script: Option<Value>, removed: Option<Value>) {
    let members: serde_json::Map<String, Value> =
        [("script", script), ("removed", removed)].into_iter().filter_map(|(name, member)| Some((name.to_owned(), member?))).collect();
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = (!members.is_empty()).then_some(Value::Object(members));
}

/// A step's counts with the members a tool left merged in. A failed step has no counts of its own and keeps the
/// members alone.
pub fn with_members(counts: Option<Value>, members: Option<Value>) -> Option<Value> {
    let Some(Value::Object(members)) = members else { return counts };
    let mut counts = match counts {
        Some(Value::Object(own)) => own,
        _ => serde_json::Map::new(),
    };
    counts.extend(members);
    Some(Value::Object(counts))
}

/// A step's counts with the `script` member merged in, when a script ran under the step. A failed step has no
/// counts of its own and keeps the member alone.
pub fn with_script(counts: Option<Value>, script: Option<Value>) -> Option<Value> {
    let Some(script) = script else { return counts };
    let mut counts = match counts {
        Some(Value::Object(members)) => members,
        _ => serde_json::Map::new(),
    };
    counts.insert("script".to_owned(), script);
    Some(Value::Object(counts))
}

/// The id in `running` now.
pub fn running_step(running: &Running) -> Option<String> {
    running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

impl Recorder {
    pub fn new(history: Arc<History>, episode: String, objects: BTreeMap<String, String>) -> Self {
        Self { history, episode, actor: Actor::lumi(), objects, running: None, script: None }
    }

    /// The same recorder, merging into a step's counts what a tool left in `slot` while it ran under that step.
    #[must_use]
    pub fn scripted(mut self, slot: Scripted) -> Self {
        self.script = Some(slot);
        self
    }

    /// The same recorder, showing the running step's id in `running`.
    #[must_use]
    pub fn showing(mut self, running: Running) -> Self {
        self.running = Some(running);
        self
    }

    fn show(&self, id: Option<&str>) {
        if let Some(running) = &self.running {
            *running.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = id.map(str::to_owned);
        }
    }
}

impl StepRecorder for Recorder {
    fn begin(&mut self, start: &StepStart<'_>) -> Result<StepHandle, StepUnrecorded> {
        let step = NewStep {
            episode: &self.episode,
            label_key: start.tool,
            label_text: start.label,
            actor: &self.actor,
            object_kind: self.objects.get(start.tool).map(String::as_str),
        };
        let begun = self.history.begin_step(&step, Utc::now());
        // A step that was not written shows no id: the tool under it finds none and asks nothing.
        self.show(begun.as_deref().ok());
        begun.map(|id| StepHandle::new(&id)).map_err(|_| StepUnrecorded)
    }

    fn end(&mut self, step: StepHandle, ending: &Ending, reading: Option<ReadingList>) {
        self.show(None);
        let status = match ending.status() {
            StepStatus::Ok => "ok",
            StepStatus::Failed => "failed",
            StepStatus::Running => "running",
        };
        // Of a reading list the record keeps the counts and nothing else (R-22.55).
        let counts = reading.map(|list| {
            let c = list.counts();
            json!({"found": c.found, "read": c.read, "outcomes": c.outcomes})
        });
        // What a script tool left for this step is taken, so the next step cannot inherit it.
        let members = self.script.as_ref().and_then(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).take());
        let counts = with_members(counts, members);
        // A failed write leaves the step `running` with no end; the call has already run and cannot be undone.
        let _ = self.history.end_step(step.id(), status, ending.code(), counts.as_ref(), Utc::now());
    }
}

/// The store as the application holds it: opened once at start, or the reason it could not be.
pub struct Shared(pub Result<Arc<History>, String>);

/// Where the file is.
pub fn path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("history").join("history.sqlite"))
}

/// Opens the store at start. A failure is kept: every turn then answers [`STEP_UNRECORDED`] and nothing runs.
pub fn start(app: &AppHandle) -> Shared {
    Shared(path(app).and_then(|p| History::open(&p)).map(Arc::new))
}

/// `/history [YYYY-MM-DD]`: the stored episodes of one local day (today when none is named) with their steps. Reading it records no step.
#[tauri::command]
pub fn history_list(day: Option<String>, shared: State<'_, Shared>) -> Result<Value, String> {
    let history = shared.0.as_ref().map_err(|e| format!("{STEP_UNRECORDED}: {e}"))?;
    let day = match day.map(|d| d.trim().to_owned()).filter(|d| !d.is_empty()) {
        Some(d) => {
            chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| "Usage: /history [YYYY-MM-DD]".to_owned())?;
            d
        }
        None => local_day(Utc::now()),
    };
    history.list(&day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumi::host::presence::{EntryKind, ReadItem, ReadingDeclaration, ReadingResult};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A folder of its own under the temporary folder, removed when it drops (the vault's `testdir` is private to that module).
    struct TempDir(PathBuf);

    impl TempDir {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tempdir() -> std::io::Result<TempDir> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "casement-history-test-{}-{}-{nanos}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(TempDir(dir))
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn step<'a>(episode: &'a str, actor: &'a Actor) -> NewStep<'a> {
        NewStep { episode, label_key: "page_read", label_text: "Reading the open page", actor, object_kind: Some("page") }
    }

    fn row(h: &History, sql: &str) -> Vec<Option<String>> {
        let conn = h.lock();
        let mut stmt = conn.prepare(sql).unwrap();
        let n = stmt.column_count();
        let mut out = Vec::new();
        let mut rows = stmt.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..n {
                let v: rusqlite::types::Value = r.get(i).unwrap();
                out.push(match v {
                    rusqlite::types::Value::Null => None,
                    rusqlite::types::Value::Integer(i) => Some(i.to_string()),
                    rusqlite::types::Value::Real(f) => Some(f.to_string()),
                    rusqlite::types::Value::Text(t) => Some(t),
                    rusqlite::types::Value::Blob(b) => Some(String::from_utf8_lossy(&b).into_owned()),
                });
            }
        }
        out
    }

    #[test]
    fn a_step_begun_and_ended_is_one_row_with_its_end() {
        let dir = tempdir().unwrap();
        let h = History::open(&dir.path().join("h.sqlite")).unwrap();
        let ep = h.open_episode("turn", "person", "turn", at("2026-11-21T14:02:03.000Z")).unwrap();
        let actor = Actor::lumi();
        let id = h.begin_step(&step(&ep, &actor), at("2026-11-21T14:02:11.120Z")).unwrap();
        assert_eq!(row(&h, "SELECT status FROM step"), vec![Some("running".into())]);
        assert_eq!(row(&h, "SELECT ended_at FROM step_host"), vec![None]);
        h.end_step(&id, "ok", None, None, at("2026-11-21T14:02:11.480Z")).unwrap();
        let got = row(&h, "SELECT s.status, s.at, h.ended_at, h.actor_kind, h.actor_name, h.object_kind, s.label FROM step s JOIN step_host h ON h.step_id = s.id");
        assert_eq!(got.len(), 7, "one row");
        assert_eq!(got[0].as_deref(), Some("ok"));
        assert_eq!(got[1].as_deref(), Some("2026-11-21T14:02:11.120Z"));
        assert_eq!(got[2].as_deref(), Some("2026-11-21T14:02:11.480Z"));
        assert!(got[1] <= got[2], "the step does not end before it starts");
        assert_eq!(got[3].as_deref(), Some("lumi"));
        assert_eq!(got[4].as_deref(), Some("Lumi"));
        assert_eq!(got[5].as_deref(), Some("page"));
        assert_eq!(got[6].as_deref(), Some("page_read"), "the label column holds the key");
    }

    #[test]
    fn a_begin_that_cannot_be_written_is_unrecorded() {
        let dir = tempdir().unwrap();
        let h = Arc::new(History::open(&dir.path().join("h.sqlite")).unwrap());
        let ep = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
        // The file can no longer take a step: its table is gone.
        h.lock().execute_batch("DROP TABLE step_host; DROP TABLE step;").unwrap();
        let mut recorder = Recorder::new(h.clone(), ep, BTreeMap::new());
        let start = StepStart { tool: "page_read", label: "Reading the open page", kind: EntryKind::Read };
        assert_eq!(recorder.begin(&start), Err(StepUnrecorded));
    }

    #[test]
    fn a_store_whose_file_cannot_be_opened_does_not_open() {
        let dir = tempdir().unwrap();
        // A folder stands where the file should be.
        let blocked = dir.path().join("h.sqlite");
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(History::open(&blocked).is_err());
    }

    #[test]
    fn a_step_left_running_keeps_no_end_and_its_episode_is_interrupted() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("h.sqlite");
        let (ep, day);
        {
            let h = History::open(&file).unwrap();
            let now = Utc::now();
            day = local_day(now);
            ep = h.open_episode("turn", "person", "turn", now).unwrap();
            h.begin_step(&step(&ep, &Actor::lumi()), now).unwrap();
            // The process dies here: no end is written.
        }
        let h = History::open(&file).unwrap();
        assert_eq!(row(&h, "SELECT status FROM step"), vec![Some("running".into())], "no status is invented");
        assert_eq!(row(&h, "SELECT ended_at FROM step_host"), vec![None], "no end time is invented");
        assert_eq!(row(&h, "SELECT state, ended_at FROM episode"), vec![Some("interrupted".into()), None]);
        let listed = h.list(&day).unwrap();
        let first = &listed["episodes"][0];
        assert_eq!(first["id"], json!(ep));
        assert_eq!(first["state"], json!("interrupted"));
        assert_eq!(first["steps"][0]["interrupted"], json!(true));
        assert_eq!(first["steps"][0]["ended_at"], Value::Null);
    }

    #[test]
    fn ids_and_seq_go_on_after_a_reopen() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("h.sqlite");
        let actor = Actor::lumi();
        let (ep, s1, s2);
        {
            let h = History::open(&file).unwrap();
            ep = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
            s1 = h.begin_step(&step(&ep, &actor), Utc::now()).unwrap();
            s2 = h.begin_step(&step(&ep, &actor), Utc::now()).unwrap();
        }
        let h = History::open(&file).unwrap();
        let ep2 = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
        let s3 = h.begin_step(&step(&ep, &actor), Utc::now()).unwrap();
        let s4 = h.begin_step(&step(&ep2, &actor), Utc::now()).unwrap();
        assert_eq!((ep.as_str(), ep2.as_str()), ("ep-1", "ep-2"));
        assert_eq!([s1.as_str(), s2.as_str(), s3.as_str(), s4.as_str()], ["st-1", "st-2", "st-3", "st-4"]);
        assert_eq!(
            row(&h, "SELECT seq FROM step ORDER BY id"),
            vec![Some("1".into()), Some("2".into()), Some("3".into()), Some("1".into())],
            "seq grows by one within an episode"
        );
    }

    #[test]
    fn a_second_write_after_the_end_changes_nothing() {
        let dir = tempdir().unwrap();
        let h = History::open(&dir.path().join("h.sqlite")).unwrap();
        let ep = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
        let id = h.begin_step(&step(&ep, &Actor::lumi()), at("2026-11-21T14:00:00.000Z")).unwrap();
        h.end_step(&id, "ok", None, None, at("2026-11-21T14:00:01.000Z")).unwrap();
        let before = row(&h, "SELECT s.status, s.code, h.ended_at, h.counts FROM step s JOIN step_host h ON h.step_id = s.id");
        h.end_step(&id, "failed", Some("late.write"), Some(&json!({"found": 9})), at("2026-11-21T15:00:00.000Z")).unwrap();
        assert_eq!(row(&h, "SELECT s.status, s.code, h.ended_at, h.counts FROM step s JOIN step_host h ON h.step_id = s.id"), before);
    }

    #[test]
    fn the_file_holds_nothing_of_what_a_tool_read() {
        // The marker stands for what the tool read. It reaches the recorder the one way content can: inside the reading list handed to
        // `end` (the search words and each item's fields). The record keeps the counts of that list and nothing else.
        const MARKER: &str = "zebra-quartz-7731";
        let declaration = ReadingDeclaration {
            reads_personal_data: true,
            item_fields: vec!["title".into()],
            outcomes: vec!["kept".into()],
            search_sentence: BTreeMap::from([("en".to_owned(), "Looked for {q}".to_owned())]),
        };
        let item = ReadItem {
            fields: BTreeMap::from([("title".to_owned(), format!("https://example.test/{MARKER}"))]),
            outcome: Some("kept".into()),
        };
        let result = ReadingResult {
            search: BTreeMap::from([("q".to_owned(), MARKER.to_owned())]),
            found: 5,
            items: vec![item.clone(), item],
            from_copy_at: None,
        };
        let reading = ReadingList::build(&declaration, &result, "en").expect("a reading list");
        assert!(reading.search().contains(MARKER) && reading.lines()[0].fields[0].1.contains(MARKER), "the list carries the marker");
        let dir = tempdir().unwrap();
        let h = Arc::new(History::open(&dir.path().join("h.sqlite")).unwrap());
        let ep = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
        let mut recorder = Recorder::new(h.clone(), ep.clone(), BTreeMap::from([("page_read".to_owned(), "page".to_owned())]));
        let start = StepStart { tool: "page_read", label: "Reading the open page", kind: EntryKind::Read };
        let handle = recorder.begin(&start).unwrap();
        recorder.end(handle, &Ending::Succeeded, Some(reading));
        h.close_episode(&ep, "done", None, Some(4), Utc::now()).unwrap();
        let mut cells = 0;
        for table in ["episode", "step", "step_host", "next_id"] {
            for cell in row(&h, &format!("SELECT * FROM {table}")).into_iter().flatten() {
                cells += 1;
                assert!(!cell.contains(MARKER), "{table} holds content: {cell}");
                assert!(!cell.contains("example.test"), "{table} holds an address: {cell}");
            }
        }
        assert!(cells > 20, "the probe read the rows it claims to have read ({cells} cells)");
        assert_eq!(row(&h, "SELECT status FROM step"), vec![Some("ok".into())]);
        assert_eq!(
            row(&h, "SELECT counts FROM step_host"),
            vec![Some(json!({"found": 5, "read": 2, "outcomes": {"kept": 2}}).to_string())]
        );
    }

    #[test]
    fn an_episode_older_than_the_retention_is_pruned_at_open() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("h.sqlite");
        let now = at("2026-11-21T12:00:00.000Z");
        let (old, kept);
        {
            let h = History::open_at(&file, now).unwrap();
            let actor = Actor::lumi();
            old = h.open_episode("turn", "person", "turn", now - Days::days(31)).unwrap();
            let s = h.begin_step(&step(&old, &actor), now - Days::days(31)).unwrap();
            h.end_step(&s, "ok", None, None, now - Days::days(31)).unwrap();
            h.close_episode(&old, "done", None, None, now - Days::days(31)).unwrap();
            kept = h.open_episode("turn", "person", "turn", now - Days::days(29)).unwrap();
            let s = h.begin_step(&step(&kept, &actor), now - Days::days(29)).unwrap();
            h.end_step(&s, "ok", None, None, now - Days::days(29)).unwrap();
            h.close_episode(&kept, "done", None, None, now - Days::days(29)).unwrap();
        }
        let h = History::open_at(&file, now).unwrap();
        assert_eq!(row(&h, "SELECT id FROM episode"), vec![Some(kept)]);
        assert_eq!(row(&h, "SELECT COUNT(*) FROM step"), vec![Some("1".into())]);
        assert_eq!(row(&h, "SELECT COUNT(*) FROM step_host"), vec![Some("1".into())]);
        assert_ne!(old, "");
    }

    #[test]
    fn the_listing_gives_a_day_newest_first_and_reading_it_writes_nothing() {
        let dir = tempdir().unwrap();
        let h = History::open(&dir.path().join("h.sqlite")).unwrap();
        let now = Utc::now();
        let first = h.open_episode("turn", "person", "turn", now - Days::seconds(60)).unwrap();
        h.close_episode(&first, "done", None, Some(1), now - Days::seconds(50)).unwrap();
        let second = h.open_episode("turn", "person", "turn", now).unwrap();
        let s = h.begin_step(&step(&second, &Actor::lumi()), now).unwrap();
        h.end_step(&s, "ok", None, Some(&json!({"found": 3, "read": 2, "outcomes": {}})), now).unwrap();
        let before = row(&h, "SELECT COUNT(*) FROM step");
        let listed = h.list(&local_day(now)).unwrap();
        assert_eq!(listed["episodes"][0]["id"], json!(second));
        assert_eq!(listed["episodes"][1]["id"], json!(first));
        assert_eq!(listed["episodes"][0]["steps"][0]["counts"]["found"], json!(3));
        assert_eq!(listed["episodes"][0]["steps"][0]["actor"]["name"], json!("Lumi"));
        assert_eq!(row(&h, "SELECT COUNT(*) FROM step"), before);
    }

    #[test]
    fn the_recorder_shows_the_running_step_s_id_between_its_begin_and_its_end_and_none_outside() {
        use lumi::host::presence::EntryKind;
        let dir = tempdir().unwrap();
        let h = Arc::new(History::open(&dir.path().join("h.sqlite")).unwrap());
        let episode = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
        let running = Running::default();
        let mut recorder = Recorder::new(Arc::clone(&h), episode, BTreeMap::new()).showing(running.clone());
        assert_eq!(running_step(&running), None);
        let handle = recorder.begin(&StepStart { tool: "saved_postings_list", label: "Reading", kind: EntryKind::Read }).unwrap();
        assert_eq!(running_step(&running).as_deref(), Some(handle.id()), "the tool under the step finds the id the history wrote");
        let listed = h.list(&local_day(Utc::now())).unwrap();
        assert_eq!(listed["episodes"][0]["steps"][0]["id"], json!(handle.id()));
        recorder.end(handle, &Ending::Failed { code: "runtime.deadline".into() }, None);
        assert_eq!(running_step(&running), None, "a call that is over shows no id");
        let listed = h.list(&local_day(Utc::now())).unwrap();
        assert_eq!(
            (listed["episodes"][0]["steps"][0]["status"].as_str(), listed["episodes"][0]["steps"][0]["code"].as_str()),
            (Some("failed"), Some("runtime.deadline"))
        );
    }

    /// docs/designs/packs-and-page-scripts.md, R-29: the `script` member a tool left is merged into its step's counts,
    /// for a failed step too, and is not inherited by the next step.
    #[test]
    fn the_recorder_merges_what_a_script_tool_left_into_that_step_s_counts_and_into_no_other() {
        use lumi::host::presence::EntryKind;
        let dir = tempdir().unwrap();
        let h = Arc::new(History::open(&dir.path().join("h.sqlite")).unwrap());
        let episode = h.open_episode("turn", "person", "turn", Utc::now()).unwrap();
        let slot = Scripted::default();
        let mut recorder = Recorder::new(Arc::clone(&h), episode, BTreeMap::new()).scripted(slot.clone());
        let start = StepStart { tool: "job_search_listed_postings", label: "Reading", kind: EntryKind::Read };
        let first = recorder.begin(&start).unwrap();
        left(&slot, Some(json!({ "pack": "linkedin-jobs", "name": "listing", "bytes": 12 })), None);
        recorder.end(first, &Ending::Failed { code: "host.internal".into() }, None);
        let second = recorder.begin(&start).unwrap();
        recorder.end(second, &Ending::Failed { code: "host.busy".into() }, None);
        let listed = h.list(&local_day(Utc::now())).unwrap();
        let steps = listed["episodes"][0]["steps"].as_array().unwrap();
        assert_eq!(steps[0]["counts"], json!({ "script": { "pack": "linkedin-jobs", "name": "listing", "bytes": 12 } }));
        assert!(steps[1]["counts"].is_null(), "nothing ran under the second step");
        assert_eq!(
            with_script(Some(json!({ "found": 3, "read": 1 })), Some(json!({ "name": "listing" }))),
            Some(json!({ "found": 3, "read": 1, "script": { "name": "listing" } }))
        );
        assert_eq!(with_script(Some(json!({ "found": 3 })), None), Some(json!({ "found": 3 })));
        assert_eq!(with_script(None, None), None);
        // The Lumi specification, R-02.93: what was removed is kept with the step as a count per kind.
        let third = recorder.begin(&start).unwrap();
        left(&slot, Some(json!({ "name": "listing" })), Some(json!({ "hidden_text": 2, "invisible_characters": 0 })));
        recorder.end(third, &Ending::Succeeded, None);
        let fourth = recorder.begin(&start).unwrap();
        left(&slot, None, None);
        recorder.end(fourth, &Ending::Succeeded, None);
        let listed = h.list(&local_day(Utc::now())).unwrap();
        let steps = listed["episodes"][0]["steps"].as_array().unwrap();
        assert_eq!(
            steps[2]["counts"],
            json!({ "script": { "name": "listing" }, "removed": { "hidden_text": 2, "invisible_characters": 0 } })
        );
        assert!(steps[3]["counts"].is_null(), "a call that left nothing clears the slot");
    }
}
