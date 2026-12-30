//! The conversations survive a restart (Lumi `08` section 4.1, R-08.7 to R-08.9; specs H-194, operator 2026-11-26: "la aplicación se
//! reinicia y queda limpia"). The engine's store is the library's `MemoryStore` behind a journal: every batch the engine writes is
//! appended to `<app local data>\conversations\records.jsonl` and flushed to disk BEFORE it is applied, so a batch the file did not
//! take is refused and changes nothing (the store's contract: a failed batch changed nothing). At start the journal is replayed
//! into a fresh `MemoryStore`, which also brings each id sequence past the last id used. A line that does not read (a write cut by a
//! crash, the last line) is counted and skipped, never silent.
//!
//! The person's message is written before any request leaves and Lumi's at the end of the turn, with its traces: that order is the
//! library engine's (`records::engine`), not this file's. Text received from a peer is not in these records: it stays in the
//! peers' sealed store (`peers_host.rs`).
//!
//! The same store answers the host's conversation commands (`/conversations`): the sessions by title and date, reopening one so the
//! next turn continues it, and a new one that deletes none.

use lumi::records::store::{Key, StoreError, Write};
use lumi::records::{
    ActionRow, DecisionSignal, Id, Kind, LogLine, MemoryStore, Message, OutwardEntry, ReadError, Role, Session, Snapshot, Store, UploadRow,
};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// One journal line's write, in the shape of `records::store::Write` (which does not serialize).
#[derive(Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
#[serde(tag = "w", content = "r", rename_all = "snake_case")]
enum Rec {
    Session(Session),
    Message(Message),
    Action(ActionRow),
    Signal(DecisionSignal),
    Upload(UploadRow),
    Outward(OutwardEntry),
    Snapshot(Snapshot),
    LogLine(LogLine),
    Delete { kind: String, id: Option<Id>, snapshot: Option<String> },
}

impl Rec {
    fn of(w: &Write) -> Self {
        match w {
            Write::Session(r) => Rec::Session(r.clone()),
            Write::Message(r) => Rec::Message(r.clone()),
            Write::Action(r) => Rec::Action(r.clone()),
            Write::Signal(r) => Rec::Signal(r.clone()),
            Write::Upload(r) => Rec::Upload(r.clone()),
            Write::Outward(r) => Rec::Outward(r.clone()),
            Write::Snapshot(r) => Rec::Snapshot(r.clone()),
            Write::LogLine(r) => Rec::LogLine(r.clone()),
            Write::Delete(k) => {
                let (kind, id, snapshot) = match k {
                    Key::Session(i) => ("session", Some(*i), None),
                    Key::Message(i) => ("message", Some(*i), None),
                    Key::Action(i) => ("action", Some(*i), None),
                    Key::Signal(i) => ("signal", Some(*i), None),
                    Key::Upload(i) => ("upload", Some(*i), None),
                    Key::Outward(i) => ("outward", Some(*i), None),
                    Key::Snapshot(s) => ("snapshot", None, Some(s.clone())),
                    Key::LogLine(i) => ("log_line", Some(*i), None),
                };
                Rec::Delete { kind: kind.to_owned(), id, snapshot }
            }
        }
    }

    fn into_write(self) -> Option<Write> {
        Some(match self {
            Rec::Session(r) => Write::Session(r),
            Rec::Message(r) => Write::Message(r),
            Rec::Action(r) => Write::Action(r),
            Rec::Signal(r) => Write::Signal(r),
            Rec::Upload(r) => Write::Upload(r),
            Rec::Outward(r) => Write::Outward(r),
            Rec::Snapshot(r) => Write::Snapshot(r),
            Rec::LogLine(r) => Write::LogLine(r),
            Rec::Delete { kind, id, snapshot } => Write::Delete(match (kind.as_str(), id, snapshot) {
                ("session", Some(i), _) => Key::Session(i),
                ("message", Some(i), _) => Key::Message(i),
                ("action", Some(i), _) => Key::Action(i),
                ("signal", Some(i), _) => Key::Signal(i),
                ("upload", Some(i), _) => Key::Upload(i),
                ("outward", Some(i), _) => Key::Outward(i),
                ("snapshot", _, Some(s)) => Key::Snapshot(s),
                ("log_line", Some(i), _) => Key::LogLine(i),
                _ => return None,
            }),
        })
    }
}

struct Inner {
    memory: MemoryStore,
    /// `None` for a store kept in memory only (the journal could not be opened).
    journal: Option<File>,
}

/// The engine's store: the library's `MemoryStore` behind the journal. Clones share it, so the host's commands read what the engine
/// wrote.
#[derive(Clone)]
pub(crate) struct Journaled {
    inner: Arc<Mutex<Inner>>,
    /// Lines of the journal that did not read at start.
    pub(crate) skipped: usize,
}

/// `<app local data>\conversations\records.jsonl`.
pub(crate) fn path_in(local_data: &Path) -> PathBuf {
    local_data.join("conversations").join("records.jsonl")
}

impl Journaled {
    /// Opens the journal at `file` (made with its folder when missing) and replays it.
    pub(crate) fn open(file: &Path) -> std::io::Result<Self> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut memory = MemoryStore::new();
        let mut skipped = 0;
        if let Ok(f) = File::open(file) {
            for line in BufReader::new(f).lines() {
                let Ok(line) = line else {
                    skipped += 1;
                    continue;
                };
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Vec<Rec>>(&line) {
                    Ok(recs) => {
                        let batch: Option<Vec<Write>> = recs.into_iter().map(Rec::into_write).collect();
                        if !batch.is_some_and(|b| memory.write(b).is_ok()) {
                            skipped += 1;
                        }
                    }
                    Err(_) => skipped += 1,
                }
            }
        }
        let journal = OpenOptions::new().create(true).append(true).open(file)?;
        Ok(Self { inner: Arc::new(Mutex::new(Inner { memory, journal: Some(journal) })), skipped })
    }

    /// A store with no file, for when the journal could not be opened: the conversations then last until the app closes.
    pub(crate) fn in_memory() -> Self {
        Self { inner: Arc::new(Mutex::new(Inner { memory: MemoryStore::new(), journal: None })), skipped: 0 }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a file keeps the conversations.
    pub(crate) fn durable(&self) -> bool {
        self.lock().journal.is_some()
    }
}

impl Store for Journaled {
    fn next_id(&mut self, kind: Kind) -> Id {
        self.lock().memory.next_id(kind)
    }

    fn write(&mut self, batch: Vec<Write>) -> Result<(), StoreError> {
        let mut inner = self.lock();
        if let Some(file) = inner.journal.as_mut() {
            let recs: Vec<Rec> = batch.iter().map(Rec::of).collect();
            let mut line = serde_json::to_string(&recs).map_err(|_| StoreError)?;
            line.push('\n');
            file.write_all(line.as_bytes()).and_then(|()| file.sync_data()).map_err(|_| StoreError)?;
        }
        inner.memory.write(batch)
    }

    fn sessions(&self) -> Vec<Session> {
        self.lock().memory.sessions()
    }
    fn messages(&self) -> Vec<Message> {
        self.lock().memory.messages()
    }
    fn actions(&self) -> Vec<ActionRow> {
        self.lock().memory.actions()
    }
    fn signals(&self) -> Vec<DecisionSignal> {
        self.lock().memory.signals()
    }
    fn uploads(&self) -> Vec<UploadRow> {
        self.lock().memory.uploads()
    }
    fn outward(&self) -> Vec<OutwardEntry> {
        self.lock().memory.outward()
    }
    fn snapshots(&self) -> Vec<Snapshot> {
        self.lock().memory.snapshots()
    }
    fn log_lines(&self) -> Vec<LogLine> {
        self.lock().memory.log_lines()
    }
    fn try_sessions(&self) -> Result<Vec<Session>, ReadError> {
        self.lock().memory.try_sessions()
    }
    fn try_messages(&self) -> Result<Vec<Message>, ReadError> {
        self.lock().memory.try_messages()
    }
}

/// Which session the next turn continues: `None` starts a new one. Shared by the engine's loop and the commands.
#[derive(Clone, Default)]
pub(crate) struct Current(pub(crate) Arc<Mutex<Option<Id>>>);

impl Current {
    pub(crate) fn get(&self) -> Option<Id> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub(crate) fn set(&self, id: Option<Id>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = id;
    }
    /// The newest stored session: after a restart the panel opens on the conversation that was going on.
    pub(crate) fn latest(store: &Journaled) -> Self {
        let c = Self::default();
        c.set(newest_first(store).first().map(|s| s.id));
        c
    }
}

/// The store and the current session, in the app's state for the commands.
pub(crate) struct Conversations {
    pub(crate) store: Journaled,
    pub(crate) current: Current,
}

/// The sessions, newest first.
fn newest_first(store: &Journaled) -> Vec<Session> {
    let mut all = store.sessions();
    all.sort_by(|a, b| b.updated_at.0.cmp(&a.updated_at.0).then(b.id.cmp(&a.id)));
    all
}

fn day(t: lumi::records::Time) -> String {
    chrono::DateTime::from_timestamp(t.0, 0)
        .map_or_else(|| "?".to_owned(), |d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
}

/// The answer of `/conversations <args>`.
pub(crate) fn answer(c: &Conversations, args: &str) -> String {
    let words: Vec<&str> = args.split_whitespace().collect();
    let all = newest_first(&c.store);
    let current = c.current.get();
    match words.as_slice() {
        [] | ["list"] => {
            if all.is_empty() {
                return "No saved conversation yet.".to_owned();
            }
            let mut out = vec![format!(
                "{} saved conversations, newest first{}:",
                all.len(),
                if !c.store.durable() {
                    " (kept in memory only: the file could not be opened)".to_owned()
                } else if c.store.skipped > 0 {
                    format!(" ({} line(s) of the file could not be read)", c.store.skipped)
                } else {
                    String::new()
                }
            )];
            for (i, s) in all.iter().enumerate() {
                let mark = if Some(s.id) == current { " · open" } else { "" };
                out.push(format!("{}. {} · {} · {} messages{mark}", i + 1, s.title, day(s.updated_at), s.message_count));
            }
            out.push("Open one with /conversations open <n>; start a new one with /conversations new.".to_owned());
            out.join("\n")
        }
        ["open" | "abrir", n] => {
            let Some(s) = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| all.get(i)) else {
                return format!("There is no conversation {n}: {} are saved (see /conversations).", all.len());
            };
            c.current.set(Some(s.id));
            let mut msgs: Vec<Message> = c.store.messages().into_iter().filter(|m| m.session_id == s.id).collect();
            msgs.sort_by_key(|m| m.seq);
            let mut out = vec![format!("Reopened \"{}\" ({} messages). Your next message continues it.", s.title, msgs.len())];
            for m in &msgs {
                let who = if m.role == Role::Operator { "You" } else { "Lumi" };
                let text = if m.text.is_empty() { "(no answer)".to_owned() } else { crate::sources::cited(&m.text).0 };
                out.push(format!("\n{who} · {}\n{text}", day(m.created_at)));
            }
            out.join("\n")
        }
        ["new" | "nueva" | "nova"] => {
            c.current.set(None);
            format!("Your next message starts a new conversation. The {} saved ones are kept.", all.len())
        }
        _ => "Usage: /conversations | /conversations open <n> | /conversations new".to_owned(),
    }
}

/// The panel's `/conversations` (alias `/historial`, `/conversas`).
#[tauri::command]
pub(crate) fn conversations_run(state: tauri::State<'_, Conversations>, args: Option<String>) -> String {
    answer(&state, args.as_deref().unwrap_or("").trim())
}

/// One conversation for the panel's history (`HostSessions.list`, panel `host.ts`).
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Listed {
    id: String,
    title: String,
    updated_at: String,
    message_count: u64,
}

/// One message as the panel draws it again (`StoredMessage`).
#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct Drawn {
    role: &'static str,
    text: String,
    traces: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<serde_json::Value>,
    /// The sources its text cites, while this run still keeps them (`sources.rs`).
    #[serde(skip_serializing_if = "Option::is_none")]
    references: Option<Vec<serde_json::Value>>,
}

fn drawn(store: &Journaled, session: Id) -> Vec<Drawn> {
    let mut msgs: Vec<Message> = store.messages().into_iter().filter(|m| m.session_id == session).collect();
    msgs.sort_by_key(|m| m.seq);
    msgs.into_iter()
        .map(|m| {
            let person = m.role == Role::Operator;
            let (text, references) = if person { (m.text, Vec::new()) } else { crate::sources::cited(&m.text) };
            Drawn {
                role: if person { "person" } else { "lumi" },
                traces: m.tool_traces.iter().map(trace).collect(),
                failure: m.error_code.as_ref().map(|c| serde_json::json!({"code": c, "stopped": c == "host.cancelled"})),
                text,
                references: (!references.is_empty()).then_some(references),
            }
        })
        .collect()
}

/// One stored trace as the panel gets it: the tool, whether it succeeded and, for a failed one, its error code (R-08.10: the code
/// is what the trace keeps; no argument, no result, no page text). R-13.16 asks a failed step to say its state in words: the code
/// is that word.
pub(crate) fn trace(t: &lumi::records::ToolTrace) -> serde_json::Value {
    match (&t.error, t.ok) {
        (Some(code), false) => serde_json::json!({"tool": t.tool, "ok": false, "code": code}),
        _ => serde_json::json!({"tool": t.tool, "ok": t.ok}),
    }
}

fn rfc3339(t: lumi::records::Time) -> String {
    chrono::DateTime::from_timestamp(t.0, 0).map_or_else(String::new, |d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// `HostSessions.current`: the session the next turn continues, with its messages; `null` when none.
#[tauri::command]
pub(crate) fn sessions_current(state: tauri::State<'_, Conversations>) -> Option<serde_json::Value> {
    let id = state.current.get()?;
    Some(serde_json::json!({"id": id.to_string(), "messages": drawn(&state.store, id)}))
}

/// `HostSessions.list`: every stored session, newest first.
#[tauri::command]
pub(crate) fn sessions_list(state: tauri::State<'_, Conversations>) -> Vec<Listed> {
    newest_first(&state.store)
        .into_iter()
        .map(|s| Listed { id: s.id.to_string(), title: s.title, updated_at: rfc3339(s.updated_at), message_count: s.message_count })
        .collect()
}

/// `HostSessions.open`: makes `id` current and answers its messages; an id that is not stored is an error and changes nothing.
#[tauri::command]
pub(crate) fn sessions_open(state: tauri::State<'_, Conversations>, id: String) -> Result<Vec<Drawn>, String> {
    open_session(&state, &id)
}

pub(crate) fn open_session(c: &Conversations, id: &str) -> Result<Vec<Drawn>, String> {
    let id: Id = id.parse().map_err(|_| format!("No conversation {id}."))?;
    if !c.store.sessions().iter().any(|s| s.id == id) {
        return Err(format!("No conversation {id}."));
    }
    c.current.set(Some(id));
    Ok(drawn(&c.store, id))
}

/// `HostSessions.create`: the next turn starts a new session; none is deleted.
#[tauri::command]
pub(crate) fn sessions_create(state: tauri::State<'_, Conversations>) {
    state.current.set(None);
}
#[cfg(test)]
mod tests {
    use super::*;
    use lumi::records::{Time, TitleSource};

    fn session(id: Id, title: &str, at: i64) -> Session {
        Session {
            id,
            context_id: 1,
            created_at: Time(at),
            updated_at: Time(at),
            title: title.into(),
            title_source: TitleSource::FirstQuestion,
            provider: String::new(),
            model: String::new(),
            message_count: 2,
        }
    }

    fn message(id: Id, session_id: Id, seq: u64, role: Role, text: &str) -> Message {
        let mut m: Message = serde_json::from_value(serde_json::json!({
            "id": id, "context_id": 1, "session_id": session_id, "seq": seq, "role": role, "created_at": format!("2026-11-26T20:00:0{seq}Z"),
            "text": text, "route": null, "focus": null, "tool_traces": [], "navigations": [], "action_ids": [], "error_code": null
        }))
        .expect("message");
        m.text = text.into();
        m
    }

    #[test]
    fn every_conversation_is_there_after_the_store_is_opened_again_and_a_new_one_deletes_none() {
        let dir = std::env::temp_dir().join(format!("casement-conversations-{}", ulid::Ulid::new()));
        let file = path_in(&dir);
        {
            let mut store = Journaled::open(&file).expect("open");
            for (s, title) in [(1, "Agilize: qué falta"), (2, "Correos de Agilize")] {
                store
                    .write(vec![
                        Write::Session(session(s, title, 1_795_700_000 + s as i64)),
                        Write::Message(message(s * 10 + 1, s, 1, Role::Operator, title)),
                        Write::Message(message(s * 10 + 2, s, 2, Role::Assistant, "respuesta")),
                    ])
                    .expect("write");
            }
        }
        // A write cut by a crash: half a line at the end is counted and skipped.
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"[{\"w\":\"session\",\"r\":{\"id\":").unwrap();

        let mut again = Journaled::open(&file).expect("reopen");
        assert_eq!(again.skipped, 1);
        let titles: Vec<String> = newest_first(&again).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Correos de Agilize", "Agilize: qué falta"]);
        assert_eq!(again.messages().len(), 4);
        assert!(again.next_id(Kind::Session) > 2, "an id is never reissued after a restart");

        let current = Current::latest(&again);
        assert_eq!(current.get(), Some(2), "a restart opens on the newest conversation");
        let c = Conversations { store: again, current };
        let opened = answer(&c, "open 2");
        assert!(opened.starts_with("Reopened \"Agilize: qué falta\" (2 messages)"), "{opened}");
        assert_eq!(c.current.get(), Some(1));
        let failed: lumi::records::ToolTrace = serde_json::from_value(serde_json::json!({
            "tool": "page_read", "ok": false, "error": "page.none", "kinds": [], "bytes": 0, "truncated": false, "untrusted": true
        }))
        .expect("trace");
        assert_eq!(
            trace(&failed),
            serde_json::json!({"tool": "page_read", "ok": false, "code": "page.none"}),
            "a failed step names its code"
        );
        let drawn_again = open_session(&c, "2").expect("open by id");
        assert_eq!(drawn_again.len(), 2);
        assert_eq!((drawn_again[0].role, drawn_again[1].role), ("person", "lumi"));
        assert_eq!(c.current.get(), Some(2));
        assert!(open_session(&c, "99").is_err());
        assert_eq!(c.current.get(), Some(2), "a missing id changes nothing");
        assert!(answer(&c, "new").contains("The 2 saved ones are kept"));
        assert_eq!(c.current.get(), None);
        assert!(answer(&c, "").starts_with("2 saved conversations"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_batch_the_file_did_not_take_is_refused_and_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("casement-conversations-{}", ulid::Ulid::new()));
        let file = path_in(&dir);
        let mut store = Journaled::open(&file).expect("open");
        // A journal opened read-only cannot take the line.
        store.lock().journal = Some(File::open(&file).expect("read-only"));
        assert_eq!(store.write(vec![Write::Session(session(1, "x", 1))]), Err(StoreError));
        assert!(store.sessions().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
}
