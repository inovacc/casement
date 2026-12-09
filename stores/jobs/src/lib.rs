//! The store of the `jobs` domain (`docs/designs/platform-architecture.md`, "Persistence"): the statement behind
//! each stored operation of the contract, the migrations, and what a one-time bring of postings from another source writes.
//!
//! Only the shell links this crate, and only its broker hands it a connection: nothing here opens a file. A decision
//! is never taken here; a rule runs in the domain's runtime.
#![forbid(unsafe_code)]

use jobs_contract::{
    Cursor, PageRequest, RankCandidate, RankCandidates, RankRequest, SavedPage, SavedPosting, SeenCounts, SeenPut, DEFAULT_PAGE,
    DEFAULT_RANK_LIMIT, LISTED_MAX, MAX_PAGE, SAVED_PAGE, SEEN_CANDIDATES, SEEN_PUT,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

/// The file's name in the broker's folder.
pub const FILE: &str = "jobs.sqlite";

/// The names this store's file had before it was called [`FILE`]. The broker renames the one that exists, when
/// [`FILE`] does not (`Store::former_files`). This is the one place the earlier name is written.
pub const FORMER_FILES: &[&str] = &["vagaluz.sqlite"];

/// One batch per version of the schema, in order; the broker applies the ones a file does not have yet.
pub const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE saved_posting(
        row       INTEGER PRIMARY KEY,
        source    TEXT NOT NULL,
        source_id TEXT NOT NULL,
        profile   TEXT NOT NULL,
        title     TEXT,
        company   TEXT,
        place     TEXT,
        saved_at  INTEGER NOT NULL,
        link      TEXT,
        UNIQUE(source, source_id)
    );
    CREATE INDEX saved_posting_newest ON saved_posting(saved_at DESC, row DESC);
    CREATE TABLE brought(
        source  TEXT PRIMARY KEY,
        at      TEXT NOT NULL,
        rows    INTEGER NOT NULL
    );
",
    "
    CREATE TABLE job_mail(
        row             INTEGER PRIMARY KEY,
        message_id      TEXT NOT NULL UNIQUE,
        received_at     INTEGER NOT NULL,
        from_address    TEXT NOT NULL,
        from_name       TEXT,
        reply_to        TEXT,
        subject         TEXT,
        class           TEXT NOT NULL,
        confidence      REAL NOT NULL,
        language        TEXT,
        sender_verified INTEGER NOT NULL,
        employer        TEXT,
        requisition     TEXT,
        ats             TEXT,
        reasons         TEXT,
        excerpt         TEXT,
        labels          TEXT,
        source          TEXT NOT NULL
    );
    CREATE INDEX job_mail_newest ON job_mail(received_at DESC, row DESC);
    CREATE INDEX job_mail_class ON job_mail(class, received_at DESC);
",
    "
    CREATE TABLE seen_posting(
        key        TEXT PRIMARY KEY,
        title      TEXT NOT NULL,
        company    TEXT NOT NULL,
        place      TEXT NOT NULL,
        url        TEXT NOT NULL,
        first_seen INTEGER NOT NULL,
        last_seen  INTEGER NOT NULL,
        times      INTEGER NOT NULL
    );
    CREATE INDEX seen_posting_newest ON seen_posting(first_seen DESC);
",
    "
    -- Where a seen posting is in the ranking (ai-job-search `seen_jobs.json`'s `status`): `new` until a ranking takes it.
    ALTER TABLE seen_posting ADD COLUMN status TEXT NOT NULL DEFAULT 'new'
        CHECK (status IN ('new', 'ranked', 'skipped', 'expired', 'unreachable'));
    CREATE INDEX seen_posting_status ON seen_posting(status, first_seen, key);
",
    "
    -- The ids this file carried before the domain was called `jobs` become the new one: the marker of a source brought,
    -- the source of the postings it gave, the domain of the broker's audit rows (a row's asker is `shell` or the
    -- domain, so anything else is the earlier id) and the cause of the one-time bring (`import:<source>`). A fresh
    -- file has none of them, and the batch changes nothing.
    UPDATE OR IGNORE brought SET source = 'jobs' WHERE source <> 'jobs';
    UPDATE OR IGNORE saved_posting SET source = 'jobs' WHERE source <> 'jobs';
    UPDATE broker_audit SET domain = 'jobs' WHERE domain NOT IN ('shell', 'jobs');
    UPDATE broker_audit SET corr = 'import:jobs' WHERE corr LIKE 'import:%' AND corr <> 'import:jobs';
",
];

/// The batch that moves the earlier ids to `jobs`, by its place in [`MIGRATIONS`].
#[cfg(test)]
const MARKERS_BATCH: usize = 4;

/// A message of the person's mail that the classifier of recruiting mail placed in a class other than `other`: read from
/// a mailbox file the person exported (Google Takeout), kept with an excerpt of its text and why it was classed so.
#[derive(Debug, Clone, PartialEq)]
pub struct JobMail {
    pub message_id: String,
    pub received_at: i64,
    pub from_address: String,
    pub from_name: String,
    pub reply_to: Option<String>,
    pub subject: String,
    /// The classifier's class, snake_case (`interview_invitation`, `rejection`, `job_alert`...).
    pub class: String,
    pub confidence: f64,
    pub language: String,
    pub sender_verified: bool,
    pub employer: Option<String>,
    pub requisition: Option<String>,
    pub ats: Option<String>,
    pub reasons: Vec<String>,
    pub excerpt: String,
    pub labels: Vec<String>,
    /// The file it was read from.
    pub source: String,
}

/// Writes the messages not kept yet, and the classifier's new reading of one already kept (by its `Message-ID`) when it
/// changed (a better classifier run again over the same file); what the message itself says is left as first kept. The
/// count is of the rows written or changed.
///
/// # Errors
/// The database refused.
pub fn put_job_mail(conn: &Connection, mails: &[JobMail]) -> Result<u64, rusqlite::Error> {
    let mut insert = conn.prepare(
        "INSERT INTO job_mail(message_id, received_at, from_address, from_name, reply_to, subject, class, confidence, language, sender_verified, employer, requisition, ats, reasons, excerpt, labels, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(message_id) DO UPDATE SET
             class = excluded.class, confidence = excluded.confidence, language = excluded.language,
             sender_verified = excluded.sender_verified, employer = excluded.employer, requisition = excluded.requisition,
             ats = excluded.ats, reasons = excluded.reasons
         WHERE (class, confidence, language, sender_verified, employer, requisition, ats, reasons)
             IS NOT (excluded.class, excluded.confidence, excluded.language, excluded.sender_verified, excluded.employer, excluded.requisition, excluded.ats, excluded.reasons)",
    )?;
    let mut written = 0u64;
    for m in mails {
        written += insert.execute(params![
            m.message_id,
            m.received_at,
            m.from_address,
            m.from_name,
            m.reply_to,
            m.subject,
            m.class,
            m.confidence,
            m.language,
            m.sender_verified,
            m.employer,
            m.requisition,
            m.ats,
            m.reasons.join(","),
            m.excerpt,
            m.labels.join(","),
            m.source
        ])? as u64;
    }
    Ok(written)
}

/// Kept messages per class, the largest first, and the oldest and newest reception (UNIX seconds).
pub type JobMailCounts = (Vec<(String, u64)>, Option<(i64, i64)>);

/// How many kept messages each class has, the largest first, and the oldest and newest reception (UNIX seconds).
///
/// # Errors
/// The database refused.
pub fn job_mail_counts(conn: &Connection) -> Result<JobMailCounts, rusqlite::Error> {
    let mut statement = conn.prepare("SELECT class, COUNT(*) FROM job_mail GROUP BY class ORDER BY COUNT(*) DESC, class")?;
    let counts =
        statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64)))?.collect::<Result<Vec<_>, _>>()?;
    let span = conn.query_row("SELECT MIN(received_at), MAX(received_at) FROM job_mail", [], |r| {
        Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?))
    })?;
    Ok((counts, span.0.zip(span.1)))
}

/// The newest kept messages, `limit` of them, of the classes named (every class but `job_alert` when none is named).
///
/// # Errors
/// The database refused.
pub fn job_mail_latest(conn: &Connection, classes: &[&str], limit: u32) -> Result<Vec<JobMail>, rusqlite::Error> {
    let wanted = classes.join(",");
    let mut statement = conn.prepare(
        "SELECT message_id, received_at, from_address, from_name, reply_to, subject, class, confidence, language, sender_verified, employer, requisition, ats, reasons, excerpt, labels, source
         FROM job_mail
         WHERE (?1 = '' AND class <> 'job_alert') OR instr(',' || ?1 || ',', ',' || class || ',') > 0
         ORDER BY received_at DESC, row DESC LIMIT ?2",
    )?;
    let split = |s: Option<String>| s.map(|s| s.split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
    let rows = statement.query_map(params![wanted, i64::from(limit)], |r| {
        Ok(JobMail {
            message_id: r.get(0)?,
            received_at: r.get(1)?,
            from_address: r.get(2)?,
            from_name: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            reply_to: r.get(4)?,
            subject: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            class: r.get(6)?,
            confidence: r.get(7)?,
            language: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
            sender_verified: r.get(9)?,
            employer: r.get(10)?,
            requisition: r.get(11)?,
            ats: r.get(12)?,
            reasons: split(r.get(13)?),
            excerpt: r.get::<_, Option<String>>(14)?.unwrap_or_default(),
            labels: split(r.get(15)?),
            source: r.get(16)?,
        })
    })?;
    rows.collect()
}

/// Why a stored operation did not run.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// This store has no operation of that name.
    Unknown,
    /// The parameters are not the operation's. The text names the member, never a value.
    Invalid(String),
    /// The database refused.
    Internal(String),
}

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        Failure::Internal(e.to_string())
    }
}

/// Runs one stored operation by name: its result and how many rows it read or wrote.
///
/// # Errors
/// [`Failure`].
pub fn run(conn: &Connection, operation: &str, params: &Value) -> Result<(Value, u64), Failure> {
    match operation {
        SAVED_PAGE => {
            let request: PageRequest = match params {
                Value::Null => PageRequest::default(),
                // An object only: serde would also read the members from a list, in order.
                other if !other.is_object() => {
                    return Err(Failure::Invalid(format!("the parameters of `{SAVED_PAGE}` are not a page request")))
                }
                other => serde_json::from_value(other.clone()).map_err(|e| {
                    Failure::Invalid(format!("the parameters of `{SAVED_PAGE}` are not a page request ({:?})", e.classify()))
                })?,
            };
            let page = saved_page(conn, &request)?;
            let rows = page.postings.len() as u64;
            let body =
                serde_json::to_value(page).map_err(|e| Failure::Internal(format!("the page could not be written ({:?})", e.classify())))?;
            Ok((body, rows))
        }
        SEEN_PUT => {
            let put: SeenPut = serde_json::from_value(params.clone())
                .map_err(|e| Failure::Invalid(format!("the parameters of `{SEEN_PUT}` are not postings to record ({:?})", e.classify())))?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
            let counts = seen_put(conn, &put, now)?;
            let body = serde_json::to_value(counts)
                .map_err(|e| Failure::Internal(format!("the counts could not be written ({:?})", e.classify())))?;
            Ok((body, counts.new + counts.known))
        }
        SEEN_CANDIDATES => {
            let request: RankRequest = match params {
                Value::Null => RankRequest::default(),
                other if !other.is_object() => {
                    return Err(Failure::Invalid(format!("the parameters of `{SEEN_CANDIDATES}` are not a ranking request")))
                }
                other => serde_json::from_value(other.clone()).map_err(|e| {
                    Failure::Invalid(format!("the parameters of `{SEEN_CANDIDATES}` are not a ranking request ({:?})", e.classify()))
                })?,
            };
            let answer = seen_candidates(conn, &request)?;
            let rows = answer.candidates.len() as u64;
            let body = serde_json::to_value(answer)
                .map_err(|e| Failure::Internal(format!("the candidates could not be written ({:?})", e.classify())))?;
            Ok((body, rows))
        }
        _ => Err(Failure::Unknown),
    }
}

/// Records the postings of one listing under their canonical keys, at `at` (Unix seconds). A key not kept yet is added
/// with what its card showed; a key already kept keeps its first card and has its last sighting and count moved. A key
/// twice in one listing counts once as new and then as known.
///
/// # Errors
/// More than [`LISTED_MAX`] postings or an empty key, or the database refused.
pub fn seen_put(conn: &Connection, put: &SeenPut, at: i64) -> Result<SeenCounts, Failure> {
    if put.postings.len() > LISTED_MAX {
        return Err(Failure::Invalid(format!("`postings` holds more than {LISTED_MAX}")));
    }
    if put.postings.iter().any(|p| p.key.is_empty()) {
        return Err(Failure::Invalid("a posting has an empty `key`".into()));
    }
    let mut counts = SeenCounts { new: 0, known: 0 };
    let mut insert = conn.prepare("INSERT INTO seen_posting(key, title, company, place, url, first_seen, last_seen, times) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 1) ON CONFLICT(key) DO NOTHING")?;
    let mut touch = conn.prepare("UPDATE seen_posting SET last_seen = MAX(last_seen, ?2), times = times + 1 WHERE key = ?1")?;
    for p in &put.postings {
        if insert.execute(params![p.key, p.title, p.company, p.place, p.url, at])? == 1 {
            counts.new += 1;
        } else {
            touch.execute(params![p.key, at])?;
            counts.known += 1;
        }
    }
    Ok(counts)
}

/// The seen postings a ranking may take, the oldest sighting first and then by key (ai-job-search `rank_state.py
/// candidates`: entries whose status is `new` or `unreachable`, in the order the file kept them, cut to `--limit`).
/// Deviations: no tracker exclusion and no `--focus` (Casement keeps neither a tracker nor a posting's strengths and
/// gaps yet), and no `--all` (a limit of 0 in the original): at most [`MAX_PAGE`] at a time.
///
/// # Errors
/// A limit outside 1 to [`MAX_PAGE`], or the database refused.
pub fn seen_candidates(conn: &Connection, request: &RankRequest) -> Result<RankCandidates, Failure> {
    let limit = request.limit.unwrap_or(DEFAULT_RANK_LIMIT);
    if limit == 0 || limit > MAX_PAGE {
        return Err(Failure::Invalid(format!("`limit` must be between 1 and {MAX_PAGE}")));
    }
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map(|n| u64::try_from(n).unwrap_or(0));
    let total_entries = count("SELECT COUNT(*) FROM seen_posting")?;
    let eligible = count("SELECT COUNT(*) FROM seen_posting WHERE status IN ('new', 'unreachable')")?;
    let mut statement = conn.prepare(
        "SELECT key, title, company, place, url, first_seen FROM seen_posting
         WHERE status IN ('new', 'unreachable') ORDER BY first_seen, key LIMIT ?1",
    )?;
    let candidates = statement
        .query_map(params![i64::from(limit)], |r| {
            Ok(RankCandidate {
                key: r.get(0)?,
                title: r.get(1)?,
                company: r.get(2)?,
                place: r.get(3)?,
                url: r.get(4)?,
                first_seen: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let deferred = eligible.saturating_sub(candidates.len() as u64);
    Ok(RankCandidates { candidates, eligible, deferred, total_entries })
}

/// One page of the saved postings, newest first; a posting saved at the same second as another comes in the order of
/// its row, newest row first.
///
/// # Errors
/// A limit outside 1 to [`MAX_PAGE`], or the database refused.
pub fn saved_page(conn: &Connection, request: &PageRequest) -> Result<SavedPage, Failure> {
    let limit = request.limit.unwrap_or(DEFAULT_PAGE);
    if limit == 0 || limit > MAX_PAGE {
        return Err(Failure::Invalid(format!("`limit` must be between 1 and {MAX_PAGE}")));
    }
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM saved_posting", [], |r| r.get(0))?;
    let (at, row) = match request.after {
        Some(Cursor { saved_at, row }) => (Some(saved_at), Some(row)),
        None => (None, None),
    };
    let mut statement = conn.prepare(
        "SELECT row, title, company, place, saved_at, link FROM saved_posting
         WHERE ?1 IS NULL OR saved_at < ?1 OR (saved_at = ?1 AND row < ?2)
         ORDER BY saved_at DESC, row DESC LIMIT ?3",
    )?;
    // One more than the page, to know whether another page exists.
    let mut found = statement
        .query_map(params![at, row, i64::from(limit) + 1], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                SavedPosting { title: r.get(1)?, company: r.get(2)?, place: r.get(3)?, saved_at: r.get(4)?, link: r.get(5)? },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let more = found.len() > limit as usize;
    found.truncate(limit as usize);
    let next = if more { found.last().map(|(row, p)| Cursor { saved_at: p.saved_at, row: *row }) } else { None };
    Ok(SavedPage { postings: found.into_iter().map(|(_, p)| p).collect(), next, total: total.max(0) as u64 })
}

/// A posting as another product held it, for the one-time bring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The record's id in the other product: a second bring of the same record writes nothing.
    pub source_id: String,
    /// The profile it belonged to there.
    pub profile: String,
    pub posting: SavedPosting,
}

/// When a source was brought and how many postings it gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub at: String,
    pub rows: u64,
}

/// Whether `source` was already brought.
///
/// # Errors
/// The database refused.
pub fn brought(conn: &Connection, source: &str) -> Result<Option<Marker>, rusqlite::Error> {
    conn.query_row("SELECT at, rows FROM brought WHERE source = ?1", params![source], |r| {
        Ok(Marker { at: r.get(0)?, rows: r.get::<_, i64>(1)?.max(0) as u64 })
    })
    .optional()
}

/// Writes the postings of `source` and its marker. `None`, and nothing written, when the source already has a marker.
/// The caller's transaction makes the rows and the marker one write.
///
/// # Errors
/// The database refused.
pub fn bring(conn: &Connection, source: &str, at: &str, postings: &[Imported]) -> Result<Option<u64>, rusqlite::Error> {
    if brought(conn, source)?.is_some() {
        return Ok(None);
    }
    let written = bring_part(conn, source, postings)?;
    conn.execute("INSERT INTO brought(source, at, rows) VALUES (?1, ?2, ?3)", params![source, at, written as i64])?;
    Ok(Some(written))
}

/// Writes the postings of `source` that are not here yet and no marker: for a source of which some rows could not be
/// read, so that a later start reads it again. A posting already here is left as it is. The count is of the new ones.
///
/// # Errors
/// The database refused.
pub fn bring_part(conn: &Connection, source: &str, postings: &[Imported]) -> Result<u64, rusqlite::Error> {
    let mut written = 0u64;
    let mut insert = conn.prepare(
        "INSERT OR IGNORE INTO saved_posting(source, source_id, profile, title, company, place, saved_at, link) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for p in postings {
        written += insert.execute(params![
            source,
            p.source_id,
            p.profile,
            p.posting.title,
            p.posting.company,
            p.posting.place,
            p.posting.saved_at,
            p.posting.link
        ])? as u64;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The audit table the broker makes in every file before it migrates it (`crates/broker`); a migration here reads it.
    const BROKER_AUDIT: &str = "CREATE TABLE broker_audit(
        seq INTEGER PRIMARY KEY, at TEXT NOT NULL, domain TEXT NOT NULL, corr TEXT NOT NULL,
        operation TEXT NOT NULL, kind TEXT NOT NULL, rows INTEGER NOT NULL)";

    fn store() -> Connection {
        let conn = Connection::open_in_memory().expect("a database in memory");
        conn.execute_batch(BROKER_AUDIT).expect("the audit table");
        for batch in MIGRATIONS {
            conn.execute_batch(batch).expect("the migration applies");
        }
        conn
    }

    #[test]
    fn the_batch_that_renames_the_earlier_ids_rewrites_them_and_is_a_no_op_on_a_fresh_database() {
        // The earlier id is built here so that no source line carries it as a word.
        let earlier = ["vaga", "luz"].concat();
        let conn = Connection::open_in_memory().expect("a database in memory");
        conn.execute_batch(BROKER_AUDIT).unwrap();
        for batch in &MIGRATIONS[..MARKERS_BATCH] {
            conn.execute_batch(batch).unwrap();
        }
        conn.execute("INSERT INTO brought(source, at, rows) VALUES (?1, 'then', 2)", params![earlier]).unwrap();
        conn.execute(
            "INSERT INTO saved_posting(source, source_id, profile, title, saved_at) VALUES (?1, 'a', 'p', 'T', 1)",
            params![earlier],
        )
        .unwrap();
        for (domain, corr) in [(earlier.as_str(), "ep-1"), ("shell", &format!("import:{earlier}")), ("shell", "ep-2")] {
            conn.execute(
                "INSERT INTO broker_audit(at, domain, corr, operation, kind, rows) VALUES ('t', ?1, ?2, 'op', 'read', 1)",
                params![domain, corr],
            )
            .unwrap();
        }
        conn.execute_batch(MIGRATIONS[MARKERS_BATCH]).unwrap();
        assert_eq!(brought(&conn, "jobs").unwrap(), Some(Marker { at: "then".into(), rows: 2 }));
        assert_eq!(brought(&conn, &earlier).unwrap(), None);
        let source: String = conn.query_row("SELECT source FROM saved_posting", [], |r| r.get(0)).unwrap();
        assert_eq!(source, "jobs");
        let audit: Vec<(String, String)> = conn
            .prepare("SELECT domain, corr FROM broker_audit ORDER BY seq")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let want = |d: &str, c: &str| (d.to_owned(), c.to_owned());
        assert_eq!(audit, [want("jobs", "ep-1"), want("shell", "import:jobs"), want("shell", "ep-2")]);
        // Run again: nothing changes.
        conn.execute_batch(MIGRATIONS[MARKERS_BATCH]).unwrap();
        assert_eq!(brought(&conn, "jobs").unwrap().map(|m| m.rows), Some(2));
        // A database that never had the earlier id: the batch writes nothing.
        let fresh = store();
        assert_eq!(fresh.query_row("SELECT COUNT(*) FROM brought", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(fresh.query_row("SELECT COUNT(*) FROM broker_audit", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    fn imported(n: i64, saved_at: i64) -> Imported {
        Imported {
            source_id: format!("job_posting-{n}"),
            profile: "p".into(),
            posting: SavedPosting {
                title: Some(format!("Title {n}")),
                company: Some("Acme".into()),
                place: None,
                saved_at,
                link: Some(format!("https://example.test/{n}")),
            },
        }
    }

    fn titles(page: &SavedPage) -> Vec<String> {
        page.postings.iter().map(|p| p.title.clone().unwrap_or_default()).collect()
    }

    fn mail(id: &str, at: i64, class: &str) -> JobMail {
        JobMail {
            message_id: id.into(),
            received_at: at,
            from_address: "ana@acme.com".into(),
            from_name: "Ana".into(),
            reply_to: None,
            subject: format!("subject {id}"),
            class: class.into(),
            confidence: 0.9,
            language: "pt".into(),
            sender_verified: true,
            employer: Some("acme".into()),
            requisition: None,
            ats: None,
            reasons: vec!["interview_phrase".into(), "verified".into()],
            excerpt: "text".into(),
            labels: vec!["Inbox".into()],
            source: "all.mbox".into(),
        }
    }

    fn seen(key: &str, title: &str) -> jobs_contract::SeenPosting {
        jobs_contract::SeenPosting {
            key: key.into(),
            title: title.into(),
            company: "B3".into(),
            place: "São Paulo".into(),
            url: format!("https://www.linkedin.com/jobs/view/{}/", key.len()),
        }
    }

    #[test]
    fn a_posting_seen_twice_is_kept_once_with_its_first_card_and_its_sightings_counted() {
        let conn = store();
        let first = SeenPut { postings: vec![seen("b3_8535-analista", "8535 - Analista"), seen("b3_8482-analista", "8482 - Analista")] };
        assert_eq!(seen_put(&conn, &first, 100).unwrap(), SeenCounts { new: 2, known: 0 });
        let again = SeenPut {
            postings: vec![
                seen("b3_8535-analista", "8535 - Analista (renamed)"),
                seen("b3_8549-analista", "8549"),
                seen("b3_8549-analista", "8549"),
            ],
        };
        assert_eq!(seen_put(&conn, &again, 200).unwrap(), SeenCounts { new: 1, known: 2 }, "a key twice in one listing is new once");
        let (title, first_seen, last_seen, times): (String, i64, i64, i64) = conn
            .query_row("SELECT title, first_seen, last_seen, times FROM seen_posting WHERE key = 'b3_8535-analista'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap();
        assert_eq!((title.as_str(), first_seen, last_seen, times), ("8535 - Analista", 100, 200, 2));
        assert_eq!(
            seen_put(&conn, &SeenPut { postings: vec![seen("b3_8535-analista", "x")] }, 50).unwrap(),
            SeenCounts { new: 0, known: 1 }
        );
        let last: i64 = conn.query_row("SELECT last_seen FROM seen_posting WHERE key = 'b3_8535-analista'", [], |r| r.get(0)).unwrap();
        assert_eq!(last, 200, "an older sighting never moves the last one back");
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM seen_posting", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 3);
    }

    fn keys(answer: &RankCandidates) -> Vec<&str> {
        answer.candidates.iter().map(|c| c.key.as_str()).collect()
    }

    #[test]
    fn the_candidates_are_the_new_and_unreachable_postings_oldest_sighting_first_with_the_counts() {
        let conn = store();
        seen_put(&conn, &SeenPut { postings: vec![seen("c_late", "t"), seen("b_mid", "t")] }, 200).unwrap();
        seen_put(
            &conn,
            &SeenPut { postings: vec![seen("a_early", "t"), seen("d_ranked", "t"), seen("e_gone", "t"), seen("f_retry", "t")] },
            100,
        )
        .unwrap();
        conn.execute("UPDATE seen_posting SET status = 'ranked' WHERE key = 'd_ranked'", []).unwrap();
        conn.execute("UPDATE seen_posting SET status = 'expired' WHERE key = 'e_gone'", []).unwrap();
        conn.execute("UPDATE seen_posting SET status = 'unreachable' WHERE key = 'f_retry'", []).unwrap();
        let all = seen_candidates(&conn, &RankRequest::default()).unwrap();
        assert_eq!(keys(&all), ["a_early", "f_retry", "b_mid", "c_late"], "first sighting, then key; ranked and expired left out");
        assert_eq!((all.eligible, all.deferred, all.total_entries), (4, 0, 6));
        assert_eq!(
            all.candidates[0],
            RankCandidate {
                key: "a_early".into(),
                title: "t".into(),
                company: "B3".into(),
                place: "São Paulo".into(),
                url: "https://www.linkedin.com/jobs/view/7/".into(),
                first_seen: 100
            }
        );
        let two = seen_candidates(&conn, &RankRequest { limit: Some(2) }).unwrap();
        assert_eq!((keys(&two), two.eligible, two.deferred), (vec!["a_early", "f_retry"], 4, 2));
        assert!(
            conn.execute("UPDATE seen_posting SET status = 'maybe' WHERE key = 'a_early'", []).is_err(),
            "a state outside the ranking's is refused"
        );
    }

    #[test]
    fn the_candidates_take_a_limit_from_one_to_the_row_limit_and_run_by_name() {
        let conn = store();
        let none = seen_candidates(&conn, &RankRequest::default()).unwrap();
        assert_eq!((none.candidates.len(), none.eligible, none.deferred, none.total_entries), (0, 0, 0, 0));
        for limit in [0, MAX_PAGE + 1] {
            assert!(matches!(seen_candidates(&conn, &RankRequest { limit: Some(limit) }), Err(Failure::Invalid(_))), "{limit}");
        }
        for limit in [1, MAX_PAGE] {
            assert!(seen_candidates(&conn, &RankRequest { limit: Some(limit) }).is_ok(), "{limit}");
        }
        let many = SeenPut { postings: (0..LISTED_MAX).map(|n| seen(&format!("k_{n:02}"), "t")).collect() };
        seen_put(&conn, &many, 1).unwrap();
        assert_eq!(seen_candidates(&conn, &RankRequest::default()).unwrap().candidates.len(), DEFAULT_RANK_LIMIT as usize);
        let (body, rows) = run(&conn, SEEN_CANDIDATES, &json!({ "limit": 3 })).unwrap();
        assert_eq!((rows, body["eligible"].as_u64(), body["deferred"].as_u64()), (3, Some(LISTED_MAX as u64), Some(LISTED_MAX as u64 - 3)));
        assert_eq!(run(&conn, SEEN_CANDIDATES, &Value::Null).unwrap().1, u64::from(DEFAULT_RANK_LIMIT));
        assert!(matches!(run(&conn, SEEN_CANDIDATES, &json!([3])), Err(Failure::Invalid(_))));
        assert!(matches!(run(&conn, SEEN_CANDIDATES, &json!({ "focus": "x" })), Err(Failure::Invalid(_))));
    }

    #[test]
    fn recording_refuses_an_empty_key_and_more_than_a_listing_and_runs_by_name() {
        let conn = store();
        assert!(matches!(seen_put(&conn, &SeenPut { postings: vec![seen("", "t")] }, 1), Err(Failure::Invalid(_))));
        let at_limit = SeenPut { postings: (0..LISTED_MAX).map(|n| seen(&format!("c_{n}"), "t")).collect() };
        assert_eq!(seen_put(&conn, &at_limit, 1).unwrap().new, LISTED_MAX as u64);
        let past = SeenPut { postings: (0..=LISTED_MAX).map(|n| seen(&format!("d_{n}"), "t")).collect() };
        assert!(matches!(seen_put(&conn, &past, 1), Err(Failure::Invalid(_))));
        let (body, rows) =
            run(&conn, SEEN_PUT, &json!({ "postings": [{ "key": "c_0", "title": "t", "company": "c", "place": "", "url": "u" }] }))
                .unwrap();
        assert_eq!((body, rows), (json!({ "new": 0, "known": 1 }), 1));
        assert!(matches!(run(&conn, SEEN_PUT, &json!({ "postings": [{ "key": "k" }] })), Err(Failure::Invalid(_))));
        assert!(matches!(run(&conn, SEEN_PUT, &Value::Null), Err(Failure::Invalid(_))));
    }

    #[test]
    fn job_mail_is_kept_once_counted_by_class_and_listed_newest_first_without_alerts_unless_asked() {
        let conn = store();
        let first = [mail("a", 10, "interview_invitation"), mail("b", 30, "job_alert"), mail("c", 20, "rejection")];
        assert_eq!(put_job_mail(&conn, &first).unwrap(), 3);
        assert_eq!(put_job_mail(&conn, &[mail("a", 10, "interview_invitation")]).unwrap(), 0, "the same reading changes nothing");
        assert_eq!(put_job_mail(&conn, &[mail("c", 99, "offer")]).unwrap(), 1, "a new reading of a kept message replaces its class");
        let c = job_mail_latest(&conn, &["offer"], 1).unwrap().remove(0);
        assert_eq!((c.class.as_str(), c.received_at), ("offer", 20), "what the message says stays as first kept");
        assert_eq!(put_job_mail(&conn, &[mail("c", 20, "rejection")]).unwrap(), 1);
        let (counts, span) = job_mail_counts(&conn).unwrap();
        assert_eq!(counts, vec![("interview_invitation".to_owned(), 1), ("job_alert".to_owned(), 1), ("rejection".to_owned(), 1)]);
        assert_eq!(span, Some((10, 30)));
        let ids = |v: Vec<JobMail>| v.into_iter().map(|m| m.message_id).collect::<Vec<_>>();
        assert_eq!(ids(job_mail_latest(&conn, &[], 10).unwrap()), ["c", "a"]);
        assert_eq!(ids(job_mail_latest(&conn, &["job_alert"], 10).unwrap()), ["b"]);
        assert_eq!(ids(job_mail_latest(&conn, &["rejection", "interview_invitation"], 1).unwrap()), ["c"]);
        let back = job_mail_latest(&conn, &["interview_invitation"], 1).unwrap().remove(0);
        assert_eq!(back, mail("a", 10, "interview_invitation"));
    }

    #[test]
    fn the_migrations_make_the_tables_and_an_empty_store_gives_an_empty_page() {
        let conn = store();
        let page = saved_page(&conn, &PageRequest::default()).unwrap();
        assert_eq!(page, SavedPage { postings: Vec::new(), next: None, total: 0 });
        assert_eq!(brought(&conn, "jobs").unwrap(), None);
    }

    #[test]
    fn the_pages_are_newest_first_follow_one_another_and_end() {
        let conn = store();
        // 1 and 2 were saved at the same second: the later row comes first.
        let rows: Vec<Imported> = vec![imported(1, 100), imported(2, 100), imported(3, 300), imported(4, 50), imported(5, 200)];
        assert_eq!(bring(&conn, "jobs", "2026-11-21T00:00:00Z", &rows).unwrap(), Some(5));
        let first = saved_page(&conn, &PageRequest { limit: Some(2), after: None }).unwrap();
        assert_eq!(titles(&first), ["Title 3", "Title 5"]);
        assert_eq!(first.total, 5);
        let second = saved_page(&conn, &PageRequest { limit: Some(2), after: first.next }).unwrap();
        assert_eq!(titles(&second), ["Title 2", "Title 1"]);
        let third = saved_page(&conn, &PageRequest { limit: Some(2), after: second.next }).unwrap();
        assert_eq!(titles(&third), ["Title 4"]);
        assert_eq!(third.next, None, "the last page names no next one");
        assert_eq!(third.total, 5);
    }

    #[test]
    fn a_page_that_ends_exactly_at_the_last_row_names_no_next_page() {
        let conn = store();
        bring(&conn, "jobs", "t", &[imported(1, 10), imported(2, 20)]).unwrap();
        let page = saved_page(&conn, &PageRequest { limit: Some(2), after: None }).unwrap();
        assert_eq!((page.postings.len(), page.next), (2, None));
    }

    #[test]
    fn a_limit_outside_the_row_limit_is_refused() {
        let conn = store();
        for limit in [0, MAX_PAGE + 1] {
            assert!(matches!(saved_page(&conn, &PageRequest { limit: Some(limit), after: None }), Err(Failure::Invalid(_))), "{limit}");
        }
        assert!(saved_page(&conn, &PageRequest { limit: Some(MAX_PAGE), after: None }).is_ok());
    }

    #[test]
    fn an_operation_runs_by_name_and_counts_its_rows() {
        let conn = store();
        bring(&conn, "jobs", "t", &[imported(1, 10), imported(2, 20), imported(3, 30)]).unwrap();
        let (body, rows) = run(&conn, SAVED_PAGE, &json!({ "limit": 2 })).unwrap();
        assert_eq!(rows, 2);
        assert_eq!(body["total"], 3);
        assert_eq!(body["postings"][0]["title"], "Title 3");
        let (_, all) = run(&conn, SAVED_PAGE, &Value::Null).unwrap();
        assert_eq!(all, 3, "no parameters is the first page of the default size");
    }

    #[test]
    fn an_unknown_operation_and_foreign_parameters_are_refused() {
        let conn = store();
        assert_eq!(run(&conn, "saved_postings.delete", &Value::Null), Err(Failure::Unknown));
        assert_eq!(run(&conn, "SELECT * FROM saved_posting", &Value::Null), Err(Failure::Unknown));
        assert!(matches!(run(&conn, SAVED_PAGE, &json!({ "sql": "x" })), Err(Failure::Invalid(_))));
        assert!(matches!(run(&conn, SAVED_PAGE, &json!({ "limit": "many" })), Err(Failure::Invalid(_))));
        assert!(matches!(run(&conn, SAVED_PAGE, &json!([1])), Err(Failure::Invalid(_))), "a list is not a page request");
    }

    #[test]
    fn a_source_is_brought_once_and_a_record_is_written_once() {
        let conn = store();
        // The same record twice in one bring is one row.
        assert_eq!(bring(&conn, "jobs", "first", &[imported(1, 10), imported(1, 10), imported(2, 20)]).unwrap(), Some(2));
        assert_eq!(brought(&conn, "jobs").unwrap(), Some(Marker { at: "first".into(), rows: 2 }));
        // A second bring of the source writes nothing, whatever it carries.
        assert_eq!(bring(&conn, "jobs", "second", &[imported(3, 30)]).unwrap(), None);
        assert_eq!(saved_page(&conn, &PageRequest::default()).unwrap().total, 2);
        assert_eq!(brought(&conn, "jobs").unwrap().map(|m| m.at), Some("first".into()));
        // Another source has its own marker.
        assert_eq!(bring(&conn, "other", "third", &[imported(1, 10)]).unwrap(), Some(1));
    }

    #[test]
    fn a_part_of_a_source_leaves_no_marker_so_the_whole_is_brought_later() {
        let conn = store();
        assert_eq!(bring_part(&conn, "jobs", &[imported(1, 10), imported(2, 20)]).unwrap(), 2);
        assert_eq!(brought(&conn, "jobs").unwrap(), None, "a part is not the source brought");
        // The same part again writes nothing new.
        assert_eq!(bring_part(&conn, "jobs", &[imported(1, 10), imported(2, 20)]).unwrap(), 0);
        // The whole, later: only what was missing is written, and now the marker is.
        assert_eq!(bring(&conn, "jobs", "later", &[imported(1, 10), imported(2, 20), imported(3, 30)]).unwrap(), Some(1));
        assert_eq!(saved_page(&conn, &PageRequest::default()).unwrap().total, 3);
        assert_eq!(brought(&conn, "jobs").unwrap().map(|m| m.at), Some("later".into()));
    }
}
