//! The store of the person's mail (operator, 2026-11-25: "a database where I can keep the mail, the mail ingestion, and
//! run some kind of semantic search on it", at `D:\casement\database.sqlite`).
//!
//! One row per message an import read (`src-tauri/src/mail.rs`), keyed by its `Message-ID`: who sent it, when, its
//! subject, its text (as `mailbox` cut it), Gmail's labels, the receiving server's verdicts and the classifier's class.
//! A full-text index (FTS5, accents folded) covers subject, sender and text, and each message may carry a vector of its
//! meaning (migration 2), computed by the shell with a local model: a search by meaning is the nearest vectors to the
//! query's, here, by cosine over every vector of that model (a few tens of thousands fit in memory).
//!
//! Only the shell links this crate, and only its broker hands it a connection.
#![forbid(unsafe_code)]

use rusqlite::{params, Connection};

/// The file's name when the broker keeps it in its own folder (tests); the application gives an absolute path.
pub const FILE: &str = "mail.sqlite";

/// One batch per version of the schema, in order.
pub const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE message(
        row           INTEGER PRIMARY KEY,
        message_id    TEXT NOT NULL UNIQUE,
        received_at   INTEGER NOT NULL,
        from_address  TEXT NOT NULL,
        from_name     TEXT,
        reply_to      TEXT,
        subject       TEXT,
        body          TEXT,
        labels        TEXT,
        unsubscribe   INTEGER NOT NULL,
        spf           TEXT,
        dkim          TEXT,
        dmarc         TEXT,
        class         TEXT,
        source        TEXT NOT NULL
    );
    CREATE INDEX message_newest ON message(received_at DESC, row DESC);
    CREATE INDEX message_from ON message(from_address);
    CREATE VIRTUAL TABLE message_text USING fts5(
        subject, from_name, from_address, body,
        content = 'message', content_rowid = 'row',
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER message_text_in AFTER INSERT ON message BEGIN
        INSERT INTO message_text(rowid, subject, from_name, from_address, body)
        VALUES (new.row, new.subject, new.from_name, new.from_address, new.body);
    END;
    CREATE TRIGGER message_text_out AFTER DELETE ON message BEGIN
        INSERT INTO message_text(message_text, rowid, subject, from_name, from_address, body)
        VALUES ('delete', old.row, old.subject, old.from_name, old.from_address, old.body);
    END;
",
    "
    CREATE TABLE message_vector(
        row     INTEGER PRIMARY KEY REFERENCES message(row) ON DELETE CASCADE,
        model   TEXT NOT NULL,
        vector  BLOB NOT NULL
    );
",
    "
    CREATE TABLE gmail_archive_message(
        account TEXT NOT NULL,
        gmail_id TEXT NOT NULL,
        archive_row INTEGER NOT NULL REFERENCES message(row) ON DELETE CASCADE,
        PRIMARY KEY (account, gmail_id)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE gmail_inventory(
        account TEXT PRIMARY KEY,
        checked_at TEXT NOT NULL,
        profile_total INTEGER NOT NULL,
        unlisted_estimate INTEGER NOT NULL
    );
    CREATE TABLE gmail_inventory_id(
        account TEXT NOT NULL REFERENCES gmail_inventory(account) ON DELETE CASCADE,
        gmail_id TEXT NOT NULL,
        PRIMARY KEY (account, gmail_id)
    ) WITHOUT ROWID;
",
    "
    CREATE TABLE attachment(
        hash TEXT PRIMARY KEY,
        size INTEGER NOT NULL,
        mime TEXT NOT NULL
    );
    CREATE TABLE message_attachment(
        message_row INTEGER NOT NULL REFERENCES message(row),
        position    INTEGER NOT NULL,
        name        TEXT NOT NULL,
        mime        TEXT NOT NULL,
        inline      INTEGER NOT NULL,
        hash        TEXT NOT NULL REFERENCES attachment(hash),
        PRIMARY KEY (message_row, position)
    );
    CREATE INDEX message_attachment_hash ON message_attachment(hash);
    CREATE INDEX IF NOT EXISTS gmail_archive_message_row ON gmail_archive_message(archive_row);
",
    // Migration 6 (user_version 6): the source of every message an import met, kept once by content hash in a file the
    // shell wrote; the link from a kept message's row to its source; and the account of each import.
    "
    CREATE TABLE message_source(
        hash         TEXT PRIMARY KEY,
        bytes        INTEGER NOT NULL,
        stored_bytes INTEGER NOT NULL,
        separator_at INTEGER,
        outcome      TEXT NOT NULL,
        label        TEXT,
        message_id   TEXT
    );
    CREATE INDEX message_source_message_id ON message_source(message_id);
    CREATE TABLE message_source_link(
        message_row INTEGER PRIMARY KEY REFERENCES message(row),
        hash        TEXT NOT NULL REFERENCES message_source(hash)
    );
    CREATE INDEX message_source_link_hash ON message_source_link(hash);
    CREATE TABLE mail_import_run(
        run             INTEGER PRIMARY KEY,
        at              INTEGER NOT NULL,
        file            TEXT NOT NULL,
        file_bytes      INTEGER NOT NULL,
        read_bytes      INTEGER NOT NULL,
        messages        INTEGER NOT NULL,
        bytes           INTEGER NOT NULL,
        sources_new     INTEGER NOT NULL,
        sources_present INTEGER NOT NULL,
        stored_bytes    INTEGER NOT NULL
    );
    CREATE TABLE mail_import_outcome(
        run     INTEGER NOT NULL REFERENCES mail_import_run(run),
        outcome TEXT NOT NULL,
        label   TEXT NOT NULL,
        count   INTEGER NOT NULL,
        bytes   INTEGER NOT NULL,
        PRIMARY KEY (run, outcome, label)
    );
",
    // Migration 7 (user_version 7): a message row may link to several sources (two messages of a file can share a
    // Message-ID and differ in their bytes), and an import's account says how many files it repaired and how many kept
    // messages' sources it could not link.
    "
    CREATE TABLE message_source_link_new(
        message_row INTEGER NOT NULL REFERENCES message(row),
        hash        TEXT NOT NULL REFERENCES message_source(hash),
        PRIMARY KEY (message_row, hash)
    );
    INSERT INTO message_source_link_new(message_row, hash) SELECT message_row, hash FROM message_source_link;
    DROP TABLE message_source_link;
    ALTER TABLE message_source_link_new RENAME TO message_source_link;
    CREATE INDEX message_source_link_hash ON message_source_link(hash);
    ALTER TABLE mail_import_run ADD COLUMN sources_repaired INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE mail_import_run ADD COLUMN sources_unlinked INTEGER NOT NULL DEFAULT 0;
",
];

fn sql_int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// One message source as the store keeps it: the bytes live in a gzip file the shell wrote, named by `hash` (lower-case
/// hex SHA-256 of the uncompressed bytes); the store never touches the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRow {
    pub hash: String,
    /// Bytes of the source as the mbox reader gave it.
    pub bytes: u64,
    /// Bytes of the file that holds it.
    pub stored_bytes: u64,
    /// The date of the message's separator line, UNIX seconds; `None` when it had none.
    pub separator_at: Option<i64>,
    /// `kept`, `skipped`, `outside` or `unreadable`.
    pub outcome: String,
    /// The label a skipped message was dropped for.
    pub label: Option<String>,
    pub message_id: Option<String>,
}

/// Writes the sources not recorded yet, inside the caller's write transaction. A source never depends on a message row: it
/// is recorded whatever became of its message, and linked to a row by [`link_sources`] as a separate, optional step. A
/// hash already there is left as it is (`INSERT OR IGNORE`), so a second import of the same file adds nothing. The count is
/// of the source rows written.
///
/// # Errors
/// The database refused.
pub fn put_sources(conn: &Connection, rows: &[SourceRow]) -> Result<u64, rusqlite::Error> {
    let mut insert = conn.prepare_cached(
        "INSERT OR IGNORE INTO message_source(hash, bytes, stored_bytes, separator_at, outcome, label, message_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut written = 0u64;
    for r in rows {
        written +=
            insert.execute(params![r.hash, sql_int(r.bytes), sql_int(r.stored_bytes), r.separator_at, r.outcome, r.label, r.message_id])?
                as u64;
    }
    Ok(written)
}

/// Links each `(message_id, hash)` to the row of the message with that `Message-ID`, inside the caller's write
/// transaction; one message row may link to several hashes. A pair whose message the store does not hold is left unlinked
/// (its source keeps its row). The count is of the pairs that are linked afterwards, whether this call or an earlier one
/// linked them, so `pairs.len()` minus it is what stayed unlinked.
///
/// # Errors
/// The database refused.
pub fn link_sources(conn: &Connection, pairs: &[(String, String)]) -> Result<u64, rusqlite::Error> {
    let mut link = conn
        .prepare_cached("INSERT OR IGNORE INTO message_source_link(message_row, hash) SELECT row, ?2 FROM message WHERE message_id = ?1")?;
    let mut present = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM message m JOIN message_source_link l ON l.message_row = m.row
                       WHERE m.message_id = ?1 AND l.hash = ?2)",
    )?;
    let mut linked = 0u64;
    for (id, hash) in pairs {
        link.execute(params![id, hash])?;
        if present.query_row(params![id, hash], |r| r.get::<_, i64>(0))? != 0 {
            linked += 1;
        }
    }
    Ok(linked)
}

/// A recorded source as a check reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCheck {
    pub hash: String,
    /// Bytes the file should decompress to.
    pub bytes: u64,
}

/// The recorded sources whose hash is above `after` (`""` for the first page), in hash order, at most `limit`.
///
/// # Errors
/// The database refused.
pub fn sources_after(conn: &Connection, after: &str, limit: u32) -> Result<Vec<SourceCheck>, rusqlite::Error> {
    let mut statement = conn.prepare_cached("SELECT hash, bytes FROM message_source WHERE hash > ?1 ORDER BY hash LIMIT ?2")?;
    let rows = statement
        .query_map(params![after, i64::from(limit)], |r| Ok(SourceCheck { hash: r.get(0)?, bytes: r.get::<_, i64>(1)?.max(0) as u64 }))?;
    rows.collect()
}

/// The hashes of the recorded sources that start with `prefix`, two lower-case hex digits (the folder a source file is in).
/// Empty for anything else. A range on the primary key, not a scan: the hex digits sort below `g`.
///
/// # Errors
/// The database refused.
pub fn hashes_with_prefix(conn: &Connection, prefix: &str) -> Result<Vec<String>, rusqlite::Error> {
    if prefix.len() != 2 || !prefix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare_cached("SELECT hash FROM message_source WHERE hash >= ?1 AND hash < ?2 ORDER BY hash")?;
    let rows = statement.query_map(params![prefix, format!("{prefix}g")], |r| r.get::<_, String>(0))?;
    rows.collect()
}

/// One source a lookup found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFound {
    pub hash: String,
    pub bytes: u64,
    pub stored_bytes: u64,
    pub separator_at: Option<i64>,
    pub outcome: String,
    pub label: Option<String>,
    pub message_id: Option<String>,
    /// The kept message's row, when one is linked to this source.
    pub row: Option<i64>,
}

fn found_of(r: &rusqlite::Row<'_>) -> Result<SourceFound, rusqlite::Error> {
    Ok(SourceFound {
        hash: r.get(0)?,
        bytes: r.get::<_, i64>(1)?.max(0) as u64,
        stored_bytes: r.get::<_, i64>(2)?.max(0) as u64,
        separator_at: r.get(3)?,
        outcome: r.get(4)?,
        label: r.get(5)?,
        message_id: r.get(6)?,
        row: r.get(7)?,
    })
}

/// The source named by a kept message's `Message-ID` (brackets allowed), by a source's own `Message-ID` (a message that was
/// not kept), by a kept message's row, or by the start of a hash (six or more hex digits), tried in that order. At most ten
/// are returned (a message id shared by several sources, or the start of a hash several share, names more than one). Empty
/// when nothing matches.
///
/// # Errors
/// The database refused.
pub fn source_of(conn: &Connection, key: &str) -> Result<Vec<SourceFound>, rusqlite::Error> {
    let key = key.trim().trim_start_matches('<').trim_end_matches('>');
    if key.is_empty() {
        return Ok(Vec::new());
    }
    let by_message = "SELECT s.hash, s.bytes, s.stored_bytes, s.separator_at, s.outcome, s.label, m.message_id, m.row
         FROM message m JOIN message_source_link l ON l.message_row = m.row JOIN message_source s ON s.hash = l.hash";
    let by_source = "SELECT s.hash, s.bytes, s.stored_bytes, s.separator_at, s.outcome, s.label, s.message_id,
             (SELECT MIN(message_row) FROM message_source_link WHERE hash = s.hash)
         FROM message_source s";
    use rusqlite::types::Value;
    let text = || Value::Text(key.to_owned());
    let mut attempts: Vec<(String, Value)> = vec![
        (format!("{by_message} WHERE m.message_id = ?1 ORDER BY s.hash LIMIT 10"), text()),
        (format!("{by_source} WHERE s.message_id = ?1 ORDER BY s.hash LIMIT 10"), text()),
    ];
    if let Ok(row) = key.parse::<i64>() {
        // The row is an integer: the text `'12'` would not equal it.
        attempts.push((format!("{by_message} WHERE m.row = ?1 ORDER BY s.hash LIMIT 10"), Value::Integer(row)));
    }
    if key.len() >= 6 && key.chars().all(|c| c.is_ascii_hexdigit()) {
        attempts.push((
            format!("{by_source} WHERE s.hash LIKE ?1 ORDER BY s.hash LIMIT 10"),
            Value::Text(format!("{}%", key.to_ascii_lowercase())),
        ));
    }
    for (sql, value) in attempts {
        let mut statement = conn.prepare(&sql)?;
        let found = statement.query_map(params![value], found_of)?.collect::<Result<Vec<_>, _>>()?;
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

/// What one import counted for one outcome (and, for `skipped`, one label; `""` otherwise).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeTally {
    pub outcome: String,
    pub label: String,
    pub count: u64,
    pub bytes: u64,
}

/// What the store holds of message sources.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceTotals {
    pub sources: u64,
    /// Bytes of the sources, uncompressed.
    pub bytes: u64,
    /// Bytes of the files that hold them.
    pub stored_bytes: u64,
    /// Kept messages linked to a source.
    pub linked: u64,
    /// Per outcome (and label) of the distinct sources.
    pub by_outcome: Vec<OutcomeTally>,
}

/// The totals of the sources kept.
///
/// # Errors
/// The database refused (a sum past 2^63 is refused by SQLite as an integer overflow).
pub fn source_totals(conn: &Connection) -> Result<SourceTotals, rusqlite::Error> {
    let n = |v: i64| v.max(0) as u64;
    let (sources, bytes, stored_bytes) =
        conn.query_row("SELECT COUNT(*), COALESCE(SUM(bytes), 0), COALESCE(SUM(stored_bytes), 0) FROM message_source", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
        })?;
    let linked = conn.query_row("SELECT COUNT(*) FROM message_source_link", [], |r| r.get::<_, i64>(0))?;
    let mut statement = conn.prepare(
        "SELECT outcome, COALESCE(label, ''), COUNT(*), COALESCE(SUM(bytes), 0) FROM message_source GROUP BY outcome, label ORDER BY outcome, label",
    )?;
    let by_outcome = statement
        .query_map([], |r| {
            Ok(OutcomeTally { outcome: r.get(0)?, label: r.get(1)?, count: n(r.get::<_, i64>(2)?), bytes: n(r.get::<_, i64>(3)?) })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SourceTotals { sources: n(sources), bytes: n(bytes), stored_bytes: n(stored_bytes), linked: n(linked), by_outcome })
}

/// The account of one import of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    /// When the import started, UNIX seconds.
    pub at: i64,
    /// The file's name.
    pub file: String,
    /// The file's size on disk when the import started.
    pub file_bytes: u64,
    /// Bytes of the file the read consumed.
    pub read_bytes: u64,
    pub messages: u64,
    /// Bytes of source the reader handed over.
    pub bytes: u64,
    /// Source files written by this import.
    pub sources_new: u64,
    /// Sources whose file was already there.
    pub sources_present: u64,
    /// Bytes of the files written by this import.
    pub stored_bytes: u64,
    /// Files that existed with the wrong content and were written again.
    pub sources_repaired: u64,
    /// Kept messages whose source is recorded but not linked to a message row.
    pub sources_unlinked: u64,
}

/// Records one import's account and its per-outcome tallies, inside the caller's write transaction. The run's number.
///
/// # Errors
/// The database refused.
pub fn put_run(conn: &Connection, run: &RunRow, tallies: &[OutcomeTally]) -> Result<i64, rusqlite::Error> {
    conn.execute(
        "INSERT INTO mail_import_run(at, file, file_bytes, read_bytes, messages, bytes, sources_new, sources_present, stored_bytes,
                                     sources_repaired, sources_unlinked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            run.at,
            run.file,
            sql_int(run.file_bytes),
            sql_int(run.read_bytes),
            sql_int(run.messages),
            sql_int(run.bytes),
            sql_int(run.sources_new),
            sql_int(run.sources_present),
            sql_int(run.stored_bytes),
            sql_int(run.sources_repaired),
            sql_int(run.sources_unlinked)
        ],
    )?;
    let id = conn.last_insert_rowid();
    let mut insert =
        conn.prepare_cached("INSERT INTO mail_import_outcome(run, outcome, label, count, bytes) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for t in tallies {
        insert.execute(params![id, t.outcome, t.label, sql_int(t.count), sql_int(t.bytes)])?;
    }
    Ok(id)
}

/// One attachment of a message as the store keeps it: its content lives in a file the shell wrote, named by `hash`
/// (lower-case hex SHA-256 of the bytes); the store never touches the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRow {
    pub name: String,
    pub mime: String,
    pub inline: bool,
    pub hash: String,
    pub size: u64,
}

/// Writes the attachments of the message `message_id`, inside the caller's write transaction, at the positions they
/// have in `list`. The message may have been written in the same call or long before; what is already there is left as
/// it is (`INSERT OR IGNORE`), so a second import of the same mail adds nothing. The count is of the message rows
/// written. A message the store does not hold gets nothing.
///
/// # Errors
/// The database refused.
pub fn put_attachments(conn: &Connection, message_id: &str, list: &[AttachmentRow]) -> Result<u64, rusqlite::Error> {
    use rusqlite::OptionalExtension;
    if list.is_empty() {
        return Ok(0);
    }
    let Some(row) = conn.query_row("SELECT row FROM message WHERE message_id = ?1", [message_id], |r| r.get::<_, i64>(0)).optional()?
    else {
        return Ok(0);
    };
    let mut content = conn.prepare_cached("INSERT OR IGNORE INTO attachment(hash, size, mime) VALUES (?1, ?2, ?3)")?;
    let mut link = conn.prepare_cached(
        "INSERT OR IGNORE INTO message_attachment(message_row, position, name, mime, inline, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let mut written = 0u64;
    for (position, a) in list.iter().enumerate() {
        content.execute(params![a.hash, i64::try_from(a.size).unwrap_or(i64::MAX), a.mime])?;
        written += link.execute(params![row, position as i64, a.name, a.mime, a.inline, a.hash])? as u64;
    }
    Ok(written)
}

/// What the store holds of attachments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttachmentTotals {
    /// Messages with at least one attachment.
    pub messages: u64,
    /// Attachment rows (one per attachment of each message).
    pub rows: u64,
    /// Distinct contents.
    pub distinct: u64,
    /// Bytes of the distinct contents: what the files take.
    pub bytes: u64,
    /// Bytes if every attachment of every message were kept apart.
    pub bytes_unshared: u64,
}

/// The totals of the attachments kept.
///
/// # Errors
/// The database refused.
pub fn attachment_totals(conn: &Connection) -> Result<AttachmentTotals, rusqlite::Error> {
    let n = |v: i64| v.max(0) as u64;
    let (messages, rows, bytes_unshared) = conn.query_row(
        "SELECT COUNT(DISTINCT ma.message_row), COUNT(*), COALESCE(SUM(a.size), 0)
         FROM message_attachment ma JOIN attachment a ON a.hash = ma.hash",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
    )?;
    let (distinct, bytes) =
        conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM attachment", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(AttachmentTotals { messages: n(messages), rows: n(rows), distinct: n(distinct), bytes: n(bytes), bytes_unshared: n(bytes_unshared) })
}

/// One message that carries attachments, as the latest list shows it: no subject, sender or id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestWithAttachments {
    pub row: i64,
    /// The day the message was received, `YYYY-MM-DD` (UTC).
    pub date: String,
    /// Attachment rows of the message.
    pub files: u64,
    /// Bytes of those attachments.
    pub bytes: u64,
}

/// The newest messages that carry attachments, newest first, at most `limit`.
///
/// # Errors
/// The database refused.
pub fn attachments_latest(conn: &Connection, limit: u32) -> Result<Vec<LatestWithAttachments>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT m.row, date(m.received_at, 'unixepoch'), COUNT(*), COALESCE(SUM(a.size), 0)
         FROM message m JOIN message_attachment ma ON ma.message_row = m.row JOIN attachment a ON a.hash = ma.hash
         GROUP BY m.row ORDER BY m.received_at DESC, m.row DESC LIMIT ?1",
    )?;
    let rows = statement.query_map([i64::from(limit)], |r| {
        Ok(LatestWithAttachments {
            row: r.get(0)?,
            date: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            files: r.get::<_, i64>(2)?.max(0) as u64,
            bytes: r.get::<_, i64>(3)?.max(0) as u64,
        })
    })?;
    rows.collect()
}

/// One attachment of one message, as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub mime: String,
    pub inline: bool,
    pub size: u64,
    pub hash: String,
}

/// The attachments of one message, named by its `Message-ID` or by its row, in the order they have in the message.
/// `None` when the store holds no such message.
///
/// # Errors
/// The database refused.
pub fn attachments_of(conn: &Connection, key: &str) -> Result<Option<(String, Vec<Listed>)>, rusqlite::Error> {
    use rusqlite::OptionalExtension;
    let key = key.trim().trim_start_matches('<').trim_end_matches('>');
    let found = conn
        .query_row("SELECT row, message_id FROM message WHERE message_id = ?1", [key], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?;
    let found = match found {
        Some(found) => Some(found),
        None => match key.parse::<i64>() {
            Ok(row) => conn
                .query_row("SELECT row, message_id FROM message WHERE row = ?1", [row], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?,
            Err(_) => None,
        },
    };
    let Some((row, message_id)) = found else { return Ok(None) };
    let mut statement = conn.prepare(
        "SELECT ma.name, ma.mime, ma.inline, a.size, ma.hash FROM message_attachment ma JOIN attachment a ON a.hash = ma.hash
         WHERE ma.message_row = ?1 ORDER BY ma.position",
    )?;
    let rows = statement.query_map([row], |r| {
        Ok(Listed {
            name: r.get(0)?,
            mime: r.get(1)?,
            inline: r.get::<_, i64>(2)? != 0,
            size: r.get::<_, i64>(3)?.max(0) as u64,
            hash: r.get(4)?,
        })
    })?;
    Ok(Some((message_id, rows.collect::<Result<_, _>>()?)))
}

/// Records which provider messages are represented by archive rows, inside the caller's write transaction.
pub fn link_gmail(conn: &Connection, account: &str, pairs: &[(String, String)]) -> Result<(), rusqlite::Error> {
    let mut link = conn.prepare(
        "INSERT INTO gmail_archive_message(account, gmail_id, archive_row)
         VALUES (?1, ?2, (SELECT row FROM message WHERE message_id = ?3))
         ON CONFLICT(account, gmail_id) DO UPDATE SET archive_row = excluded.archive_row",
    )?;
    for (gmail_id, archive_key) in pairs {
        link.execute(params![account, gmail_id, archive_key])?;
    }
    Ok(())
}

/// Replaces an account's full-scope ID snapshot inside the caller's write transaction.
pub fn put_gmail_inventory(
    conn: &Connection,
    account: &str,
    checked_at: &str,
    profile_total: i64,
    unlisted_estimate: i64,
    ids: &[String],
) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO gmail_inventory(account, checked_at, profile_total, unlisted_estimate) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(account) DO UPDATE SET checked_at = excluded.checked_at,
             profile_total = excluded.profile_total, unlisted_estimate = excluded.unlisted_estimate",
        params![account, checked_at, profile_total, unlisted_estimate],
    )?;
    conn.execute("DELETE FROM gmail_inventory_id WHERE account = ?1", [account])?;
    let mut insert = conn.prepare("INSERT INTO gmail_inventory_id(account, gmail_id) VALUES (?1, ?2)")?;
    for id in ids {
        insert.execute(params![account, id])?;
    }
    Ok(())
}

/// Last complete listing attempt and current archive overlap for an account.
pub struct GmailInventory {
    pub checked_at: String,
    pub profile_total: i64,
    pub unlisted_estimate: i64,
    pub online: i64,
    pub linked: i64,
}

/// Reads the inventory and the current number of provider IDs with a surviving archive row.
pub fn gmail_inventory(conn: &Connection, account: &str) -> Result<Option<GmailInventory>, rusqlite::Error> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT i.checked_at, i.profile_total, i.unlisted_estimate,
            (SELECT count(*) FROM gmail_inventory_id WHERE account = i.account),
            (SELECT count(*) FROM gmail_inventory_id id
             JOIN gmail_archive_message g ON g.account = id.account AND g.gmail_id = id.gmail_id
             JOIN message m ON m.row = g.archive_row WHERE id.account = i.account)
         FROM gmail_inventory i WHERE i.account = ?1",
        [account],
        |row| {
            Ok(GmailInventory {
                checked_at: row.get(0)?,
                profile_total: row.get(1)?,
                unlisted_estimate: row.get(2)?,
                online: row.get(3)?,
                linked: row.get(4)?,
            })
        },
    )
    .optional()
}

/// Loads a saved uncapped inventory for resuming the same account's interrupted scan.
pub fn gmail_resume_ids(conn: &Connection, account: &str) -> Result<Option<Vec<String>>, rusqlite::Error> {
    use rusqlite::OptionalExtension;
    let saved = conn
        .query_row("SELECT unlisted_estimate FROM gmail_inventory WHERE account = ?1", [account], |row| row.get::<_, i64>(0))
        .optional()?;
    if saved != Some(0) {
        return Ok(None);
    }
    let mut stmt = conn.prepare("SELECT gmail_id FROM gmail_inventory_id WHERE account = ?1 ORDER BY gmail_id DESC")?;
    let ids = stmt.query_map([account], |row| row.get::<_, String>(0))?;
    Ok(Some(ids.collect::<Result<_, _>>()?))
}

/// A message as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub message_id: String,
    pub received_at: i64,
    pub from_address: String,
    pub from_name: String,
    pub reply_to: Option<String>,
    pub subject: String,
    pub body: String,
    pub labels: Vec<String>,
    pub unsubscribe: bool,
    /// `pass`, `fail`, `none` or `unknown`.
    pub spf: String,
    pub dkim: String,
    pub dmarc: String,
    /// The classifier of recruiting mail's class (`other` for the rest).
    pub class: String,
    pub source: String,
}

/// Writes the messages not kept yet, and the class of one already kept when it changed. The count is of the rows written
/// or changed.
///
/// # Errors
/// The database refused.
pub fn put(conn: &Connection, messages: &[Message]) -> Result<u64, rusqlite::Error> {
    let mut insert = conn.prepare(
        "INSERT INTO message(message_id, received_at, from_address, from_name, reply_to, subject, body, labels, unsubscribe, spf, dkim, dmarc, class, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(message_id) DO UPDATE SET class = excluded.class WHERE class IS NOT excluded.class",
    )?;
    let mut written = 0u64;
    for m in messages {
        written += insert.execute(params![
            m.message_id,
            m.received_at,
            m.from_address,
            m.from_name,
            m.reply_to,
            m.subject,
            m.body,
            m.labels.join(","),
            m.unsubscribe,
            m.spf,
            m.dkim,
            m.dmarc,
            m.class,
            m.source
        ])? as u64;
    }
    Ok(written)
}

/// A message a search found.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub message_id: String,
    pub received_at: i64,
    pub from_address: String,
    pub from_name: String,
    pub subject: String,
    pub class: String,
    /// The words around what matched, the matches between `[` and `]`.
    pub snippet: String,
}

/// The FTS5 query of what a person typed: each word a phrase of its own (no operator of FTS5's syntax is read from the
/// text), the last one a prefix, all of them required. `None` when nothing is left.
pub fn query_of(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '@' || c == '.' || c == '-' || c == '_'))
        .map(|w| w.trim_matches(|c: char| c == '.' || c == '-' || c == '_'))
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{}\"", w.replace('"', "")))
        .collect();
    let last = words.len().checked_sub(1)?;
    Some(words.iter().enumerate().map(|(i, w)| if i == last { format!("{w}*") } else { w.clone() }).collect::<Vec<_>>().join(" "))
}

/// The messages whose subject, sender or text hold every word of `text`, best match first, `limit` of them.
///
/// # Errors
/// The database refused.
pub fn search(conn: &Connection, text: &str, limit: u32) -> Result<Vec<Hit>, rusqlite::Error> {
    let Some(query) = query_of(text) else { return Ok(Vec::new()) };
    let mut statement = conn.prepare(
        "SELECT m.message_id, m.received_at, m.from_address, m.from_name, m.subject, m.class,
                snippet(message_text, 3, '[', ']', '…', 14)
         FROM message_text JOIN message m ON m.row = message_text.rowid
         WHERE message_text MATCH ?1
         ORDER BY bm25(message_text, 4.0, 2.0, 2.0, 1.0), m.received_at DESC
         LIMIT ?2",
    )?;
    let rows = statement.query_map(params![query, i64::from(limit)], |r| {
        Ok(Hit {
            message_id: r.get(0)?,
            received_at: r.get(1)?,
            from_address: r.get(2)?,
            from_name: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            subject: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            class: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            snippet: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
        })
    })?;
    rows.collect()
}

/// How many messages are kept, and the oldest and newest reception (UNIX seconds).
///
/// # Errors
/// The database refused.
pub fn counts(conn: &Connection) -> Result<(u64, Option<(i64, i64)>), rusqlite::Error> {
    conn.query_row("SELECT COUNT(*), MIN(received_at), MAX(received_at) FROM message", [], |r| {
        let n: i64 = r.get(0)?;
        Ok((n.max(0) as u64, r.get::<_, Option<i64>>(1)?.zip(r.get::<_, Option<i64>>(2)?)))
    })
}

/// The categories of the general mail catalog, in the order they are tried and listed (operator's goal of 2026-12-16:
/// "analyze each email's content and catalog it"; BUGS.md B-mail-has-no-general-catalog).
pub const CATEGORIES: &[&str] =
    &["employment", "accounting", "finance", "code", "social", "promotions", "newsletters", "updates", "personal", "other"];

/// Sender domains of the accounting and tax category: the person's accountant and the Brazilian tax services.
const ACCOUNTING: &[&str] = &["agilize.com.br", "agilize.zendesk.com", "receita.fazenda.gov.br", "esocial.gov.br", "gov.br"];
/// Sender domains of banks, cards and payments.
const FINANCE: &[&str] = &[
    "santander.com.br",
    "c6bank.com.br",
    "itau.com.br",
    "nubank.com.br",
    "bradesco.com.br",
    "bancointer.com.br",
    "inter.co",
    "caixa.gov.br",
    "bb.com.br",
    "mercadopago.com",
    "paypal.com",
    "wise.com",
    "picpay.com",
    "xpi.com.br",
    "btgpactual.com",
    "sicredi.com.br",
    "stone.com.br",
    "pagbank.com.br",
];
/// Sender domains of code hosting, cloud and engineering tools.
const CODE: &[&str] = &[
    "github.com",
    "gitlab.com",
    "atlassian.net",
    "atlassian.com",
    "cloudflare.com",
    "vercel.com",
    "anthropic.com",
    "openai.com",
    "jetbrains.com",
    "docker.com",
    "npmjs.com",
    "crates.io",
    "sentry.io",
    "figma.com",
    "postman.com",
];
/// Sender domains of social networks.
const SOCIAL: &[&str] = &["linkedin.com", "facebookmail.com", "instagram.com", "x.com", "twitter.com", "youtube.com", "reddit.com"];

/// Whether `address`'s domain is one of `domains` or a subdomain of one (`mail.c6bank.com.br` is `c6bank.com.br`).
fn from_one_of(address: &str, domains: &[&str]) -> bool {
    let Some((_, domain)) = address.rsplit_once('@') else { return false };
    let domain = domain.trim().trim_end_matches('>').to_ascii_lowercase();
    domains.iter().any(|d| domain == *d || domain.ends_with(&format!(".{d}")))
}

/// The catalog category of one kept message, from what the store holds of it: the recruiting classifier's `class`
/// (any class but `other` is employment), the sender's domain, Gmail's category labels (`labels` as kept, comma
/// separated: `Category Promotions`), and whether it carries a List-Unsubscribe header. The first rule that matches wins,
/// in the order of [`CATEGORIES`]. Deterministic: the same row always lands in the same category.
pub fn category(class: &str, from_address: &str, labels: &str, unsubscribe: bool) -> &'static str {
    let label = |name: &str| labels.split(',').any(|l| l.trim().eq_ignore_ascii_case(name));
    let class = class.trim();
    if !class.is_empty() && class != "other" {
        "employment"
    } else if from_one_of(from_address, ACCOUNTING) {
        "accounting"
    } else if from_one_of(from_address, FINANCE) {
        "finance"
    } else if from_one_of(from_address, CODE) {
        "code"
    } else if from_one_of(from_address, SOCIAL) || label("Category Social") {
        "social"
    } else if label("Category Promotions") {
        "promotions"
    } else if unsubscribe || label("Category Forums") {
        "newsletters"
    } else if label("Category Updates") {
        "updates"
    } else if label("Category Personal") || label("Sent") {
        "personal"
    } else {
        "other"
    }
}

/// One line of the catalog: a category, its messages received since the bound, and how many of them carry Gmail's
/// `Inbox` label (the ones an archive would move).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLine {
    pub category: &'static str,
    pub messages: u64,
    pub in_inbox: u64,
}

/// The general catalog of the messages received at or after `since` (UNIX seconds): one line per category of
/// [`CATEGORIES`] that has messages, in that order. Spam and trash are not counted.
///
/// # Errors
/// The database refused.
pub fn catalog(conn: &Connection, since: i64) -> Result<Vec<CatalogLine>, rusqlite::Error> {
    let mut stmt =
        conn.prepare("SELECT COALESCE(class, ''), from_address, COALESCE(labels, ''), unsubscribe FROM message WHERE received_at >= ?1")?;
    let mut tally: Vec<(u64, u64)> = vec![(0, 0); CATEGORIES.len()];
    let rows =
        stmt.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?)))?;
    for row in rows {
        let (class, from, labels, unsubscribe) = row?;
        let held = |name: &str| labels.split(',').any(|l| l.trim().eq_ignore_ascii_case(name));
        if held("Spam") || held("Trash") {
            continue;
        }
        let at = CATEGORIES.iter().position(|c| *c == category(&class, &from, &labels, unsubscribe)).unwrap_or(CATEGORIES.len() - 1);
        tally[at].0 += 1;
        if held("Inbox") {
            tally[at].1 += 1;
        }
    }
    Ok(CATEGORIES
        .iter()
        .zip(tally)
        .filter(|(_, (n, _))| *n > 0)
        .map(|(c, (messages, in_inbox))| CatalogLine { category: c, messages, in_inbox })
        .collect())
}

/// The text a message's vector is computed from: its subject, its sender and the start of its text.
pub fn passage(subject: &str, from: &str, body: &str, chars: usize) -> String {
    let body: String = body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(chars).collect();
    format!("{subject}\n{from}\n{body}")
}

/// Up to `limit` messages with no vector of `model` yet, newest first: their row and the text to embed.
///
/// # Errors
/// The database refused.
pub fn unembedded(conn: &Connection, model: &str, limit: u32, chars: usize) -> Result<Vec<(i64, String)>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT m.row, m.subject, m.from_name, m.from_address, m.body FROM message m
         LEFT JOIN message_vector v ON v.row = m.row AND v.model = ?1
         WHERE v.row IS NULL ORDER BY m.received_at DESC LIMIT ?2",
    )?;
    let rows = statement.query_map(params![model, i64::from(limit)], |r| {
        let subject: Option<String> = r.get(1)?;
        let name: Option<String> = r.get(2)?;
        let address: String = r.get(3)?;
        let body: Option<String> = r.get(4)?;
        let from = match name.filter(|n| !n.is_empty()) {
            Some(n) => format!("{n} <{address}>"),
            None => address,
        };
        Ok((r.get(0)?, passage(subject.as_deref().unwrap_or(""), &from, body.as_deref().unwrap_or(""), chars)))
    })?;
    rows.collect()
}

/// How many messages have no vector of `model`.
///
/// # Errors
/// The database refused.
pub fn unembedded_count(conn: &Connection, model: &str) -> Result<u64, rusqlite::Error> {
    conn.query_row(
        "SELECT COUNT(*) FROM message m LEFT JOIN message_vector v ON v.row = m.row AND v.model = ?1 WHERE v.row IS NULL",
        params![model],
        |r| Ok(r.get::<_, i64>(0)?.max(0) as u64),
    )
}

fn bytes_of(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn vector_of(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

/// Keeps the vectors of `model` for the rows given. The count is of the rows written.
///
/// # Errors
/// The database refused.
pub fn put_vectors(conn: &Connection, model: &str, vectors: &[(i64, Vec<f32>)]) -> Result<u64, rusqlite::Error> {
    let mut insert = conn.prepare("INSERT OR REPLACE INTO message_vector(row, model, vector) VALUES (?1, ?2, ?3)")?;
    let mut written = 0u64;
    for (row, vector) in vectors {
        // A vector the model could not have produced is not kept (Codex, 2026-11-25): empty, or holding NaN or infinity.
        if vector.is_empty() || !vector.iter().all(|x| x.is_finite()) {
            return Err(rusqlite::Error::InvalidParameterName(format!("the vector of row {row} is empty or not finite")));
        }
        written += insert.execute(params![row, model, bytes_of(vector)])? as u64;
    }
    Ok(written)
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// The `limit` messages whose vector of `model` is nearest `query`, nearest first, with their cosine.
///
/// # Errors
/// The database refused.
pub fn nearest(conn: &Connection, model: &str, query: &[f32], limit: usize) -> Result<Vec<(Hit, f32)>, rusqlite::Error> {
    let mut statement = conn.prepare("SELECT row, vector FROM message_vector WHERE model = ?1")?;
    let mut scored: Vec<(i64, f32)> = statement
        .query_map(params![model], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?
        .filter_map(Result::ok)
        // A stored vector of another length than the question's is not comparable with it, so it is not compared.
        .filter(|(_, bytes)| bytes.len() == query.len() * 4)
        .map(|(row, bytes)| (row, cosine(query, &vector_of(&bytes))))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(limit);
    let mut hit = conn.prepare(
        "SELECT message_id, received_at, from_address, from_name, subject, class, substr(body, 1, 160) FROM message WHERE row = ?1",
    )?;
    let mut out = Vec::with_capacity(scored.len());
    for (row, score) in scored {
        let h = hit.query_row(params![row], |r| {
            Ok(Hit {
                message_id: r.get(0)?,
                received_at: r.get(1)?,
                from_address: r.get(2)?,
                from_name: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                subject: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                class: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                snippet: r.get::<_, Option<String>>(6)?.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "),
            })
        })?;
        out.push((h, score));
    }
    Ok(out)
}

/// The two lists fused by their ranks (reciprocal rank fusion, k = 60): a message both found comes first. `limit` of them.
pub fn fused(words: Vec<Hit>, meaning: Vec<Hit>, limit: usize) -> Vec<Hit> {
    let mut score: Vec<(Hit, f64)> = Vec::new();
    for list in [words, meaning] {
        for (rank, hit) in list.into_iter().enumerate() {
            let add = 1.0 / (60.0 + rank as f64 + 1.0);
            match score.iter_mut().find(|(h, _)| h.message_id == hit.message_id) {
                Some((_, s)) => *s += add,
                None => score.push((hit, add)),
            }
        }
    }
    score.sort_by(|a, b| b.1.total_cmp(&a.1));
    score.into_iter().take(limit).map(|(h, _)| h).collect()
}
/// A kept message as the people in it are read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub message_id: String,
    pub received_at: i64,
    pub from_address: String,
    pub from_name: String,
    pub subject: String,
    pub body: String,
    pub class: String,
    /// The message offers a way to unsubscribe (a `List-Unsubscribe` header): it was sent to a list.
    pub unsubscribe: bool,
    /// How many kept messages its sender sent.
    pub from_volume: i64,
}

/// The classes of the recruiting classifier that speak of a hiring process.
pub const HIRING_CLASSES: &[&str] =
    &["interview_invitation", "interview_change", "recruiter_outreach", "application_confirmation", "rejection", "offer", "assessment"];

/// The words of a subject that speak of a hiring process, in the languages the mail is written in (FTS5 syntax).
const HIRING_WORDS: &str = "subject:(interview OR interviews OR entrevista OR entrevistas OR \"processo seletivo\" OR \"proceso de selección\" OR candidatura OR candidate OR candidato OR application OR assessment OR recrutamento OR recruiter OR recruiting OR recrutadora OR \"next steps\" OR \"próximos passos\" OR \"próximos pasos\" OR vaga OR position OR opportunity OR oportunidade OR \"tech screen\" OR \"technical\")";

/// The messages since `since` (UNIX seconds) that speak of a hiring process: placed in one of [`HIRING_CLASSES`], or with
/// one of the hiring words in their subject. Oldest first.
///
/// # Errors
/// The database refused.
pub fn hiring(conn: &Connection, since: i64) -> Result<Vec<Seen>, rusqlite::Error> {
    let classes = HIRING_CLASSES.join(",");
    let mut statement = conn.prepare(
        "SELECT message_id, received_at, from_address, from_name, subject, body, class, unsubscribe,
                (SELECT count(*) FROM message AS same WHERE same.from_address = message.from_address) FROM message
         WHERE received_at >= ?1
           AND (instr(',' || ?2 || ',', ',' || class || ',') > 0
                OR row IN (SELECT rowid FROM message_text WHERE message_text MATCH ?3))
         ORDER BY received_at, row",
    )?;
    seen_rows(&mut statement, params![since, classes, HIRING_WORDS])
}

fn seen_rows(statement: &mut rusqlite::Statement<'_>, params: impl rusqlite::Params) -> Result<Vec<Seen>, rusqlite::Error> {
    let rows = statement.query_map(params, |r| {
        Ok(Seen {
            message_id: r.get(0)?,
            received_at: r.get(1)?,
            from_address: r.get(2)?,
            from_name: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            subject: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            body: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            class: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            unsubscribe: r.get::<_, Option<bool>>(7)?.unwrap_or(false),
            from_volume: r.get(8)?,
        })
    })?;
    rows.collect()
}

/// The messages the person sent since `since` (Gmail's `Sent` label), oldest first.
///
/// # Errors
/// The database refused.
pub fn sent(conn: &Connection, since: i64) -> Result<Vec<Seen>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT message_id, received_at, from_address, from_name, subject, body, class, unsubscribe,
                (SELECT count(*) FROM message AS same WHERE same.from_address = message.from_address) FROM message
         WHERE received_at >= ?1 AND instr(',' || labels || ',', ',Sent,') > 0 ORDER BY received_at, row",
    )?;
    seen_rows(&mut statement, params![since])
}

/// The messages since `since` sent from one of `domains` (lowercase, exact) or whose subject holds one of `names` as a word
/// (a hiring platform writing on a company's behalf names it there), oldest first.
///
/// # Errors
/// The database refused.
pub fn about_companies(conn: &Connection, domains: &[String], names: &[String], since: i64) -> Result<Vec<Seen>, rusqlite::Error> {
    let domains = domains.join(",");
    let words: Vec<String> = names.iter().filter(|n| n.chars().count() >= 3).map(|n| format!("\"{}\"", n.replace('"', ""))).collect();
    // A query that matches nothing when no name is given.
    let fts = if words.is_empty() { "\"\u{1}\"".to_owned() } else { format!("subject:({})", words.join(" OR ")) };
    let mut statement = conn.prepare(
        "SELECT message_id, received_at, from_address, from_name, subject, body, class, unsubscribe,
                (SELECT count(*) FROM message AS same WHERE same.from_address = message.from_address) FROM message
         WHERE received_at >= ?1
           AND (instr(',' || ?2 || ',', ',' || lower(substr(from_address, instr(from_address, '@') + 1)) || ',') > 0
                OR row IN (SELECT rowid FROM message_text WHERE message_text MATCH ?3))
         ORDER BY received_at, row",
    )?;
    seen_rows(&mut statement, params![since, domains, fts])
}
/// The messages since `since` sent from one of `domains` (lowercase, exact) or holding one of `phrases` anywhere (subject,
/// sender or text, each phrase whole), oldest first. A person's file of one matter: the mail of its parties and every message
/// that names them (a signing platform or a billing platform writing on a party's behalf names it in the text).
///
/// # Errors
/// The database refused.
pub fn mentioning(conn: &Connection, domains: &[String], phrases: &[String], since: i64) -> Result<Vec<Seen>, rusqlite::Error> {
    let domains = domains.join(",");
    let words: Vec<String> = phrases.iter().filter(|n| n.chars().count() >= 3).map(|n| format!("\"{}\"", n.replace('"', ""))).collect();
    let fts = if words.is_empty() { "\"\u{1}\"".to_owned() } else { words.join(" OR ") };
    let mut statement = conn.prepare(
        "SELECT message_id, received_at, from_address, from_name, subject, body, class, unsubscribe,
                (SELECT count(*) FROM message AS same WHERE same.from_address = message.from_address) FROM message
         WHERE received_at >= ?1
           AND (instr(',' || ?2 || ',', ',' || lower(substr(from_address, instr(from_address, '@') + 1)) || ',') > 0
                OR row IN (SELECT rowid FROM message_text WHERE message_text MATCH ?3))
         ORDER BY received_at, row",
    )?;
    seen_rows(&mut statement, params![since, domains, fts])
}
/// The addresses the person sends from: the senders of the messages Gmail labelled `Sent`, lowercased.
///
/// # Errors
/// The database refused.
pub fn own_addresses(conn: &Connection) -> Result<Vec<String>, rusqlite::Error> {
    let mut statement = conn.prepare("SELECT DISTINCT lower(from_address) FROM message WHERE instr(',' || labels || ',', ',Sent,') > 0")?;
    let rows = statement.query_map([], |r| r.get(0))?;
    rows.collect()
}
#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for batch in MIGRATIONS {
            conn.execute_batch(batch).unwrap();
        }
        conn
    }

    fn message(id: &str, at: i64, from: &str, subject: &str, body: &str) -> Message {
        Message {
            message_id: id.into(),
            received_at: at,
            from_address: from.into(),
            from_name: String::new(),
            reply_to: None,
            subject: subject.into(),
            body: body.into(),
            labels: vec!["Inbox".into()],
            unsubscribe: false,
            spf: "pass".into(),
            dkim: "pass".into(),
            dmarc: "pass".into(),
            class: "other".into(),
            source: "all.mbox".into(),
        }
    }

    #[test]
    fn each_rule_of_the_catalog_places_its_message_and_the_first_match_wins() {
        assert_eq!(category("job_alert", "jobalerts-noreply@linkedin.com", "Inbox", true), "employment");
        assert_eq!(category("other", "suporte@agilize.zendesk.com", "Inbox", false), "accounting");
        assert_eq!(category("other", "x@esocial.gov.br", "", false), "accounting");
        assert_eq!(category("other", "cliente@brasil.santander.com.br", "Inbox,Category Promotions", true), "finance");
        assert_eq!(category("other", "noreply@github.com", "Inbox", false), "code");
        assert_eq!(category("other", "newsletters-noreply@linkedin.com", "Inbox", true), "social");
        assert_eq!(category("other", "news@emkt.kalunga.com.br", "Inbox,Category Promotions", true), "promotions");
        assert_eq!(category("other", "lg@substack.com", "Inbox", true), "newsletters");
        assert_eq!(category("other", "alerts@service.example", "Inbox,Category Updates", false), "updates");
        assert_eq!(category("other", "friend@example.com", "Inbox,Category Personal", false), "personal");
        assert_eq!(category("", "someone@example.com", "", false), "other");
    }

    #[test]
    fn a_domain_matches_itself_and_its_subdomains_never_a_lookalike() {
        assert!(from_one_of("a@github.com", CODE));
        assert!(from_one_of("\"GitHub\" <a@mail.github.com>", CODE));
        assert!(from_one_of("A@GITHUB.COM", CODE));
        assert!(!from_one_of("a@notgithub.com", CODE));
        assert!(!from_one_of("a@github.com.evil.example", CODE));
        assert!(!from_one_of("no-at-sign", CODE));
        assert!(!from_one_of("", CODE));
    }

    #[test]
    fn the_catalog_counts_each_category_since_the_bound_and_its_inbox_share_without_spam_or_trash() {
        let conn = store();
        let mut old = message("old@x", 99, "noreply@github.com", "s", "b");
        old.labels = vec!["Inbox".into()];
        let code = message("c@x", 100, "noreply@github.com", "s", "b");
        let mut archived = message("a@x", 150, "noreply@github.com", "s", "b");
        archived.labels = vec!["Opened".into()];
        let mut promo = message("p@x", 200, "news@shop.example", "s", "b");
        promo.labels = vec!["Inbox".into(), "Category Promotions".into()];
        let mut spam = message("s@x", 300, "noreply@github.com", "s", "b");
        spam.labels = vec!["Spam".into()];
        put(&conn, &[old, code, archived, promo, spam]).unwrap();
        let lines = catalog(&conn, 100).unwrap();
        assert_eq!(
            lines,
            vec![
                CatalogLine { category: "code", messages: 2, in_inbox: 1 },
                CatalogLine { category: "promotions", messages: 1, in_inbox: 1 },
            ]
        );
        assert!(catalog(&conn, 1_000).unwrap().is_empty(), "nothing at or after the bound: no line");
    }

    #[test]
    fn gmail_inventory_resumes_by_account_and_counts_only_ids_in_the_snapshot() {
        let conn = store();
        let account = "archive@example.com";
        put(&conn, &[message("legacy@x", 10, "x@example.com", "subject", "body")]).unwrap();
        link_gmail(&conn, account, &[("g1".into(), "legacy@x".into()), ("gone".into(), "legacy@x".into())]).unwrap();
        link_gmail(&conn, "other@example.com", &[("g2".into(), "legacy@x".into())]).unwrap();
        let ids = vec!["g1".into(), "g2".into()];
        put_gmail_inventory(&conn, account, "2026-12-07T03:00:00Z", 8, 0, &ids).unwrap();
        let saved = gmail_inventory(&conn, account).unwrap().unwrap();
        assert_eq!((saved.online, saved.linked, saved.profile_total), (2, 1, 8));
        assert_eq!(gmail_resume_ids(&conn, account).unwrap().unwrap(), ["g2", "g1"]);
        assert!(gmail_resume_ids(&conn, "other@example.com").unwrap().is_none());
        put_gmail_inventory(&conn, account, "2026-12-07T03:01:00Z", 9, 1, &ids[..1]).unwrap();
        let replaced = gmail_inventory(&conn, account).unwrap().unwrap();
        assert_eq!((replaced.online, replaced.linked, replaced.unlisted_estimate), (1, 1, 1));
        assert!(gmail_resume_ids(&conn, account).unwrap().is_none());
    }

    fn file(name: &str, hash: &str, size: u64) -> AttachmentRow {
        AttachmentRow { name: name.into(), mime: "application/pdf".into(), inline: false, hash: hash.into(), size }
    }

    #[test]
    fn the_attachment_migration_applies_over_a_database_at_the_previous_version_with_rows_in_it() {
        let conn = Connection::open_in_memory().unwrap();
        // The attachment migration is the fifth; later ones have their own tests.
        let (before, from) = MIGRATIONS.split_at(4);
        let last = &from[0];
        for batch in before {
            conn.execute_batch(batch).unwrap();
        }
        put(&conn, &[message("old@x", 10, "a@example.com", "kept before", "text")]).unwrap();
        link_gmail(&conn, "me@example.com", &[("g1".into(), "old@x".into())]).unwrap();
        conn.execute_batch(last).unwrap();
        assert_eq!(counts(&conn).unwrap(), (1, Some((10, 10))));
        let linked: i64 = conn.query_row("SELECT count(*) FROM gmail_archive_message", [], |r| r.get(0)).unwrap();
        assert_eq!(linked, 1);
        let index: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'gmail_archive_message_row'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(index, 1, "the archive_row lookup has its index");
        assert_eq!(attachment_totals(&conn).unwrap(), AttachmentTotals::default());
        assert_eq!(put_attachments(&conn, "old@x", &[file("late.pdf", "aa", 5)]).unwrap(), 1, "a message kept before gets its attachments");
    }

    fn source(hash: &str, outcome: &str, label: Option<&str>, id: Option<&str>, bytes: u64) -> SourceRow {
        SourceRow {
            hash: hash.into(),
            bytes,
            stored_bytes: bytes / 2,
            separator_at: Some(10),
            outcome: outcome.into(),
            label: label.map(Into::into),
            message_id: id.map(Into::into),
        }
    }

    #[test]
    fn the_source_migration_applies_over_a_database_at_the_previous_version_with_rows_in_it() {
        let conn = Connection::open_in_memory().unwrap();
        assert_eq!(MIGRATIONS.len(), 7, "the source migrations are the sixth and the seventh: user_version 7");
        let (before, last) = MIGRATIONS.split_at(5);
        for batch in before {
            conn.execute_batch(batch).unwrap();
        }
        put(&conn, &[message("old@x", 10, "a@example.com", "kept before", "text")]).unwrap();
        put_attachments(&conn, "old@x", &[file("a.pdf", "aa11", 5)]).unwrap();
        conn.execute_batch(last[0]).unwrap();
        assert_eq!(counts(&conn).unwrap(), (1, Some((10, 10))));
        assert_eq!(attachment_totals(&conn).unwrap().rows, 1);
        assert_eq!(source_totals(&conn).unwrap(), SourceTotals::default());
        assert!(source_of(&conn, "old@x").unwrap().is_empty(), "a message kept before has no source yet");
    }

    #[test]
    fn the_link_migration_keeps_the_links_and_lets_a_message_row_link_to_several_sources() {
        let conn = Connection::open_in_memory().unwrap();
        for batch in &MIGRATIONS[..6] {
            conn.execute_batch(batch).unwrap();
        }
        put(&conn, &[message("a@x", 10, "a@example.com", "one", "")]).unwrap();
        put_sources(&conn, &[source("aaaaaa11", "kept", None, Some("a@x"), 5)]).unwrap();
        conn.execute("INSERT INTO message_source_link(message_row, hash) VALUES (1, 'aaaaaa11')", []).unwrap();
        conn.execute_batch(MIGRATIONS[6]).unwrap();
        let n = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(n("SELECT count(*) FROM message_source_link"), 1, "the link written before the migration stays");
        put_sources(&conn, &[source("aaaaaa22", "kept", None, Some("a@x"), 6)]).unwrap();
        let pairs = vec![("a@x".to_owned(), "aaaaaa11".to_owned()), ("a@x".to_owned(), "aaaaaa22".to_owned())];
        assert_eq!(link_sources(&conn, &pairs).unwrap(), 2);
        assert_eq!(n("SELECT count(*) FROM message_source_link WHERE message_row = 1"), 2, "two sources, one message row");
        assert_eq!(source_of(&conn, "a@x").unwrap().len(), 2);
        let run = RunRow {
            at: 1,
            file: "f".into(),
            file_bytes: 1,
            read_bytes: 1,
            messages: 1,
            bytes: 1,
            sources_new: 1,
            sources_present: 0,
            stored_bytes: 1,
            sources_repaired: 2,
            sources_unlinked: 3,
        };
        put_run(&conn, &run, &[]).unwrap();
        assert_eq!((n("SELECT sources_repaired FROM mail_import_run"), n("SELECT sources_unlinked FROM mail_import_run")), (2, 3));
    }

    #[test]
    fn a_source_is_recorded_without_its_message_and_linked_only_when_the_message_row_exists() {
        let conn = store();
        // No message row at all: the source is recorded, the link is not made.
        let rows = vec![source("aaaaaa11", "kept", None, Some("lost@x"), 7)];
        assert_eq!(put_sources(&conn, &rows).unwrap(), 1);
        assert_eq!(link_sources(&conn, &[("lost@x".into(), "aaaaaa11".into())]).unwrap(), 0);
        assert_eq!(source_totals(&conn).unwrap().linked, 0);
        assert_eq!(source_of(&conn, "lost@x").unwrap()[0].row, None, "found by its own id, unlinked");
        // The message arrives later: the same link now holds.
        put(&conn, &[message("lost@x", 10, "a@example.com", "late", "")]).unwrap();
        assert_eq!(link_sources(&conn, &[("lost@x".into(), "aaaaaa11".into())]).unwrap(), 1);
        assert_eq!(source_of(&conn, "lost@x").unwrap()[0].row, Some(1));
        // The check pages walk every source once, in hash order.
        put_sources(&conn, &[source("bbbbbb22", "outside", None, None, 3), source("cccccc33", "outside", None, None, 4)]).unwrap();
        let first = sources_after(&conn, "", 2).unwrap();
        assert_eq!(first.iter().map(|s| s.hash.as_str()).collect::<Vec<_>>(), ["aaaaaa11", "bbbbbb22"]);
        let rest = sources_after(&conn, &first[1].hash, 2).unwrap();
        assert_eq!(rest, [SourceCheck { hash: "cccccc33".into(), bytes: 4 }]);
        assert!(sources_after(&conn, "cccccc33", 2).unwrap().is_empty());
        // The hashes of one folder: its two hex digits only.
        put_sources(&conn, &[source("aaffff00", "outside", None, None, 1), source("abffff00", "outside", None, None, 1)]).unwrap();
        assert_eq!(hashes_with_prefix(&conn, "aa").unwrap(), ["aaaaaa11", "aaffff00"]);
        assert_eq!(hashes_with_prefix(&conn, "ab").unwrap(), ["abffff00"]);
        assert!(hashes_with_prefix(&conn, "ee").unwrap().is_empty());
        for bad in ["", "a", "aaa", "AA", "zz", "a%"] {
            assert!(hashes_with_prefix(&conn, bad).unwrap().is_empty(), "{bad}");
        }
    }

    #[test]
    fn a_source_is_written_once_a_kept_one_is_linked_and_putting_again_changes_nothing() {
        let conn = store();
        put(&conn, &[message("k@x", 10, "a@example.com", "kept", "")]).unwrap();
        let rows = vec![
            source("aaaaaa11", "kept", None, Some("k@x"), 100),
            source("bbbbbb22", "skipped", Some("Chat"), Some("c@x"), 40),
            source("cccccc33", "unreadable", None, None, 10),
            source("dddddd44", "outside", None, Some("o@x"), 20),
        ];
        assert_eq!(put_sources(&conn, &rows).unwrap(), 4);
        assert_eq!(put_sources(&conn, &rows).unwrap(), 0, "a second import adds no row");
        let pair = |id: &str, hash: &str| (id.to_owned(), hash.to_owned());
        let pairs = [pair("k@x", "aaaaaa11"), pair("c@x", "bbbbbb22")];
        assert_eq!(link_sources(&conn, &pairs).unwrap(), 1, "only the message the store holds is linked");
        assert_eq!(link_sources(&conn, &pairs).unwrap(), 1, "linking again changes nothing");
        let t = source_totals(&conn).unwrap();
        assert_eq!((t.sources, t.bytes, t.stored_bytes, t.linked), (4, 170, 85, 1));
        let by: Vec<(&str, &str, u64, u64)> =
            t.by_outcome.iter().map(|o| (o.outcome.as_str(), o.label.as_str(), o.count, o.bytes)).collect();
        assert_eq!(by, [("kept", "", 1, 100), ("outside", "", 1, 20), ("skipped", "Chat", 1, 40), ("unreadable", "", 1, 10)]);
        // By the message's id (brackets allowed), by its row, by its source's own id, by the start of the hash.
        let by_id = source_of(&conn, "<k@x>").unwrap();
        assert_eq!((by_id.len(), by_id[0].hash.as_str(), by_id[0].bytes, by_id[0].stored_bytes), (1, "aaaaaa11", 100, 50));
        let row = by_id[0].row.unwrap();
        assert_eq!(source_of(&conn, &row.to_string()).unwrap(), by_id);
        assert_eq!(source_of(&conn, "c@x").unwrap()[0].label.as_deref(), Some("Chat"));
        assert_eq!(source_of(&conn, "CCCCCC").unwrap()[0].outcome, "unreadable");
        // Nothing found says so; a start two hashes share is not a choice.
        assert!(source_of(&conn, "999999").unwrap().is_empty());
        assert!(source_of(&conn, "ffffff").unwrap().is_empty());
        assert!(source_of(&conn, "").unwrap().is_empty());
        put_sources(&conn, &[source("aaaaaa99", "outside", None, None, 1)]).unwrap();
        assert_eq!(source_of(&conn, "aaaaaa").unwrap().len(), 2);
    }

    #[test]
    fn an_import_s_account_is_kept_with_its_tallies() {
        let conn = store();
        let run = RunRow {
            at: 5,
            file: "all.mbox".into(),
            file_bytes: 9,
            read_bytes: 9,
            messages: 2,
            bytes: 8,
            sources_new: 2,
            sources_present: 0,
            stored_bytes: 4,
            sources_repaired: 0,
            sources_unlinked: 0,
        };
        let tally = |o: &str, l: &str, c: u64, b: u64| OutcomeTally { outcome: o.into(), label: l.into(), count: c, bytes: b };
        let id = put_run(&conn, &run, &[tally("kept", "", 1, 5), tally("skipped", "Chat", 1, 3)]).unwrap();
        let n = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((n("SELECT count(*) FROM mail_import_run"), n("SELECT count(*) FROM mail_import_outcome WHERE run = 1")), (1, 2));
        assert_eq!(id, 1);
        assert_eq!(n("SELECT sum(bytes) FROM mail_import_outcome"), 8);
    }

    #[test]
    fn one_content_in_two_messages_is_one_attachment_row_and_two_links_and_putting_twice_changes_nothing() {
        let conn = store();
        put(&conn, &[message("a@x", 10, "a@example.com", "one", ""), message("b@x", 20, "b@example.com", "two", "")]).unwrap();
        let shared = file("cv.pdf", "aa11", 100);
        assert_eq!(put_attachments(&conn, "a@x", &[shared.clone(), file("n.pdf", "bb22", 7)]).unwrap(), 2);
        assert_eq!(put_attachments(&conn, "b@x", std::slice::from_ref(&shared)).unwrap(), 1);
        let rows = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((rows("SELECT count(*) FROM attachment"), rows("SELECT count(*) FROM message_attachment")), (2, 3));
        let totals = attachment_totals(&conn).unwrap();
        assert_eq!(
            totals,
            AttachmentTotals { messages: 2, rows: 3, distinct: 2, bytes: 107, bytes_unshared: 207 },
            "shared content is counted once in bytes and each time in the unshared bytes"
        );
        assert_eq!(put_attachments(&conn, "a@x", &[shared.clone(), file("n.pdf", "bb22", 7)]).unwrap(), 0);
        assert_eq!(put_attachments(&conn, "b@x", &[shared]).unwrap(), 0);
        assert_eq!(attachment_totals(&conn).unwrap(), totals);
        assert_eq!(put_attachments(&conn, "nobody@x", &[file("x", "cc33", 1)]).unwrap(), 0, "no message, no rows");
        assert_eq!(rows("SELECT count(*) FROM attachment"), 2);
    }

    #[test]
    fn the_latest_messages_with_attachments_come_newest_first_with_their_files_and_bytes() {
        let conn = store();
        assert!(attachments_latest(&conn, 5).unwrap().is_empty());
        put(
            &conn,
            &[
                message("old@x", 1_795_168_800, "a@example.com", "old", ""),
                message("new@x", 1_795_255_200, "b@example.com", "new", ""),
                message("none@x", 1_795_300_000, "c@example.com", "none", ""),
            ],
        )
        .unwrap();
        put_attachments(&conn, "old@x", &[file("a.pdf", "aa11", 100)]).unwrap();
        put_attachments(&conn, "new@x", &[file("b.pdf", "bb22", 7), file("c.pdf", "cc33", 5)]).unwrap();
        let row = |id: &str| conn.query_row("SELECT row FROM message WHERE message_id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap();
        let latest = attachments_latest(&conn, 5).unwrap();
        assert_eq!(
            latest,
            [
                LatestWithAttachments { row: row("new@x"), date: "2026-11-21".into(), files: 2, bytes: 12 },
                LatestWithAttachments { row: row("old@x"), date: "2026-11-20".into(), files: 1, bytes: 100 },
            ]
        );
        assert!(latest.iter().all(|l| l.row != row("none@x")));
        assert_eq!(attachments_latest(&conn, 1).unwrap(), latest[..1]);
        assert!(attachments_latest(&conn, 0).unwrap().is_empty());
    }

    #[test]
    fn a_message_lists_its_attachments_by_id_or_by_row_in_order() {
        let conn = store();
        put(&conn, &[message("a@x", 10, "a@example.com", "one", "")]).unwrap();
        let mut inline = file("logo.png", "bb22", 7);
        inline.inline = true;
        put_attachments(&conn, "a@x", &[file("cv.pdf", "aa11", 100), inline]).unwrap();
        let (id, listed) = attachments_of(&conn, "<a@x>").unwrap().unwrap();
        assert_eq!(id, "a@x");
        assert_eq!(
            listed.iter().map(|l| (l.name.as_str(), l.size, l.inline, l.hash.as_str())).collect::<Vec<_>>(),
            [("cv.pdf", 100, false, "aa11"), ("logo.png", 7, true, "bb22")]
        );
        let row: i64 = conn.query_row("SELECT row FROM message", [], |r| r.get(0)).unwrap();
        assert_eq!(attachments_of(&conn, &row.to_string()).unwrap().unwrap().1.len(), 2);
        assert_eq!(attachments_of(&conn, "999999").unwrap(), None);
    }

    #[test]
    fn a_message_is_kept_once_and_its_class_follows_a_new_reading() {
        let conn = store();
        let m = message("a@x", 10, "ana@umbrella.com", "EPAM Project Interview", "Entrevista técnica amanhã");
        assert_eq!(put(&conn, std::slice::from_ref(&m)).unwrap(), 1);
        assert_eq!(put(&conn, std::slice::from_ref(&m)).unwrap(), 0);
        assert_eq!(put(&conn, &[Message { class: "interview_invitation".into(), ..m }]).unwrap(), 1);
        assert_eq!(counts(&conn).unwrap(), (1, Some((10, 10))));
        assert_eq!(search(&conn, "interview", 5).unwrap()[0].class, "interview_invitation");
    }

    #[test]
    fn a_search_finds_every_word_folds_accents_takes_a_prefix_and_reads_no_operator() {
        let conn = store();
        put(
            &conn,
            &[
                message("a@x", 10, "ana@umbrella.com", "EPAM Project Interview", "Entrevista técnica amanhã às 11h"),
                message("b@x", 20, "jobs@linkedin.com", "5 new jobs for Rust", "Senior Rust engineer, remote"),
                message("c@x", 30, "mom@gmail.com", "Dinner", "Are you coming on Sunday?"),
            ],
        )
        .unwrap();
        let ids = |q: &str| search(&conn, q, 10).unwrap().into_iter().map(|h| h.message_id).collect::<Vec<_>>();
        assert_eq!(ids("tecnica entrevista"), ["a@x"], "accents folded, every word required");
        assert_eq!(ids("entrev"), ["a@x"], "the last word is a prefix");
        assert_eq!(ids("umbrella.com"), ["a@x"], "a sender's address is searched");
        assert_eq!(ids("rust"), ["b@x"]);
        assert!(ids("rust NOT dinner OR \"x\" NEAR(a b)").is_empty(), "FTS5 operators are words, not syntax");
        assert!(ids("  ").is_empty());
        let hit = &search(&conn, "entrevista", 1).unwrap()[0];
        assert!(hit.snippet.contains("[Entrevista]"), "{}", hit.snippet);
    }

    #[test]
    fn vectors_are_kept_per_model_the_nearest_comes_first_and_both_lists_fuse() {
        let conn = store();
        put(
            &conn,
            &[
                message("a@x", 10, "ana@umbrella.com", "Interview", "x"),
                message("b@x", 20, "jobs@linkedin.com", "Jobs", "y"),
                message("c@x", 30, "mom@gmail.com", "Dinner", "z"),
            ],
        )
        .unwrap();
        assert_eq!(unembedded_count(&conn, "m").unwrap(), 3);
        let todo = unembedded(&conn, "m", 2, 100).unwrap();
        assert_eq!(todo.iter().map(|(_, t)| t.lines().next().unwrap().to_owned()).collect::<Vec<_>>(), ["Dinner", "Jobs"], "newest first");
        let rows: Vec<i64> = conn
            .prepare("SELECT row FROM message ORDER BY received_at")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        put_vectors(&conn, "m", &[(rows[0], vec![1.0, 0.0]), (rows[1], vec![0.7, 0.7]), (rows[2], vec![0.0, 1.0])]).unwrap();
        assert_eq!(unembedded_count(&conn, "m").unwrap(), 0);
        assert_eq!(unembedded_count(&conn, "other-model").unwrap(), 3, "a vector is of one model");
        assert!(put_vectors(&conn, "m", &[(rows[0], vec![f32::NAN, 1.0])]).is_err(), "a vector holding NaN is refused");
        assert!(nearest(&conn, "m", &[1.0, 0.0, 0.0], 3).unwrap().is_empty(), "a question of another length compares with nothing");
        let near = nearest(&conn, "m", &[1.0, 0.1], 2).unwrap();
        assert_eq!(near.iter().map(|(h, _)| h.message_id.as_str()).collect::<Vec<_>>(), ["a@x", "b@x"]);
        assert!(near[0].1 > near[1].1);
        let hit = |id: &str| Hit {
            message_id: id.into(),
            received_at: 0,
            from_address: String::new(),
            from_name: String::new(),
            subject: String::new(),
            class: String::new(),
            snippet: String::new(),
        };
        let both = fused(vec![hit("x"), hit("y")], vec![hit("y"), hit("z")], 3);
        assert_eq!(both.iter().map(|h| h.message_id.as_str()).collect::<Vec<_>>(), ["y", "x", "z"]);
    }

    #[test]
    fn the_hiring_mail_is_the_classified_and_the_one_whose_subject_speaks_of_hiring_and_the_own_address_is_the_sent_one() {
        let conn = store();
        let mut sent = message("s@x", 5, "Me@Gmail.com", "Re: Entrevista", "ok");
        sent.labels = vec!["Sent".into(), "Opened".into()];
        let mut offer = message("o@x", 6, "hr@acme.com", "Your new role", "welcome");
        offer.class = "offer".into();
        put(
            &conn,
            &[
                sent,
                offer,
                message("i@x", 7, "ana@umbrella.com", "EPAM Project Interview", "x"),
                message("d@x", 8, "mom@gmail.com", "Dinner", "x"),
            ],
        )
        .unwrap();
        let ids: Vec<String> = hiring(&conn, 0).unwrap().into_iter().map(|s| s.message_id).collect();
        assert_eq!(ids, ["s@x", "o@x", "i@x"]);
        assert!(hiring(&conn, 7).unwrap().iter().all(|s| s.received_at >= 7));
        assert_eq!(own_addresses(&conn).unwrap(), ["me@gmail.com"]);
        assert_eq!(super::sent(&conn, 0).unwrap().iter().map(|s| s.message_id.as_str()).collect::<Vec<_>>(), ["s@x"]);
        let about = |d: &[&str], n: &[&str]| {
            about_companies(
                &conn,
                &d.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                &n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                0,
            )
            .unwrap()
            .into_iter()
            .map(|s| s.message_id)
            .collect::<Vec<_>>()
        };
        assert_eq!(about(&["acme.com"], &[]), ["o@x"], "by the sender's domain");
        assert_eq!(about(&[], &["epam"]), ["i@x"], "by a name in the subject");
        assert!(about(&[], &[]).is_empty());
    }

    #[test]
    fn the_query_quotes_each_word_and_prefixes_the_last() {
        assert_eq!(query_of("Rust engineer").as_deref(), Some("\"Rust\" \"engineer\"*"));
        assert_eq!(query_of("a\"b"), Some("\"a\" \"b\"*".to_owned()));
        assert_eq!(query_of("!!"), None);
    }

    #[test]
    fn a_matter_s_mail_is_its_parties_and_every_message_that_names_them() {
        let conn = Connection::open_in_memory().unwrap();
        for m in MIGRATIONS {
            conn.execute_batch(m).unwrap();
        }
        let msg = |id: &str, at: i64, from: &str, subject: &str, body: &str| Message {
            message_id: id.into(),
            received_at: at,
            from_address: from.into(),
            from_name: String::new(),
            reply_to: None,
            subject: subject.into(),
            body: body.into(),
            labels: Vec::new(),
            unsubscribe: false,
            spf: "none".into(),
            dkim: "none".into(),
            dmarc: "none".into(),
            class: "other".into(),
            source: "t".into(),
        };
        put(
            &conn,
            &[
                msg("a", 10, "x@agilize.com.br", "Pagamento confirmado", ""),
                msg("b", 20, "nao@autentique.com.br", "Enviou um documento", "COWORKING SMART enviou o termo"),
                msg("c", 30, "z@other.com", "Nada", "nada aqui"),
                msg("d", 5, "x@agilize.com.br", "Antigo", ""),
            ],
        )
        .unwrap();
        let got = mentioning(&conn, &["agilize.com.br".into()], &["Coworking Smart".into()], 8).unwrap();
        assert_eq!(got.iter().map(|s| s.message_id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }
}
