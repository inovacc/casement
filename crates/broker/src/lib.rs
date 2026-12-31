//! The persistence broker (`docs/designs/platform-architecture.md`, "Persistence"; ADR 0003): the only code that opens a
//! domain's database file.
//!
//! A runtime never sends SQL or a path. It sends the name of a stored operation of its own domain with typed
//! parameters, and the broker decides whether it runs:
//!
//! * the domain is the one the shell read from the pipe the request came on, never a member of the request;
//! * the request carries a correlation id the shell issued for that domain and that is still in flight, or it is
//!   refused `unrecorded`;
//! * the operation is one of that domain's, or it is refused `unauthorized` (another domain's) or `unsupported`;
//! * the operation and its audit row (domain, correlation id, operation, time, rows) are one transaction.
//!
//! The statements and the migrations are the store crates'; the shell hands them over as a [`Store`]. This crate knows
//! no domain.
//!
//! Each file has one connection for writes and one for the shell's reads, each behind its own lock: a read waits for
//! no write in progress (the file is in write-ahead logging, so a reader sees what was committed before it began), and
//! a domain waits for no other domain.
//!
//! Not built yet, because no operation needs it: idempotency keys of writes, batches with preconditions, a pool of
//! several readers, the `blob` capability.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ipc::serde_json::Value;
use ipc::{Code, ErrorBody};
use rusqlite::{params, Connection};

/// One stored operation a domain may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operation {
    pub name: &'static str,
    /// Whether it changes the store.
    pub write: bool,
}

/// What a stored operation gave: its typed result and how many rows it read or wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    pub body: Value,
    pub rows: u64,
}

/// Why a store crate did not run an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub code: Code,
    pub detail: String,
}

/// A store crate's entry: runs one of its operations on the connection the broker gives it.
pub type Run = fn(&Connection, &str, &Value) -> Result<Ran, Refused>;

/// One domain's store, as its store crate describes it.
pub struct Store {
    pub domain: &'static str,
    /// The file's name inside the broker's folder.
    pub file: &'static str,
    /// The names the file had before it was called `file`, inside the broker's folder. When `file` does not exist and
    /// exactly one of these does, that one is renamed to `file` before the store is opened (its write-ahead files with
    /// it); an existing `file` is never replaced.
    pub former_files: &'static [&'static str],
    /// One batch per schema version, in order.
    pub migrations: &'static [&'static str],
    pub operations: Vec<Operation>,
    pub run: Run,
}

/// One row of a file's audit table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    pub at: String,
    pub domain: String,
    pub corr: String,
    pub operation: String,
    /// `read` or `write`.
    pub kind: String,
    pub rows: u64,
}

/// The time of an audit row, as text. The shell gives its clock; this crate reads none.
pub type Clock = Box<dyn Fn() -> String + Send + Sync>;

const AUDIT: &str = "CREATE TABLE IF NOT EXISTS broker_audit(
    seq       INTEGER PRIMARY KEY,
    at        TEXT NOT NULL,
    domain    TEXT NOT NULL,
    corr      TEXT NOT NULL,
    operation TEXT NOT NULL,
    kind      TEXT NOT NULL,
    rows      INTEGER NOT NULL
)";

fn refusal(code: Code, retryable: bool, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable, detail: detail.into() }
}

/// The broker. One per application.
pub struct Broker {
    folder: PathBuf,
    stores: Vec<Store>,
    clock: Clock,
    /// The files that are open, by domain: the connection that writes, each behind its own lock. The map's lock is held
    /// only to find or open a connection, never while one works.
    open: Mutex<BTreeMap<&'static str, Arc<Mutex<Connection>>>>,
    /// The connection each file's shell reads go through, apart from the writer's (B-mail-answers-slowly-during-sync).
    readers: Mutex<BTreeMap<&'static str, Arc<Mutex<Connection>>>>,
    /// The correlation ids in flight, each with the domain it was issued to.
    admitted: Mutex<BTreeMap<String, &'static str>>,
    closed: AtomicBool,
}

impl Broker {
    /// A broker over `folder` that knows `stores` and has opened none of their files.
    pub fn new(folder: PathBuf, stores: Vec<Store>, clock: Clock) -> Self {
        Self {
            folder,
            stores,
            clock,
            open: Mutex::new(BTreeMap::new()),
            readers: Mutex::new(BTreeMap::new()),
            admitted: Mutex::new(BTreeMap::new()),
            closed: AtomicBool::new(false),
        }
    }

    fn store(&self, domain: &str) -> Option<&Store> {
        self.stores.iter().find(|s| s.domain == domain)
    }

    fn admitted(&self) -> MutexGuard<'_, BTreeMap<String, &'static str>> {
        self.admitted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The shell issued `corr` (the episode or job it recorded) for a request to `domain`: until [`Self::release`],
    /// that domain's runtime may ask for stored operations with it.
    ///
    /// # Errors
    /// `unauthorized` for a domain with no store; `unrecorded` for an empty id.
    pub fn admit(&self, corr: &str, domain: &str) -> Result<(), ErrorBody> {
        let store = self.store(domain).ok_or_else(|| refusal(Code::Unauthorized, false, format!("the domain `{domain}` has no store")))?;
        if corr.is_empty() {
            return Err(refusal(Code::Unrecorded, false, "a request needs the id of the episode or job that caused it"));
        }
        self.admitted().insert(corr.to_owned(), store.domain);
        Ok(())
    }

    /// The request `corr` was issued for is over: nothing may be asked with it any more.
    pub fn release(&self, corr: &str) {
        self.admitted().remove(corr);
    }

    /// The connection of `store`, opened and migrated at its first use.
    fn with<T>(&self, store: &Store, work: impl FnOnce(&mut Connection) -> Result<T, String>) -> Result<T, String> {
        let conn = self.writer(store)?;
        let mut conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
        work(&mut conn)
    }

    /// The writing connection of `store`, opened and migrated at its first use. Only the map's lock is taken here.
    fn writer(&self, store: &Store) -> Result<Arc<Mutex<Connection>>, String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("the broker has closed its files".to_owned());
        }
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(conn) = open.get(store.domain) {
            return Ok(Arc::clone(conn));
        }
        let conn = Arc::new(Mutex::new(opened(&self.folder, store)?));
        open.insert(store.domain, Arc::clone(&conn));
        Ok(conn)
    }

    /// The reading connection of `store`, opened after its writer has opened and migrated the file.
    fn reader(&self, store: &Store) -> Result<Arc<Mutex<Connection>>, String> {
        self.writer(store)?;
        let mut readers = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(conn) = readers.get(store.domain) {
            return Ok(Arc::clone(conn));
        }
        let conn = Connection::open(self.folder.join(store.file)).map_err(|e| e.to_string())?;
        // A reader in write-ahead logging is not blocked by a writer; the timeout covers a checkpoint's short moments.
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        let conn = Arc::new(Mutex::new(conn));
        readers.insert(store.domain, Arc::clone(&conn));
        Ok(conn)
    }

    /// Whether what the runtime of `domain` asks the shell has a recorded cause: `corr` is an id the shell issued for
    /// a request to that very domain and has not taken back. The same check stands before a stored operation
    /// ([`Self::ask`]) and before every other act the shell does for a runtime (a page read, slice P5a): the design's
    /// rule "each carries a `corr` the shell issued; the shell refuses one without it".
    ///
    /// # Errors
    /// `unrecorded` for no id, an empty one or one not in flight; `unauthorized` for an id issued to another domain.
    pub fn caused(&self, domain: &str, corr: Option<&str>) -> Result<(), ErrorBody> {
        let corr = corr.filter(|c| !c.is_empty()).ok_or_else(|| {
            refusal(Code::Unrecorded, false, "what a runtime asks the shell needs the correlation id the shell issued; none was sent")
        })?;
        match self.admitted().get(corr) {
            None => Err(refusal(Code::Unrecorded, false, "no request with this correlation id is in flight")),
            Some(issued_to) if *issued_to != domain => {
                Err(refusal(Code::Unauthorized, false, "this correlation id was issued to another domain"))
            }
            Some(_) => Ok(()),
        }
    }

    /// A stored operation asked by the runtime of `domain` (the domain of the pipe the request came on), with the
    /// correlation id its request carried.
    ///
    /// # Errors
    /// `unauthorized`, `unrecorded`, `unsupported`, the store's own refusal, or `internal` when the database refused.
    pub fn ask(&self, domain: &str, corr: Option<&str>, operation: &str, params: &Value) -> Result<Ran, ErrorBody> {
        let store = self.store(domain).ok_or_else(|| refusal(Code::Unauthorized, false, format!("the domain `{domain}` has no store")))?;
        self.caused(store.domain, corr)?;
        let corr = corr.unwrap_or_default();
        let Some(known) = store.operations.iter().find(|o| o.name == operation) else {
            let elsewhere = self.stores.iter().any(|s| s.domain != store.domain && s.operations.iter().any(|o| o.name == operation));
            return Err(if elsewhere {
                refusal(Code::Unauthorized, false, format!("`{operation}` is a stored operation of another domain"))
            } else {
                refusal(Code::Unsupported, false, format!("the store of `{domain}` has no operation named `{operation}`"))
            });
        };
        let kind = if known.write { "write" } else { "read" };
        let at = (self.clock)();
        let outcome = self.with(store, |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let ran = match (store.run)(&tx, operation, params) {
                Ok(ran) => ran,
                // Dropping the transaction undoes whatever the operation wrote before it refused.
                Err(refused) => return Ok(Err(refused)),
            };
            tx.execute(
                "INSERT INTO broker_audit(at, domain, corr, operation, kind, rows) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![at, store.domain, corr, operation, kind, ran.rows as i64],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(Ok(ran))
        });
        match outcome {
            Ok(Ok(ran)) => Ok(ran),
            Ok(Err(refused)) => Err(refusal(refused.code, false, refused.detail)),
            Err(why) => Err(refusal(Code::Internal, true, format!("the store of `{domain}` could not run `{operation}`: {why}"))),
        }
    }

    /// A write of the shell itself against a domain's store (a donor's import runs in the shell), named `operation` in
    /// the audit row with `corr` as its cause. `work` returns its value and how many rows it wrote; its writes and the
    /// audit row are one transaction, and an error leaves neither.
    ///
    /// # Errors
    /// The domain has no store, the file could not be opened, or `work` or the database refused.
    pub fn shell_write<T>(
        &self,
        domain: &str,
        corr: &str,
        operation: &str,
        work: impl FnOnce(&Connection) -> Result<(T, u64), String>,
    ) -> Result<T, String> {
        let store = self.store(domain).ok_or_else(|| format!("the domain `{domain}` has no store"))?;
        let at = (self.clock)();
        self.with(store, |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let (value, rows) = work(&tx)?;
            tx.execute(
                "INSERT INTO broker_audit(at, domain, corr, operation, kind, rows) VALUES (?1, 'shell', ?2, ?3, 'write', ?4)",
                params![at, corr, operation, rows as i64],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(value)
        })
    }

    /// Moves what the write-ahead log of a domain's store holds into its file and empties the log: bytes overwritten in the file are then
    /// in neither.
    ///
    /// # Errors
    /// The domain has no store, the file could not be opened, or a reader kept the log in use.
    pub fn empty_log(&self, domain: &str) -> Result<(), String> {
        let store = self.store(domain).ok_or_else(|| format!("the domain `{domain}` has no store"))?;
        self.with(store, |conn| {
            let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0)).map_err(|e| e.to_string())?;
            if busy == 0 {
                Ok(())
            } else {
                Err(format!("the log of `{domain}` is in use"))
            }
        })
    }

    /// A read of the shell itself against a domain's store. It writes no audit row: nothing left the shell.
    ///
    /// # Errors
    /// The domain has no store, the file could not be opened, or `work` refused.
    pub fn shell_read<T>(&self, domain: &str, work: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
        let store = self.store(domain).ok_or_else(|| format!("the domain `{domain}` has no store"))?;
        let conn = self.reader(store)?;
        let conn = conn.lock().unwrap_or_else(PoisonError::into_inner);
        work(&conn)
    }

    /// The audit rows of a domain's file, oldest first.
    ///
    /// # Errors
    /// As [`Self::shell_read`].
    pub fn audit(&self, domain: &str) -> Result<Vec<AuditRow>, String> {
        self.shell_read(domain, |conn| {
            let mut statement =
                conn.prepare("SELECT at, domain, corr, operation, kind, rows FROM broker_audit ORDER BY seq").map_err(|e| e.to_string())?;
            let rows = statement
                .query_map([], |r| {
                    Ok(AuditRow {
                        at: r.get(0)?,
                        domain: r.get(1)?,
                        corr: r.get(2)?,
                        operation: r.get(3)?,
                        kind: r.get(4)?,
                        rows: r.get::<_, i64>(5)?.max(0) as u64,
                    })
                })
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            Ok(rows)
        })
    }

    /// Closes every file, for the quit. Whatever is asked afterwards is refused.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.open.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.readers.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.admitted().clear();
    }
}

/// Gives a store's file the name it has now. Nothing happens when `path` exists (it is opened, and a former file is left
/// alone), when none of `store.former_files` exists in `folder`, or when more than one does (which of them is the data
/// is not this function's to say). A rename that fails is the caller's error.
fn adopt_former_file(folder: &Path, path: &Path, store: &Store) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    let mut found = store.former_files.iter().filter(|name| folder.join(name).is_file());
    let (Some(former), None) = (found.next(), found.next()) else {
        return Ok(());
    };
    let from = folder.join(former);
    std::fs::rename(&from, path)
        .map_err(|e| format!("`{former}` could not be renamed to `{}` ({:?}); nothing was opened", store.file, e.kind()))?;
    // The write-ahead files belong to the name of their database: a database left with its log carries them along.
    for suffix in ["-wal", "-shm"] {
        let with = |p: &Path| {
            let mut name = p.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        let (old, new) = (with(&from), with(path));
        if old.exists() {
            std::fs::rename(&old, &new)
                .map_err(|e| format!("the `{suffix}` file of `{former}` could not be renamed ({:?}); nothing was opened", e.kind()))?;
        }
    }
    Ok(())
}

/// Opens a store's file in `folder`, with write-ahead logging, and brings its schema to the store crate's version. A
/// file that already holds an older version is copied beside itself first.
fn opened(folder: &Path, store: &Store) -> Result<Connection, String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("the data folder could not be made ({:?})", e.kind()))?;
    // A store may name an absolute file of its own (the mail, on the disk the person chose): its folder is made too.
    let path = folder.join(store.file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("the folder of `{}` could not be made ({:?})", store.file, e.kind()))?;
    }
    adopt_former_file(folder, &path, store)?;
    let mut conn = Connection::open(&path).map_err(|e| e.to_string())?;
    conn.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
    conn.execute_batch(AUDIT).map_err(|e| e.to_string())?;
    let have: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(|e| e.to_string())?;
    let want = store.migrations.len() as u32;
    if have > want {
        return Err(format!("`{}` is of schema version {have}; this application knows up to {want}", store.file));
    }
    if have == want {
        return Ok(conn);
    }
    if have > 0 {
        // A copy the migration cannot touch. One left whole by an attempt whose migration did not finish is the same data: it
        // stays. One that does not open as a database of this version is a copy that was interrupted while it was written
        // (seen: 741 MB starting with zero bytes, BUGS `B-database-copy-before-v3-does-not-open`): it is set aside under
        // another name, never deleted, and the copy is made again.
        let copy = folder.join(format!("{}.before-v{}", store.file, have + 1));
        if copy.exists() && !copy_is_whole(&copy, have) {
            set_aside(&copy)?;
        }
        if !copy.exists() {
            // Written under a name of its own and given its name only when whole, so a stop in the middle leaves no file that
            // passes for the copy. What an earlier stop left under that name is this function's own and is written again.
            let part = folder.join(format!("{}.before-v{}.part", store.file, have + 1));
            if part.exists() {
                std::fs::remove_file(&part).map_err(|e| format!("an unfinished copy could not be removed ({:?})", e.kind()))?;
            }
            conn.execute("VACUUM INTO ?1", params![part.to_string_lossy()])
                .map_err(|e| format!("the copy before the migration could not be made: {e}"))?;
            if !copy_is_whole(&part, have) {
                return Err(format!("the copy before the migration of `{}` does not open; nothing was migrated", store.file));
            }
            std::fs::rename(&part, &copy).map_err(|e| format!("the copy before the migration could not be named ({:?})", e.kind()))?;
        }
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for batch in &store.migrations[have as usize..] {
        tx.execute_batch(batch).map_err(|e| format!("a migration of `{}` failed: {e}", store.file))?;
    }
    tx.pragma_update(None, "user_version", want).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(conn)
}

/// Whether `path` opens as a database of schema version `version` whose tables can be listed. It reads the header and the
/// schema, not every page: a copy cut short after its first pages is not caught here, which is why a new copy is written
/// under another name and only renamed when `VACUUM INTO` has returned.
fn copy_is_whole(path: &Path, version: u32) -> bool {
    let Ok(conn) = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return false };
    let stamped: Result<u32, _> = conn.pragma_query_value(None, "user_version", |r| r.get(0));
    let listed: Result<i64, _> = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0));
    stamped.is_ok_and(|v| v == version) && listed.is_ok()
}

/// Moves a copy that does not open out of the way, under the first free of `<name>.unfinished`, `<name>.unfinished-2` …
/// It is never deleted here: whether anything in it is worth keeping is a person's call.
fn set_aside(copy: &Path) -> Result<(), String> {
    let name = copy.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    for n in 1..=9u32 {
        let aside = copy.with_file_name(if n == 1 { format!("{name}.unfinished") } else { format!("{name}.unfinished-{n}") });
        if !aside.exists() {
            return std::fs::rename(copy, &aside)
                .map_err(|e| format!("`{name}` does not open and could not be set aside ({:?})", e.kind()));
        }
    }
    Err(format!("`{name}` does not open and nine earlier ones are already set aside beside it; nothing was migrated"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ipc::serde_json::json;
    use std::sync::atomic::AtomicU32;

    /// A folder of this test, removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path =
                std::env::temp_dir().join(format!("casement-broker-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const NOTES_V1: &str = "CREATE TABLE note(text TEXT NOT NULL)";
    const NOTES_V2: &str = "ALTER TABLE note ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0";

    /// A toy store: `notes.count` reads, `notes.add` writes one row, `notes.add_then_fail` writes one and refuses.
    fn notes(conn: &Connection, operation: &str, params: &Value) -> Result<Ran, Refused> {
        let internal = |e: rusqlite::Error| Refused { code: Code::Internal, detail: e.to_string() };
        match operation {
            "notes.count" => {
                let n: i64 = conn.query_row("SELECT COUNT(*) FROM note", [], |r| r.get(0)).map_err(internal)?;
                Ok(Ran { body: json!({ "count": n }), rows: n as u64 })
            }
            "notes.add" | "notes.add_then_fail" => {
                let text = params["text"].as_str().ok_or(Refused { code: Code::Invalid, detail: "`text` is missing".into() })?;
                conn.execute("INSERT INTO note(text) VALUES (?1)", params![text]).map_err(internal)?;
                if operation == "notes.add_then_fail" {
                    return Err(Refused { code: Code::Conflict, detail: "refused after writing".into() });
                }
                Ok(Ran { body: Value::Null, rows: 1 })
            }
            _ => Err(Refused { code: Code::Unsupported, detail: "unknown".into() }),
        }
    }

    fn other(_: &Connection, _: &str, _: &Value) -> Result<Ran, Refused> {
        Ok(Ran { body: json!("other"), rows: 0 })
    }

    fn notes_store(migrations: &'static [&'static str]) -> Store {
        let operations = vec![
            Operation { name: "notes.count", write: false },
            Operation { name: "notes.add", write: true },
            Operation { name: "notes.add_then_fail", write: true },
        ];
        Store { domain: "notes", file: "notes.sqlite", former_files: &["old-notes.sqlite"], migrations, operations, run: notes }
    }

    fn broker_with(folder: &Folder, migrations: &'static [&'static str]) -> Broker {
        let other = Store {
            domain: "other",
            file: "other.sqlite",
            former_files: &[],
            migrations: &[],
            operations: vec![Operation { name: "other.read", write: false }],
            run: other,
        };
        Broker::new(folder.0.clone(), vec![notes_store(migrations), other], Box::new(|| "2026-11-21T10:00:00.000Z".to_owned()))
    }

    fn broker(folder: &Folder) -> Broker {
        broker_with(folder, &[NOTES_V1])
    }

    fn code<T: std::fmt::Debug>(r: Result<T, ErrorBody>) -> Code {
        r.expect_err("a refusal").code
    }

    #[test]
    fn an_admitted_request_runs_its_operation_and_leaves_an_audit_row_with_its_cause() {
        let folder = Folder::new();
        let b = broker(&folder);
        b.admit("ep-1", "notes").unwrap();
        assert_eq!(b.ask("notes", Some("ep-1"), "notes.add", &json!({ "text": "a" })).unwrap().rows, 1);
        assert_eq!(b.ask("notes", Some("ep-1"), "notes.count", &Value::Null).unwrap(), Ran { body: json!({ "count": 1 }), rows: 1 });
        let audit = b.audit("notes").unwrap();
        let row = |operation: &str, kind: &str| AuditRow {
            at: "2026-11-21T10:00:00.000Z".into(),
            domain: "notes".into(),
            corr: "ep-1".into(),
            operation: operation.into(),
            kind: kind.into(),
            rows: 1,
        };
        assert_eq!(audit, vec![row("notes.add", "write"), row("notes.count", "read")]);
    }

    #[test]
    fn a_request_with_no_cause_the_shell_issued_is_unrecorded() {
        let folder = Folder::new();
        let b = broker(&folder);
        assert_eq!(code(b.ask("notes", None, "notes.count", &Value::Null)), Code::Unrecorded);
        assert_eq!(code(b.ask("notes", Some(""), "notes.count", &Value::Null)), Code::Unrecorded);
        assert_eq!(code(b.ask("notes", Some("ep-nobody-issued"), "notes.count", &Value::Null)), Code::Unrecorded);
        b.admit("ep-1", "notes").unwrap();
        assert!(b.ask("notes", Some("ep-1"), "notes.count", &Value::Null).is_ok());
        b.release("ep-1");
        assert_eq!(
            code(b.ask("notes", Some("ep-1"), "notes.count", &Value::Null)),
            Code::Unrecorded,
            "a request that is over admits nothing"
        );
        assert_eq!(code(b.admit("", "notes")), Code::Unrecorded);
        assert_eq!(b.audit("notes").unwrap().len(), 1, "a refusal leaves no audit row");
    }

    #[test]
    fn a_domain_reaches_only_its_own_store_and_its_own_causes() {
        let folder = Folder::new();
        let b = broker(&folder);
        b.admit("ep-1", "notes").unwrap();
        b.admit("ep-2", "other").unwrap();
        // Another domain's operation, with one's own cause.
        assert_eq!(code(b.ask("notes", Some("ep-1"), "other.read", &Value::Null)), Code::Unauthorized);
        // One's own operation, with a cause issued to another domain.
        assert_eq!(code(b.ask("notes", Some("ep-2"), "notes.count", &Value::Null)), Code::Unauthorized);
        assert_eq!(code(b.ask("other", Some("ep-1"), "other.read", &Value::Null)), Code::Unauthorized);
        // A domain nobody gave a store.
        assert_eq!(code(b.ask("alpha", Some("ep-1"), "notes.count", &Value::Null)), Code::Unauthorized);
        assert_eq!(code(b.admit("ep-3", "alpha")), Code::Unauthorized);
        assert!(!folder.0.join("other.sqlite").exists(), "a refused request opens no file");
    }

    #[test]
    fn an_operation_nobody_declared_is_unsupported_and_never_reaches_the_store_crate() {
        let folder = Folder::new();
        let b = broker(&folder);
        b.admit("ep-1", "notes").unwrap();
        for name in ["notes.drop", "SELECT * FROM note", "../other.sqlite", ""] {
            assert_eq!(code(b.ask("notes", Some("ep-1"), name, &Value::Null)), Code::Unsupported, "{name}");
        }
        assert!(b.audit("notes").unwrap().is_empty());
    }

    #[test]
    fn an_operation_that_refuses_after_writing_leaves_no_row_and_no_audit_row() {
        let folder = Folder::new();
        let b = broker(&folder);
        b.admit("ep-1", "notes").unwrap();
        assert_eq!(code(b.ask("notes", Some("ep-1"), "notes.add_then_fail", &json!({ "text": "a" }))), Code::Conflict);
        assert_eq!(code(b.ask("notes", Some("ep-1"), "notes.add", &json!({}))), Code::Invalid);
        assert_eq!(b.ask("notes", Some("ep-1"), "notes.count", &Value::Null).unwrap().body, json!({ "count": 0 }));
        assert_eq!(b.audit("notes").unwrap().len(), 1, "only the count ran");
    }

    #[test]
    fn the_shell_s_own_write_is_one_transaction_with_its_audit_row() {
        let folder = Folder::new();
        let b = broker(&folder);
        let add = |conn: &Connection| {
            conn.execute("INSERT INTO note(text) VALUES ('brought')", []).map(|n| ((), n as u64)).map_err(|e| e.to_string())
        };
        b.shell_write("notes", "import:donor", "import", add).unwrap();
        let failed: Result<(), String> = b.shell_write("notes", "import:donor", "import", |conn| {
            add(conn)?;
            Err("stopped".to_owned())
        });
        assert_eq!(failed, Err("stopped".to_owned()));
        assert_eq!(
            b.shell_read("notes", |conn| conn
                .query_row("SELECT COUNT(*) FROM note", [], |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string()))
                .unwrap(),
            1
        );
        let audit = b.audit("notes").unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(
            (audit[0].domain.as_str(), audit[0].corr.as_str(), audit[0].operation.as_str(), audit[0].kind.as_str(), audit[0].rows),
            ("shell", "import:donor", "import", "write", 1)
        );
        assert!(b.shell_write("alpha", "c", "import", |_| Ok(((), 0))).is_err());
    }

    #[test]
    fn the_file_is_made_at_the_first_use_in_the_broker_s_folder_and_migrated_once() {
        let folder = Folder::new();
        {
            let b = broker(&folder);
            assert!(!folder.0.exists(), "nothing is opened before something is asked");
            b.admit("ep-1", "notes").unwrap();
            b.ask("notes", Some("ep-1"), "notes.add", &json!({ "text": "kept" })).unwrap();
            assert!(folder.0.join("notes.sqlite").exists());
            b.close();
            assert_eq!(code(b.ask("notes", Some("ep-1"), "notes.count", &Value::Null)), Code::Unrecorded, "a closed broker admits nothing");
            assert!(b.audit("notes").is_err());
        }
        // The same version again: the table is not made a second time and the row is still there.
        let b = broker(&folder);
        b.admit("ep-2", "notes").unwrap();
        assert_eq!(b.ask("notes", Some("ep-2"), "notes.count", &Value::Null).unwrap().body, json!({ "count": 1 }));
        assert!(!folder.0.join("notes.sqlite.before-v2").exists(), "no migration, no copy");
    }

    #[test]
    fn a_file_of_an_older_version_is_copied_then_migrated() {
        let folder = Folder::new();
        {
            let b = broker(&folder);
            b.admit("ep-1", "notes").unwrap();
            b.ask("notes", Some("ep-1"), "notes.add", &json!({ "text": "old" })).unwrap();
            b.close();
        }
        let b = broker_with(&folder, &[NOTES_V1, NOTES_V2]);
        let pinned: i64 =
            b.shell_read("notes", |conn| conn.query_row("SELECT pinned FROM note", [], |r| r.get(0)).map_err(|e| e.to_string())).unwrap();
        assert_eq!(pinned, 0, "the second migration ran over the old row");
        let copy = Connection::open(folder.0.join("notes.sqlite.before-v2")).unwrap();
        assert_eq!(copy.query_row("SELECT text FROM note", [], |r| r.get::<_, String>(0)).unwrap(), "old");
        assert!(copy.prepare("SELECT pinned FROM note").is_err(), "the copy is the file as it was");
        assert_eq!(copy.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0)).unwrap(), 1);
    }

    #[test]
    fn a_copy_that_does_not_open_is_set_aside_and_made_again_and_a_whole_one_stays() {
        let folder = Folder::new();
        {
            let b = broker(&folder);
            b.admit("ep-1", "notes").unwrap();
            b.ask("notes", Some("ep-1"), "notes.add", &json!({ "text": "old" })).unwrap();
            b.close();
        }
        // What an interrupted copy left (the case seen: a file of zero bytes where the header should be), and an unfinished
        // part of an earlier attempt.
        let copy = folder.0.join("notes.sqlite.before-v2");
        std::fs::write(&copy, vec![0u8; 8192]).unwrap();
        std::fs::write(folder.0.join("notes.sqlite.before-v2.part"), b"half").unwrap();
        {
            let b = broker_with(&folder, &[NOTES_V1, NOTES_V2]);
            assert_eq!(only_note(&b), "old", "the migration ran over the row");
            b.close();
        }
        assert_eq!(std::fs::read(folder.0.join("notes.sqlite.before-v2.unfinished")).unwrap(), vec![0u8; 8192], "set aside, not deleted");
        assert!(!folder.0.join("notes.sqlite.before-v2.part").exists(), "the part became the copy");
        let made = Connection::open(&copy).unwrap();
        assert_eq!(made.query_row("SELECT text FROM note", [], |r| r.get::<_, String>(0)).unwrap(), "old");
        assert_eq!(made.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0)).unwrap(), 1);
        drop(made);
        // The checks themselves: a whole copy of the version, the same copy asked for another version, bytes that are no database.
        assert!(copy_is_whole(&copy, 1));
        assert!(!copy_is_whole(&copy, 2), "a copy of another version is not this migration's");
        assert!(!copy_is_whole(&folder.0.join("notes.sqlite.before-v2.unfinished"), 1));
        assert!(!copy_is_whole(&folder.0.join("absent"), 1));
    }

    /// A file of the toy store holding one note, closed, under `name` in `folder`.
    fn write_notes_file(folder: &Folder, name: &str, text: &str) {
        std::fs::create_dir_all(&folder.0).unwrap();
        let conn = Connection::open(folder.0.join(name)).unwrap();
        conn.execute_batch(NOTES_V1).unwrap();
        conn.execute("INSERT INTO note(text) VALUES (?1)", params![text]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
    }

    fn only_note(b: &Broker) -> String {
        b.shell_read("notes", |conn| conn.query_row("SELECT text FROM note", [], |r| r.get(0)).map_err(|e| e.to_string())).unwrap()
    }

    #[test]
    fn a_store_whose_folder_holds_only_the_former_file_opens_under_the_new_name_with_its_rows() {
        let folder = Folder::new();
        write_notes_file(&folder, "old-notes.sqlite", "kept");
        let b = broker(&folder);
        assert_eq!(only_note(&b), "kept");
        assert!(folder.0.join("notes.sqlite").is_file());
        assert!(!folder.0.join("old-notes.sqlite").exists(), "the file was renamed, not copied");
    }

    #[test]
    fn with_both_files_the_current_one_is_used_and_the_former_one_is_left_alone() {
        let folder = Folder::new();
        write_notes_file(&folder, "old-notes.sqlite", "former");
        write_notes_file(&folder, "notes.sqlite", "current");
        let b = broker(&folder);
        assert_eq!(only_note(&b), "current");
        let former = Connection::open(folder.0.join("old-notes.sqlite")).unwrap();
        assert_eq!(former.query_row("SELECT text FROM note", [], |r| r.get::<_, String>(0)).unwrap(), "former");
    }

    #[test]
    fn with_neither_file_the_current_one_is_created() {
        let folder = Folder::new();
        let b = broker(&folder);
        b.shell_read("notes", |_| Ok(())).unwrap();
        assert!(folder.0.join("notes.sqlite").is_file());
        assert!(!folder.0.join("old-notes.sqlite").exists());
    }

    /// Windows refuses to rename a file another connection holds open (SQLite does not share deletion), which is how a
    /// rename that fails is made here.
    #[cfg(windows)]
    #[test]
    fn a_rename_that_fails_is_an_error_told_to_the_caller_and_nothing_is_opened() {
        let folder = Folder::new();
        write_notes_file(&folder, "old-notes.sqlite", "kept");
        let held = Connection::open(folder.0.join("old-notes.sqlite")).unwrap();
        held.query_row("SELECT COUNT(*) FROM note", [], |r| r.get::<_, i64>(0)).unwrap();
        let b = broker(&folder);
        let error = b.shell_read("notes", |_| Ok(())).unwrap_err();
        assert!(error.contains("could not be renamed"), "{error}");
        assert!(folder.0.join("old-notes.sqlite").is_file());
        assert!(!folder.0.join("notes.sqlite").exists());
    }

    #[test]
    fn a_file_of_a_newer_version_is_not_opened() {
        let folder = Folder::new();
        {
            let b = broker_with(&folder, &[NOTES_V1, NOTES_V2]);
            b.shell_read("notes", |_| Ok(())).unwrap();
            b.close();
        }
        let b = broker(&folder);
        b.admit("ep-1", "notes").unwrap();
        let e = b.ask("notes", Some("ep-1"), "notes.count", &Value::Null).unwrap_err();
        assert_eq!(e.code, Code::Internal);
        assert!(e.detail.contains("schema version 2"), "{}", e.detail);
    }

    /// A read waits for no write in progress, of its own domain or another (B-mail-answers-slowly-during-sync: `/mail`
    /// took about 5 minutes to count while the mail sync wrote its batches).
    #[test]
    fn a_read_answers_while_a_write_of_the_same_domain_is_in_progress() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let folder = Folder::new();
        let b = broker(&folder);
        b.shell_read("notes", |_| Ok(())).unwrap();
        let (inside, writing) = channel();
        let (release, released) = channel::<()>();
        let (answered, answer) = channel();
        std::thread::scope(|s| {
            let (b, store) = (&b, b.store("notes").unwrap());
            s.spawn(move || {
                b.with(store, |conn| {
                    conn.execute("INSERT INTO note(text) VALUES ('held')", []).map_err(|e| e.to_string())?;
                    inside.send(()).unwrap();
                    released.recv().unwrap();
                    Ok(())
                })
                .unwrap();
            });
            writing.recv().unwrap();
            s.spawn(move || {
                let n = b.shell_read("notes", |conn| {
                    conn.query_row("SELECT COUNT(*) FROM note", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())
                });
                let _ = answered.send(n);
            });
            let got = answer.recv_timeout(Duration::from_secs(5));
            release.send(()).unwrap();
            assert!(matches!(got, Ok(Ok(_))), "the read did not answer while the write held its closure: {got:?}");
        });
        let other = b.shell_read("other", |_| Ok(()));
        assert!(other.is_ok());
    }
}
