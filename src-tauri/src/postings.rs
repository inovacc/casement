//! `/postings`: the saved postings of Job Search, read through the `jobs` domain's runtime (slice P3a).
//!
//! The path of one read, end to end: this command opens an episode in the audit history and a step in it (who asked,
//! which request); the episode's id is the request's correlation id, which the broker admits for the `jobs` domain;
//! the supervisor sends `postings.saved.list` to that domain's runtime, starting it when it has no process; the
//! runtime asks the shell for the stored operation with the same id; the broker runs it and writes its audit row; the
//! page goes back the same way; the step ends with the counts and the id is released. Nothing is read when the
//! history cannot record the step. No word of a posting is written to the history or to a log.

use std::sync::Arc;
use std::time::Duration;

use broker::Broker;
use ipc::{Code, ErrorBody};
use jobs_contract::{DOMAIN, SAVED_LIST};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::history::{Actor, History, NewStep};

/// How long the read may take, the start of the runtime included.
const DEADLINE: Duration = Duration::from_secs(15);
/// The step's label key in the history: the domain and the request.
const LABEL_KEY: &str = "jobs/postings.saved.list";
const LABEL_TEXT: &str = "Job Search: read the saved postings";
const OBJECT_KIND: &str = "saved-postings";

/// The person, as the actor of a step they asked for by hand.
fn person() -> Actor {
    Actor { kind: "person".into(), id: "person".into(), name: "You".into() }
}

/// What the person reads when the read was refused. Plain words; the code is kept for whoever looks further.
fn said(e: &ErrorBody) -> String {
    match e.code {
        Code::Deadline => "Job Search did not answer in time. Try /postings again.".to_owned(),
        Code::Busy => "Job Search is busy. Try /postings again in a moment.".to_owned(),
        Code::Disconnected => format!("Job Search's runtime is not available: {}.", e.detail),
        _ => format!("The saved postings could not be read ({:?}): {}.", e.code, e.detail),
    }
}

fn code_word(code: Code) -> String {
    serde_json::to_value(code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "internal".to_owned())
}

/// One recorded read: the episode and its step are written before `ask` runs, `ask` gets the episode's id as the
/// correlation id the broker admits, and the step ends with the counts or the refusal's code.
///
/// The id is given back when the read ends, an unwinding included (`tools::Admitted`). With the page comes a sentence
/// when the step's end or the episode's could not be written: the page is shown all the same and the gap is said.
///
/// # Errors
/// What the person reads: the history could not record the step (nothing was asked), or the read was refused.
pub(crate) fn recorded_read(
    history: &History,
    broker: &Broker,
    body: Value,
    ask: impl FnOnce(&str, Value) -> Result<Value, ErrorBody>,
) -> Result<(Value, Option<String>), String> {
    let unrecorded = |e: String| format!("The history could not record this read, so nothing was read: {e}");
    let episode = history.open_episode("request", "person", SAVED_LIST, chrono::Utc::now()).map_err(unrecorded)?;
    let actor = person();
    let begun = history.begin_step(
        &NewStep { episode: &episode, label_key: LABEL_KEY, label_text: LABEL_TEXT, actor: &actor, object_kind: Some(OBJECT_KIND) },
        chrono::Utc::now(),
    );
    let step = match begun {
        Ok(step) => step,
        Err(e) => {
            let _ = history.close_episode(&episode, "failed", Some(crate::history::STEP_UNRECORDED), None, chrono::Utc::now());
            return Err(unrecorded(e));
        }
    };
    // The guard gives the id back at the end of this statement, whatever `ask` does.
    let outcome = crate::tools::Admitted::new(broker, &episode, DOMAIN).and_then(|_admitted| ask(&episode, body));
    match outcome {
        Ok(page) => {
            // Counts only: how many postings exist and how many this page read.
            let counts = json!({ "found": page["total"].as_u64().unwrap_or(0), "read": page["postings"].as_array().map_or(0, Vec::len) });
            let ended = history.end_step(&step, "ok", None, Some(&counts), chrono::Utc::now());
            let closed = history.close_episode(&episode, "done", None, None, chrono::Utc::now());
            Ok((page, crate::tools::unfinished(&[ended, closed])))
        }
        Err(e) => {
            let code = code_word(e.code);
            let ended = history.end_step(&step, "failed", Some(&code), None, chrono::Utc::now());
            let closed = history.close_episode(&episode, "failed", Some(&code), None, chrono::Utc::now());
            let note = crate::tools::unfinished(&[ended, closed]).map(|note| format!(" {note}")).unwrap_or_default();
            Err(format!("{}{note}", said(&e)))
        }
    }
}

fn list(app: &AppHandle, limit: Option<u32>, after: Option<Value>) -> Result<Value, String> {
    let shared = app.try_state::<crate::history::Shared>().ok_or("The application is still starting. Try /postings again in a moment.")?;
    let history = shared.0.as_ref().map_err(|e| format!("The history is not available, so nothing was read: {e}"))?;
    let broker = app.try_state::<Arc<Broker>>().ok_or("The application's stores are not ready.")?;
    let supervisor =
        app.try_state::<crate::supervisor::Supervisor>().ok_or("The application is still starting. Try /postings again in a moment.")?;
    let mut body = serde_json::Map::new();
    if let Some(limit) = limit {
        body.insert("limit".into(), json!(limit));
    }
    if let Some(after) = after.filter(|a| !a.is_null()) {
        body.insert("after".into(), after);
    }
    let (page, history_note) =
        recorded_read(history, &broker, Value::Object(body), |corr, body| supervisor.request(DOMAIN, SAVED_LIST, body, corr, DEADLINE))?;
    Ok(json!({ "page": page, "history": history_note }))
}

/// `/postings [more]`: one page of the saved postings, newest first, with the count of all of them. `after` is the
/// `next` of the page before.
#[tauri::command]
pub(crate) async fn postings_list(app: AppHandle, limit: Option<u32>, after: Option<Value>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || list(&app, limit, after)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};
    use jobs_contract::SAVED_PAGE;

    fn history(folder: &TestFolder) -> History {
        std::fs::create_dir_all(&folder.0).unwrap();
        History::open(&folder.0.join("history.sqlite")).expect("a history")
    }

    /// The steps of the one episode of today, as `/history` gives them.
    fn steps(history: &History) -> (Value, Vec<Value>) {
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let listing = history.list(&day).unwrap();
        let episode = listing["episodes"][0].clone();
        let steps = episode["steps"].as_array().cloned().unwrap_or_default();
        (episode, steps)
    }

    #[test]
    fn a_read_is_recorded_before_it_runs_and_its_cause_is_the_broker_s_audit_row() {
        let folder = TestFolder::new("postings");
        let (history, broker) = (history(&folder), broker_in(folder.0.join("data")));
        let mut cause = String::new();
        // The runtime's part, played here: it asks the broker with the id it was given.
        let (page, note) = recorded_read(&history, &broker, json!({ "limit": 5 }), |corr, body| {
            cause = corr.to_owned();
            let (_, running) = steps(&history);
            assert_eq!(running[0]["status"], "running", "the step was written before the read ran");
            broker.ask(DOMAIN, Some(corr), SAVED_PAGE, &body).map(|ran| ran.body)
        })
        .unwrap();
        assert_eq!((page, note), (json!({ "postings": [], "total": 0 }), None));
        let (episode, steps) = steps(&history);
        assert_eq!(
            (episode["id"].as_str(), episode["kind"].as_str(), episode["outcome"].as_str()),
            (Some(cause.as_str()), Some("request"), Some("done"))
        );
        assert_eq!(steps.len(), 1);
        assert_eq!(
            (steps[0]["status"].as_str(), steps[0]["label_key"].as_str(), steps[0]["actor"]["kind"].as_str()),
            (Some("ok"), Some(LABEL_KEY), Some("person"))
        );
        assert_eq!(steps[0]["counts"], json!({ "found": 0, "read": 0 }));
        let audit = broker.audit(DOMAIN).unwrap();
        assert_eq!((audit.len(), audit[0].corr.as_str(), audit[0].operation.as_str()), (1, cause.as_str(), SAVED_PAGE));
        // The read is over: its id admits nothing more.
        assert_eq!(broker.ask(DOMAIN, Some(&cause), SAVED_PAGE, &Value::Null).unwrap_err().code, Code::Unrecorded);
    }

    #[test]
    fn a_refused_read_ends_its_step_failed_with_the_code_and_says_it_in_plain_words() {
        let folder = TestFolder::new("postings");
        let (history, broker) = (history(&folder), broker_in(folder.0.join("data")));
        let said = recorded_read(&history, &broker, Value::Null, |_, _| {
            Err(ErrorBody { code: Code::Deadline, retryable: true, detail: "x".into() })
        })
        .unwrap_err();
        assert_eq!(said, "Job Search did not answer in time. Try /postings again.");
        let (episode, steps) = steps(&history);
        assert_eq!((episode["outcome"].as_str(), episode["code"].as_str()), (Some("failed"), Some("deadline")));
        assert_eq!((steps[0]["status"].as_str(), steps[0]["code"].as_str()), (Some("failed"), Some("deadline")));
        assert!(broker.audit(DOMAIN).unwrap().is_empty());
    }

    /// Independent review of P4, the sibling of the tool route: a read that panics still gives its id back.
    #[test]
    fn a_read_that_panics_still_gives_its_id_back() {
        let folder = TestFolder::new("postings");
        let (history, broker) = (history(&folder), broker_in(folder.0.join("data")));
        let cause = std::cell::RefCell::new(String::new());
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            recorded_read(&history, &broker, Value::Null, |corr, _| {
                *cause.borrow_mut() = corr.to_owned();
                panic!("played: the read panics")
            })
        }));
        assert!(unwound.is_err(), "the panic went through");
        let cause = cause.borrow().clone();
        assert!(!cause.is_empty());
        assert_eq!(
            broker.ask(DOMAIN, Some(&cause), SAVED_PAGE, &Value::Null).unwrap_err().code,
            Code::Unrecorded,
            "the id admits nothing after the unwinding"
        );
    }

    /// The sibling of the tool call by hand: a read whose record cannot be finished still gives its page, and says so.
    #[test]
    fn a_read_whose_history_cannot_be_completed_says_so_with_its_page() {
        let folder = TestFolder::new("postings");
        let (history, broker) = (history(&folder), broker_in(folder.0.join("data")));
        let file = folder.0.join("history.sqlite");
        let (page, note) = recorded_read(&history, &broker, Value::Null, |corr, body| {
            // The history's file loses its step table while the read runs: the step's end cannot be written.
            let _ = rusqlite::Connection::open(&file).unwrap().execute_batch("ALTER TABLE step RENAME TO step_gone;");
            broker.ask(DOMAIN, Some(corr), SAVED_PAGE, &body).map(|ran| ran.body)
        })
        .unwrap();
        assert_eq!(page["total"], 0, "the page is still given");
        assert!(note.is_some_and(|n| n.starts_with("The history could not be completed")));
    }

    #[test]
    fn a_refusal_s_code_is_one_lower_case_word_in_the_history_and_in_what_is_said() {
        assert_eq!(code_word(Code::NotFound), "not_found");
        let e = ErrorBody { code: Code::Unrecorded, retryable: false, detail: "no cause".into() };
        assert_eq!(said(&e), "The saved postings could not be read (Unrecorded): no cause.");
    }
}
