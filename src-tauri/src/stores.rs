//! The shell's side of the domains' stores (`docs/designs/platform-architecture.md`, "Persistence"; ADR 0003): the
//! broker is made here with each store crate's entry, and what a runtime asks the shell is answered here.
//!
//! A runtime may ask the shell for one thing in this version, `store`: a stored operation of its own domain, by name,
//! with typed parameters. The domain is the one of the pipe the frame came on (the supervisor passes it); nothing in
//! the frame can name another. No SQL text and no path is taken: a body with any member other than `operation` and
//! `params` is refused.

use std::path::PathBuf;

use broker::{Broker, Operation, Ran, Refused, Store};
use ipc::runtime::STORE;
use ipc::{Code, Envelope, ErrorBody};
use serde_json::Value;
use tauri::{AppHandle, Manager};

/// The folder of the domains' database files, inside the application's data folder.
const FOLDER: &str = "data";

/// The `jobs` store crate's entry, in the broker's terms.
fn jobs_run(conn: &rusqlite::Connection, operation: &str, params: &Value) -> Result<Ran, Refused> {
    use jobs_store::Failure;
    match jobs_store::run(conn, operation, params) {
        Ok((body, rows)) => Ok(Ran { body, rows }),
        Err(Failure::Unknown) => {
            Err(Refused { code: Code::Unsupported, detail: format!("the store of jobs has no operation named `{operation}`") })
        }
        Err(Failure::Invalid(detail)) => Err(Refused { code: Code::Invalid, detail }),
        Err(Failure::Internal(detail)) => Err(Refused { code: Code::Internal, detail }),
    }
}

/// The domain name of the person's mail store: the shell reads and writes it, no runtime asks it.
pub(crate) const MAIL: &str = "mail";

/// Where the application keeps the mail (operator, 2026-11-25): its own file, beside nothing of the broker's folder:
/// `database.sqlite` in the data root (`paths.rs`; `D:\casement\database.sqlite` on the operator's machine). The broker makes the
/// file's folder when it opens it (`crates/broker/src/lib.rs:300`).
pub(crate) fn mail_file() -> PathBuf {
    crate::paths::data(&["database.sqlite"])
}

/// [`mail_file`] as the `&'static str` the broker's `Store::file` takes: built once, kept for the life of the process. A path that
/// is not valid Unicode is not representable there; the lossy form is used and the broker would open that one.
fn mail_file_static() -> &'static str {
    static FILE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FILE.get_or_init(|| mail_file().to_string_lossy().into_owned())
}

/// The mail store has no stored operation a runtime may ask.
fn mail_run(_conn: &rusqlite::Connection, operation: &str, _params: &Value) -> Result<Ran, Refused> {
    Err(Refused { code: Code::Unsupported, detail: format!("the store of mail has no operation named `{operation}`") })
}

/// The applications' state store has no stored operation a runtime may ask.
fn apps_run(_conn: &rusqlite::Connection, operation: &str, _params: &Value) -> Result<Ran, Refused> {
    Err(Refused { code: Code::Unsupported, detail: format!("the store of apps has no operation named `{operation}`") })
}

/// The pages' calls have no stored operation a runtime may ask.
fn calls_run(_conn: &rusqlite::Connection, operation: &str, _params: &Value) -> Result<Ran, Refused> {
    Err(Refused { code: Code::Unsupported, detail: format!("the store of calls has no operation named `{operation}`") })
}

/// Every domain's store, the mail kept in `mail_file` (absolute, or a name inside the broker's folder). A new domain is
/// one more entry here.
fn stores(mail_file: &'static str) -> Vec<Store> {
    vec![
        Store {
            domain: jobs_contract::DOMAIN,
            file: jobs_store::FILE,
            former_files: jobs_store::FORMER_FILES,
            migrations: jobs_store::MIGRATIONS,
            operations: jobs_contract::STORED_OPERATIONS.iter().map(|o| Operation { name: o.name, write: o.write }).collect(),
            run: jobs_run,
        },
        Store {
            domain: MAIL,
            file: mail_file,
            former_files: &[],
            migrations: mail_store::MIGRATIONS,
            operations: Vec::new(),
            run: mail_run,
        },
        Store {
            domain: crate::app_state::DOMAIN,
            file: crate::app_state::FILE,
            former_files: &[],
            migrations: crate::app_state::MIGRATIONS,
            operations: Vec::new(),
            run: apps_run,
        },
        Store {
            domain: crate::calls::DOMAIN,
            file: crate::calls::FILE,
            former_files: &[],
            migrations: crate::calls::MIGRATIONS,
            operations: Vec::new(),
            run: calls_run,
        },
    ]
}

/// The broker over `folder`, the mail kept in that folder too (tests). It opens no file until something is asked.
#[cfg(test)]
pub(crate) fn broker_in(folder: PathBuf) -> Broker {
    Broker::new(folder, stores(mail_store::FILE), Box::new(|| crate::history::stamp(chrono::Utc::now())))
}

/// The broker of this application: its files are `<app data>/data/<domain>.sqlite`, and the mail is [`mail_file`].
pub(crate) fn broker_of(app: &AppHandle) -> Result<Broker, String> {
    let folder = app.path().app_data_dir().map_err(|e| e.to_string())?.join(FOLDER);
    Ok(Broker::new(folder, stores(mail_file_static()), Box::new(|| crate::history::stamp(chrono::Utc::now()))))
}

fn refusal(code: Code, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable: false, detail: detail.into() }
}

/// The answer to what the runtime of `domain` asked the shell with `frame`.
///
/// # Errors
/// `unauthorized` for anything but `store`; `invalid` for a body that is not `{operation, params}`; or the broker's
/// refusal (`unrecorded`, `unauthorized`, `unsupported`, the store's own).
pub(crate) fn answer(broker: &Broker, domain: &str, frame: &Envelope) -> Result<Value, ErrorBody> {
    match frame.name.as_deref() {
        Some(STORE) => {}
        Some(other) => {
            return Err(refusal(
                Code::Unauthorized,
                format!("the domain `{domain}` may ask the shell for `{STORE}` only; `{other}` is not granted"),
            ))
        }
        None => return Err(refusal(Code::Invalid, "a request needs a name")),
    }
    let members =
        frame.body.as_object().ok_or_else(|| refusal(Code::Invalid, format!("the body of `{STORE}` is `{{operation, params}}`")))?;
    if let Some(extra) = members.keys().find(|k| *k != "operation" && *k != "params") {
        return Err(refusal(Code::Invalid, format!("`{STORE}` takes an operation's name and its parameters; `{extra}` is neither")));
    }
    let operation = members
        .get("operation")
        .and_then(Value::as_str)
        .ok_or_else(|| refusal(Code::Invalid, format!("`{STORE}` needs the name of a stored operation")))?;
    let params = members.get("params").unwrap_or(&Value::Null);
    broker.ask(domain, frame.corr.as_deref(), operation, params).map(|ran| ran.body)
}

/// A folder of one test, removed when the test ends.
#[cfg(test)]
pub(crate) struct TestFolder(pub PathBuf);

#[cfg(test)]
impl TestFolder {
    pub(crate) fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path =
            std::env::temp_dir().join(format!("casement-{name}-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }
}

#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ipc::Kind;
    use jobs_contract::{DOMAIN, SAVED_PAGE};
    use serde_json::json;

    fn asked(name: &str, corr: Option<&str>, body: Value) -> Envelope {
        Envelope { name: Some(name.to_owned()), corr: corr.map(str::to_owned), body, ..Envelope::new(Kind::Request, 1) }
    }

    fn page(limit: u32) -> Value {
        json!({ "operation": SAVED_PAGE, "params": { "limit": limit } })
    }

    fn code(outcome: Result<Value, ErrorBody>) -> Code {
        outcome.expect_err("a refusal").code
    }

    #[test]
    fn the_runtime_of_jobs_reads_its_saved_postings_with_a_cause_the_shell_issued() {
        let folder = TestFolder::new("stores");
        let broker = broker_in(folder.0.clone());
        broker.admit("ep-5", DOMAIN).unwrap();
        let got = answer(&broker, DOMAIN, &asked(STORE, Some("ep-5"), page(10))).unwrap();
        assert_eq!(got, json!({ "postings": [], "total": 0 }));
        assert!(folder.0.join("jobs.sqlite").is_file(), "the file is the broker's, in its folder");
        let audit = broker.audit(DOMAIN).unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(
            (audit[0].domain.as_str(), audit[0].corr.as_str(), audit[0].operation.as_str(), audit[0].kind.as_str(), audit[0].rows),
            (DOMAIN, "ep-5", SAVED_PAGE, "read", 0)
        );
        assert!(audit[0].at.ends_with('Z'), "the shell's clock stamped it: {}", audit[0].at);
    }

    #[test]
    fn a_question_with_no_cause_or_a_cause_nobody_issued_is_unrecorded() {
        let folder = TestFolder::new("stores");
        let broker = broker_in(folder.0.clone());
        assert_eq!(code(answer(&broker, DOMAIN, &asked(STORE, None, page(10)))), Code::Unrecorded);
        assert_eq!(code(answer(&broker, DOMAIN, &asked(STORE, Some("ep-made-up"), page(10)))), Code::Unrecorded);
        broker.admit("ep-5", DOMAIN).unwrap();
        broker.release("ep-5");
        assert_eq!(code(answer(&broker, DOMAIN, &asked(STORE, Some("ep-5"), page(10)))), Code::Unrecorded);
        assert!(!folder.0.exists(), "nothing was opened for a refused question");
    }

    #[test]
    fn another_domain_reaches_no_operation_of_jobs() {
        let folder = TestFolder::new("stores");
        let broker = broker_in(folder.0.clone());
        broker.admit("ep-5", DOMAIN).unwrap();
        // The pipe is another domain's: the same frame, cause included, is refused.
        assert_eq!(code(answer(&broker, "alpha", &asked(STORE, Some("ep-5"), page(10)))), Code::Unauthorized);
        assert!(!folder.0.exists());
    }

    #[test]
    fn anything_but_a_stored_operation_by_name_is_refused() {
        let folder = TestFolder::new("stores");
        let broker = broker_in(folder.0.clone());
        broker.admit("ep-5", DOMAIN).unwrap();
        // A capability nobody granted.
        for name in ["secret", "page", "net", "blob", "sql"] {
            assert_eq!(code(answer(&broker, DOMAIN, &asked(name, Some("ep-5"), page(10)))), Code::Unauthorized, "{name}");
        }
        // An operation the contract does not have.
        for operation in ["saved_postings.delete", "SELECT * FROM saved_posting", "..\\history\\history.sqlite"] {
            let body = json!({ "operation": operation, "params": null });
            assert_eq!(code(answer(&broker, DOMAIN, &asked(STORE, Some("ep-5"), body))), Code::Unsupported, "{operation}");
        }
        // SQL text, a path, or no name at all.
        for body in [
            json!({ "operation": SAVED_PAGE, "sql": "SELECT 1" }),
            json!({ "operation": SAVED_PAGE, "path": "C:\\x.sqlite" }),
            json!({ "params": {} }),
            json!("saved_postings.page"),
            json!({ "operation": 7 }),
        ] {
            assert_eq!(code(answer(&broker, DOMAIN, &asked(STORE, Some("ep-5"), body.clone()))), Code::Invalid, "{body}");
        }
        // Parameters that are not the operation's.
        assert_eq!(
            code(answer(&broker, DOMAIN, &asked(STORE, Some("ep-5"), json!({ "operation": SAVED_PAGE, "params": { "limit": 0 } })))),
            Code::Invalid
        );
        assert_eq!(
            code(answer(&broker, DOMAIN, &asked(STORE, Some("ep-5"), json!({ "operation": SAVED_PAGE, "params": { "where": "1=1" } })))),
            Code::Invalid
        );
        assert!(broker.audit(DOMAIN).unwrap().is_empty(), "none of them left an audit row");
    }
}
