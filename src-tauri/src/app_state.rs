//! What every application tells the database about itself: that it is active, when it was last signed in, and its measures
//! (operator, 2026-12-08: "Todas las aplicaciones tienen que notificar a la base de datos que están activas, cuándo fue la
//! última vez que fue logada y toda la métrica necesaria. Todas. No quiero archivos regados para operaciones que caben
//! dentro de una base de datos.").
//!
//! One store, the `apps` domain, in the broker's folder: a row per application (`application`: when its tab last opened,
//! how many times, when it was last seen signed in) and a row per run of one of its commands (`application_run`). A run has
//! an `origin`: `asked` (a command someone typed or handed in) or `unattended` (the application started it by itself, as
//! Instagram's collect at start does). An unattended run also has `told_at`, when Lumi's panel showed its result, empty until
//! then, so a result the panel was not there to show is shown the next time it is ([`untold`], [`told`]). The shell writes
//! it; no runtime asks it. `/app state [name]` reads it ([`app_state_run`]).

use std::sync::Arc;

use broker::Broker;
use rusqlite::{params, Connection, OptionalExtension};
use tauri::{AppHandle, Emitter, Manager};

/// The domain's name in the broker.
pub(crate) const DOMAIN: &str = "apps";

/// The file's name inside the broker's folder.
pub(crate) const FILE: &str = "apps.sqlite";

/// One batch per version of the schema, in order. The third adds how a run began (`origin`) and when the panel showed its
/// result (`told_at`); the runs `collect-at-start` wrote before it are marked as the application's own. The fourth adds the
/// `account` table: the accounts an application's family has beside the default one (`accounts.rs`). The fifth adds
/// `diagnosis` and `diagnosis_entry`: what `/diagnose` recorded of a page, read back by `/diagnose last` and `show`
/// (`diagnose.rs`). The sixth adds `diagnosis_entry.tab`: the tab a row came from. The seventh adds `schedule`: the jobs the
/// application runs by itself, seeded with Instagram's collect at start (`schedule.rs`). The eighth adds `page_image` and
/// `page_image_tag`: the images `/tab images` collected from a page and their tags (`page_images.rs`). The ninth adds `kb_item`,
/// `kb_item_tag` and `kb_item_fts`: the knowledge items `/kb add` keeps, their tags and the full-text index over title and body
/// (`knowledge.rs`). The tenth adds `refine_run`: one row per `/refine` run in a ChatGPT project (`refine.rs`). The eleventh adds `refine_run.sent_mark`: the mark of the text a run sent. The twelfth adds `refine_run.file_path` and `refine_run.file_bytes`: the file `/refine deliver` brought in. The thirteenth adds `refine_run.file_asked_at`: when the phrase asking for the file was sent. The last adds `refine_turn`: one row per later message of a run (`/refine say`).
pub(crate) const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE application(
        id           TEXT PRIMARY KEY,
        opened_at    TEXT,
        signed_in_at TEXT,
        opens        INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE application_run(
        seq         INTEGER PRIMARY KEY,
        application TEXT NOT NULL,
        command     TEXT NOT NULL,
        started_at  TEXT NOT NULL,
        ended_at    TEXT NOT NULL,
        result      TEXT NOT NULL
    );
    CREATE INDEX application_run_last ON application_run(application, command, seq);
    ",
    "
    CREATE TABLE extension(
        id         TEXT PRIMARY KEY,
        name       TEXT NOT NULL,
        version    TEXT NOT NULL,
        fetched_at TEXT NOT NULL,
        bytes      INTEGER NOT NULL,
        sha256     TEXT NOT NULL,
        folder     TEXT NOT NULL,
        source     TEXT NOT NULL
    );
    ",
    "
    ALTER TABLE application_run ADD COLUMN origin TEXT NOT NULL DEFAULT 'asked';
    ALTER TABLE application_run ADD COLUMN told_at TEXT;
    UPDATE application_run SET origin = 'unattended' WHERE command = 'collect-at-start';
    UPDATE application_run SET told_at = ended_at WHERE origin = 'unattended';
    ",
    "
    CREATE TABLE account(
        family     TEXT NOT NULL,
        id         TEXT NOT NULL,
        name       TEXT NOT NULL,
        profile    TEXT NOT NULL UNIQUE,
        created_at TEXT NOT NULL,
        lock       TEXT,
        PRIMARY KEY(family, id)
    );
    ",
    "
    CREATE TABLE diagnosis(
        id         INTEGER PRIMARY KEY,
        target     TEXT NOT NULL,
        command    TEXT NOT NULL,
        started_at TEXT NOT NULL,
        seconds    INTEGER NOT NULL
    );
    CREATE TABLE diagnosis_entry(
        diagnosis INTEGER NOT NULL REFERENCES diagnosis(id),
        seq       INTEGER NOT NULL,
        ms        INTEGER NOT NULL,
        kind      TEXT NOT NULL,
        level     TEXT NOT NULL,
        text      TEXT NOT NULL,
        PRIMARY KEY(diagnosis, seq)
    );
    ",
    "
    ALTER TABLE diagnosis_entry ADD COLUMN tab TEXT NOT NULL DEFAULT '';
    ",
    "
    CREATE TABLE schedule(
        id            INTEGER PRIMARY KEY,
        application   TEXT NOT NULL,
        command       TEXT NOT NULL,
        every_minutes INTEGER,
        at_start      INTEGER NOT NULL DEFAULT 0,
        enabled       INTEGER NOT NULL DEFAULT 1,
        created_at    TEXT NOT NULL,
        UNIQUE(application, command)
    );
    INSERT INTO schedule(application, command, every_minutes, at_start, enabled, created_at)
        VALUES ('instagram', 'collect-at-start', NULL, 1, 1, '2026-12-09T00:00:00.000Z');
    ",
    "
    CREATE TABLE page_image(
        hash     TEXT PRIMARY KEY,
        app      TEXT NOT NULL,
        host     TEXT NOT NULL,
        path     TEXT NOT NULL,
        position INTEGER NOT NULL,
        width    INTEGER NOT NULL,
        height   INTEGER NOT NULL,
        mime     TEXT NOT NULL,
        bytes    INTEGER NOT NULL,
        alt      TEXT NOT NULL,
        file     TEXT NOT NULL,
        taken_at INTEGER NOT NULL
    );
    CREATE TABLE page_image_tag(
        hash TEXT NOT NULL REFERENCES page_image(hash),
        tag  TEXT NOT NULL,
        PRIMARY KEY(hash, tag)
    );
    CREATE INDEX page_image_tag_by_tag ON page_image_tag(tag);
    ",
    "
    CREATE TABLE kb_item(
        id       INTEGER PRIMARY KEY,
        source   TEXT NOT NULL,
        kind     TEXT NOT NULL,
        key      TEXT NOT NULL,
        title    TEXT NOT NULL,
        body     TEXT NOT NULL,
        url      TEXT NOT NULL,
        author   TEXT NOT NULL DEFAULT '',
        at       INTEGER NOT NULL DEFAULT 0,
        hash     TEXT NOT NULL,
        added_at INTEGER NOT NULL,
        UNIQUE(source, key)
    );
    CREATE TABLE kb_item_tag(
        item INTEGER NOT NULL REFERENCES kb_item(id),
        tag  TEXT NOT NULL,
        PRIMARY KEY(item, tag)
    );
    CREATE INDEX kb_item_tag_by_tag ON kb_item_tag(tag);
    CREATE VIRTUAL TABLE kb_item_fts USING fts5(
        title, body,
        content = 'kb_item', content_rowid = 'id',
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER kb_item_ai AFTER INSERT ON kb_item BEGIN
        INSERT INTO kb_item_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
    END;
    CREATE TRIGGER kb_item_ad AFTER DELETE ON kb_item BEGIN
        INSERT INTO kb_item_fts(kb_item_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
    END;
    CREATE TRIGGER kb_item_au AFTER UPDATE ON kb_item BEGIN
        INSERT INTO kb_item_fts(kb_item_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
        INSERT INTO kb_item_fts(rowid, title, body) VALUES (new.id, new.title, new.body);
    END;
    ",
    "
    CREATE TABLE refine_run(
        id           INTEGER PRIMARY KEY,
        tag          TEXT NOT NULL UNIQUE,
        project      TEXT NOT NULL,
        seed_chars   INTEGER NOT NULL,
        prompt_chars INTEGER NOT NULL,
        state        TEXT NOT NULL,
        chat_path    TEXT NOT NULL DEFAULT '',
        answer_chars INTEGER NOT NULL DEFAULT 0,
        started_at   INTEGER NOT NULL,
        ended_at     INTEGER NOT NULL DEFAULT 0,
        note         TEXT NOT NULL DEFAULT ''
    );
    ",
    "
    ALTER TABLE refine_run ADD COLUMN sent_mark TEXT;
    ",
    "
    ALTER TABLE refine_run ADD COLUMN file_path TEXT;
    ALTER TABLE refine_run ADD COLUMN file_bytes INTEGER;
    ",
    "
    ALTER TABLE refine_run ADD COLUMN file_asked_at TEXT;
    ",
    "
    INSERT OR IGNORE INTO schedule(application, command, every_minutes, at_start, enabled, created_at)
        VALUES ('gmail', 'new-mail', 15, 0, 1, '2026-12-25T00:00:00.000Z');
    ",
    "
    CREATE TABLE approval_gate(
        id              INTEGER PRIMARY KEY CHECK (id = 1),
        failures        INTEGER NOT NULL,
        last_failure_at INTEGER
    );
    CREATE TABLE approval_snapshot(
        id        TEXT PRIMARY KEY,
        action_id INTEGER NOT NULL,
        taken_at  INTEGER NOT NULL,
        state     TEXT NOT NULL
    );
    CREATE TABLE approval_event(
        seq       INTEGER PRIMARY KEY,
        at        INTEGER NOT NULL,
        actor     TEXT NOT NULL,
        outcome   TEXT NOT NULL,
        action_id INTEGER,
        counter   INTEGER,
        form      TEXT
    );
    ",
    // Every change of one of Lumi's agents (`team.rs`); its latest row is its state.
    "
    CREATE TABLE agent_change(
        seq        INTEGER PRIMARY KEY,
        agent      TEXT NOT NULL,
        from_state TEXT NOT NULL,
        to_state   TEXT NOT NULL,
        who        TEXT NOT NULL,
        at         TEXT NOT NULL,
        reason     TEXT NOT NULL
    );
    ",
    // The agents the person made (`team.rs`). A deleted one keeps its row, so its name is never taken again; `words` and
    // `works_with` are lists separated by commas.
    "
    CREATE TABLE made_agent(
        name        TEXT PRIMARY KEY,
        words       TEXT NOT NULL,
        works_with  TEXT NOT NULL,
        instruction TEXT NOT NULL,
        created_at  TEXT NOT NULL,
        created_by  TEXT NOT NULL,
        deleted_at  TEXT,
        deleted_by  TEXT
    );
    ",
    // The messages after a refine run's first one (`refine.rs`); `turn` 2 is the first of them.
    "
    CREATE TABLE refine_turn(
        id           INTEGER PRIMARY KEY,
        tag          TEXT NOT NULL,
        turn         INTEGER NOT NULL,
        state        TEXT NOT NULL,
        sent_chars   INTEGER NOT NULL,
        sent_mark    TEXT,
        answer_chars INTEGER NOT NULL DEFAULT 0,
        started_at   INTEGER NOT NULL,
        ended_at     INTEGER NOT NULL DEFAULT 0,
        note         TEXT NOT NULL DEFAULT '',
        UNIQUE (tag, turn)
    );
    ",
    // What each agent ended (`team_live.rs`): a tool, or the answer of a question routed to it. `error` is the code of a failure.
    "
    CREATE TABLE agent_call(
        seq        INTEGER PRIMARY KEY,
        agent      TEXT NOT NULL,
        tool       TEXT NOT NULL,
        started_at TEXT NOT NULL,
        ended_at   TEXT NOT NULL,
        error      TEXT
    );
    CREATE INDEX agent_call_last ON agent_call(agent, ended_at);
    ",
];

const OPENED: &str = "application.opened";
const SIGNED_IN: &str = "application.signed_in";
const RAN: &str = "application.ran";
const RAN_UNATTENDED: &str = "application.ran_unattended";
const TOLD: &str = "application.told";

/// The `origin` of a run the application started by itself, with nobody asking in that moment.
const UNATTENDED: &str = "unattended";

/// The event the shell sends Lumi's panel when a run the application started by itself ends; its payload is the [`Run`].
pub(crate) const JOB_ENDED: &str = "job-ended";

/// How many results at most a panel that was away is told of: the newest ones.
const UNTOLD_LIMIT: u32 = 10;

/// How many runs `/app state <name>` lists: the newest ones.
const RUNS_SHOWN: u32 = 10;

/// The start of a query for [`Run`]s: the columns in the order [`run_of`] reads them.
const RUN_SELECT: &str = "SELECT seq, application, command, origin, started_at, ended_at, result, told_at FROM application_run";

/// Every application: the rows of `application`, and the applications that only have runs (a run can be recorded before a tab
/// ever opened), by id.
const APPLICATIONS_SQL: &str = "
    SELECT id, opened_at, signed_in_at, opens FROM application
    UNION ALL
    SELECT DISTINCT application, NULL, NULL, 0 FROM application_run WHERE application NOT IN (SELECT id FROM application)
    ORDER BY 1";

/// What `/app state` answers to a name followed by more words.
const STATE_USAGE: &str = "Usage: /app state [name]";

/// One run of an application's command, as the `application_run` table holds it. It reaches the panel as it is (the event
/// [`JOB_ENDED`], the command `jobs_untold`), so its field names are those of the front end's `Run` type (`src/jobs.ts`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Run {
    /// The row's number; a later run has a larger one.
    pub(crate) seq: i64,
    /// The application's id.
    pub(crate) application: String,
    /// The command that ran.
    pub(crate) command: String,
    /// `asked` (someone typed or handed in the command) or `unattended` (the application started it by itself).
    pub(crate) origin: String,
    /// When it started, as a stored time.
    pub(crate) started_at: String,
    /// When it ended, as a stored time.
    pub(crate) ended_at: String,
    /// What it answered.
    pub(crate) result: String,
    /// When Lumi's panel showed an unattended run's result; `None` until then.
    pub(crate) told_at: Option<String>,
}

/// What the database holds about one application: its row, and its latest run when it has one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Application {
    /// The application's id.
    pub(crate) id: String,
    /// When its tab last opened; `None` when it never did.
    pub(crate) opened_at: Option<String>,
    /// When it was last found signed in; `None` when it never was.
    pub(crate) signed_in_at: Option<String>,
    /// How many times its tab opened.
    pub(crate) opens: i64,
    /// Its latest run; `None` when it never ran anything.
    pub(crate) last: Option<Run>,
}

/// Records that application `id`'s tab opened at `at`.
pub(crate) fn opened(broker: &Broker, id: &str, at: &str) -> Result<(), String> {
    broker.shell_write(DOMAIN, &format!("apps-{at}"), OPENED, |conn| {
        conn.execute(
            "INSERT INTO application(id, opened_at, opens) VALUES (?1, ?2, 1)
             ON CONFLICT(id) DO UPDATE SET opened_at = excluded.opened_at, opens = opens + 1",
            params![id, at],
        )
        .map_err(|e| e.to_string())?;
        Ok(((), 1))
    })
}

/// Records that application `id` was found signed in at `at`.
pub(crate) fn signed_in(broker: &Broker, id: &str, at: &str) -> Result<(), String> {
    broker.shell_write(DOMAIN, &format!("apps-{at}"), SIGNED_IN, |conn| {
        conn.execute(
            "INSERT INTO application(id, signed_in_at) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET signed_in_at = excluded.signed_in_at",
            params![id, at],
        )
        .map_err(|e| e.to_string())?;
        Ok(((), 1))
    })
}

/// Records one run of `command` of application `id`: when it started, when it ended and what it answered.
pub(crate) fn ran(broker: &Broker, id: &str, command: &str, started_at: &str, ended_at: &str, result: &str) -> Result<(), String> {
    broker.shell_write(DOMAIN, &format!("apps-{ended_at}"), RAN, |conn| {
        conn.execute(
            "INSERT INTO application_run(application, command, started_at, ended_at, result) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, command, started_at, ended_at, result],
        )
        .map_err(|e| e.to_string())?;
        Ok(((), 1))
    })
}

/// When application `id` was last found signed in; `None` when it never was.
pub(crate) fn signed_in_at(broker: &Broker, id: &str) -> Result<Option<String>, String> {
    broker.shell_read(DOMAIN, |conn| {
        let at = conn
            .query_row("SELECT signed_in_at FROM application WHERE id = ?1", params![id], |r| r.get::<_, Option<String>>(0))
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(at.flatten())
    })
}

/// The latest run of `command` of application `id`, as (ended at, result); `None` when it never ran.
pub(crate) fn last_run(broker: &Broker, id: &str, command: &str) -> Result<Option<(String, String)>, String> {
    broker.shell_read(DOMAIN, |conn| {
        conn.query_row(
            "SELECT ended_at, result FROM application_run WHERE application = ?1 AND command = ?2 ORDER BY seq DESC LIMIT 1",
            params![id, command],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())
    })
}

/// The latest run of every command of every application that records its runs, as (application, command, ended at), by
/// application then command.
pub(crate) fn last_runs(broker: &Broker) -> Result<Vec<(String, String, String)>, String> {
    broker.shell_read(DOMAIN, |conn| {
        let mut read = conn
            .prepare("SELECT application, command, MAX(ended_at) FROM application_run GROUP BY application, command ORDER BY application, command")
            .map_err(|e| e.to_string())?;
        let rows = read
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    })
}

/// [`last_runs`] as a person reads it, times in `offset`: what "when did everything last run" is answered with (BUGS
/// `B-scheduler-cannot-say-last-sync`).
pub(crate) fn last_runs_text(runs: &[(String, String, String)], offset: chrono::FixedOffset) -> String {
    if runs.is_empty() {
        return "No run of any application is recorded yet.".to_owned();
    }
    let lines: Vec<String> =
        runs.iter().map(|(application, command, at)| format!("  @{application} {command}: {}", shown(at, offset))).collect();
    format!("Last run of each command that records its runs, scheduled or not:\n{}", lines.join("\n"))
}

/// Records one run the application started by itself ([`UNATTENDED`]): as [`ran`], and answers the new row's number.
pub(crate) fn ran_unattended(
    broker: &Broker,
    id: &str,
    command: &str,
    started_at: &str,
    ended_at: &str,
    result: &str,
) -> Result<i64, String> {
    broker.shell_write(DOMAIN, &format!("apps-{ended_at}"), RAN_UNATTENDED, |conn| {
        conn.execute(
            "INSERT INTO application_run(application, command, origin, started_at, ended_at, result) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, command, UNATTENDED, started_at, ended_at, result],
        )
        .map_err(|e| e.to_string())?;
        Ok((conn.last_insert_rowid(), 1))
    })
}

/// A row of [`RUN_SELECT`]'s columns as a [`Run`].
fn run_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        seq: r.get(0)?,
        application: r.get(1)?,
        command: r.get(2)?,
        origin: r.get(3)?,
        started_at: r.get(4)?,
        ended_at: r.get(5)?,
        result: r.get(6)?,
        told_at: r.get(7)?,
    })
}

/// A row of [`APPLICATIONS_SQL`] as an [`Application`] that has no latest run yet.
fn application_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Application> {
    Ok(Application { id: r.get(0)?, opened_at: r.get(1)?, signed_in_at: r.get(2)?, opens: r.get(3)?, last: None })
}

/// The unattended runs whose result Lumi's panel has not shown yet: the newest [`UNTOLD_LIMIT`] of them, oldest first.
pub(crate) fn untold(broker: &Broker) -> Result<Vec<Run>, String> {
    broker.shell_read(DOMAIN, |conn| {
        let sql = format!("{RUN_SELECT} WHERE origin = ?1 AND told_at IS NULL ORDER BY seq DESC LIMIT ?2");
        let mut statement = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![UNATTENDED, UNTOLD_LIMIT], run_of).map_err(|e| e.to_string())?;
        let mut newest_first = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        newest_first.reverse();
        Ok(newest_first)
    })
}

/// Marks the runs `seqs` as shown by the panel at `at`. A run already marked keeps the time it has. An empty list writes
/// nothing.
pub(crate) fn told(broker: &Broker, seqs: &[i64], at: &str) -> Result<(), String> {
    if seqs.is_empty() {
        return Ok(());
    }
    broker.shell_write(DOMAIN, &format!("apps-{at}"), TOLD, |conn| {
        let mut changed = 0;
        for seq in seqs {
            let rows = conn
                .execute("UPDATE application_run SET told_at = ?1 WHERE seq = ?2 AND told_at IS NULL", params![at, seq])
                .map_err(|e| e.to_string())?;
            changed += rows as u64;
        }
        Ok(((), changed))
    })
}

/// The runs of application `id` on `conn`, newest first, at most `limit`.
fn runs_of(conn: &Connection, id: &str, limit: u32) -> Result<Vec<Run>, String> {
    let sql = format!("{RUN_SELECT} WHERE application = ?1 ORDER BY seq DESC LIMIT ?2");
    let mut statement = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![id, limit], run_of).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// Application `id`'s runs, newest first, at most `limit`.
pub(crate) fn runs(broker: &Broker, id: &str, limit: u32) -> Result<Vec<Run>, String> {
    broker.shell_read(DOMAIN, |conn| runs_of(conn, id, limit))
}

/// Every application by id, each with its latest run when it has one. An application that has runs but no `application` row is
/// one too, with no opens and no times: a run can be recorded before a tab ever opened.
pub(crate) fn applications(broker: &Broker) -> Result<Vec<Application>, String> {
    broker.shell_read(DOMAIN, |conn| {
        let mut statement = conn.prepare(APPLICATIONS_SQL).map_err(|e| e.to_string())?;
        let rows = statement.query_map([], application_of).map_err(|e| e.to_string())?;
        let mut apps = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        for app in &mut apps {
            app.last = runs_of(conn, &app.id, 1)?.pop();
        }
        Ok(apps)
    })
}

/// A stored time as a moment in `offset`; `None` for a text that is not an RFC 3339 time.
fn moment(stamp: &str, offset: chrono::FixedOffset) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(stamp).ok().map(|at| at.with_timezone(&offset))
}

/// A stored time as `YYYY-MM-DD HH:MM` in `offset`; a text that is not an RFC 3339 time is answered as it is stored.
pub(crate) fn shown(stamp: &str, offset: chrono::FixedOffset) -> String {
    moment(stamp, offset).map_or_else(|| stamp.to_owned(), |at| at.format("%Y-%m-%d %H:%M").to_string())
}

/// `<start> to <end>`, both as [`shown`]; the end is only its `HH:MM` when it falls on the start's day in `offset`.
fn span(started_at: &str, ended_at: &str, offset: chrono::FixedOffset) -> String {
    let end = match (moment(started_at, offset), moment(ended_at, offset)) {
        (Some(from), Some(to)) if from.date_naive() == to.date_naive() => to.format("%H:%M").to_string(),
        _ => shown(ended_at, offset),
    };
    format!("{} to {end}", shown(started_at, offset))
}

/// The words for who started a run: `by itself` for an unattended one, `asked` for any other.
fn how(run: &Run) -> &'static str {
    if run.origin == UNATTENDED {
        "by itself"
    } else {
        "asked"
    }
}

/// `<command>, <asked | by itself>, <start> to <end>`.
fn run_line(run: &Run, offset: chrono::FixedOffset) -> String {
    format!("{}, {}, {}", run.command, how(run), span(&run.started_at, &run.ended_at, offset))
}

/// `opened <time> (<opens> times)`, or `never opened`.
fn opened_phrase(app: &Application, offset: chrono::FixedOffset) -> String {
    let Some(at) = &app.opened_at else { return "never opened".to_owned() };
    let times = if app.opens == 1 { "time" } else { "times" };
    format!("opened {} ({} {times})", shown(at, offset), app.opens)
}

/// The applications whose session Casement looks at ([`note_signed_in`]'s callers: `gmail_page.rs`, `instagram.rs`,
/// `refine.rs`). A new caller is added here.
const SESSION_LOOKED_AT: [&str; 3] = ["gmail", "instagram", "chatgpt"];

/// `signed in <time>`; `never seen signed in` when Casement looks and did not see it; `sign-in not checked` when it never
/// looks: Outlook and Teams were told as never signed in with the person's session open in both (2026-12-22, BUGS
/// `B-app-state-never-sees-outlook-or-teams-signed-in`).
fn signed_in_phrase(app: &Application, offset: chrono::FixedOffset) -> String {
    match &app.signed_in_at {
        Some(at) => format!("signed in {}", shown(at, offset)),
        None if SESSION_LOOKED_AT.contains(&app.id.as_str()) => "never seen signed in".to_owned(),
        None => "sign-in not checked".to_owned(),
    }
}

/// What `/app state` says: how many applications are recorded and, one line each, when it was opened, when it was last seen
/// signed in and its latest run.
fn list_text(apps: &[Application], offset: chrono::FixedOffset) -> String {
    if apps.is_empty() {
        return "No application has recorded anything yet.".to_owned();
    }
    let mut lines = vec![format!("Applications: {} recorded.", apps.len())];
    for app in apps {
        let last = match &app.last {
            Some(run) => format!("last run: {}", run_line(run, offset)),
            None => "no run recorded".to_owned(),
        };
        lines.push(format!("  {}  {}  {}  {last}", app.id, opened_phrase(app, offset), signed_in_phrase(app, offset)));
    }
    lines.push("Use /app state <name> for an application's runs.".to_owned());
    lines.join("\n")
}

/// What `/app state <name>` says: the application's opens and sign-in, then its `rows` (newest first), each followed by its
/// result with every line indented.
fn runs_text(app: &Application, rows: &[Run], offset: chrono::FixedOffset) -> String {
    let mut lines = vec![format!("{}: {}; {}.", app.id, opened_phrase(app, offset), signed_in_phrase(app, offset))];
    if rows.is_empty() {
        lines.push("No run recorded.".to_owned());
        return lines.join("\n");
    }
    lines.push(format!("Runs, newest first ({}):", rows.len()));
    for run in rows {
        lines.push(format!("  {}", run_line(run, offset)));
        lines.extend(run.result.lines().map(|line| format!("    {line}")));
    }
    lines.join("\n")
}

/// The text of `/app state [name]`: every application, or the one `name` names in any case with its newest [`RUNS_SHOWN`] runs.
fn state_text(broker: &Broker, name: Option<&str>, offset: chrono::FixedOffset) -> Result<String, String> {
    let apps = applications(broker)?;
    let Some(name) = name else { return Ok(list_text(&apps, offset)) };
    let wanted = name.to_lowercase();
    let Some(found) = apps.iter().find(|a| a.id.to_lowercase() == wanted) else {
        return Ok(format!("No application named {name} has recorded anything. /app state lists the recorded ones."));
    };
    Ok(runs_text(found, &runs(broker, &found.id, RUNS_SHOWN)?, offset))
}

fn now() -> String {
    crate::history::stamp(chrono::Utc::now())
}

/// The time text of this moment, for a caller that times a run.
pub(crate) fn stamp_now() -> String {
    now()
}

fn report(done: Result<(), String>) {
    if let Err(e) = done {
        eprintln!("app state: {e}");
    }
}

/// [`opened`] for the application's tab that just opened; a failure is only printed.
pub(crate) fn note_opened(app: &AppHandle, id: &str) {
    if let Some(broker) = app.try_state::<Arc<Broker>>() {
        report(opened(&broker, id, &now()));
    }
}

/// [`signed_in`] for an application found signed in now; a failure is only printed.
pub(crate) fn note_signed_in(app: &AppHandle, id: &str) {
    if let Some(broker) = app.try_state::<Arc<Broker>>() {
        report(signed_in(&broker, id, &now()));
    }
}

/// [`ran`] for a run of `command` that started at `started_at` and ends now; a failure is only printed.
pub(crate) fn note_ran(app: &AppHandle, id: &str, command: &str, started_at: &str, result: &str) {
    if let Some(broker) = app.try_state::<Arc<Broker>>() {
        report(ran(&broker, id, command, started_at, &now(), result));
    }
}

/// [`ran_unattended`], answering the run as it was written: `told_at` still empty.
fn record_job(broker: &Broker, id: &str, command: &str, started_at: &str, ended_at: &str, result: &str) -> Result<Run, String> {
    let seq = ran_unattended(broker, id, command, started_at, ended_at, result)?;
    Ok(Run {
        seq,
        application: id.to_owned(),
        command: command.to_owned(),
        origin: UNATTENDED.to_owned(),
        started_at: started_at.to_owned(),
        ended_at: ended_at.to_owned(),
        result: result.to_owned(),
        told_at: None,
    })
}

/// [`ran_unattended`] for a run of `command` that the application started by itself at `started_at` and that ends now, then
/// tells Lumi's panel with the event [`JOB_ENDED`], carrying the [`Run`] as it was written. The panel shows the result as a
/// note, and the database keeps it ([`untold`]) until the panel showed it, so a panel that was closed, or not started yet,
/// shows it the next time it is there. A failure of either step is only printed.
pub(crate) fn note_ran_unattended(app: &AppHandle, id: &str, command: &str, started_at: &str, result: &str) {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return };
    let job = match record_job(&broker, id, command, started_at, &now(), result) {
        Ok(job) => job,
        Err(e) => {
            eprintln!("app state: {e}");
            return;
        }
    };
    if let Err(e) = app.emit_to("lumi", JOB_ENDED, job) {
        eprintln!("app state: the panel could not be told: {e}");
    }
}

/// [`note_ran_unattended`] for a run that has nothing to say: the row is written as already told, so `/schedule` and `/app state`
/// show that it ran and the panel shows no note.
pub(crate) fn note_ran_quietly(app: &AppHandle, id: &str, command: &str, started_at: &str, result: &str) {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return };
    let ended = now();
    report(ran_unattended(&broker, id, command, started_at, &ended, result).and_then(|seq| told(&broker, &[seq], &ended)));
}

/// Whether the database holds a sign-in time for application `id`. A database that cannot be read answers no.
pub(crate) fn was_signed_in(app: &AppHandle, id: &str) -> bool {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return false };
    match signed_in_at(&broker, id) {
        Ok(at) => at.is_some(),
        Err(e) => {
            eprintln!("app state: {e}");
            false
        }
    }
}

/// Whether a start-up job of `command` of application `id` may run now: `check` is given the latest run of that command as
/// (ended at, result) and the time, and answers `Ok` or the reason it must wait. A database that cannot be read, or no broker
/// yet, answers `Ok` (the job runs as it did before), after printing why.
pub(crate) fn start_job_may_run(
    app: &AppHandle,
    id: &str,
    command: &str,
    check: impl FnOnce(Option<(&str, &str)>, chrono::DateTime<chrono::Utc>) -> Result<(), String>,
) -> Result<(), String> {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return Ok(()) };
    match last_run(&broker, id, command) {
        Ok(last) => check(last.as_ref().map(|(at, result)| (at.as_str(), result.as_str())), chrono::Utc::now()),
        Err(e) => {
            eprintln!("app state: {e}");
            Ok(())
        }
    }
}

/// Runs `work` against the shell's broker on a thread that may block, so a command never holds the async runtime (as
/// `extensions::extension_run` does); the failure of any step is a text.
pub(crate) async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Broker) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let task = tauri::async_runtime::spawn_blocking(move || {
        let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
        work(&broker)
    });
    task.await.map_err(|e| e.to_string())?
}

/// `/app state [name]`: when each application was opened and last seen signed in and what it ran, or one application's newest
/// runs with their results. Times are shown on this machine's own clock.
#[tauri::command]
pub(crate) async fn app_state_run(app: AppHandle, args: Option<String>) -> String {
    let original = args.unwrap_or_default();
    let mut words = original.split_whitespace();
    let name = words.next().map(str::to_owned);
    if words.next().is_some() {
        return STATE_USAGE.to_owned();
    }
    let offset = *chrono::Local::now().offset();
    match blocking(app, move |broker| state_text(broker, name.as_deref(), offset)).await {
        Ok(text) => text,
        Err(e) => format!("The applications' state could not be read: {e}"),
    }
}

/// The unattended runs Lumi's panel has not shown yet, oldest first: what ended while it was closed or not started. A
/// database that cannot be read answers none, and says why on standard error.
#[tauri::command]
pub(crate) async fn jobs_untold(app: AppHandle) -> Vec<Run> {
    blocking(app, untold).await.unwrap_or_else(|e| {
        eprintln!("app state: {e}");
        Vec::new()
    })
}

/// The panel showed the runs `seqs`: they are marked told now, so they are not shown again. A failure is only printed.
#[tauri::command]
pub(crate) async fn jobs_told(app: AppHandle, seqs: Vec<i64>) {
    report(blocking(app, move |broker| told(broker, &seqs, &now())).await);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    /// A stored time on 2026-12-08 at `hour:minute`, UTC.
    fn at(hour: u32, minute: u32) -> String {
        format!("2026-12-08T{hour:02}:{minute:02}:00.000Z")
    }

    fn utc() -> chrono::FixedOffset {
        chrono::FixedOffset::east_opt(0).unwrap()
    }

    /// The offset `hours` hours west of UTC: `west(3)` is -03:00.
    fn west(hours: i32) -> chrono::FixedOffset {
        chrono::FixedOffset::west_opt(hours * 3600).unwrap()
    }

    fn sample_run(seq: i64, command: &str, origin: &str, started_at: &str, ended_at: &str, result: &str) -> Run {
        Run {
            seq,
            application: "instagram".to_owned(),
            command: command.to_owned(),
            origin: origin.to_owned(),
            started_at: started_at.to_owned(),
            ended_at: ended_at.to_owned(),
            result: result.to_owned(),
            told_at: None,
        }
    }

    fn application(id: &str, opened: Option<&str>, signed: Option<&str>, opens: i64, last: Option<Run>) -> Application {
        Application { id: id.to_owned(), opened_at: opened.map(str::to_owned), signed_in_at: signed.map(str::to_owned), opens, last }
    }

    #[test]
    fn an_application_never_seen_has_no_sign_in_and_no_run() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        assert_eq!(signed_in_at(&broker, "instagram").unwrap(), None);
        assert_eq!(last_run(&broker, "instagram", "collect").unwrap(), None);
    }

    #[test]
    fn opening_an_application_twice_counts_two_opens() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        opened(&broker, "instagram", "2026-12-08T10:00:00.000Z").unwrap();
        opened(&broker, "instagram", "2026-12-08T11:00:00.000Z").unwrap();
        let (opens, at) = broker
            .shell_read(DOMAIN, |conn| {
                conn.query_row("SELECT opens, opened_at FROM application WHERE id = 'instagram'", [], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!((opens, at.as_str()), (2, "2026-12-08T11:00:00.000Z"));
        assert_eq!(signed_in_at(&broker, "instagram").unwrap(), None, "opening is not signing in");
    }

    #[test]
    fn a_sign_in_comes_back_with_its_time_and_keeps_the_opens() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        opened(&broker, "instagram", "2026-12-08T10:00:00.000Z").unwrap();
        signed_in(&broker, "instagram", "2026-12-08T10:05:00.000Z").unwrap();
        assert_eq!(signed_in_at(&broker, "instagram").unwrap().as_deref(), Some("2026-12-08T10:05:00.000Z"));
        let opens = broker
            .shell_read(DOMAIN, |c| {
                c.query_row("SELECT opens FROM application WHERE id = 'instagram'", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(opens, 1);
    }

    #[test]
    fn the_later_of_two_runs_is_the_last_run() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        ran(&broker, "instagram", "collect", "2026-12-08T10:00:00.000Z", "2026-12-08T10:01:00.000Z", "first").unwrap();
        ran(&broker, "instagram", "collect", "2026-12-08T11:00:00.000Z", "2026-12-08T11:02:00.000Z", "second").unwrap();
        ran(&broker, "instagram", "other", "2026-12-08T12:00:00.000Z", "2026-12-08T12:01:00.000Z", "elsewhere").unwrap();
        assert_eq!(last_run(&broker, "instagram", "collect").unwrap(), Some(("2026-12-08T11:02:00.000Z".to_owned(), "second".to_owned())));
        assert_eq!(last_run(&broker, "jira", "collect").unwrap(), None);
    }

    #[test]
    fn the_last_runs_give_each_command_once_with_its_latest_end() {
        let folder = TestFolder::new("app-state-last-runs");
        let broker = broker_in(folder.0.clone());
        let utc = chrono::FixedOffset::east_opt(0).unwrap();
        assert_eq!(last_runs(&broker).unwrap(), Vec::new());
        assert_eq!(last_runs_text(&[], utc), "No run of any application is recorded yet.");
        ran(&broker, "instagram", "collect", "2026-12-08T10:00:00.000Z", "2026-12-08T10:01:00.000Z", "first").unwrap();
        ran(&broker, "instagram", "collect", "2026-12-08T11:00:00.000Z", "2026-12-08T11:02:00.000Z", "second").unwrap();
        ran(&broker, "gmail", "sync", "2026-12-09T07:00:00.000Z", "2026-12-09T07:30:00.000Z", "read").unwrap();
        let runs = last_runs(&broker).unwrap();
        assert_eq!(
            runs,
            vec![
                ("gmail".to_owned(), "sync".to_owned(), "2026-12-09T07:30:00.000Z".to_owned()),
                ("instagram".to_owned(), "collect".to_owned(), "2026-12-08T11:02:00.000Z".to_owned()),
            ]
        );
        assert_eq!(
            last_runs_text(&runs, utc),
            "Last run of each command that records its runs, scheduled or not:\n  @gmail sync: 2026-12-09 07:30\n  @instagram collect: 2026-12-08 11:02"
        );
    }

    #[test]
    fn a_run_the_application_started_by_itself_is_unattended_and_one_asked_for_is_not() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        let seq = ran_unattended(&broker, "instagram", "collect-at-start", &at(10, 0), &at(10, 4), "done").unwrap();
        ran(&broker, "instagram", "collect", &at(11, 0), &at(11, 1), "asked for").unwrap();
        let rows = runs(&broker, "instagram", 10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], sample_run(rows[0].seq, "collect", "asked", &at(11, 0), &at(11, 1), "asked for"));
        assert_eq!(rows[1], sample_run(seq, "collect-at-start", "unattended", &at(10, 0), &at(10, 4), "done"));
        assert!(rows[0].seq > seq, "the row numbers grow");
    }

    #[test]
    fn the_untold_runs_are_the_newest_ten_unattended_ones_oldest_first() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        for n in 0..12 {
            ran_unattended(&broker, "instagram", &format!("job-{n}"), &at(10, n), &at(10, n + 1), "done").unwrap();
        }
        ran(&broker, "instagram", "asked", &at(11, 0), &at(11, 1), "not unattended").unwrap();
        let first = untold(&broker).unwrap();
        let commands: Vec<&str> = first.iter().map(|r| r.command.as_str()).collect();
        assert_eq!(commands, ["job-2", "job-3", "job-4", "job-5", "job-6", "job-7", "job-8", "job-9", "job-10", "job-11"]);
        let seqs: Vec<i64> = first.iter().map(|r| r.seq).collect();
        told(&broker, &seqs, &at(12, 0)).unwrap();
        let rest = untold(&broker).unwrap();
        assert_eq!(rest.iter().map(|r| r.command.as_str()).collect::<Vec<_>>(), ["job-0", "job-1"]);
    }

    #[test]
    fn a_run_is_told_once_with_the_first_time_and_an_empty_list_writes_nothing() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        let a = ran_unattended(&broker, "instagram", "one", &at(10, 0), &at(10, 1), "1").unwrap();
        let b = ran_unattended(&broker, "instagram", "two", &at(10, 2), &at(10, 3), "2").unwrap();
        told(&broker, &[a], &at(12, 0)).unwrap();
        told(&broker, &[a, b], &at(13, 0)).unwrap();
        let rows = runs(&broker, "instagram", 10).unwrap();
        assert_eq!(rows[0].told_at, Some(at(13, 0)), "the second run was told at the second call");
        assert_eq!(rows[1].told_at, Some(at(12, 0)), "the first run keeps the time it was told at first");
        assert!(untold(&broker).unwrap().is_empty());
        let audited = broker.audit(DOMAIN).unwrap().len();
        told(&broker, &[], &at(14, 0)).unwrap();
        assert_eq!(broker.audit(DOMAIN).unwrap().len(), audited, "an empty list wrote nothing");
    }

    #[test]
    fn the_applications_come_by_id_each_with_its_latest_run_and_one_with_only_runs_is_one_too() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        opened(&broker, "jira", &at(9, 0)).unwrap();
        opened(&broker, "instagram", &at(10, 0)).unwrap();
        signed_in(&broker, "instagram", &at(10, 5)).unwrap();
        ran(&broker, "instagram", "collect", &at(11, 0), &at(11, 1), "asked for").unwrap();
        let later = ran_unattended(&broker, "instagram", "collect-at-start", &at(12, 0), &at(12, 4), "by itself").unwrap();
        ran(&broker, "extensions", "fetch", &at(13, 0), &at(13, 2), "fetched").unwrap();
        let apps = applications(&broker).unwrap();
        assert_eq!(apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["extensions", "instagram", "jira"]);
        let (extensions, instagram, jira) = (&apps[0], &apps[1], &apps[2]);
        assert_eq!((extensions.opens, extensions.opened_at.as_deref(), extensions.signed_in_at.as_deref()), (0, None, None));
        assert_eq!(extensions.last.as_ref().map(|r| r.command.as_str()), Some("fetch"));
        assert_eq!((instagram.opens, instagram.opened_at.clone()), (1, Some(at(10, 0))));
        assert_eq!(instagram.signed_in_at, Some(at(10, 5)));
        assert_eq!(instagram.last.as_ref().map(|r| r.seq), Some(later), "the latest run is the one with the highest number");
        assert_eq!((jira.opens, jira.last.clone()), (1, None));
    }

    #[test]
    fn a_new_database_has_no_application() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        assert!(applications(&broker).unwrap().is_empty());
    }

    #[test]
    fn an_applications_runs_come_newest_first_and_no_more_than_the_limit() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        for n in 0..3 {
            ran(&broker, "instagram", &format!("run-{n}"), &at(10, n), &at(10, n + 1), "r").unwrap();
        }
        ran(&broker, "jira", "elsewhere", &at(11, 0), &at(11, 1), "r").unwrap();
        let two = runs(&broker, "instagram", 2).unwrap();
        assert_eq!(two.iter().map(|r| r.command.as_str()).collect::<Vec<_>>(), ["run-2", "run-1"]);
        assert!(runs(&broker, "nobody", 5).unwrap().is_empty());
    }

    #[test]
    fn the_third_batch_marks_the_old_collect_at_start_runs_unattended_and_leaves_the_others_asked() {
        assert_eq!(MIGRATIONS.len(), 19);
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.execute_batch(MIGRATIONS[1]).unwrap();
        for command in ["collect", "collect-at-start"] {
            conn.execute(
                "INSERT INTO application_run(application, command, started_at, ended_at, result) VALUES ('instagram', ?1, 's', 'e', 'r')",
                params![command],
            )
            .unwrap();
        }
        conn.execute_batch(MIGRATIONS[2]).unwrap();
        let mut statement = conn.prepare("SELECT origin FROM application_run ORDER BY seq").unwrap();
        let origins = statement.query_map([], |r| r.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(origins, ["asked", "unattended"]);
        let mut statement = conn.prepare("SELECT told_at FROM application_run ORDER BY seq").unwrap();
        let told = statement.query_map([], |r| r.get::<_, Option<String>>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(told, [None, Some("e".to_owned())], "the old unattended runs are not brought to the panel all at once");
    }

    #[test]
    fn the_fourth_batch_adds_the_account_table_with_one_profile_for_one_account_only() {
        let conn = Connection::open_in_memory().unwrap();
        for batch in MIGRATIONS {
            conn.execute_batch(batch).unwrap();
        }
        let row = |family: &str, id: &str, profile: &str| {
            conn.execute(
                "INSERT INTO account(family, id, name, profile, created_at) VALUES (?1, ?2, 'n', ?3, 't')",
                params![family, id, profile],
            )
        };
        row("teams", "work", "teams--work").unwrap();
        assert!(row("teams", "work", "teams--other").is_err(), "an account is one (family, id)");
        assert!(row("slack", "work", "teams--work").is_err(), "a profile folder serves one account");
        row("slack", "work", "slack--work").unwrap();
        let lock: Option<String> = conn.query_row("SELECT lock FROM account LIMIT 1", [], |r| r.get(0)).unwrap();
        assert_eq!(lock, None, "the lock is for a later slice");
    }

    #[test]
    fn a_stored_time_is_shown_to_the_minute_in_the_offset_and_a_text_that_is_no_time_as_it_is() {
        assert_eq!(shown("2026-12-08T10:00:00.000Z", utc()), "2026-12-08 10:00");
        assert_eq!(shown("2026-12-09T01:10:00.000Z", utc()), "2026-12-09 01:10");
        assert_eq!(shown("2026-12-09T01:10:00.000Z", west(3)), "2026-12-08 22:10");
        assert_eq!(shown("", utc()), "");
        assert_eq!(shown("not a time", utc()), "not a time");
    }

    #[test]
    fn the_end_is_only_a_clock_time_when_it_falls_on_the_starts_day_in_the_offset() {
        let (start, end) = ("2026-12-08T01:00:00.000Z", "2026-12-08T04:00:00.000Z");
        assert_eq!(span(start, end, utc()), "2026-12-08 01:00 to 04:00");
        assert_eq!(span(start, end, west(3)), "2026-12-07 22:00 to 2026-12-08 01:00");
        assert_eq!(span("not a time", end, utc()), "not a time to 2026-12-08 04:00");
        assert_eq!(span(start, "", utc()), "2026-12-08 01:00 to ");
    }

    #[test]
    fn the_list_has_one_line_per_application_with_its_opens_sign_in_and_last_run() {
        let by_itself = sample_run(7, "collect-at-start", "unattended", &at(10, 1), &at(10, 4), "done");
        let across_midnight = sample_run(3, "fetch", "asked", "2026-12-07T23:50:00.000Z", &at(0, 10), "fetched");
        let apps = [
            application("instagram", Some(&at(10, 0)), Some(&at(10, 5)), 3, Some(by_itself)),
            application("jira", None, None, 0, None),
            application("extensions", None, None, 0, Some(across_midnight)),
        ];
        let expected = [
            "Applications: 3 recorded.",
            "  instagram  opened 2026-12-08 10:00 (3 times)  signed in 2026-12-08 10:05  last run: collect-at-start, by itself, 2026-12-08 10:01 to 10:04",
            "  jira  never opened  sign-in not checked  no run recorded",
            "  extensions  never opened  sign-in not checked  last run: fetch, asked, 2026-12-07 23:50 to 2026-12-08 00:10",
            "Use /app state <name> for an application's runs.",
        ]
        .join("\n");
        assert_eq!(list_text(&apps, utc()), expected);
        assert_eq!(list_text(&[], utc()), "No application has recorded anything yet.");
    }

    #[test]
    fn the_runs_text_shows_the_application_then_each_run_with_its_result_indented() {
        let app = application("instagram", Some(&at(10, 0)), Some(&at(10, 5)), 1, None);
        let rows = [
            sample_run(7, "collect-at-start", "unattended", &at(10, 1), &at(10, 4), "1. Read 12 posts.\n2. Downloaded 3."),
            sample_run(5, "collect", "asked", "2026-12-07T09:00:00.000Z", "2026-12-07T09:02:00.000Z", "done"),
        ];
        let expected = [
            "instagram: opened 2026-12-08 10:00 (1 time); signed in 2026-12-08 10:05.",
            "Runs, newest first (2):",
            "  collect-at-start, by itself, 2026-12-08 10:01 to 10:04",
            "    1. Read 12 posts.",
            "    2. Downloaded 3.",
            "  collect, asked, 2026-12-07 09:00 to 09:02",
            "    done",
        ]
        .join("\n");
        assert_eq!(runs_text(&app, &rows, utc()), expected);
        let never = application("jira", None, None, 0, None);
        assert_eq!(runs_text(&never, &[], utc()), "jira: never opened; sign-in not checked.\nNo run recorded.");
        // Only an application whose session is looked at is told as never signed in.
        let looked_at = application("gmail", None, None, 0, None);
        assert_eq!(runs_text(&looked_at, &[], utc()), "gmail: never opened; never seen signed in.\nNo run recorded.");
        let silent = runs_text(&never, &[sample_run(9, "collect", "asked", &at(10, 0), &at(10, 1), "")], utc());
        assert!(silent.ends_with("(1):\n  collect, asked, 2026-12-08 10:00 to 10:01"), "{silent}");
    }

    #[test]
    fn the_state_text_lists_the_applications_or_one_of_them_by_name_in_any_case() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        assert_eq!(state_text(&broker, None, utc()).unwrap(), "No application has recorded anything yet.");
        opened(&broker, "instagram", &at(10, 0)).unwrap();
        signed_in(&broker, "instagram", &at(10, 5)).unwrap();
        ran_unattended(&broker, "instagram", "collect-at-start", &at(10, 1), &at(10, 4), "1. read\n2. downloaded").unwrap();
        let list = state_text(&broker, None, utc()).unwrap();
        assert!(list.starts_with("Applications: 1 recorded.\n  instagram  opened 2026-12-08 10:00 (1 time)"), "{list}");
        assert!(list.contains("last run: collect-at-start, by itself, 2026-12-08 10:01 to 10:04"), "{list}");
        let expected = [
            "instagram: opened 2026-12-08 10:00 (1 time); signed in 2026-12-08 10:05.",
            "Runs, newest first (1):",
            "  collect-at-start, by itself, 2026-12-08 10:01 to 10:04",
            "    1. read",
            "    2. downloaded",
        ]
        .join("\n");
        assert_eq!(state_text(&broker, Some("InstaGram"), utc()).unwrap(), expected);
        assert_eq!(
            state_text(&broker, Some("nobody"), utc()).unwrap(),
            "No application named nobody has recorded anything. /app state lists the recorded ones."
        );
    }

    #[test]
    fn the_job_told_to_the_panel_is_the_row_that_was_written() {
        let folder = TestFolder::new("app-state");
        let broker = broker_in(folder.0.clone());
        let job = record_job(&broker, "instagram", "collect-at-start", &at(10, 0), &at(10, 4), "done").unwrap();
        assert_eq!(runs(&broker, "instagram", 1).unwrap(), std::slice::from_ref(&job));
        assert_eq!((job.origin.as_str(), job.told_at.as_deref()), ("unattended", None));
    }

    #[test]
    fn a_run_goes_to_the_panel_with_the_field_names_of_its_front_end_type() {
        let job = sample_run(7, "collect-at-start", "unattended", &at(10, 0), &at(10, 4), "done");
        let sent = serde_json::to_value(&job).unwrap();
        let expected = serde_json::json!({
            "seq": 7, "application": "instagram", "command": "collect-at-start", "origin": "unattended",
            "started_at": at(10, 0), "ended_at": at(10, 4), "result": "done", "told_at": null
        });
        assert_eq!(sent, expected);
    }
}
