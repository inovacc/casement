//! The jobs the application runs by itself, as rows of the database (operator, 2026-12-08: nothing the application keeps lives
//! in loose files, and what it does unattended must be seen and changed from Lumi).
//!
//! A row of `schedule` says what runs (an application and one of its Lumi commands), how often (`every_minutes`, whether it
//! also runs `at_start`) and whether it is on. When it last ran, with what result, is not copied: it is read from
//! `application_run`, where [`crate::app_state::note_ran_unattended`] writes every unattended run. The parent process is the
//! only one that reads or writes it (the broker), and it runs the jobs: [`start`] runs the rows marked `at_start` once, after
//! the start delay, and one timer thread looks every [`TICK`] for the interval rows that are due.
//!
//! An unattended job must not post, send, delete or sign in, so only the commands of [`ALLOWED`] can be scheduled, and a row
//! whose command is not on the list never runs even if the table holds it. `/schedule` lists and changes the rows
//! ([`schedule_run`]); its words are parsed on the panel's side (`src/schedule.ts`).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use broker::Broker;
use chrono::{DateTime, Utc};
use rusqlite::params;
use tauri::{AppHandle, Manager};

use crate::app_state::DOMAIN;

/// The commands an application may run unattended: (application, command). The one Instagram's start job runs, and
/// the read of new mail, which only reads Gmail and keeps what it read. A command is added here only when it reads or
/// downloads, and never posts, sends, deletes or signs in.
pub(crate) const ALLOWED: &[(&str, &str)] = &[("instagram", "collect-at-start"), ("gmail", crate::mail::NEW_MAIL)];

/// The fewest minutes between two runs of an interval job.
pub(crate) const MIN_EVERY: i64 = 5;

/// The most minutes between two runs of an interval job: one week.
pub(crate) const MAX_EVERY: i64 = 10_080;

/// How often the timer thread looks for a job that is due.
const TICK: Duration = Duration::from_secs(60);

const ADDED: &str = "schedule.added";
const CHANGED: &str = "schedule.changed";
const REMOVED: &str = "schedule.removed";

/// What `/schedule` answers to words it does not understand.
const USAGE: &str = "Usage: /schedule [list] | /schedule every <minutes> @<app> <command> | /schedule at-start @<app> <command> | /schedule off <id> | /schedule on <id> | /schedule remove <id>";

/// Whether `command` of `application` is on the list of what may run unattended.
pub(crate) fn allowed(application: &str, command: &str) -> bool {
    ALLOWED.iter().any(|(a, c)| *a == application && *c == command)
}

/// The sentence that refuses a job that is not on the list, naming the ones that are.
pub(crate) fn refusal(application: &str, command: &str) -> String {
    let list = ALLOWED.iter().map(|(a, c)| format!("@{a} {c}")).collect::<Vec<_>>().join(", ");
    format!(
        "@{application} {command} cannot be scheduled: a job that runs unattended must not post, send, delete or sign in, so only these can: {list}."
    )
}

/// The fewest minutes between two runs that a job itself accepts, when it has such a wait: an interval below it is refused,
/// because every attempt would be declined by the job and `/schedule` would show a next time already past (BUGS
/// `B-schedule-interval-below-the-start-wait`).
pub(crate) fn own_wait(application: &str, command: &str) -> Option<i64> {
    match (application, command) {
        ("instagram", "collect-at-start") => crate::instagram::WAIT_AFTER_RUN_HOURS.checked_mul(60),
        ("gmail", crate::mail::NEW_MAIL) => Some(15),
        _ => None,
    }
}

/// The gap between two runs of an every-`minutes` job; `None` when `minutes` is outside [`MIN_EVERY`]..=[`MAX_EVERY`] or the
/// arithmetic does not fit.
fn interval(minutes: i64) -> Option<chrono::Duration> {
    if !(MIN_EVERY..=MAX_EVERY).contains(&minutes) {
        return None;
    }
    minutes.checked_mul(60).and_then(chrono::Duration::try_seconds)
}

/// Whether a job is due at `now`. `last_started` is when its latest run began (`None`: it never ran). A job marked `at_start`
/// is due until it has started once in this run of the application (`started_this_run`); an interval job (`every_minutes`
/// inside the limits) is due when it never ran or a whole interval has passed since the start of its latest run. A job with
/// neither, an interval outside the limits, and a latest run that began in the future, are not due.
pub(crate) fn due(
    now: DateTime<Utc>,
    last_started: Option<DateTime<Utc>>,
    every_minutes: Option<i64>,
    at_start: bool,
    started_this_run: bool,
) -> bool {
    if at_start && !started_this_run {
        return true;
    }
    let Some(step) = every_minutes.and_then(interval) else { return false };
    let Some(last) = last_started else { return true };
    last.checked_add_signed(step).is_some_and(|next| now >= next)
}

/// When an interval job is next due: `now` when it never ran, otherwise a whole interval after the start of its latest run
/// (a moment already past means due now). `None` for a job with no valid interval.
pub(crate) fn next_due(now: DateTime<Utc>, last_started: Option<DateTime<Utc>>, every_minutes: Option<i64>) -> Option<DateTime<Utc>> {
    let step = every_minutes.and_then(interval)?;
    match last_started {
        None => Some(now),
        Some(last) => last.checked_add_signed(step),
    }
}

/// One row of `schedule` with its latest run of that command, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Job {
    pub(crate) id: i64,
    pub(crate) application: String,
    pub(crate) command: String,
    pub(crate) every_minutes: Option<i64>,
    pub(crate) at_start: bool,
    pub(crate) enabled: bool,
    pub(crate) last_started: Option<String>,
    pub(crate) last_ended: Option<String>,
    pub(crate) last_result: Option<String>,
    /// Whether the agent it works for is archived (`team.rs`): the row stays and does not run.
    pub(crate) rests: bool,
    /// When that agent was last brought back: what came due before is not made up for.
    pub(crate) back_at: Option<String>,
}

impl Job {
    /// What its next run is counted from: the start of its latest run, or the return of its agent when that came later.
    pub(crate) fn counted_from(&self) -> Option<DateTime<Utc>> {
        let at = |text: &Option<String>| Some(DateTime::parse_from_rfc3339(text.as_deref()?).ok()?.with_timezone(&Utc));
        at(&self.last_started).max(at(&self.back_at))
    }
}

const JOB_SELECT: &str = "SELECT s.id, s.application, s.command, s.every_minutes, s.at_start, s.enabled,
    (SELECT started_at FROM application_run r WHERE r.application = s.application AND r.command = s.command ORDER BY r.seq DESC LIMIT 1),
    (SELECT ended_at   FROM application_run r WHERE r.application = s.application AND r.command = s.command ORDER BY r.seq DESC LIMIT 1),
    (SELECT result     FROM application_run r WHERE r.application = s.application AND r.command = s.command ORDER BY r.seq DESC LIMIT 1)
    FROM schedule s ORDER BY s.id";

/// Every row, by id, each with its latest run.
pub(crate) fn jobs(broker: &Broker) -> Result<Vec<Job>, String> {
    broker.shell_read(DOMAIN, |conn| {
        let agents = crate::team::changes_in(conn)?;
        let mut statement = conn.prepare(JOB_SELECT).map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |r| {
                let application: String = r.get(1)?;
                let agent = crate::team::change_of_application(&agents, &application);
                Ok(Job {
                    id: r.get(0)?,
                    rests: agent.is_some_and(|c| c.archived),
                    back_at: agent.filter(|c| !c.archived).map(|c| c.at.clone()),
                    application,
                    command: r.get(2)?,
                    every_minutes: r.get(3)?,
                    at_start: r.get::<_, i64>(4)? != 0,
                    enabled: r.get::<_, i64>(5)? != 0,
                    last_started: r.get(6)?,
                    last_ended: r.get(7)?,
                    last_result: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    })
}

/// Puts `command` of `application` on the schedule every `minutes` minutes (and turns it on); the row it already has keeps its
/// at-start flag. Answers the row's id.
fn add_every(broker: &Broker, application: &str, command: &str, minutes: i64, at: &str) -> Result<i64, String> {
    broker.shell_write(DOMAIN, &format!("apps-{at}"), ADDED, |conn| {
        conn.execute(
            "INSERT INTO schedule(application, command, every_minutes, at_start, enabled, created_at) VALUES (?1, ?2, ?3, 0, 1, ?4)
             ON CONFLICT(application, command) DO UPDATE SET every_minutes = excluded.every_minutes, enabled = 1",
            params![application, command, minutes, at],
        )
        .map_err(|e| e.to_string())?;
        let id = conn
            .query_row("SELECT id FROM schedule WHERE application = ?1 AND command = ?2", params![application, command], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok((id, 1))
    })
}

/// Puts `command` of `application` on the schedule at start (and turns it on); the row it already has keeps its interval.
fn add_at_start(broker: &Broker, application: &str, command: &str, at: &str) -> Result<i64, String> {
    broker.shell_write(DOMAIN, &format!("apps-{at}"), ADDED, |conn| {
        conn.execute(
            "INSERT INTO schedule(application, command, every_minutes, at_start, enabled, created_at) VALUES (?1, ?2, NULL, 1, 1, ?3)
             ON CONFLICT(application, command) DO UPDATE SET at_start = 1, enabled = 1",
            params![application, command, at],
        )
        .map_err(|e| e.to_string())?;
        let id = conn
            .query_row("SELECT id FROM schedule WHERE application = ?1 AND command = ?2", params![application, command], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok((id, 1))
    })
}

/// Turns row `id` on or off; answers whether the row exists.
fn set_enabled(broker: &Broker, id: i64, enabled: bool, at: &str) -> Result<bool, String> {
    broker.shell_write(DOMAIN, &format!("apps-{at}"), CHANGED, |conn| {
        let n =
            conn.execute("UPDATE schedule SET enabled = ?1 WHERE id = ?2", params![i64::from(enabled), id]).map_err(|e| e.to_string())?;
        Ok((n > 0, n as u64))
    })
}

/// Removes row `id`; answers whether the row existed. Its runs stay in `application_run`.
fn remove(broker: &Broker, id: i64, at: &str) -> Result<bool, String> {
    broker.shell_write(DOMAIN, &format!("apps-{at}"), REMOVED, |conn| {
        let n = conn.execute("DELETE FROM schedule WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
        Ok((n > 0, n as u64))
    })
}

/// What `/schedule` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    List,
    Every { minutes: i64, application: String, command: String },
    AtStart { application: String, command: String },
    On(i64),
    Off(i64),
    Remove(i64),
}

/// The request the panel's loose fields make, or the sentence that says what is missing or out of range.
pub(crate) fn request_of(
    verb: &str,
    id: Option<i64>,
    minutes: Option<i64>,
    application: Option<String>,
    command: Option<String>,
) -> Result<Request, String> {
    let named = |what: &str| application.clone().zip(command.clone()).ok_or_else(|| format!("{what} needs @<app> <command>. {USAGE}"));
    let row = |what: &str| id.ok_or_else(|| format!("{what} needs a row number, the first column of /schedule. {USAGE}"));
    match verb {
        "list" => Ok(Request::List),
        "every" => {
            let (application, command) = named("every")?;
            let minutes = minutes.ok_or_else(|| format!("every needs a number of minutes. {USAGE}"))?;
            if !(MIN_EVERY..=MAX_EVERY).contains(&minutes) {
                return Err(format!("Minutes must be from {MIN_EVERY} to {MAX_EVERY} (a week); {minutes} is not."));
            }
            let (application, command) = (application.to_lowercase(), command.to_lowercase());
            if let Some(least) = own_wait(&application, &command).filter(|least| minutes < *least) {
                return Err(format!(
                    "@{application} {command} waits {least} minutes between its own runs: asked every {minutes} minutes it would only decline. Use {least} or more."
                ));
            }
            Ok(Request::Every { minutes, application, command })
        }
        "at-start" => {
            let (application, command) = named("at-start")?;
            Ok(Request::AtStart { application: application.to_lowercase(), command: command.to_lowercase() })
        }
        "on" => Ok(Request::On(row("on")?)),
        "off" => Ok(Request::Off(row("off")?)),
        "remove" => Ok(Request::Remove(row("remove")?)),
        _ => Err(USAGE.to_owned()),
    }
}

/// How a row's cadence reads: `at start`, `every 30 min`, or both.
fn cadence(job: &Job) -> String {
    match (job.at_start, job.every_minutes) {
        (true, Some(m)) => format!("at start and every {m} min"),
        (true, None) => "at start".to_owned(),
        (false, Some(m)) => format!("every {m} min"),
        (false, None) => "no cadence".to_owned(),
    }
}

/// The first line of a result, cut to 60 characters.
fn first_line(result: &str) -> String {
    let line = result.lines().next().unwrap_or("");
    if line.chars().count() > 60 {
        format!("{}...", line.chars().take(60).collect::<String>())
    } else {
        line.to_owned()
    }
}

/// When the row runs next: `off` when it is off, a time for an interval row (`now` when already due), `at next start` for a
/// row that only runs at start.
fn next_phrase(job: &Job, now: DateTime<Utc>, offset: chrono::FixedOffset) -> String {
    if !job.enabled {
        return "off".to_owned();
    }
    if job.rests {
        return "when its agent is back".to_owned();
    }
    match next_due(now, job.counted_from(), job.every_minutes) {
        Some(at) if at > now => crate::app_state::shown(&crate::history::stamp(at), offset),
        Some(_) => "now".to_owned(),
        None if job.at_start => "at next start".to_owned(),
        None => "never".to_owned(),
    }
}

/// One job as a person reads it: the job, its cadence, on or off, its latest run and when it is due next.
pub(crate) fn job_line(job: &Job, now: DateTime<Utc>, offset: chrono::FixedOffset) -> String {
    let last = match (&job.last_ended, &job.last_result) {
        (Some(ended), Some(result)) => format!("last run {}: {}", crate::app_state::shown(ended, offset), first_line(result)),
        _ => "never ran".to_owned(),
    };
    format!(
        "@{} {}  {}  {}  {}  next: {}",
        job.application,
        job.command,
        cadence(job),
        if job.enabled { "on" } else { "off" },
        last,
        next_phrase(job, now, offset)
    )
}

/// What `/schedule list` says: a count, then a line per row: id, the job, its cadence, on or off, its latest run with its
/// result's first line, and when it is due next.
pub(crate) fn list_text(jobs: &[Job], now: DateTime<Utc>, offset: chrono::FixedOffset) -> String {
    if jobs.is_empty() {
        return "Nothing is scheduled. /schedule every <minutes> @<app> <command> or /schedule at-start @<app> <command> adds a job."
            .to_owned();
    }
    let mut lines = vec![format!("Scheduled: {} {}.", jobs.len(), if jobs.len() == 1 { "job" } else { "jobs" })];
    for job in jobs {
        lines.push(format!("  {}  {}", job.id, job_line(job, now, offset)));
    }
    lines.join("\n")
}

/// Does `request` against the database and answers what to tell the person.
pub(crate) fn apply(broker: &Broker, request: &Request, now: DateTime<Utc>, offset: chrono::FixedOffset) -> Result<String, String> {
    let at = crate::history::stamp(now);
    match request {
        Request::List => Ok(list_text(&jobs(broker)?, now, offset)),
        Request::Every { minutes, application, command } => {
            if !allowed(application, command) {
                return Ok(refusal(application, command));
            }
            let id = add_every(broker, application, command, *minutes, &at)?;
            Ok(format!("Scheduled @{application} {command} every {minutes} minutes (row {id}), on."))
        }
        Request::AtStart { application, command } => {
            if !allowed(application, command) {
                return Ok(refusal(application, command));
            }
            let id = add_at_start(broker, application, command, &at)?;
            Ok(format!("Scheduled @{application} {command} at start (row {id}), on."))
        }
        Request::On(id) => Ok(if set_enabled(broker, *id, true, &at)? { format!("Row {id} is on.") } else { no_row(*id) }),
        Request::Off(id) => Ok(if set_enabled(broker, *id, false, &at)? { format!("Row {id} is off.") } else { no_row(*id) }),
        Request::Remove(id) => Ok(if remove(broker, *id, &at)? {
            format!("Row {id} is removed. /schedule every or at-start adds it again.")
        } else {
            no_row(*id)
        }),
    }
}

fn no_row(id: i64) -> String {
    format!("There is no row {id}. /schedule lists the rows.")
}

/// The jobs of `rows` that are due at `now` and may run: on, on the list, and [`due`] (`started_this_run` as given).
pub(crate) fn pick_due(rows: &[Job], now: DateTime<Utc>, started_this_run: bool) -> Vec<&Job> {
    rows.iter()
        .filter(|j| j.enabled && !j.rests && allowed(&j.application, &j.command))
        .filter(|j| due(now, j.counted_from(), j.every_minutes, j.at_start, started_this_run))
        .collect()
}

/// The jobs running now: application, command and when each began.
static BUSY: Mutex<Vec<(String, String, DateTime<Utc>)>> = Mutex::new(Vec::new());

/// Whether `command` of `application` is running now.
pub(crate) fn is_running(application: &str, command: &str) -> bool {
    BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|(a, c, _)| a == application && c == command)
}

/// The jobs of `application` running now: each one's command and when it began.
pub(crate) fn running_of(application: &str) -> Vec<(String, DateTime<Utc>)> {
    let running = BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    running.iter().filter(|(a, _, _)| a == application).map(|(_, command, since)| (command.clone(), *since)).collect()
}

/// Whether any job is running now.
pub(crate) fn any_running() -> bool {
    !BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty()
}

std::thread_local! {
    /// Whether this thread is running a scheduled job.
    static IN_JOB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether what runs on this thread is a scheduled job, and not something the person asked for by hand.
pub(crate) fn in_job() -> bool {
    IN_JOB.get()
}

/// The claim on a job that is running; dropping it frees the job.
pub(crate) struct Busy(String, String);

impl Busy {
    /// Claims `command` of `application`; `None` when its previous run is still going.
    pub(crate) fn begin(application: &str, command: &str) -> Option<Busy> {
        let mut running = BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if running.iter().any(|(a, c, _)| a == application && c == command) {
            return None;
        }
        running.push((application.to_owned(), command.to_owned(), Utc::now()));
        drop(running);
        crate::team_live::changed();
        IN_JOB.set(true);
        Some(Busy(application.to_owned(), command.to_owned()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        IN_JOB.set(false);
        let mut running = BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        running.retain(|(a, c, _)| !(a == &self.0 && c == &self.1));
        drop(running);
        crate::team_live::changed();
    }
}

/// One line to the shell's standard error and to `schedule.log`, in the folder of `supervisor.log` (operator, 2026-12-11: what
/// the scheduler read and decided must be checked in the logs; BUGS `B-no-log-for-lumi-or-the-agent-channel`). The state itself
/// stays in the database; this is its trace. A log that cannot be written stops nothing.
pub(crate) fn log(app: &AppHandle, line: &str) {
    use std::io::Write;
    let line = format!("{} schedule: {line}", Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let _ = writeln!(std::io::stderr(), "{line}");
    let Ok(folder) = app.path().app_local_data_dir().map(|d| d.join("logs")) else { return };
    let _ = std::fs::create_dir_all(&folder);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("schedule.log")) {
        let _ = writeln!(file, "{line}");
    }
}

/// What the database says of `job` at `now`, in one line: its command, whether it is on, its latest run (start, end and the
/// first line of its result), whether it is due and when next.
fn state_line(job: &Job, now: DateTime<Utc>, started_this_run: bool) -> String {
    let result = job.last_result.as_deref().and_then(|r| r.lines().next()).unwrap_or("none");
    let result: String = result.chars().take(120).collect();
    let due_now = job.enabled
        && !job.rests
        && allowed(&job.application, &job.command)
        && due(now, job.counted_from(), job.every_minutes, job.at_start, started_this_run);
    let next = next_due(now, job.counted_from(), job.every_minutes)
        .map_or_else(|| "none".to_owned(), |t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    format!(
        "job {} @{} {}: {}, at start {}, every {} min; last start {}, last end {}, last result \"{}\"; due now {}, next {}",
        job.id,
        job.application,
        job.command,
        if job.enabled { "on" } else { "off" },
        if job.at_start { "yes" } else { "no" },
        job.every_minutes.map_or_else(|| "-".to_owned(), |m| m.to_string()),
        job.last_started.as_deref().unwrap_or("never"),
        job.last_ended.as_deref().unwrap_or("never"),
        result,
        if due_now { "yes" } else { "no" },
        next,
    )
}

/// Runs one job now, by the path the start job has always used; `false` for a job that is not on the list, or whose previous
/// run is still going. The run records itself (`app_state::note_ran_unattended`).
fn run_job(app: &AppHandle, application: &str, command: &str) -> bool {
    if !allowed(application, command) {
        return false;
    }
    let rests = || crate::team::application_rests(app, application);
    run_claimed(application, command, rests, || {
        match (application, command) {
            ("instagram", "collect-at-start") => crate::instagram::collect_job(app),
            ("gmail", crate::mail::NEW_MAIL) => crate::mail::new_mail_job(app),
            _ => return false,
        }
        true
    })
}

/// Claims the job and does `work`, unless its previous run is still going or its agent `rests`.
fn run_claimed(application: &str, command: &str, rests: impl FnOnce() -> bool, work: impl FnOnce() -> bool) -> bool {
    let Some(_claim) = Busy::begin(application, command) else { return false };
    // Asked again, and after the claim: the agent may have been archived while an earlier job of the same round ran, and one
    // archived from here on finds this job already begun, which `/team` says.
    if rests() {
        return false;
    }
    work()
}

fn jobs_of(app: &AppHandle) -> Option<Vec<Job>> {
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        log(app, "the database is not available; no job read");
        return None;
    };
    match jobs(&broker) {
        Ok(rows) => Some(rows),
        Err(e) => {
            log(app, &format!("the jobs could not be read: {e}"));
            None
        }
    }
}

/// Starts the scheduler: a thread that, after [`crate::instagram::START_DELAY`], runs every row marked `at_start` that is on,
/// once; and the timer thread that looks every [`TICK`] for an interval row that is due and runs it, one job at a time.
/// A row that was attempted is not attempted again before its interval has passed, so a job that declines to run (its own
/// wait between runs) is not asked every minute.
pub(crate) fn start(app: &AppHandle) {
    let at_start = app.clone();
    let spawned = std::thread::Builder::new().name("schedule-at-start".to_owned()).spawn(move || {
        std::thread::sleep(crate::instagram::START_DELAY);
        let Some(rows) = jobs_of(&at_start) else { return };
        let now = Utc::now();
        log(&at_start, &format!("start: {} job(s) read from the database", rows.len()));
        for job in &rows {
            log(&at_start, &state_line(job, now, false));
        }
        for job in pick_due(&rows, now, false).into_iter().filter(|j| j.at_start) {
            log(&at_start, &format!("job {}: running at start", job.id));
            let ran = run_job(&at_start, &job.application, &job.command);
            log(
                &at_start,
                &format!(
                    "job {}: {}",
                    job.id,
                    if ran {
                        "ended"
                    } else {
                        "not run (not on the allowed list, its agent is archived, or its previous run is still going)"
                    }
                ),
            );
        }
    });
    if let Err(e) = spawned {
        log(app, &format!("the start thread did not start: {e}"));
    }
    let timer = app.clone();
    let spawned = std::thread::Builder::new().name("schedule-tick".to_owned()).spawn(move || {
        let mut attempted: std::collections::HashMap<i64, Instant> = std::collections::HashMap::new();
        loop {
            std::thread::sleep(TICK);
            let Some(rows) = jobs_of(&timer) else { continue };
            for job in pick_due(&rows, Utc::now(), true) {
                let Some(step) = job.every_minutes.and_then(interval).and_then(|d| d.to_std().ok()) else { continue };
                if attempted.get(&job.id).is_some_and(|at| at.elapsed() < step) {
                    continue;
                }
                attempted.insert(job.id, Instant::now());
                log(&timer, &state_line(job, Utc::now(), true));
                log(&timer, &format!("job {}: running, its interval has passed", job.id));
                let ran = run_job(&timer, &job.application, &job.command);
                log(
                    &timer,
                    &format!(
                        "job {}: {}",
                        job.id,
                        if ran {
                            "ended"
                        } else {
                            "not run (not on the allowed list, its agent is archived, or its previous run is still going)"
                        }
                    ),
                );
            }
        }
    });
    if let Err(e) = spawned {
        log(app, &format!("the timer thread did not start: {e}"));
    }
}

/// `/schedule ...`: lists the scheduler's rows or changes them. The panel parses the words (`src/schedule.ts`) and sends the
/// verb and its fields; this checks them again, because the limits are the application's.
#[tauri::command]
pub(crate) async fn schedule_run(
    app: AppHandle,
    verb: String,
    id: Option<i64>,
    minutes: Option<i64>,
    application: Option<String>,
    command: Option<String>,
) -> String {
    let request = match request_of(&verb, id, minutes, application, command) {
        Ok(request) => request,
        Err(why) => return why,
    };
    let offset = *chrono::Local::now().offset();
    let work = move |broker: &Broker| {
        let text = apply(broker, &request, Utc::now(), offset)?;
        // The list also says when everything that records its runs last ran: a sync that is not a scheduled job was invisible
        // to "when did everything last sync" (BUGS `B-scheduler-cannot-say-last-sync`).
        if matches!(request, Request::List) {
            return Ok(format!("{text}\n{}", crate::app_state::last_runs_text(&crate::app_state::last_runs(broker)?, offset)));
        }
        Ok(text)
    };
    match crate::app_state::blocking(app, work).await {
        Ok(text) => text,
        Err(e) => format!("The schedule could not be read or changed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn t(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(&format!("2026-12-09T{hour:02}:{minute:02}:{second:02}Z")).unwrap().with_timezone(&Utc)
    }

    fn utc() -> chrono::FixedOffset {
        chrono::FixedOffset::east_opt(0).unwrap()
    }

    #[test]
    fn the_state_line_says_what_the_database_holds_and_whether_the_job_is_due() {
        let job = Job {
            id: 1,
            application: "instagram".into(),
            command: "collect-at-start".into(),
            every_minutes: Some(720),
            at_start: true,
            enabled: true,
            last_started: Some("2026-12-09T10:00:00Z".into()),
            last_ended: Some("2026-12-09T10:02:00Z".into()),
            last_result: Some("1. read 18, 17 new\n2. media".into()),
            rests: false,
            back_at: None,
        };
        let line = state_line(&job, t(21, 59, 59), true);
        assert!(line.contains("last start 2026-12-09T10:00:00Z") && line.contains("last result \"1. read 18, 17 new\""), "{line}");
        assert!(line.contains("due now no") && line.contains("next 2026-12-09T22:00:00Z"), "one second short of the interval: {line}");
        assert!(state_line(&job, t(22, 0, 0), true).contains("due now yes"));
        assert!(state_line(&job, t(11, 0, 0), false).contains("due now yes"), "an at-start job is due until it ran in this run");
        let never = Job { last_started: None, last_ended: None, last_result: None, enabled: false, ..job };
        let line = state_line(&never, t(11, 0, 0), true);
        assert!(
            line.contains(": off,")
                && line.contains("last start never")
                && line.contains("last result \"none\"")
                && line.contains("due now no"),
            "{line}"
        );
    }

    #[test]
    fn an_interval_job_is_due_when_the_whole_interval_has_passed_and_not_one_second_before() {
        let last = Some(t(10, 0, 0));
        assert!(due(t(10, 30, 0), last, Some(30), false, true), "exactly the interval");
        assert!(!due(t(10, 29, 59), last, Some(30), false, true), "one second short");
        assert!(due(t(10, 30, 1), last, Some(30), false, true));
    }

    #[test]
    fn an_interval_job_that_never_ran_is_due_and_one_whose_last_run_is_in_the_future_is_not() {
        assert!(due(t(10, 0, 0), None, Some(30), false, true));
        assert!(!due(t(10, 0, 0), Some(t(11, 0, 0)), Some(30), false, true));
    }

    #[test]
    fn an_interval_outside_five_minutes_to_a_week_is_never_due() {
        for every in [0, -1, -30, 4, 10_081, i64::MAX, i64::MIN] {
            assert!(!due(t(23, 0, 0), None, Some(every), false, true), "{every} with no last run");
            assert!(!due(t(23, 0, 0), Some(t(1, 0, 0)), Some(every), false, true), "{every} with a last run");
            assert_eq!(next_due(t(10, 0, 0), None, Some(every)), None, "{every}");
        }
        assert!(due(t(23, 0, 0), None, Some(5), false, true), "five is the edge that is inside");
        assert!(due(t(23, 0, 0), None, Some(10_080), false, true), "a week is the edge that is inside");
    }

    #[test]
    fn an_at_start_job_is_due_until_it_has_started_once_in_this_run_and_a_job_with_no_cadence_never() {
        assert!(due(t(10, 0, 0), Some(t(9, 59, 59)), None, true, false));
        assert!(!due(t(10, 0, 0), None, None, true, true));
        assert!(!due(t(10, 0, 0), None, None, false, false));
        assert!(!due(t(10, 0, 0), None, None, false, true));
    }

    #[test]
    fn the_next_due_time_is_now_with_no_run_and_one_interval_after_the_start_of_the_last() {
        assert_eq!(next_due(t(10, 0, 0), None, Some(60)), Some(t(10, 0, 0)));
        assert_eq!(next_due(t(12, 0, 0), Some(t(10, 0, 0)), Some(60)), Some(t(11, 0, 0)));
        assert_eq!(next_due(t(12, 0, 0), Some(t(10, 0, 0)), None), None);
    }

    #[test]
    fn the_migration_seeds_instagrams_start_job_and_a_database_kept_across_a_restart_keeps_what_was_changed() {
        let folder = TestFolder::new("schedule");
        {
            let broker = broker_in(folder.0.clone());
            let rows = jobs(&broker).unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!((rows[1].application.as_str(), rows[1].command.as_str()), ("gmail", "new-mail"));
            assert_eq!((rows[1].every_minutes, rows[1].at_start, rows[1].enabled), (Some(15), false, true));
            let seed = &rows[0];
            assert_eq!((seed.application.as_str(), seed.command.as_str()), ("instagram", "collect-at-start"));
            assert_eq!((seed.every_minutes, seed.at_start, seed.enabled), (None, true, true));
            let said = apply(
                &broker,
                &Request::Every { minutes: 90, application: "instagram".into(), command: "collect-at-start".into() },
                t(9, 0, 0),
                utc(),
            )
            .unwrap();
            assert!(said.contains("every 90 minutes (row 1)"), "{said}");
            assert_eq!(apply(&broker, &Request::Off(1), t(9, 1, 0), utc()).unwrap(), "Row 1 is off.");
        }
        let again = broker_in(folder.0.clone());
        let rows = jobs(&again).unwrap();
        assert_eq!(rows.len(), 2, "the same pair is one row");
        assert_eq!((rows[0].every_minutes, rows[0].at_start, rows[0].enabled), (Some(90), true, false));
    }

    #[test]
    fn a_job_off_the_list_is_refused_with_the_list_and_writes_nothing() {
        let folder = TestFolder::new("schedule");
        let broker = broker_in(folder.0.clone());
        for request in [
            Request::Every { minutes: 30, application: "instagram".into(), command: "collect".into() },
            Request::AtStart { application: "linkedin".into(), command: "post".into() },
        ] {
            let said = apply(&broker, &request, t(9, 0, 0), utc()).unwrap();
            assert!(said.contains("cannot be scheduled") && said.contains("@instagram collect-at-start"), "{said}");
        }
        assert_eq!(jobs(&broker).unwrap().len(), 2);
    }

    #[test]
    fn a_removed_row_can_be_added_again_and_a_missing_row_is_said_so() {
        let folder = TestFolder::new("schedule");
        let broker = broker_in(folder.0.clone());
        apply(&broker, &Request::Remove(2), t(7, 0, 0), utc()).unwrap();
        assert!(apply(&broker, &Request::Remove(1), t(9, 0, 0), utc()).unwrap().contains("Row 1 is removed"));
        assert!(jobs(&broker).unwrap().is_empty());
        assert_eq!(apply(&broker, &Request::Off(1), t(9, 0, 0), utc()).unwrap(), "There is no row 1. /schedule lists the rows.");
        let added =
            apply(&broker, &Request::AtStart { application: "instagram".into(), command: "collect-at-start".into() }, t(9, 0, 0), utc())
                .unwrap();
        assert!(added.contains("at start"), "{added}");
        assert_eq!(jobs(&broker).unwrap().len(), 1);
    }

    #[test]
    fn the_list_shows_each_row_with_its_cadence_its_state_its_last_run_and_when_it_is_due_next() {
        let folder = TestFolder::new("schedule");
        let broker = broker_in(folder.0.clone());
        apply(&broker, &Request::Remove(2), t(7, 0, 0), utc()).unwrap();
        apply(
            &broker,
            &Request::Every { minutes: 60, application: "instagram".into(), command: "collect-at-start".into() },
            t(8, 0, 0),
            utc(),
        )
        .unwrap();
        let before = apply(&broker, &Request::List, t(9, 0, 0), utc()).unwrap();
        assert_eq!(before, "Scheduled: 1 job.\n  1  @instagram collect-at-start  at start and every 60 min  on  never ran  next: now");
        crate::app_state::ran_unattended(
            &broker,
            "instagram",
            "collect-at-start",
            "2026-12-09T09:00:00.000Z",
            "2026-12-09T09:04:00.000Z",
            "1. read 3 posts\n2. downloaded 3",
        )
        .unwrap();
        let after = apply(&broker, &Request::List, t(9, 30, 0), utc()).unwrap();
        assert_eq!(
            after,
            "Scheduled: 1 job.\n  1  @instagram collect-at-start  at start and every 60 min  on  last run 2026-12-09 09:04: 1. read 3 posts  next: 2026-12-09 10:00"
        );
        apply(&broker, &Request::Off(1), t(9, 31, 0), utc()).unwrap();
        assert!(apply(&broker, &Request::List, t(9, 32, 0), utc()).unwrap().ends_with("next: off"));
    }

    #[test]
    fn only_a_row_that_is_on_on_the_list_and_due_is_picked() {
        let job = |id, command: &str, every, at_start, enabled| Job {
            id,
            application: "instagram".into(),
            command: command.into(),
            every_minutes: every,
            at_start,
            enabled,
            last_started: None,
            last_ended: None,
            last_result: None,
            rests: false,
            back_at: None,
        };
        let rows = [
            job(1, "collect-at-start", Some(30), false, true),
            job(2, "collect-at-start", Some(30), false, false),
            job(3, "post", Some(30), false, true),
            job(4, "collect-at-start", None, true, true),
        ];
        let at_tick: Vec<i64> = pick_due(&rows, t(10, 0, 0), true).iter().map(|j| j.id).collect();
        assert_eq!(at_tick, [1]);
        let at_start: Vec<i64> = pick_due(&rows, t(10, 0, 0), false).iter().map(|j| j.id).collect();
        assert_eq!(at_start, [1, 4]);
    }

    #[test]
    fn the_jobs_of_an_archived_agent_do_not_run_and_wait_a_whole_interval_once_it_is_back() {
        let folder = TestFolder::new("schedule");
        let broker = broker_in(folder.0.clone());
        let due_at = |now| {
            let rows = jobs(&broker).unwrap();
            pick_due(&rows, now, true).iter().map(|j| j.application.clone()).collect::<Vec<_>>()
        };
        let change = |from: &str, to: &str, at: DateTime<Utc>| {
            broker
                .shell_write(DOMAIN, "test", CHANGED, |conn| {
                    conn.execute(
                        "INSERT INTO agent_change(agent, from_state, to_state, who, at, reason) VALUES ('mail', ?1, ?2, 'person', ?3, '')",
                        params![from, to, crate::history::stamp(at)],
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(((), 1))
                })
                .unwrap();
        };
        assert_eq!(due_at(t(10, 0, 0)), ["gmail"], "never ran, so due");
        change("enabled", "archived", t(10, 1, 0));
        assert!(due_at(t(12, 0, 0)).is_empty(), "archived: due and not run");
        change("archived", "enabled", t(13, 0, 0));
        assert!(due_at(t(13, 14, 59)).is_empty(), "what came due while it was archived is not made up for");
        assert_eq!(due_at(t(13, 15, 0)), ["gmail"], "a whole interval after it came back");
    }

    #[test]
    fn a_job_whose_agent_rests_once_claimed_is_not_run() {
        let ran = std::cell::Cell::new(false);
        let work = || {
            ran.set(true);
            true
        };
        let claimed_first = || {
            assert!(is_running("test-app", "job-d"), "asked after the claim");
            true
        };
        assert!(!run_claimed("test-app", "job-d", claimed_first, work));
        assert!(!ran.get());
        assert!(!is_running("test-app", "job-d"), "the claim is given back");
        assert!(run_claimed("test-app", "job-d", || false, work));
        assert!(ran.get());
    }

    #[test]
    fn only_the_thread_of_a_scheduled_job_counts_as_one() {
        assert!(!in_job());
        let job = Busy::begin("test-app", "job-c").expect("free");
        assert!(in_job());
        assert!(!std::thread::spawn(in_job).join().unwrap(), "what the person asks for meanwhile runs on another thread");
        drop(job);
        assert!(!in_job());
    }

    #[test]
    fn a_job_whose_previous_run_is_still_going_cannot_begin_again_until_it_ends() {
        let first = Busy::begin("test-app", "job-a").expect("free");
        assert!(Busy::begin("test-app", "job-a").is_none(), "still running");
        assert!(Busy::begin("test-app", "job-b").is_some(), "another job is free");
        drop(first);
        assert!(Busy::begin("test-app", "job-a").is_some(), "free after it ended");
    }

    #[test]
    fn the_fields_the_panel_sends_become_a_request_or_the_sentence_that_says_what_is_wrong() {
        assert_eq!(request_of("list", None, None, None, None), Ok(Request::List));
        assert_eq!(
            request_of("every", None, Some(360), Some("Instagram".into()), Some("Collect-At-Start".into())),
            Ok(Request::Every { minutes: 360, application: "instagram".into(), command: "collect-at-start".into() }),
            "exactly the job's own wait is accepted"
        );
        // One minute below the job's own wait (six hours) is refused, with the least it accepts; a job with no wait of its
        // own takes any interval in range.
        let below = request_of("every", None, Some(359), Some("Instagram".into()), Some("Collect-At-Start".into())).unwrap_err();
        assert!(below.contains("waits 360 minutes") && below.contains("Use 360 or more"), "{below}");
        assert_eq!(own_wait("instagram", "collect-at-start"), Some(360));
        assert_eq!(own_wait("instagram", "other"), None);
        assert_eq!(own_wait("gmail", "new-mail"), Some(15));
        assert!(request_of("every", None, Some(5), Some("a".into()), Some("c".into())).is_ok());
        assert!(request_of("every", None, Some(4), Some("a".into()), Some("c".into())).unwrap_err().contains("from 5 to 10080"));
        assert!(request_of("every", None, Some(10_081), Some("a".into()), Some("c".into())).is_err());
        assert!(request_of("every", None, Some(i64::MAX), Some("a".into()), Some("c".into())).is_err());
        assert!(request_of("off", None, None, None, None).unwrap_err().contains("row number"));
        assert_eq!(request_of("remove", Some(2), None, None, None), Ok(Request::Remove(2)));
        assert!(request_of("dance", None, None, None, None).unwrap_err().starts_with("Usage:"));
    }
}
