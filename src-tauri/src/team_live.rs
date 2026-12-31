//! What Lumi's agents do now and what they did, for the section of her panel that stays open (operator: "Quiero una sección
//! donde ... se pueda monitorear qué están haciendo los agentes, si están parados o no"; BACKLOG B-161).
//!
//! An agent works while one of its jobs runs (`schedule.rs`), while one of its tools runs, and while a question routed to it is
//! answered (the marks of `team.rs`). Its history is the runs of its jobs (`application_run`, those Casement started by itself)
//! and a row of `agent_call` for each tool and each answer: the step's name, when, and the code of a failure. Nothing an agent
//! read is in either, and a mail job's senders and subjects are left out of what is told here.
//!
//! The panel is told the whole list at each change, and again every [`AGAIN`] while an agent works, so a row never goes on
//! saying that one works on old news. The words are the panel's side (`src/agent-states.ts`).

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use broker::Broker;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_state::DOMAIN;
use crate::history::stamp;
use crate::schedule::Job;
use crate::team::{Member, Work};

/// The event with every agent's state.
const TOLD: &str = "agent-states";
/// How often it is told again while an agent works. The panel stops believing "working" after 90 seconds without a word.
const AGAIN: Duration = Duration::from_secs(25);
/// How long changes that come together are waited for.
const GATHER: Duration = Duration::from_millis(200);
/// How many steps of an agent's past are given, the newest ones.
const PAST: u32 = 50;
/// How much of a job's result is given.
const DETAIL: usize = 200;
const CALLED: &str = "agent.called";
/// A tool's own code that is not one is told as this.
const FAILED: &str = "tool.failed";

/// One step an agent ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Past {
    at: String,
    /// The tool, the job's command, or `agent_answer`.
    step: String,
    /// `done`, `failed` or `stopped`.
    outcome: &'static str,
    /// The code of a tool or of an answer that failed.
    code: Option<String>,
    /// What a job answered.
    detail: Option<String>,
}

/// One agent now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Live {
    id: String,
    /// Whether the person made it.
    made: bool,
    does: String,
    /// `working`, `idle` or `archived`.
    state: &'static str,
    since: Option<String>,
    /// The step it is on, when it works.
    step: Option<String>,
    /// Why it is archived, in the words of the person who archived it.
    why: Option<String>,
    last: Option<Past>,
    next: Option<String>,
}

/// Every agent, and when that was looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct States {
    at: String,
    agents: Vec<Live>,
}

/// How a job's run ended, by what it answered: a run writes its failure in its result, not beside it.
fn ending(command: &str, result: &str) -> &'static str {
    if command != crate::mail::NEW_MAIL {
        crate::instagram::collect_ending(result)
    } else if result.contains(crate::team::HALTED) {
        "stopped"
    } else if result.starts_with(crate::mail::STOPPED_SINCE) {
        "failed"
    } else {
        "done"
    }
}

/// What a job answered, on one line; of the mail job only its count, never the senders and subjects under it.
fn told_of(command: &str, result: &str) -> String {
    let lines = if command == crate::mail::NEW_MAIL { 1 } else { usize::MAX };
    let whole = result.lines().take(lines).collect::<Vec<_>>().join(" · ");
    if whole.chars().count() > DETAIL {
        format!("{}...", whole.chars().take(DETAIL).collect::<String>())
    } else {
        whole
    }
}

/// The newest `limit` steps `agent` ended, newest first; `application` is the one whose jobs are its own.
fn past_in(conn: &Connection, agent: &str, application: Option<&str>, limit: u32) -> Result<Vec<Past>, String> {
    let mut read = conn
        .prepare(
            "SELECT ended_at, tool, error, NULL FROM agent_call WHERE agent = ?1
             UNION ALL
             SELECT ended_at, command, NULL, result FROM application_run WHERE application = ?2 AND origin = 'unattended'
             ORDER BY 1 DESC LIMIT ?3",
        )
        .map_err(|e| e.to_string())?;
    let rows = read
        .query_map(params![agent, application, limit], |r| {
            let (step, code, result): (String, Option<String>, Option<String>) = (r.get(1)?, r.get(2)?, r.get(3)?);
            let outcome = match (&code, &result) {
                (Some(_), _) => "failed",
                (None, Some(result)) => ending(&step, result),
                (None, None) => "done",
            };
            Ok(Past { at: r.get(0)?, outcome, code, detail: result.map(|result| told_of(&step, &result)), step })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// One agent now: `works` are its marks and `running` when each of its jobs that runs now began, by command.
fn live(member: Member, last: Option<Past>, jobs: &[Job], works: &[Work], running: &[(String, DateTime<Utc>)], now: DateTime<Utc>) -> Live {
    let own: Vec<&Job> = jobs.iter().filter(|j| member.application == Some(j.application.as_str())).collect();
    let mut steps: Vec<(DateTime<Utc>, &str)> = works.iter().filter(|w| w.agent == member.id).map(|w| (w.since, w.tool.as_str())).collect();
    steps.extend(running.iter().map(|(command, since)| (*since, command.as_str())));
    // The latest step is the one it is on; it works since the first.
    let began = steps.iter().map(|(since, _)| *since).min();
    let step = steps.iter().max_by_key(|(since, _)| *since).map(|(_, step)| (*step).to_owned());
    let next = own
        .iter()
        .filter(|j| j.enabled && !j.rests)
        .filter_map(|j| crate::schedule::next_due(now, j.counted_from(), j.every_minutes))
        .min()
        .map(|at| stamp(at.max(now)));
    let (state, since, step, why) = match (member.archived, began) {
        (Some(change), _) => ("archived", Some(change.at), None, Some(change.why).filter(|why| !why.is_empty())),
        (None, Some(began)) => ("working", Some(stamp(began)), step, None),
        (None, None) => ("idle", None, None, None),
    };
    Live { id: member.id, made: member.made, does: member.does, state, since, step, why, last, next }
}

/// Every agent, with what the database, the marks and the scheduler say now.
fn states(broker: &Broker, works: &[Work], now: DateTime<Utc>) -> Result<States, String> {
    let jobs = crate::schedule::jobs(broker)?;
    let members = broker.shell_read(DOMAIN, |conn| {
        crate::team::members_in(conn)?
            .into_iter()
            .map(|m| past_in(conn, &m.id, m.application, 1).map(|past| (m, past.into_iter().next())))
            .collect::<Result<Vec<_>, String>>()
    })?;
    let agents = members
        .into_iter()
        .map(|(member, last)| {
            let running = member.application.map(crate::schedule::running_of).unwrap_or_default();
            live(member, last, &jobs, works, &running, now)
        })
        .collect();
    Ok(States { at: stamp(now), agents })
}

/// Keeps that `work` ended, with the code of its failure when it failed.
fn keep_in(broker: &Broker, work: &Work, error: Option<&str>, ended: DateTime<Utc>) -> Result<(), String> {
    let code_shaped = |code: &str| {
        (1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    };
    let error = error.map(|code| if code_shaped(code) { code } else { FAILED });
    let at = stamp(ended);
    broker.shell_write(DOMAIN, &format!("team-{at}"), CALLED, |conn| {
        conn.execute(
            "INSERT INTO agent_call(agent, tool, started_at, ended_at, error) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![work.agent, work.tool, stamp(work.since), at, error],
        )
        .map_err(|e| e.to_string())?;
        Ok(((), 1))
    })
}

/// [`keep_in`] with the application's database; a row that cannot be written stops nothing.
pub(crate) fn keep(app: &AppHandle, work: &Work, error: Option<&str>) {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return };
    if let Err(e) = keep_in(&broker, work, error, Utc::now()) {
        eprintln!("team: what {} did was not kept: {e}", work.agent);
    }
}

/// Whether something changed since the panel was last told.
static NEWS: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Says that an agent began, ended, was made, archived, brought back or deleted.
pub(crate) fn changed() {
    *NEWS.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    NEWS.1.notify_one();
}

/// Waits for a change, `at_most` this long; whether there was one.
fn wait(at_most: Duration) -> bool {
    let news = NEWS.0.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut news, _) = NEWS.1.wait_timeout_while(news, at_most, |news| !*news).unwrap_or_else(PoisonError::into_inner);
    std::mem::take(&mut *news)
}

/// Starts the thread that tells the panel.
pub(crate) fn start(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("agent-states".to_owned()).spawn(move || loop {
        let news = wait(AGAIN);
        if !news && crate::team::working().is_empty() && !crate::schedule::any_running() {
            continue;
        }
        std::thread::sleep(GATHER);
        let Some(broker) = app.try_state::<Arc<Broker>>() else { continue };
        match states(&broker, &crate::team::working(), Utc::now()) {
            Ok(states) => {
                let _ = app.emit_to("lumi", TOLD, states);
            }
            Err(e) => eprintln!("team: the panel was not told what the agents do: {e}"),
        }
    });
    if let Err(e) = spawned {
        eprintln!("team: the panel will not be told what the agents do: {e}");
    }
}

/// Every agent now.
#[tauri::command]
pub(crate) async fn team_states(app: AppHandle) -> Result<States, String> {
    crate::app_state::blocking(app, |broker| states(broker, &crate::team::working(), Utc::now())).await
}

/// What `agent` did, newest first.
#[tauri::command]
pub(crate) async fn team_history(app: AppHandle, agent: String) -> Result<Vec<Past>, String> {
    crate::app_state::blocking(app, move |broker| {
        broker.shell_read(DOMAIN, |conn| {
            let members = crate::team::members_in(conn)?;
            let member = members.iter().find(|m| m.id == agent).ok_or_else(|| format!("no agent is named {agent}"))?;
            past_in(conn, &member.id, member.application, PAST)
        })
    })
    .await
}

/// Archives `agent`, or brings it back.
#[tauri::command]
pub(crate) async fn team_archive(app: AppHandle, agent: String, archive: bool) -> Result<(), String> {
    let done = crate::app_state::blocking(app, move |broker| crate::team::put_away(broker, &agent, archive, &stamp(Utc::now()))).await;
    changed();
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn t(hour: u32, minute: u32) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(&format!("2026-12-31T{hour:02}:{minute:02}:00Z")).unwrap().with_timezone(&Utc)
    }

    fn of<'a>(states: &'a States, id: &str) -> &'a Live {
        states.agents.iter().find(|a| a.id == id).unwrap()
    }

    fn work(tool: &str, since: DateTime<Utc>) -> Work {
        Work { agent: "mail".to_owned(), tool: tool.to_owned(), since }
    }

    #[test]
    fn an_agent_works_on_its_latest_step_since_its_first_and_then_rests_with_what_it_did() {
        let folder = TestFolder::new("team-live-work");
        let broker = broker_in(folder.0.clone());
        let marks = [work("agent_answer", t(9, 0)), work("mail_search", t(9, 1))];
        let now = states(&broker, &marks, t(9, 2)).unwrap();
        let mail = of(&now, "mail");
        assert_eq!(
            (mail.state, mail.since.as_deref(), mail.step.as_deref()),
            ("working", Some("2026-12-31T09:00:00.000Z"), Some("mail_search"))
        );
        assert_eq!(of(&now, "hunter").state, "idle", "another agent's work is not its own");
        keep_in(&broker, &marks[1], Some("tool.timeout"), t(9, 3)).unwrap();
        keep_in(&broker, &marks[0], None, t(9, 4)).unwrap();
        let now = states(&broker, &[], t(9, 5)).unwrap();
        let mail = of(&now, "mail");
        assert_eq!((mail.state, mail.since.as_deref(), mail.step.as_deref()), ("idle", None, None));
        let last = mail.last.as_ref().unwrap();
        assert_eq!((last.step.as_str(), last.outcome, last.at.as_str()), ("agent_answer", "done", "2026-12-31T09:04:00.000Z"));
        let past = broker.shell_read(DOMAIN, |conn| past_in(conn, "mail", Some("gmail"), PAST)).unwrap();
        assert_eq!(
            past.iter().map(|p| (p.step.as_str(), p.outcome)).collect::<Vec<_>>(),
            [("agent_answer", "done"), ("mail_search", "failed")]
        );
        assert_eq!(past[1].code.as_deref(), Some("tool.timeout"));
        assert!(broker.shell_read(DOMAIN, |conn| past_in(conn, "hunter", None, PAST)).unwrap().is_empty());
    }

    #[test]
    fn a_failure_that_is_no_code_is_kept_as_one_and_never_with_its_words() {
        let folder = TestFolder::new("team-live-code");
        let broker = broker_in(folder.0.clone());
        keep_in(&broker, &work("mail_read", t(9, 0)), Some("The message \"Payslip\" is gone"), t(9, 1)).unwrap();
        keep_in(&broker, &work("mail_read", t(9, 2)), Some(""), t(9, 3)).unwrap();
        let past = broker.shell_read(DOMAIN, |conn| past_in(conn, "mail", None, PAST)).unwrap();
        assert!(past.iter().all(|p| p.code.as_deref() == Some(FAILED) && p.outcome == "failed"), "{past:?}");
    }

    #[test]
    fn a_jobs_run_is_the_agents_with_its_count_and_no_subject_and_what_the_person_ran_is_not() {
        let folder = TestFolder::new("team-live-job");
        let broker = broker_in(folder.0.clone());
        let ran = |origin: &str, command: &str, minute: u32, result: &str| {
            broker
                .shell_write(DOMAIN, "test", "test", |conn| {
                    conn.execute(
                        "INSERT INTO application_run(application, command, origin, started_at, ended_at, result) VALUES ('gmail', ?1, ?2, ?3, ?3, ?4)",
                        params![command, origin, stamp(t(10, minute)), result],
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(((), 1))
                })
                .unwrap();
        };
        ran("unattended", crate::mail::NEW_MAIL, 0, "stopped, since 1767170000: no network");
        ran("unattended", crate::mail::NEW_MAIL, 15, "2 new\nAna: the invoice\nBank: your statement");
        ran("asked", "sync", 20, "9 messages");
        let now = states(&broker, &[], t(10, 21)).unwrap();
        let last = of(&now, "mail").last.clone().unwrap();
        assert_eq!((last.step.as_str(), last.outcome, last.detail.as_deref()), (crate::mail::NEW_MAIL, "done", Some("2 new")));
        assert_eq!(of(&now, "mail").next.as_deref(), Some("2026-12-31T10:30:00.000Z"), "a whole interval after its latest run");
        let past = broker.shell_read(DOMAIN, |conn| past_in(conn, "mail", Some("gmail"), PAST)).unwrap();
        assert_eq!(past.iter().map(|p| p.outcome).collect::<Vec<_>>(), ["done", "failed"]);
        // A time already past is told as now.
        assert_eq!(of(&states(&broker, &[], t(12, 0)).unwrap(), "mail").next.as_deref(), Some("2026-12-31T12:00:00.000Z"));
    }

    #[test]
    fn a_run_that_says_it_could_not_or_was_halted_is_not_told_as_done() {
        let collect = |read: &str, media: &str, release: &str| {
            ending("collect-at-start", &format!("1. saved posts: 3 read ({read})\n2. {media}\n3. of 3 asked for ({release})"))
        };
        let (whole, tried) = ("the whole saved feed was read", "every post asked for was tried");
        assert_eq!(collect(whole, "3 of 3 posts now hold their files", tried), "done");
        assert_eq!(collect(whole, "1 files could not be downloaded", tried), "done", "a missing file is counted, the run ended");
        assert_eq!(collect("the Instagram tab did not answer", "3 of 3", tried), "failed");
        assert_eq!(collect("Instagram asked to wait; /instagram saved continues later where it stopped", "3 of 3", tried), "failed");
        assert_eq!(collect(whole, "3 of 3", "4 posts failed in a row"), "failed");
        assert_eq!(collect("stopped at 600 pages; /instagram saved continues", "3 of 3", tried), "stopped");
        assert_eq!(collect(whole, &format!("not begun: {}", crate::team::HALTED), tried), "stopped");
        assert_eq!(
            ending("new-mail", "3 new\n- A shop - It could not be delivered (31/12 10:00)"),
            "done",
            "a subject says nothing of the run"
        );
        assert_eq!(ending("new-mail", "stopped, since 1767170000: no network"), "failed");
        assert_eq!(told_of("collect-at-start", "1. a\n2. b"), "1. a · 2. b");
        assert_eq!(told_of("collect-at-start", &"é".repeat(DETAIL)).chars().count(), DETAIL);
        assert_eq!(told_of("collect-at-start", &"é".repeat(DETAIL + 1)).chars().count(), DETAIL + 3);
    }

    #[test]
    fn an_archived_agent_says_since_when_and_why_and_has_no_next_run() {
        let folder = TestFolder::new("team-live-archived");
        let broker = broker_in(folder.0.clone());
        assert!(of(&states(&broker, &[], t(9, 0)).unwrap(), "mail").next.is_some());
        crate::team::put_away(&broker, "mail", true, &stamp(t(9, 1))).unwrap();
        let now = states(&broker, &[work("mail_search", t(9, 0))], t(9, 2)).unwrap();
        let mail = of(&now, "mail");
        assert_eq!((mail.state, mail.since.as_deref(), mail.next.as_deref()), ("archived", Some("2026-12-31T09:01:00.000Z"), None));
        crate::team::put_away(&broker, "mail", false, &stamp(t(9, 3))).unwrap();
        assert_eq!(of(&states(&broker, &[], t(9, 4)).unwrap(), "mail").state, "idle");
        assert!(crate::team::put_away(&broker, "nobody", true, &stamp(t(9, 5))).is_err());
    }

    #[test]
    fn a_change_is_waited_for_and_told_once() {
        changed();
        assert!(wait(Duration::from_secs(5)));
    }
}
