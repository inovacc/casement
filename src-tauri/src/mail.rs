//! The person's mail, read for employment (operator, 2026-11-25: "ingest the emails [of the Google Takeout export] ...
//! of the last year, all the information related to employment").
//!
//! `/mail import <file>` reads a mailbox file the person exported (Takeout's `All mail Including Spam and Trash.mbox`,
//! on the person's own disk) on a thread of its own: every message that Gmail did not put in Spam, Trash or Chat
//! (`mailbox`), however old (operator, 2026-12-04: "bajar todos los emails hasta hoy y almacenarlos"), is kept in the
//! mail store; it goes through the reference shell's classifier of recruiting mail (`jobsignals`, rules only, no model, no network),
//! and one of the last [`DAYS`] days it places in a class other than `other` is kept in the jobs domain's store
//! (`job_mail`) too, in batches written by the broker with an audit row each. Nothing leaves the machine.
//!
//! `/mail sync` reads the same way the messages Gmail's API has since the newest one kept (`/mail sync all`: the whole
//! mailbox), each one whole (`format=raw`, `gmail.readonly`): what arrived after an export, kept beside it.
//!
//! Every attachment of a kept message is written once per distinct content under the data root, in `mail/attachments/<two hex>/<sha-256>`,
//! and listed in the mail store (`attachment`, `message_attachment`); `/mail attachments [message id or row]` answers it.
//!
//! The source of EVERY message an import meets, whatever its label, date or readability (Chat, Spam, Trash, outside the
//! window, unreadable included), is kept once per distinct content, gzip-compressed, in
//! `mail/sources/<two hex>/<sha-256 of the bytes>.eml.gz`, and listed in the mail store (`message_source`; a kept message's
//! row is linked to it by `message_source_link`, as a separate step that may leave a source unlinked). What is stored is
//! the message as the mbox reader gives it: without the `From ` separator line (its date is kept in `separator_at`) and
//! with the mbox `>From ` quoting undone; it is not the file's bytes one for one. The import's reply ends with an account
//! of the file, stored in `mail_import_run` and `mail_import_outcome`; `/mail source [message id, row or hash start]`
//! answers the file and `/mail source verify` checks every file against its hash.
//!
//! `/mail` gives the counts by class and the state of an import; `/mail jobs [n]` lists the newest kept messages but the
//! job alerts; `/mail <class> [n]` lists one class.

use std::cell::Cell;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use broker::Broker;
use chrono::{DateTime, Utc};
use jobs_contract::DOMAIN;
use jobs_store::JobMail;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::stores::MAIL;

/// The days read back from now: two years (operator, 2026-11-25: "vamos a ampliar la búsqueda a los últimos 2 años";
/// it was one year).
pub(crate) const DAYS: i64 = 730;
/// Messages kept per write.
const BATCH: usize = 500;
/// Messages met between two progress notes.
const EVERY: u64 = 20_000;
/// Characters of a kept message's text.
const EXCERPT: usize = 1_200;
const OPERATION: &str = "mail_import";

/// The classes `/mail <class>` takes, as the classifier names them.
const CLASSES: &[&str] = &[
    "application_confirmation",
    "rejection",
    "recruiter_outreach",
    "interview_invitation",
    "interview_change",
    "assessment",
    "offer",
    "job_alert",
    "uncertain",
];

pub(crate) static RUNNING: AtomicBool = AtomicBool::new(false);
static LAST: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn say(text: String) {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
}

/// What an import read and kept.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Imported {
    pub counts: mailbox::Counts,
    /// Messages the classifier placed in a class other than `other`.
    pub job: u64,
    /// Of those, the ones written or reclassified in the jobs store.
    pub written: u64,
    /// Messages written or reclassified in the mail store (every message of the window that was read).
    pub archived: u64,
    /// Kept messages that carry at least one attachment.
    pub with_attachments: u64,
    /// Attachments seen in the kept messages.
    pub attachments: u64,
    /// Attachment files written (a content already on disk is not written again).
    pub files_written: u64,
    /// Bytes of those files.
    pub bytes_written: u64,
    /// The account of the file an import read (empty for a sync, which keeps no source).
    pub account: Account,
}

/// Messages and bytes of source of one outcome.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tally {
    pub count: u64,
    pub bytes: u64,
}

/// The error of a total that does not fit in 64 bits: input-derived sums are checked.
fn overflow() -> String {
    "a total of the import's account does not fit in 64 bits".to_owned()
}

fn checked(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b).ok_or_else(overflow)
}

impl Tally {
    fn add(&mut self, bytes: u64) -> Result<(), String> {
        self.count = checked(self.count, 1)?;
        self.bytes = checked(self.bytes, bytes)?;
        Ok(())
    }
}

/// What an import found in the file, by outcome, and what became of the sources. The per-outcome bytes are the bytes
/// of source the reader handed over: they must add up to `counts.bytes`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Account {
    /// The file's size on disk when the import started.
    pub file_bytes: u64,
    /// Bytes of the file the read consumed.
    pub read_bytes: u64,
    pub kept: Tally,
    pub outside: Tally,
    pub unreadable: Tally,
    /// Skipped, one tally per label of `mailbox::SKIPPED_LABELS`, in its order.
    pub skipped: [Tally; mailbox::SKIPPED_LABELS.len()],
    /// Source files this import wrote.
    pub sources_new: u64,
    /// Sources whose file was already there.
    pub sources_present: u64,
    /// Bytes of the files this import wrote.
    pub stored_bytes: u64,
    /// Sources whose file existed with the wrong content and was written again (counted in `stored_bytes`, not in
    /// `sources_new`).
    pub sources_repaired: u64,
    /// Sources whose row is recorded in the store.
    pub sources_recorded: u64,
    /// Kept messages whose source is recorded but not linked to a message row.
    pub sources_unlinked: u64,
}

impl Account {
    fn note(&mut self, outcome: mailbox::Outcome, bytes: u64) -> Result<(), String> {
        match outcome {
            mailbox::Outcome::Kept => self.kept.add(bytes),
            mailbox::Outcome::Outside => self.outside.add(bytes),
            mailbox::Outcome::Unreadable => self.unreadable.add(bytes),
            mailbox::Outcome::Skipped(label) => {
                let at = mailbox::SKIPPED_LABELS
                    .iter()
                    .position(|known| *known == label)
                    .ok_or_else(|| format!("the label {label} is not one the reader skips"))?;
                self.skipped[at].add(bytes)
            }
        }
    }

    fn tallies(&self) -> Vec<(&'static str, &'static str, Tally)> {
        let mut out = vec![("kept", "", self.kept)];
        for (label, tally) in mailbox::SKIPPED_LABELS.iter().zip(&self.skipped) {
            out.push(("skipped", *label, *tally));
        }
        out.push(("outside", "", self.outside));
        out.push(("unreadable", "", self.unreadable));
        out
    }

    /// Messages and bytes of every outcome added up.
    pub(crate) fn total(&self) -> Result<Tally, String> {
        let mut total = Tally::default();
        for (_, _, t) in self.tallies() {
            total.count = checked(total.count, t.count)?;
            total.bytes = checked(total.bytes, t.bytes)?;
        }
        Ok(total)
    }
}

/// Counts the bytes the reader takes from the file.
struct Counted<R> {
    inner: R,
    read: std::rc::Rc<Cell<u64>>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let total = self.read.get().checked_add(n as u64).ok_or_else(|| std::io::Error::other(overflow()))?;
        self.read.set(total);
        Ok(n)
    }
}

/// The folder of the attachment files: `<data root>\mail\attachments`.
pub(crate) fn attachments_root() -> PathBuf {
    crate::paths::data(&["mail", "attachments"])
}

/// The folder of the message source files: `<data root>\mail\sources`.
pub(crate) fn sources_root() -> PathBuf {
    crate::paths::data(&["mail", "sources"])
}

/// The path of the file that holds the source with this `hash`: `<root>\<first two characters>\<hash>.eml.gz`.
pub(crate) fn source_path(root: &Path, hash: &str) -> PathBuf {
    root.join(hash.get(..2).unwrap_or("00")).join(format!("{hash}.eml.gz"))
}

/// Lower-case hex SHA-256 of `bytes`.
fn hash_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The path of the file that holds the content with this `hash`: `<root>\<first two characters>\<hash>`.
pub(crate) fn attachment_path(root: &Path, hash: &str) -> PathBuf {
    root.join(hash.get(..2).unwrap_or("00")).join(hash)
}

/// Writes `bytes` as the file of `hash` under `root` unless that file exists with the same size: to a temporary name in
/// the same folder first, then renamed. Whether a file was written.
///
/// # Errors
/// A sentence naming the folder: the disk refused, so the attachment must not be dropped silently.
fn keep_file(root: &Path, hash: &str, bytes: &[u8]) -> Result<bool, String> {
    let path = attachment_path(root, hash);
    if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64) {
        return Ok(false);
    }
    let dir = path.parent().unwrap_or(root);
    let refused = |what: &str, e: std::io::Error| format!("an attachment could not be written in {} ({what}: {e})", dir.display());
    std::fs::create_dir_all(dir).map_err(|e| refused("the folder", e))?;
    let part = dir.join(format!("{hash}.part"));
    std::fs::write(&part, bytes).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        refused("the file", e)
    })?;
    // A file of another size under this name is a cut one: it goes before the rename (Windows will not rename over it).
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| refused("a cut file in the way", e))?;
    }
    std::fs::rename(&part, &path).map_err(|e| refused("the rename", e))?;
    Ok(true)
}

/// What [`keep_source`] did with the file of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// There was none: it was written.
    Written,
    /// One was there and decompresses to the bytes of the hash: left as it is.
    Present,
    /// One was there with other content (cut, corrupted, another message's): it was written again.
    Repaired,
}

/// Whether the file at `path` is one complete gzip member and nothing else, decompressing to exactly `bytes` bytes whose
/// SHA-256 is `hash`. Streamed in pieces of 64 KiB and decoded to the end of the stream; stopped as soon as more than
/// `bytes` bytes appear, so a file that expands without end is cut short. A file that cannot be opened, is truncated or
/// corrupt, is followed by any byte (trailing data, a second member) or decodes to something else does not match.
fn file_matches(path: &Path, hash: &str, bytes: u64) -> bool {
    use sha2::{Digest, Sha256};
    let Ok(file) = File::open(path) else { return false };
    // One gzip member (not the multi-member decoder), decoded to its end: a truncated or corrupt stream is an error.
    let mut decoder = flate2::bufread::GzDecoder::new(BufReader::new(file));
    let mut sha = Sha256::new();
    let mut piece = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        match decoder.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => {
                total = total.saturating_add(n as u64);
                // More than the recorded bytes: stop at once, whatever else the stream holds.
                if total > bytes {
                    return false;
                }
                sha.update(&piece[..n]);
            }
            Err(_) => return false,
        }
    }
    // The decoder takes from the file only what its one member uses: a byte left is trailing data or a second member.
    let mut rest = decoder.into_inner();
    match rest.fill_buf() {
        Ok([]) => {}
        _ => return false,
    }
    total == bytes && sha.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == hash
}

/// Keeps `raw` as the gzip file of `hash` under `root`. A file of that hash already there is trusted only when
/// [`file_matches`] says it decompresses to `raw`'s hash; otherwise it is written again ([`Keep::Repaired`]). A new file is
/// compressed to a temporary name in the same folder, finished, flushed to the disk (`sync_all`) and then renamed. The size
/// of the file and what was done.
///
/// # Errors
/// A sentence naming the folder: the disk refused, so the source must not be dropped silently.
fn keep_source(root: &Path, hash: &str, raw: &[u8]) -> Result<(u64, Keep), String> {
    let path = source_path(root, hash);
    let existed = std::fs::metadata(&path).is_ok_and(|m| m.is_file());
    if existed && file_matches(&path, hash, raw.len() as u64) {
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        return Ok((len, Keep::Present));
    }
    let dir = path.parent().unwrap_or(root);
    let refused = |what: &str, e: std::io::Error| format!("a message source could not be written in {} ({what}: {e})", dir.display());
    std::fs::create_dir_all(dir).map_err(|e| refused("the folder", e))?;
    let part = dir.join(format!("{hash}.part"));
    let written = (|| -> std::io::Result<u64> {
        let file = std::fs::File::create(&part)?;
        let mut gz = flate2::write::GzEncoder::new(std::io::BufWriter::new(file), flate2::Compression::default());
        gz.write_all(raw)?;
        let mut out = gz.finish()?;
        out.flush()?;
        out.get_ref().sync_all()?;
        Ok(out.get_ref().metadata()?.len())
    })();
    let stored = written.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        refused("the file", e)
    })?;
    // A file in the way (cut, corrupted) goes before the rename, which Windows will not do over a file.
    if existed {
        std::fs::remove_file(&path).map_err(|e| refused("a wrong file in the way", e))?;
    }
    std::fs::rename(&part, &path).map_err(|e| refused("the rename", e))?;
    Ok((stored, if existed { Keep::Repaired } else { Keep::Written }))
}

fn verdict(v: mailbox::Verdict) -> jobsignals::AuthVerdict {
    match v {
        mailbox::Verdict::Pass => jobsignals::AuthVerdict::Pass,
        mailbox::Verdict::Fail => jobsignals::AuthVerdict::Fail,
        mailbox::Verdict::None => jobsignals::AuthVerdict::None,
        mailbox::Verdict::Unknown => jobsignals::AuthVerdict::Unknown,
    }
}

fn word(value: impl serde::Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

/// The classifier's reading of one message, as kept; `None` for a message it places in `other`.
#[cfg(test)]
pub(crate) fn classified(mail: mailbox::Mail, source: &str) -> Option<JobMail> {
    read_one(mail, source).1
}

fn verdict_word(v: mailbox::Verdict) -> &'static str {
    match v {
        mailbox::Verdict::Pass => "pass",
        mailbox::Verdict::Fail => "fail",
        mailbox::Verdict::None => "none",
        mailbox::Verdict::Unknown => "unknown",
    }
}

/// One message as the mail store keeps it, and, when the classifier places it in a class other than `other`, as the
/// jobs store keeps it too.
pub(crate) fn read_one(mail: mailbox::Mail, source: &str) -> (mail_store::Message, Option<JobMail>) {
    let facts = jobsignals::MailFacts {
        from_address: mail.from_address.clone(),
        from_display: mail.from_name.clone(),
        reply_to: mail.reply_to.clone(),
        subject: mail.subject.clone(),
        body_text: mail.body.clone(),
        received_unix: mail.at,
        auth: jobsignals::AuthResult { spf: verdict(mail.auth.spf), dkim: verdict(mail.auth.dkim), dmarc: verdict(mail.auth.dmarc) },
        list_unsubscribe: mail.list_unsubscribe,
    };
    let c = jobsignals::classify(&facts);
    let kept = mail_store::Message {
        message_id: mail.id.clone(),
        received_at: mail.at,
        from_address: mail.from_address.clone(),
        from_name: mail.from_name.clone(),
        reply_to: mail.reply_to.clone(),
        subject: mail.subject.clone(),
        body: mail.body.clone(),
        labels: mail.labels.clone(),
        unsubscribe: mail.list_unsubscribe,
        spf: verdict_word(mail.auth.spf).to_owned(),
        dkim: verdict_word(mail.auth.dkim).to_owned(),
        dmarc: verdict_word(mail.auth.dmarc).to_owned(),
        class: word(c.class),
        source: source.to_owned(),
    };
    if c.class == jobsignals::Class::Other {
        return (kept, None);
    }
    let excerpt: String = mail.body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(EXCERPT).collect();
    let job = JobMail {
        message_id: mail.id,
        received_at: mail.at,
        from_address: mail.from_address,
        from_name: mail.from_name,
        reply_to: mail.reply_to,
        subject: mail.subject,
        class: word(c.class),
        confidence: f64::from(c.confidence),
        language: c.language.code().to_owned(),
        sender_verified: c.sender_verified,
        employer: c.employer_hint,
        requisition: c.requisition_hint,
        ats: c.ats.map(word),
        reasons: c.reasons.iter().map(|r| (*r).to_owned()).collect(),
        excerpt,
        labels: mail.labels,
        source: source.to_owned(),
    };
    (kept, Some(job))
}

/// The writes of an import or a sync: the mail store's rows and the jobs store's employment mail, [`BATCH`] at a
/// time, each write by the broker with its audit row.
struct Batches<'a> {
    broker: &'a Broker,
    corr: &'a str,
    operation: &'static str,
    /// A message received before this goes to the mail store only: the employment mail is the last [`DAYS`] days'.
    jobs_since: i64,
    kept: Vec<mail_store::Message>,
    gmail_account: Option<String>,
    gmail_links: Vec<(String, String)>,
    jobs: Vec<JobMail>,
    /// The folder the attachment files go to.
    files: PathBuf,
    /// The attachments of the waiting messages: only what the store keeps, never the bytes.
    attached: Vec<(String, Vec<mail_store::AttachmentRow>)>,
    /// The folder the message source files go to; empty for a sync, which hands over no source.
    sources_root: PathBuf,
    /// The sources waiting to be recorded: only what the store keeps, never the bytes. Written on their own, whatever
    /// happens to their messages.
    sources: Vec<mail_store::SourceRow>,
    /// `(message id, hash)` of the kept messages' sources, waiting for the message row: linked after it is written, as a
    /// separate step that may fail to link without losing the source.
    links: Vec<(String, String)>,
    done: Imported,
}

impl<'a> Batches<'a> {
    fn new(broker: &'a Broker, corr: &'a str, operation: &'static str, now: i64, files: &Path) -> Self {
        Self {
            broker,
            corr,
            operation,
            jobs_since: now.saturating_sub(DAYS * 86_400),
            kept: Vec::with_capacity(BATCH),
            gmail_account: None,
            gmail_links: Vec::new(),
            jobs: Vec::new(),
            files: files.to_path_buf(),
            attached: Vec::new(),
            sources_root: PathBuf::new(),
            sources: Vec::new(),
            links: Vec::new(),
            done: Imported::default(),
        }
    }

    /// Keeps the source of one message the reader met, whatever became of it: its file is written (or checked) first, and
    /// its row waits for a batch of its own. It does not wait for its message: a kept message's link is queued apart
    /// ([`Batches::flush_links`]) and made once the message row is written, or not made at all.
    fn add_source(&mut self, src: &mailbox::Source<'_>) -> Result<(), String> {
        let bytes = src.raw.len() as u64;
        self.done.account.note(src.outcome, bytes)?;
        let hash = hash_of(src.raw);
        let (stored, how) = keep_source(&self.sources_root, &hash, src.raw)?;
        let a = &mut self.done.account;
        match how {
            Keep::Written => {
                a.sources_new = checked(a.sources_new, 1)?;
                a.stored_bytes = checked(a.stored_bytes, stored)?;
            }
            Keep::Repaired => {
                a.sources_repaired = checked(a.sources_repaired, 1)?;
                a.stored_bytes = checked(a.stored_bytes, stored)?;
            }
            Keep::Present => a.sources_present = checked(a.sources_present, 1)?,
        }
        if src.outcome == mailbox::Outcome::Kept {
            if let Some(id) = &src.message_id {
                self.links.push((id.clone(), hash.clone()));
            }
        }
        self.sources.push(mail_store::SourceRow {
            hash,
            bytes,
            stored_bytes: stored,
            separator_at: (src.separator_at > 0).then_some(src.separator_at),
            outcome: src.outcome.word().to_owned(),
            label: src.outcome.label().map(str::to_owned),
            message_id: src.message_id.clone(),
        });
        if self.sources.len() >= BATCH {
            self.flush_sources()?;
        }
        Ok(())
    }

    /// Records the waiting sources in a write of their own. What was not recorded stays queued.
    fn flush_sources(&mut self) -> Result<(), String> {
        if self.sources.is_empty() {
            return Ok(());
        }
        self.broker.shell_write(MAIL, self.corr, self.operation, |conn| {
            let n = mail_store::put_sources(conn, &self.sources).map_err(|e| e.to_string())?;
            Ok(((), n))
        })?;
        let queued = self.sources.len() as u64;
        self.done.account.sources_recorded = checked(self.done.account.sources_recorded, queued)?;
        self.sources.clear();
        Ok(())
    }

    /// Links the waiting kept sources to their message rows, in a write of their own, after the messages were written and
    /// the sources recorded. A source whose message row is not there stays recorded and is counted as unlinked.
    fn flush_links(&mut self) -> Result<(), String> {
        if self.links.is_empty() {
            return Ok(());
        }
        let linked = self.broker.shell_write(MAIL, self.corr, self.operation, |conn| {
            let n = mail_store::link_sources(conn, &self.links).map_err(|e| e.to_string())?;
            Ok((n, n))
        })?;
        let unlinked = (self.links.len() as u64).saturating_sub(linked);
        self.done.account.sources_unlinked = checked(self.done.account.sources_unlinked, unlinked)?;
        self.links.clear();
        Ok(())
    }

    /// After a stop: the sources still queued are recorded if the store allows, and the links that never found their
    /// message row are counted as unlinked. Best effort: the error that stopped the import is the one reported.
    fn settle_after_stop(&mut self) {
        let _ = self.flush_sources();
        let waiting = self.links.len() as u64;
        self.done.account.sources_unlinked = self.done.account.sources_unlinked.saturating_add(waiting);
        self.links.clear();
    }

    /// Records the account of the file just read, with the bytes it was told.
    fn store_run(&self, file: &str, at: i64) -> Result<(), String> {
        let a = &self.done.account;
        let total = a.total()?;
        let run = mail_store::RunRow {
            at,
            file: file.to_owned(),
            file_bytes: a.file_bytes,
            read_bytes: a.read_bytes,
            messages: total.count,
            bytes: total.bytes,
            sources_new: a.sources_new,
            sources_present: a.sources_present,
            stored_bytes: a.stored_bytes,
            sources_repaired: a.sources_repaired,
            sources_unlinked: a.sources_unlinked,
        };
        let tallies: Vec<mail_store::OutcomeTally> = a
            .tallies()
            .into_iter()
            .map(|(outcome, label, t)| mail_store::OutcomeTally {
                outcome: outcome.to_owned(),
                label: label.to_owned(),
                count: t.count,
                bytes: t.bytes,
            })
            .collect();
        self.broker.shell_write(MAIL, self.corr, self.operation, |conn| {
            mail_store::put_run(conn, &run, &tallies).map_err(|e| e.to_string())?;
            Ok(((), 1))
        })
    }

    /// Keeps `mail`, writing when a batch is full. Each attachment is written to its file first (once per distinct
    /// content) and only its facts wait for the batch: a batch never holds attachment bytes.
    fn add(&mut self, mut mail: mailbox::Mail, source: &str, gmail_id: Option<String>) -> Result<(), String> {
        let attachments = std::mem::take(&mut mail.attachments);
        let mut rows = Vec::with_capacity(attachments.len());
        for a in attachments {
            let hash = hash_of(&a.bytes);
            if keep_file(&self.files, &hash, &a.bytes)? {
                self.done.files_written = self.done.files_written.saturating_add(1);
                self.done.bytes_written = self.done.bytes_written.saturating_add(a.bytes.len() as u64);
            }
            rows.push(mail_store::AttachmentRow { name: a.name, mime: a.mime, inline: a.inline, hash, size: a.bytes.len() as u64 });
        }
        if !rows.is_empty() {
            self.done.with_attachments = self.done.with_attachments.saturating_add(1);
            self.done.attachments = self.done.attachments.saturating_add(rows.len() as u64);
        }
        let recent = mail.at >= self.jobs_since && !gmail_excluded(&mail.labels, false);
        let (message, job) = read_one(mail, source);
        if !rows.is_empty() {
            self.attached.push((message.message_id.clone(), rows));
        }
        if let Some(id) = gmail_id.filter(|id| self.gmail_account.is_some() && !id.is_empty()) {
            self.gmail_links.push((id, message.message_id.clone()));
        }
        self.kept.push(message);
        if let Some(job) = job.filter(|_| recent) {
            self.done.job += 1;
            self.jobs.push(job);
        }
        if self.kept.len() >= BATCH {
            self.flush()?;
        }
        Ok(())
    }

    /// Links an inventory ID to a message already represented in the local archive without downloading its body again.
    fn link_existing(&mut self, gmail_id: String, message_id: String) -> Result<(), String> {
        if self.gmail_account.is_some() && !gmail_id.is_empty() {
            self.gmail_links.push((gmail_id, message_id));
            if self.gmail_links.len() >= BATCH {
                self.flush()?;
            }
        }
        Ok(())
    }

    /// Writes what is waiting.
    fn flush(&mut self) -> Result<(), String> {
        // The sources first, in a write of their own: a message that cannot be stored must not take its source with it.
        self.flush_sources()?;
        if !self.kept.is_empty() || !self.gmail_links.is_empty() || !self.attached.is_empty() {
            let n = self.broker.shell_write(MAIL, self.corr, self.operation, |conn| {
                let n = if self.kept.is_empty() { 0 } else { mail_store::put(conn, &self.kept).map_err(|e| e.to_string())? };
                let linked = self.gmail_links.len() as u64;
                if let Some(account) = self.gmail_account.as_deref() {
                    mail_store::link_gmail(conn, account, &self.gmail_links).map_err(|e| e.to_string())?;
                }
                // Messages first, so one written in this batch has its row; a message kept earlier has it already.
                let mut attached = 0u64;
                for (message_id, rows) in &self.attached {
                    attached = attached.saturating_add(mail_store::put_attachments(conn, message_id, rows).map_err(|e| e.to_string())?);
                }
                Ok((n, n.saturating_add(linked).saturating_add(attached)))
            })?;
            self.gmail_links.clear();
            self.attached.clear();
            self.done.archived += n;
            self.kept.clear();
        }
        // The links last: the message rows are written, the sources recorded.
        self.flush_links()?;
        if !self.jobs.is_empty() {
            let n = self.broker.shell_write(DOMAIN, self.corr, self.operation, |conn| {
                let n = jobs_store::put_job_mail(conn, &self.jobs).map_err(|e| e.to_string())?;
                Ok((n, n))
            })?;
            self.done.written += n;
            self.jobs.clear();
        }
        Ok(())
    }
}

fn refused_after(why: String, done: &Imported) -> String {
    format!(
        "a store refused a write after {} messages were kept and {} sources were recorded: {why}",
        done.archived, done.account.sources_recorded
    )
}

/// Reads `file`: every message up to `now`, however old, goes to the mail store, the employment mail of the last
/// [`DAYS`] days to the jobs store too; `progress` hears every [`EVERY`] messages. The source of EVERY message the file
/// holds, kept or not, is written under `sources` and listed in the mail store; the account of the file is stored and
/// is in the result.
///
/// # Errors
/// The file could not be opened or read to its end, or a store refused a write, or a total of the account passed 64
/// bits. What was read before the stop is written first (a refused write excepted), so a run again keeps nothing twice
/// and loses nothing read.
#[allow(clippy::too_many_arguments)] // one read of a file: its store, clock, scope, two folders and a listener
pub(crate) fn import(
    broker: &Broker,
    file: &Path,
    now: i64,
    corr: &str,
    include_spam_trash: bool,
    files: &Path,
    sources: &Path,
    mut progress: impl FnMut(&Imported),
) -> Result<Imported, String> {
    let source = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let opened = File::open(file).map_err(|e| format!("the file could not be opened ({e})"))?;
    let file_bytes = opened.metadata().map_err(|e| format!("the size of the file could not be read ({e})"))?.len();
    let taken = std::rc::Rc::new(Cell::new(0u64));
    let reader = BufReader::with_capacity(4 << 20, Counted { inner: opened, read: std::rc::Rc::clone(&taken) });
    let mut batches = Batches::new(broker, corr, OPERATION, now, files);
    batches.sources_root = sources.to_path_buf();
    batches.done.account.file_bytes = file_bytes;
    let mut refused: Option<String> = None;
    // The progress closure reads the counts the batch closure keeps.
    let seen = Cell::new(Imported::default());
    let read = mailbox::read_events(
        reader,
        mailbox::Window::until(now),
        include_spam_trash,
        |event| {
            let step = match event {
                mailbox::Event::Source(src) => batches.add_source(&src),
                mailbox::Event::Mail(mail) => batches.add(*mail, &source, None),
            };
            if let Err(why) = step {
                refused = Some(why);
                return ControlFlow::Break(());
            }
            seen.set(batches.done);
            ControlFlow::Continue(())
        },
        EVERY,
        |counts| progress(&Imported { counts: *counts, ..seen.get() }),
    );
    batches.done.account.read_bytes = taken.get();
    if let Some(why) = refused {
        // The sources already read are recorded before the error is returned, and so is what the account knows.
        batches.settle_after_stop();
        let _ = batches.store_run(&source, now);
        return Err(refused_after(why, &batches.done));
    }
    // What was read before a failed read is still written, and so is its account.
    if let Err(why) = batches.flush() {
        batches.settle_after_stop();
        let _ = batches.store_run(&source, now);
        return Err(refused_after(why, &batches.done));
    }
    batches.settle_after_stop();
    batches.store_run(&source, now).map_err(|why| refused_after(why, &batches.done))?;
    let mut done = batches.done;
    done.counts = read.map_err(|e| {
        format!(
            "the file could not be read to its end ({e}); {} messages kept and {} sources recorded from what was read",
            done.archived, done.account.sources_recorded
        )
    })?;
    Ok(done)
}

/// The source a message kept from Gmail's API carries.
const API_SOURCE: &str = "gmail-api";
const SYNC_OPERATION: &str = "mail_sync";
/// Messages read from Gmail between two progress notes.
const SYNC_EVERY: u64 = 100;
/// The most messages one sync asks Gmail for: above any mailbox a person keeps, so the search's end is what stops it.
const SYNC_CEILING: usize = usize::MAX;

/// One Gmail inventory item: a downloaded message or a provider ID matched to an existing local Message-ID.
pub(crate) enum ArchiveItem {
    Whole(google::GmailWhole),
    Existing { gmail_id: String, message_id: String },
}

/// A walk over Gmail's messages and local archive matches.
pub(crate) type Walk<'w> = &'w mut dyn FnMut(ArchiveItem) -> ControlFlow<()>;

/// Keeps every message `walk` hands over, as an import keeps a message of a file: Spam, Trash and Chat left out, each
/// message read by `mailbox`, the mail store and the employment mail written [`BATCH`] at a time. `progress` hears
/// every [`SYNC_EVERY`] messages. What was kept, and how many messages the search had beyond its ceiling.
///
/// # Errors
/// Gmail stopped answering, or a store refused a write. What was read before the stop is written first (a refused
/// write excepted): a sync again keeps nothing twice.
#[allow(clippy::too_many_arguments)] // one read of Gmail: its store, clock, account, scope, folder, walk and two listeners
pub(crate) fn sync(
    broker: &Broker,
    now: i64,
    corr: &str,
    account: Option<String>,
    include_spam_trash: bool,
    files: &Path,
    walk: impl FnOnce(Walk<'_>) -> Result<(usize, usize), String>,
    mut progress: impl FnMut(&Imported),
) -> Result<(Imported, usize), String> {
    let mut batches = Batches::new(broker, corr, SYNC_OPERATION, now, files);
    batches.gmail_account = account;
    let mut counts = mailbox::Counts::default();
    let mut refused: Option<String> = None;
    let walked = walk(&mut |item| {
        counts.read += 1;
        match item {
            ArchiveItem::Whole(whole) => {
                counts.bytes += whole.rfc822.len() as u64;
                let labels = mailbox::gmail_labels(&whole.labels);
                if gmail_excluded(&labels, include_spam_trash) {
                    counts.skipped += 1;
                } else {
                    match mailbox::one(&whole.rfc822, whole.received_ms / 1000, labels) {
                        None => counts.unreadable += 1,
                        Some(mail) => {
                            counts.kept += 1;
                            if let Err(why) = batches.add(mail, API_SOURCE, Some(whole.id)) {
                                refused = Some(why);
                                return ControlFlow::Break(());
                            }
                        }
                    }
                }
            }
            ArchiveItem::Existing { gmail_id, message_id } => {
                counts.kept += 1;
                if let Err(why) = batches.link_existing(gmail_id, message_id) {
                    refused = Some(why);
                    return ControlFlow::Break(());
                }
            }
        }
        if counts.read % SYNC_EVERY == 0 {
            progress(&Imported { counts, ..batches.done });
        }
        ControlFlow::Continue(())
    });
    if let Some(why) = refused {
        return Err(refused_after(why, &batches.done));
    }
    batches.flush().map_err(|why| refused_after(why, &batches.done))?;
    let done = Imported { counts, ..batches.done };
    let (_, left) = walked.map_err(|why| format!("Gmail stopped answering ({why}); {} messages kept from what was read", done.archived))?;
    Ok((done, left))
}

fn gmail_excluded(labels: &[String], include_spam_trash: bool) -> bool {
    labels.iter().any(|label| {
        label.eq_ignore_ascii_case("Chat")
            || (!include_spam_trash && mailbox::SKIPPED_LABELS.iter().any(|skip| label.eq_ignore_ascii_case(skip)))
    })
}

const ALL_GMAIL: &str = "in:anywhere -in:chats";

/// Gmail's search of a sync: Chat left out (the API leaves Spam and Trash out by itself) and, when the mail store
/// holds mail, from a day before its newest message, so what arrived while the last read ran is not missed.
fn sync_query(newest: Option<i64>) -> String {
    match newest {
        Some(at) => format!("in:anywhere -in:chats after:{}", at.saturating_sub(86_400)),
        None => ALL_GMAIL.to_owned(),
    }
}
/// Clears [`RUNNING`] when the import's thread ends, a panic included.
pub(crate) struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}
fn gib(bytes: u64) -> String {
    format!("{:.2} GiB", bytes as f64 / f64::from(1u32 << 30))
}

fn progress_line(d: &Imported) -> String {
    let mut line = format!(
        "{} messages read ({}); {} kept, {} of the last {DAYS} days about employment.",
        d.counts.read,
        gib(d.counts.bytes),
        d.counts.kept,
        d.job
    );
    if d.attachments > 0 {
        line.push_str(&format!(
            " {} messages carry attachments: {} attachments seen, {} new files written ({}).",
            d.with_attachments,
            d.attachments,
            d.files_written,
            gib(d.bytes_written)
        ));
    }
    line
}

/// The account of the file an import read, as the end of its reply: what the file holds by outcome, in messages and bytes of
/// source, what became of the sources, and whether the outcomes add up to what the reader handed over.
fn account_line(d: &Imported) -> String {
    let a = &d.account;
    let exact = |n: u64| format!("{n} bytes ({})", size_of(n));
    let tally = |t: Tally| format!("{} messages, {}", t.count, exact(t.bytes));
    let skipped: Vec<String> = mailbox::SKIPPED_LABELS.iter().zip(&a.skipped).map(|(label, t)| format!("{label} {}", tally(*t))).collect();
    let closes = match a.total() {
        Ok(t) if t.bytes == d.counts.bytes && t.count == d.counts.read => {
            "the outcomes add up to the messages and bytes the reader handed over".to_owned()
        }
        Ok(t) => format!(
            "the outcomes add up to {} messages and {} bytes but the reader handed over {} and {}: the account does not close",
            t.count, t.bytes, d.counts.read, d.counts.bytes
        ),
        Err(why) => format!("the account could not be added up ({why})"),
    };
    let size = if a.file_bytes == a.read_bytes {
        String::new()
    } else {
        format!(" The file is {} bytes, the reader consumed {}.", a.file_bytes, a.read_bytes)
    };
    format!(
        "Account of the file: {} read of its {}; {} messages, {} of source. Kept: {}. Skipped by label: {}. Outside the window: {}. Unreadable: {}. Sources: {} files written now ({} stored), {} repaired, {} already there and checked; {} sources recorded in the store, {} kept messages' sources not linked to a message row; {closes}.{size}",
        exact(a.read_bytes),
        exact(a.file_bytes),
        d.counts.read,
        exact(d.counts.bytes),
        tally(a.kept),
        skipped.join("; "),
        tally(a.outside),
        tally(a.unreadable),
        a.sources_new,
        exact(a.stored_bytes),
        a.sources_repaired,
        a.sources_present,
        a.sources_recorded,
        a.sources_unlinked
    )
}

pub(crate) fn day(at: i64) -> String {
    DateTime::<Utc>::from_timestamp(at, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// Waits briefly for first-start to manage the vault before a Gmail read needs its account identity.
fn gmail_account_after_startup(app: &AppHandle) -> Option<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Some(account) = crate::google_command::gmail_account(app) {
            return Some(account);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn start(app: &AppHandle, file: PathBuf, include_spam_trash: bool) -> String {
    if !file.is_file() {
        return format!("There is no file at {}.", file.display());
    }
    let Some(broker) = app.try_state::<Arc<Broker>>().map(|b| Arc::clone(&b)) else {
        return "This application's stores are not ready.".to_owned();
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return "An import is already running; /mail shows how far it is.".to_owned();
    }
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    let app = app.clone();
    let shown = file.display().to_string();
    let answer = format!("Reading {shown} ({}) on its own; Lumi says how far it is. /mail shows it too.", gib(size));
    let spawned = std::thread::Builder::new().name("mail-import".into()).spawn(move || {
        let _running = Running;
        let now = Utc::now();
        let corr = format!("mail-import-{}", now.timestamp());
        say(format!("Reading {shown}: started {}.", now.format("%H:%M:%S")));
        let notify = |text: String, done: bool| {
            say(text.clone());
            let _ = app.emit_to("lumi", "mail-import", json!({ "text": text, "done": done }));
        };
        let result = import(&broker, &file, now.timestamp(), &corr, include_spam_trash, &attachments_root(), &sources_root(), |d| notify(format!("Reading your mail: {}", progress_line(d)), false));
        let outcome = match &result {
            Ok(d) => format!("read: {} messages new or reclassified", d.archived),
            Err(why) => format!("stopped: {why}"),
        };
        // The run is recorded, so `/mail` and `/schedule` can say when mail was last read (BUGS `B-scheduler-cannot-say-last-sync`).
        crate::app_state::note_ran(&app, "gmail", "import", &crate::history::stamp(now), &outcome);
        let took = (Utc::now() - now).num_seconds();
        match result {
            Ok(d) => notify(
                format!(
                    "Mail read in {} min: {} Kept in {}: {} messages new or reclassified; about employment: {} new or reclassified ({} as they were). Excluded by the import scope: {}; unreadable: {}. /mail jobs lists them; /mail search <words> searches all. {}",
                    took / 60,
                    progress_line(&d),
                    crate::stores::mail_file().display(),
                    d.archived,
                    d.written,
                    d.job - d.written,
                    d.counts.skipped,
                    d.counts.unreadable,
                    account_line(&d)
                ),
                true,
            ),
            Err(why) => notify(format!("The mail import stopped: {why}. What was kept stays; /mail import runs it again."), true),
        }
        // What was kept is given its meaning next, whatever stopped the read.
        crate::meaning::start(&app, true);
    });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        return "The import could not be started.".to_owned();
    }
    answer
}

/// `/mail sync [all | Gmail query]`: reads from the newest local mail by default,
/// or walks the whole mailbox or the requested Gmail query.
fn start_sync(app: &AppHandle, scope: &str) -> String {
    let Some(broker) = app.try_state::<Arc<Broker>>().map(|b| Arc::clone(&b)) else {
        return "This application's stores are not ready.".to_owned();
    };
    let newest = if !scope.is_empty() {
        None
    } else {
        match broker.shell_read(MAIL, |conn| mail_store::counts(conn).map_err(|e| e.to_string())) {
            Ok((_, span)) => span.map(|(_, newest)| newest),
            Err(why) => return format!("The mail in {} could not be read ({why}).", crate::stores::mail_file().display()),
        }
    };
    let resume = scope.eq_ignore_ascii_case("resume") || scope.eq_ignore_ascii_case("continuar");
    let all = scope.eq_ignore_ascii_case("all") || scope.eq_ignore_ascii_case("todo");
    let query = if all || resume {
        ALL_GMAIL.to_owned()
    } else if scope.is_empty() {
        sync_query(newest)
    } else {
        format!("{ALL_GMAIL} {scope}")
    };
    let include_spam_trash = true;
    if RUNNING.swap(true, Ordering::SeqCst) {
        return "A mail read is already running; /mail shows how far it is.".to_owned();
    }
    let answer = if resume {
        "Resuming the saved Gmail inventory; /mail shows progress.".to_owned()
    } else {
        format!("Reading Gmail through the API ({query}); /mail shows progress.")
    };
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("mail-sync".into()).spawn(move || {
        let _running = Running;
        let now = Utc::now();
        let corr = format!("mail-sync-{}", now.timestamp());
        say(format!("Reading Gmail ({query}): started at {}.", now.to_rfc3339()));
        let notify = |text: String, done: bool| {
            say(text.clone());
            let _ = app.emit_to("lumi", "mail-import", json!({ "text": text, "done": done }));
        };
        // A sync that stops before it reads is a run too: without its record `/mail` would show an older sync as the last one
        // (Codex review, 2026-12-22).
        let stopped = |text: String| {
            crate::app_state::note_ran(&app, "gmail", "sync", &crate::history::stamp(now), &format!("stopped: {text}"));
            notify(text, true);
        };
        let account = match crate::google_command::gmail_account(&app) {
            Some(account) => Some(account),
            None => {
                notify("Waiting for the Gmail account to finish loading.".to_owned(), false);
                match gmail_account_after_startup(&app) {
                    Some(account) => Some(account),
                    None => {
                        stopped("Gmail account identity is still unavailable after startup; no mail was read. Retry /mail sync after the account is ready.".to_owned());
                        return;
                    }
                }
            }
        };
        let known = match linked_gmail(&broker, account.as_deref()) {
            Ok(ids) => ids,
            Err(why) => {
                stopped(format!("Local Gmail links could not be read: {why}"));
                return;
            }
        };
        let local_message_ids = match local_message_ids(&broker) {
            Ok(ids) => ids,
            Err(why) => {
                stopped(format!("Local archive IDs could not be read: {why}"));
                return;
            }
        };
        let saved_ids = if resume {
            let Some(owner) = account.as_deref() else {
                stopped("Casement has no Gmail account identity for resuming the inventory.".to_owned());
                return;
            };
            match broker.shell_read(MAIL, |conn| mail_store::gmail_resume_ids(conn, owner).map_err(|e| e.to_string())) {
                Ok(Some(ids)) => {
                    notify(format!("Reusing {} saved Gmail IDs; already linked messages will be skipped.", ids.len()), false);
                    Some((owner.to_owned(), ids))
                }
                Ok(None) => {
                    stopped("No uncapped inventory for this account. Use /mail sync all to list Gmail.".to_owned());
                    return;
                }
                Err(why) => {
                    stopped(format!("The saved inventory could not be read: {why}"));
                    return;
                }
            }
        } else {
            None
        };
        let result = sync(
            &broker,
            now.timestamp(),
            &corr,
            account,
            include_spam_trash,
            &attachments_root(),
            |each| crate::google_command::live_gmail_archive(
                &app, &query, SYNC_CEILING, saved_ids, &known, Some(&local_message_ids),
                &mut |listed, _| notify(format!("Listing Gmail: {listed} provider IDs so far."), false),
                &mut |scan| {
                    notify(format!("Gmail listed {} IDs; reading messages not linked in the archive.", scan.ids.len()), false);
                    if all { remember_gmail(&broker, &corr, scan)?; }
                    Ok(())
                },
                each,
            ).map(|(_, _, listed, linked, left)| (listed - linked, left)),
            |d| notify(format!("Reading Gmail: {}", progress_line(d)), false),
        );
        let outcome = match &result {
            Ok((d, left)) => format!("read: {} messages new or reclassified, {left} left beyond the scan", d.archived),
            Err(why) => format!("stopped: {why}"),
        };
        crate::app_state::note_ran(&app, "gmail", "sync", &crate::history::stamp(now), &outcome);
        let took = (Utc::now() - now).num_seconds();
        match result {
            Ok((d, left)) => {
                let beyond = if left > 0 { format!(" {left} results were beyond the scan limit or unavailable. Rerun the same scope to revisit them.") } else { String::new() };
                notify(
                    format!(
                        "Gmail read in {} min: {} Kept in {}: {} messages new or reclassified; about employment: {} new or reclassified. Excluded by the scan scope: {}; unreadable: {}.{beyond}",
                        took / 60,
                        progress_line(&d),
                        crate::stores::mail_file().display(),
                        d.archived,
                        d.written,
                        d.counts.skipped,
                        d.counts.unreadable
                    ),
                    true,
                );
            }
            Err(why) => notify(format!("The Gmail read stopped: {why}. Previously written mail remains. Resume the saved inventory with /mail sync resume, or rerun the original query."), true),
        }
        crate::meaning::start(&app, true);
    });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        return "The Gmail read could not be started.".to_owned();
    }
    answer
}

/// The command of the unattended read of Gmail, in `schedule` and in `application_run`.
pub(crate) const NEW_MAIL: &str = "new-mail";
/// How many new messages one note names; the rest are counted.
const NAMED: usize = 10;
/// The first words of the result of an unattended read that stopped, then the second its search began from.
pub(crate) const STOPPED_SINCE: &str = "stopped, since ";

/// One message the unattended read found: when it arrived, from whom, and its subject.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Arrived {
    at: i64,
    from: String,
    subject: String,
}

/// `mail` as a new message to tell of; `None` for one the person sent or is writing, or that sits in Spam, Trash or Chat.
fn arrived(mail: &mailbox::Mail) -> Option<Arrived> {
    let own = |label: &String| label.eq_ignore_ascii_case("Sent") || label.eq_ignore_ascii_case("Drafts");
    if gmail_excluded(&mail.labels, false) || mail.labels.iter().any(own) {
        return None;
    }
    let from = if mail.from_name.trim().is_empty() { &mail.from_address } else { &mail.from_name };
    Some(Arrived { at: mail.at, from: plain(from, 60), subject: plain(&mail.subject, 120) })
}

/// `text`, which a stranger wrote, as words on one line of at most `most` characters: no line break and none of the signs
/// that would make a link, a picture, an emphasis or a tag of it in the panel.
fn plain(text: &str, most: usize) -> String {
    let words: String = text.chars().map(|c| if c.is_control() || "[]<>`*_|\\".contains(c) { ' ' } else { c }).collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return "-".to_owned();
    }
    if words.chars().count() <= most {
        return words;
    }
    format!("{}...", words.chars().take(most).collect::<String>())
}

/// The result of a read: `first`, then one line per message of `found`, newest first, times in `offset`. The panel makes its note
/// of it (`src/jobs.ts`); the log and `/schedule` show the first line only, which holds nothing of a message.
fn new_mail_text(first: String, found: &mut [Arrived], offset: chrono::FixedOffset) -> String {
    found.sort_by_key(|m| std::cmp::Reverse(m.at));
    let mut out = first;
    for m in found.iter().take(NAMED) {
        let at = DateTime::<Utc>::from_timestamp(m.at, 0).map(|t| t.with_timezone(&offset).format("%d/%m %H:%M").to_string());
        out.push_str(&format!("\n- {} - {} ({})", m.from, m.subject, at.unwrap_or_default()));
    }
    if found.len() > NAMED {
        out.push_str(&format!("\n- +{}", found.len() - NAMED));
    }
    out
}

/// From which second the next unattended read searches, given the latest one (ended at, result) and the newest kept message: a
/// read that ended is followed from its end, and one that stopped is made again from where it began, so nothing between is lost.
fn since(last: Option<(&str, &str)>, newest: Option<i64>) -> Option<i64> {
    let Some((ended_at, result)) = last else { return newest };
    match result.strip_prefix(STOPPED_SINCE) {
        Some(rest) => rest.split(':').next().and_then(|n| n.trim().parse().ok()).or(newest),
        None => DateTime::parse_from_rfc3339(ended_at).ok().map(|t| t.timestamp()).or(newest),
    }
}

/// The scheduled read of Gmail (`schedule.rs`, `@gmail new-mail`; BUGS `B-no-stimuli-from-incoming-messages`): keeps what arrived
/// since the last one and, when something did, tells the panel who wrote and about what. A read that found nothing is recorded
/// and not told; one that stopped is told once, not at every attempt. It only reads Gmail. The log holds counts, never a message.
pub(crate) fn new_mail_job(app: &AppHandle) {
    let log = |text: &str| crate::schedule::log(app, &format!("gmail new-mail: {text}"));
    let Some(broker) = app.try_state::<Arc<Broker>>().map(|b| Arc::clone(&b)) else { return log("not run, the stores are not ready") };
    let Some(account) = crate::google_command::gmail_account(app) else { return log("not run, no Gmail account is connected") };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return log("not run, another read of the mail is going");
    }
    let _running = Running;
    let started = crate::app_state::stamp_now();
    let last = crate::app_state::last_run(&broker, "gmail", NEW_MAIL).unwrap_or_default();
    let last = last.as_ref().map(|(at, result)| (at.as_str(), result.as_str()));
    let failed_before = last.is_some_and(|(_, result)| result.starts_with(STOPPED_SINCE));
    let newest = broker.shell_read(MAIL, |conn| mail_store::counts(conn).map_err(|e| e.to_string()));
    let Some(from) = since(last, newest.ok().and_then(|(_, span)| span).map(|(_, newest)| newest)) else {
        return log("not run, no mail is kept yet; /mail sync reads the mailbox the first time");
    };
    let mut found = Vec::new();
    let read = read_new(app, &broker, account, &sync_query(Some(from)), &mut found);
    // A read that stopped has written what it read before: those messages are named now, because the next read finds them kept.
    let (first, tell) = match read {
        Ok(()) => (format!("{} new", found.len()), !found.is_empty()),
        Err(why) => (format!("{STOPPED_SINCE}{from}: {}", why.replace('\n', " ")), !failed_before || !found.is_empty()),
    };
    let result = new_mail_text(first, &mut found, *chrono::Local::now().offset());
    log(result.lines().next().unwrap_or_default());
    if tell {
        crate::app_state::note_ran_unattended(app, "gmail", NEW_MAIL, &started, &result);
    } else {
        crate::app_state::note_ran_quietly(app, "gmail", NEW_MAIL, &started, &result);
    }
    if !found.is_empty() {
        crate::meaning::start(app, true);
    }
}

/// Keeps the messages of `query` the archive lacks, as `/mail sync` does, and puts the ones to tell of in `found`.
fn read_new(app: &AppHandle, broker: &Broker, account: String, query: &str, found: &mut Vec<Arrived>) -> Result<(), String> {
    let known = linked_gmail(broker, Some(&account))?;
    let local = local_message_ids(broker)?;
    let now = Utc::now().timestamp();
    // Archived in the middle (`team.rs`): the read ends before the next message, and as one that stopped, so that the next one
    // starts where this one did and skips nothing.
    let halted = std::cell::Cell::new(false);
    let walk = |each: Walk<'_>| {
        let mut heard = |item: ArchiveItem| {
            if crate::team::halted(app, "gmail") {
                halted.set(true);
                return ControlFlow::Break(());
            }
            if let ArchiveItem::Whole(whole) = &item {
                let labels = mailbox::gmail_labels(&whole.labels);
                found.extend(mailbox::one(&whole.rfc822, whole.received_ms / 1000, labels).as_ref().and_then(arrived));
            }
            each(item)
        };
        crate::google_command::live_gmail_archive(
            app,
            query,
            SYNC_CEILING,
            None,
            &known,
            Some(&local),
            &mut |_, _| {},
            &mut |_| Ok(()),
            &mut heard,
        )
        .map(|(_, _, listed, linked, left)| (listed.saturating_sub(linked), left))
    };
    sync(broker, now, &format!("mail-new-{now}"), Some(account), true, &attachments_root(), walk, |_| {})?;
    if halted.get() {
        return Err(crate::team::HALTED.to_owned());
    }
    Ok(())
}

fn counts(broker: &Broker) -> String {
    let read = broker.shell_read(DOMAIN, |conn| jobs_store::job_mail_counts(conn).map_err(|e| e.to_string()));
    let mut out = match read {
        Err(why) => format!("The kept mail could not be read ({why})."),
        Ok((counts, _)) if counts.is_empty() => "No mail is kept yet. /mail import <file of a Takeout export (.mbox)> reads it.".to_owned(),
        Ok((counts, span)) => {
            let total: u64 = counts.iter().map(|(_, n)| n).sum();
            let mut out = format!("{total} messages about employment are kept");
            if let Some((from, to)) = span {
                out.push_str(&format!(", {} to {}", day(from), day(to)));
            }
            out.push(':');
            for (class, n) in counts {
                out.push_str(&format!("\n  {class}: {n}"));
            }
            out
        }
    };
    if let Some(last) = LAST.lock().unwrap_or_else(PoisonError::into_inner).clone() {
        let state = if RUNNING.load(Ordering::SeqCst) { "Running" } else { "Last import" };
        out.push_str(&format!("\n{state}: {last}"));
    }
    out
}

/// The kept messages holding every word, and, given the words' vector (`meaning`), the ones nearest in meaning, the two
/// lists fused, best first; with how they were searched. `/mail search` and Lumi's `mail_search` both read through it.
///
/// # Errors
/// The mail store could not be read.
pub(crate) fn find(broker: &Broker, words: &str, limit: u32, meaning: Option<Vec<f32>>) -> Result<(Vec<mail_store::Hit>, String), String> {
    let by_words = broker.shell_read(MAIL, |conn| mail_store::search(conn, words, limit).map_err(|e| e.to_string()))?;
    let indexing = crate::meaning::indexing();
    let (by_meaning, how) = match meaning {
        None => (
            Vec::new(),
            match indexing {
                Some((done, total)) => format!("by words only: the mail is still being indexed by meaning ({done} of {total})"),
                None => "by words only (the index of meaning is not ready; /mail meaning builds it)".to_owned(),
            },
        ),
        Some(vector) => match broker
            .shell_read(MAIL, |conn| mail_store::nearest(conn, crate::meaning::MODEL, &vector, limit as usize).map_err(|e| e.to_string()))
        {
            Ok(near) => (
                near.into_iter().map(|(h, _)| h).collect(),
                match indexing {
                    Some((done, total)) => format!("by words and by meaning, the indexing not finished ({done} of {total})"),
                    None => "by words and by meaning".to_owned(),
                },
            ),
            Err(_) => (Vec::new(), "by words only (the vectors could not be read)".to_owned()),
        },
    };
    Ok((mail_store::fused(by_words, by_meaning, limit as usize), how))
}

/// `/mail search <words>`: what [`find`] finds, as lines.
fn search(broker: &Broker, words: &str, limit: u32, meaning: Option<Vec<f32>>) -> String {
    if words.trim().is_empty() {
        return "Use /mail search <words>: the subject, the sender and the text are searched, by words and by meaning. With --from, --since or --until, the mail of a sender or of some days.".to_owned();
    }
    let (hits, how) = match find(broker, words, limit, meaning) {
        Ok(found) => found,
        Err(why) => return format!("The mail could not be searched ({why})."),
    };
    if hits.is_empty() {
        return format!("No kept message matches \"{}\" ({how}).", words.trim());
    }
    let lines: Vec<String> = hits
        .iter()
        .map(|h| {
            let who = if h.from_name.is_empty() { h.from_address.clone() } else { format!("{} <{}>", h.from_name, h.from_address) };
            format!("{} · {} · {}\n   {}", day(h.received_at), who, h.subject, h.snippet)
        })
        .collect();
    format!("{} messages, searched {how}:\n{}", hits.len(), lines.join("\n"))
}

fn remember_gmail(broker: &Broker, corr: &str, scan: crate::google_command::GmailListing<'_>) -> Result<(), String> {
    let checked_at = Utc::now().to_rfc3339();
    let total = i64::try_from(scan.profile_total).map_err(|e| e.to_string())?;
    let unlisted = i64::try_from(scan.unlisted).map_err(|e| e.to_string())?;
    broker.shell_write(MAIL, corr, "mail_inventory", |conn| {
        mail_store::put_gmail_inventory(conn, scan.account, &checked_at, total, unlisted, scan.ids).map_err(|e| e.to_string())?;
        Ok(((), scan.ids.len() as u64))
    })
}

fn cached_gmail(app: &AppHandle, broker: &Broker) -> String {
    let Some(account) = crate::google_command::gmail_account(app) else {
        return "The Gmail account is not identified in Casement.".to_owned();
    };
    match broker.shell_read(MAIL, |conn| mail_store::gmail_inventory(conn, &account).map_err(|e| e.to_string())) {
        Ok(Some(s)) => {
            let coverage = if s.unlisted_estimate == 0 { "" } else { " Listing was capped." };
            format!(
                "Gmail inventory at {}: {} IDs in the full email scope (profile total {}).{} {} linked to the local archive; {} not linked yet, including any older archived mail awaiting reconciliation.",
                s.checked_at, s.online, s.profile_total, coverage, s.linked, s.online - s.linked,
            )
        }
        Ok(None) => "No full Gmail inventory has been recorded for this account yet.".to_owned(),
        Err(why) => format!("The saved Gmail inventory could not be read: {why}"),
    }
}

fn linked_gmail(broker: &Broker, account: Option<&str>) -> Result<std::collections::HashSet<String>, String> {
    broker.shell_read(MAIL, |conn| {
        let mut stmt = conn
            .prepare("SELECT g.gmail_id FROM gmail_archive_message g JOIN message m ON m.row = g.archive_row WHERE g.account = ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([account], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    })
}

fn local_message_ids(broker: &Broker) -> Result<std::collections::HashSet<String>, String> {
    broker.shell_read(MAIL, |conn| {
        let mut stmt = conn.prepare("SELECT message_id FROM message").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<std::collections::HashSet<_>, _>>().map_err(|e| e.to_string())
    })
}

/// Compares the same parsed archive keys that sync writes, without changing either mailbox.
fn gmail_status(app: &AppHandle, broker: &Broker, query: &str) -> String {
    let account = crate::google_command::gmail_account(app);
    let local = match local_message_ids(broker) {
        Ok(local) => local,
        Err(why) => return format!("Local archive could not be read: {why}"),
    };
    let (mut online, mut present, mut missing, mut unreadable, mut excluded) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut matched = 0u64;
    let linked = match linked_gmail(broker, account.as_deref()) {
        Ok(ids) => ids,
        Err(why) => return format!("Local Gmail links could not be read: {why}"),
    };
    let checked_from = Utc::now();
    let mut pending = Vec::new();
    let result = crate::google_command::live_gmail_archive(
        app,
        query,
        SYNC_CEILING,
        None,
        &linked,
        // Metadata first, as sync reads: a message whose Message-ID the archive holds is counted without downloading it.
        // Without this the comparison downloaded every unlinked message whole (B-mail-status-holds-the-channel-for-over-forty-minutes).
        Some(&local),
        &mut |listed, _| {
            say(format!("Listing Gmail: {listed} provider IDs so far."));
        },
        &mut |scan| {
            say(format!("Gmail listed {} IDs; comparing with the local archive.", scan.ids.len()));
            if query == ALL_GMAIL {
                let corr = format!("mail-status-{}", checked_from.timestamp_micros());
                remember_gmail(broker, &corr, scan)?;
            }
            Ok(())
        },
        &mut |item| {
            online += 1;
            match item {
                ArchiveItem::Existing { .. } => {
                    present += 1;
                    matched += 1;
                }
                ArchiveItem::Whole(whole) => {
                    let labels = mailbox::gmail_labels(&whole.labels);
                    if gmail_excluded(&labels, true) {
                        excluded += 1;
                    } else if let Some(mail) = mailbox::one(&whole.rfc822, whole.received_ms / 1000, labels) {
                        if local.contains(&mail.id) {
                            present += 1;
                        } else {
                            missing += 1;
                            pending.push(json!({
                                "gmail_id": whole.id,
                                "received_at": DateTime::from_timestamp(mail.at, 0).map(|date| date.to_rfc3339()),
                                "sender": mail.from_address,
                                "subject": mail.subject,
                            }));
                        }
                    } else {
                        unreadable += 1;
                    }
                }
            }
            if online % SYNC_EVERY == 0 {
                say(format!("Comparing Gmail with the archive: {online} messages examined, {missing} missing so far."));
            }
            ControlFlow::Continue(())
        },
    );
    let (profile_total, provider_matches, complete_walk, coverage) = match result {
        Ok((_, total, listed, links, remaining)) => {
            let coverage = if remaining == 0 {
                format!(
                    "Gmail walk ended. {listed} messages matched the query; the Gmail profile reports {total} messages across the mailbox."
                )
            } else {
                format!("Partial: {listed} IDs listed, with at least one result beyond the limit or unavailable during the read.")
            };
            // `links` holds the ids already linked and the ones the metadata matched; the walk above counted the second kind
            // as they arrived, so only the first kind is added below (Codex review, 2026-12-22).
            (Some(total), (links as u64).saturating_sub(matched), remaining == 0, coverage)
        }
        Err(why) => (None, 0, false, format!("Partial: Gmail inventory or read stopped ({why}).")),
    };
    present += provider_matches;
    online += provider_matches;
    let mut out = format!(
        "Local archive: {} messages. Gmail query: {query}. {coverage}\nOnline messages read: {online}; represented in archive: {present}; missing archive key: {missing}; unreadable: {unreadable}; excluded: {excluded}.",
        local.len()
    );
    let report = json!({
        "query": query,
        "started_at": checked_from.to_rfc3339(),
        "finished_at": Utc::now().to_rfc3339(),
        "complete_walk": complete_walk,
        "coverage": coverage,
        "account": account,
        "match_method": "Gmail ID scoped to account, then Casement archive key",
        "gmail_profile_total": profile_total,
        "provider_id_matches": provider_matches,
        "local_count_at_start": local.len(),
        "online_read": online,
        "present": present,
        "missing": missing,
        "unreadable": unreadable,
        "excluded": excluded,
        "pending": pending,
    });
    let dir = crate::stores::mail_file().parent().expect("mail store has a parent").join("mail-status");
    let stem = checked_from.format("%Y%m%dT%H%M%S%.6fZ").to_string();
    let path = dir.join(format!("{stem}.json"));
    let part = dir.join(format!("{stem}.part"));
    let save = || -> Result<(), Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&dir)?;
        let mut file = std::io::BufWriter::new(File::create_new(&part)?);
        serde_json::to_writer_pretty(&mut file, &report)?;
        std::io::Write::flush(&mut file)?;
        drop(file);
        std::fs::rename(&part, &path)?;
        Ok(())
    };
    match save() {
        Ok(()) => out.push_str(&format!("\nFull status and missing list: {}", path.display())),
        Err(why) => out.push_str(&format!("\nThe status file could not be saved: {why}")),
    }
    out
}

/// The mail store's total, for `/mail`.
fn archive(broker: &Broker) -> String {
    match broker.shell_read(MAIL, |conn| mail_store::counts(conn).map_err(|e| e.to_string())) {
        Err(why) => format!("The mail in {} could not be read ({why}).", crate::stores::mail_file().display()),
        Ok((0, _)) => format!("No mail is kept in {} yet.", crate::stores::mail_file().display()),
        Ok((n, span)) => {
            let span = span.map(|(a, b)| format!(", {} to {}", day(a), day(b))).unwrap_or_default();
            let meaning = match crate::meaning::pending(broker) {
                Ok(0) => " Every one has its vector of meaning.".to_owned(),
                Ok(p) => match crate::meaning::indexing() {
                    Some((done, total)) => {
                        format!(" Indexing by meaning in the background: {done} of {total}; {p} still without a vector.")
                    }
                    None => format!(" {p} have no vector of meaning yet (/mail meaning computes them)."),
                },
                Err(_) => String::new(),
            };
            format!("{n} messages are kept in {}{span}; /mail search <words> searches them.{meaning}", crate::stores::mail_file().display())
        }
    }
}

/// When Gmail was last read into the archive, by sync and by import, with what each run answered, and whether a mail operation
/// runs now. Runs before these were recorded (2026-12-22) are not known, and the sentence says so.
fn last_read(broker: &Broker, offset: chrono::FixedOffset) -> String {
    let one = |command: &str, name: &str| match crate::app_state::last_run(broker, "gmail", command) {
        Ok(Some((at, result))) => format!("Last Gmail {name} ended {} ({result}).", crate::app_state::shown(&at, offset)),
        Ok(None) => format!("No Gmail {name} is recorded (runs are recorded from 2026-12-22)."),
        Err(why) => format!("The last Gmail {name} could not be read ({why})."),
    };
    let running = if RUNNING.load(Ordering::SeqCst) { " A mail operation is running now." } else { "" };
    format!("{} {}{running}", one("sync", "sync"), one("import", "import"))
}

/// The size as a person reads it.
fn size_of(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => gib(b),
        b if b >= 1 << 20 => format!("{:.1} MiB", b as f64 / f64::from(1u32 << 20)),
        b if b >= 1 << 10 => format!("{:.1} KiB", b as f64 / 1024.0),
        b => format!("{b} bytes"),
    }
}

/// `/mail attachments [message id or row]`: with no word, the totals of the attachments kept; with one, the attachments of
/// that message, each with the full path of its file under `root`.
fn attachments(broker: &Broker, root: &Path, key: &str) -> String {
    if key.is_empty() {
        return match broker.shell_read(MAIL, |conn| {
            let totals = mail_store::attachment_totals(conn).map_err(|e| e.to_string())?;
            let latest = mail_store::attachments_latest(conn, 5).map_err(|e| e.to_string())?;
            Ok((totals, latest))
        }) {
            Err(why) => format!("The attachments could not be read ({why})."),
            Ok((t, _)) if t.rows == 0 => {
                "No attachment is kept yet; /mail import <file.mbox> keeps the attachments of every message it reads.".to_owned()
            }
            Ok((t, latest)) => {
                let recent = if latest.is_empty() {
                    String::new()
                } else {
                    let items: Vec<String> = latest
                        .iter()
                        .map(|m| {
                            format!(
                                "row {} ({}, {} {}, {})",
                                m.row,
                                m.date,
                                m.files,
                                if m.files == 1 { "file" } else { "files" },
                                size_of(m.bytes)
                            )
                        })
                        .collect();
                    format!(" Latest with files: {}.", items.join("; "))
                };
                format!(
                    "{} messages carry attachments: {} attachments, {} distinct contents taking {} in {} ({} if every copy were kept apart).{recent} /mail attachments <message id or row> lists one message's files.",
                    t.messages,
                    t.rows,
                    t.distinct,
                    gib(t.bytes),
                    root.display(),
                    gib(t.bytes_unshared)
                )
            }
        };
    }
    match broker.shell_read(MAIL, |conn| mail_store::attachments_of(conn, key).map_err(|e| e.to_string())) {
        Err(why) => format!("The attachments could not be read ({why})."),
        Ok(None) => format!("No kept message has the id or row `{key}`."),
        Ok(Some((id, list))) if list.is_empty() => format!("The message {id} has no attachment."),
        Ok(Some((id, list))) => {
            let lines: Vec<String> = list
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let name = if a.name.is_empty() { "(unnamed)" } else { a.name.as_str() };
                    let inline = if a.inline { ", inline" } else { "" };
                    format!("{}. {name} · {} · {}{inline}\n   {}", i + 1, a.mime, size_of(a.size), attachment_path(root, &a.hash).display())
                })
                .collect();
            format!("{} attachments of {id}:\n{}", list.len(), lines.join("\n"))
        }
    }
}

/// `/mail source [message id, row or hash start]`: with no word, the totals of the message sources kept; with one, the path
/// of the file that holds that message's source (gzip: it decompresses to the message as the mbox reader gave it), its
/// original and stored sizes, and whether the file exists under `root`.
fn source(broker: &Broker, root: &Path, key: &str) -> String {
    if key.is_empty() {
        return match broker.shell_read(MAIL, |conn| mail_store::source_totals(conn).map_err(|e| e.to_string())) {
            Err(why) => format!("The message sources could not be read ({why})."),
            Ok(t) if t.sources == 0 => {
                "No message source is kept yet; /mail import <file.mbox> keeps the source of every message the file holds.".to_owned()
            }
            Ok(t) => {
                let exact = |n: u64| format!("{n} bytes ({})", size_of(n));
                let by: Vec<String> = t
                    .by_outcome
                    .iter()
                    .map(|o| {
                        let what = if o.label.is_empty() { o.outcome.clone() } else { format!("{} {}", o.outcome, o.label) };
                        format!("{what} {} ({})", o.count, exact(o.bytes))
                    })
                    .collect();
                format!(
                    "{} sources are kept in {}: {} of source, {} stored compressed. By outcome: {}. {} kept messages are linked to their source. /mail source <message id, row or hash start> gives one's file.",
                    t.sources,
                    root.display(),
                    exact(t.bytes),
                    exact(t.stored_bytes),
                    by.join("; "),
                    t.linked
                )
            }
        };
    }
    match broker.shell_read(MAIL, |conn| mail_store::source_of(conn, key).map_err(|e| e.to_string())) {
        Err(why) => format!("The message source could not be read ({why})."),
        Ok(found) if found.is_empty() => format!("No kept source has the message id, row or hash start `{key}`."),
        Ok(found) if found.len() > 1 => {
            let lines: Vec<String> = found
                .iter()
                .map(|s| format!("{} ({}, {} bytes): {}", s.hash, s.outcome, s.bytes, source_path(root, &s.hash).display()))
                .collect();
            format!("`{key}` names {} sources; /mail source <hash start> gives one:\n{}", found.len(), lines.join("\n"))
        }
        Ok(found) => {
            let s = &found[0];
            let path = source_path(root, &s.hash);
            let file = match std::fs::metadata(&path) {
                Ok(m) if m.is_file() && m.len() == s.stored_bytes => "The file exists.".to_owned(),
                Ok(m) if m.is_file() => format!("The file exists but takes {} bytes, not the {} recorded.", m.len(), s.stored_bytes),
                _ => "The file does not exist; /mail import of the same export file writes it again.".to_owned(),
            };
            let what = match &s.label {
                Some(label) => format!("{} {label}", s.outcome),
                None => s.outcome.clone(),
            };
            let of = match (&s.message_id, s.row) {
                (Some(id), Some(row)) => format!("{id} (row {row})"),
                (Some(id), None) => id.clone(),
                (None, _) => format!("the message with hash {}", s.hash),
            };
            format!("The source of {of} ({what}): {}\n{} bytes original, {} bytes stored. {file}", path.display(), s.bytes, s.stored_bytes)
        }
    }
}

/// The answer of `/mail source verify` while a mail operation runs.
/// What `/mail status` answers at once: the comparison runs as a job. Nothing is read for this answer: the archive count and the saved
/// inventory took 34 to 100 s on the operator's 153481 messages (run 2026-12-22), which is the wait this answer exists to end.
const STATUS_STARTED: &str = "Comparing Gmail with the local archive: started; it walks Gmail's ids and takes minutes. The result arrives here as a note. Meanwhile /mail shows how far it is and /mail status cached says the saved Gmail inventory.";

const VERIFY_BUSY: &str = "An import is running; /mail source verify waits until it ends, so that it checks a store that is not changing.";
/// Sources read from the store per page by `/mail source verify`.
const VERIFY_PAGE: u32 = 500;
/// Hash prefixes `/mail source verify` names per kind.
const VERIFY_LISTED: usize = 10;

#[derive(Debug, Default)]
struct Verified {
    right: u64,
    missing: u64,
    wrong: u64,
    first_missing: Vec<String>,
    first_wrong: Vec<String>,
    /// Files `<64 hex>.eml.gz` on disk that no row names.
    orphans: u64,
    first_orphans: Vec<String>,
    /// Leftover `.part` files of writes that did not finish.
    parts: u64,
    /// Hash folders or folder entries the walk could not read: what they hold was not counted.
    unread: u64,
}

/// Whether `name` is `<64 lower-case hex>.eml.gz`; the hash if so.
fn source_file_hash(name: &str) -> Option<&str> {
    let hash = name.strip_suffix(".eml.gz")?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then_some(hash)
}

/// The 256 hash folders under `root`, one at a time: the files in a folder that no recorded source names are orphans (written,
/// never recorded), and `.part` files are writes that did not finish. Only that folder's hashes are held in memory.
fn verify_folders(broker: &Broker, root: &Path, out: &mut Verified) -> Result<(), String> {
    for n in 0..=255u8 {
        let prefix = format!("{n:02x}");
        let folder = root.join(&prefix);
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            // A folder that does not exist holds nothing; any other failure is a folder that was not looked at.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                out.unread = checked(out.unread, 1)?;
                continue;
            }
        };
        let named: std::collections::HashSet<String> =
            broker.shell_read(MAIL, |conn| mail_store::hashes_with_prefix(conn, &prefix).map_err(|e| e.to_string()))?.into_iter().collect();
        for entry in entries {
            let Ok(entry) = entry else {
                out.unread = checked(out.unread, 1)?;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".part") {
                out.parts = checked(out.parts, 1)?;
            } else if let Some(hash) = source_file_hash(&name) {
                if !named.contains(hash) {
                    out.orphans = checked(out.orphans, 1)?;
                    if out.first_orphans.len() < VERIFY_LISTED {
                        out.first_orphans.push(hash.chars().take(12).collect());
                    }
                }
            }
        }
    }
    Ok(())
}

/// Walks every recorded source in pages of [`VERIFY_PAGE`], in hash order, into `out`.
fn verify_walk(broker: &Broker, root: &Path, out: &mut Verified) -> Result<(), String> {
    let mut after = String::new();
    loop {
        let page = broker.shell_read(MAIL, |conn| mail_store::sources_after(conn, &after, VERIFY_PAGE).map_err(|e| e.to_string()))?;
        let Some(last) = page.last() else { return Ok(()) };
        after = last.hash.clone();
        for s in &page {
            let path = source_path(root, &s.hash);
            let prefix: String = s.hash.chars().take(12).collect();
            if std::fs::metadata(&path).is_err() {
                out.missing = checked(out.missing, 1)?;
                if out.first_missing.len() < VERIFY_LISTED {
                    out.first_missing.push(prefix);
                }
            } else if file_matches(&path, &s.hash, s.bytes) {
                out.right = checked(out.right, 1)?;
            } else {
                out.wrong = checked(out.wrong, 1)?;
                if out.first_wrong.len() < VERIFY_LISTED {
                    out.first_wrong.push(prefix);
                }
            }
        }
    }
}

/// `/mail source verify`: reads every recorded source's file under `root`, decompresses it, hashes it and compares the hash
/// with the recorded one. Read-only: it changes no file and no row. How many are right, how many files are missing, how many
/// do not match (the first [`VERIFY_LISTED`] hash prefixes of each kind), and how long it took.
fn verify(broker: &Broker, root: &Path) -> String {
    let started = std::time::Instant::now();
    let mut v = Verified::default();
    let stopped = verify_walk(broker, root, &mut v).and_then(|()| verify_folders(broker, root, &mut v)).err();
    let listed = |list: &[String]| if list.is_empty() { String::new() } else { format!(" (first: {})", list.join(", ")) };
    let total = v.right.saturating_add(v.missing).saturating_add(v.wrong);
    let head = match stopped {
        Some(why) => format!("The check stopped ({why}) after {total} sources"),
        None => format!("Checked {total} sources"),
    };
    format!(
        "{head} in {:.1} s: {} right, {} files missing{}, {} do not match{}; {} files on disk have no row{}, {} unfinished .part files, {} folders or entries could not be read (what they hold is not counted). Nothing was changed. This checks that each kept source is whole; it does not compare the store with the export file (the import's account does).",
        started.elapsed().as_secs_f64(),
        v.right,
        v.missing,
        listed(&v.first_missing),
        v.wrong,
        listed(&v.first_wrong),
        v.orphans,
        listed(&v.first_orphans),
        v.parts,
        v.unread
    )
}

fn list(broker: &Broker, classes: &[&str], limit: u32) -> String {
    let read = broker.shell_read(DOMAIN, |conn| jobs_store::job_mail_latest(conn, classes, limit).map_err(|e| e.to_string()));
    match read {
        Err(why) => format!("The kept mail could not be read ({why})."),
        Ok(mails) if mails.is_empty() => "No kept message is of that kind.".to_owned(),
        Ok(mails) => mails
            .iter()
            .map(|m| {
                let who =
                    m.employer.clone().unwrap_or_else(|| if m.from_name.is_empty() { m.from_address.clone() } else { m.from_name.clone() });
                let mark = if m.sender_verified { "" } else { " (sender not verified)" };
                format!("{} · {} · {} · {}{mark}", day(m.received_at), m.class, who, m.subject)
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// `--mail-import <file>` on the command line: the import `/mail import` starts, its first word said to the panel.
pub(crate) fn import_from_args(app: &AppHandle, file: String) {
    let said = start(app, PathBuf::from(file.trim_matches('"')), false);
    if !RUNNING.load(Ordering::SeqCst) {
        say(said.clone());
    }
    let _ = app.emit_to("lumi", "mail-import", json!({ "text": said, "done": false }));
}

/// `/mail [import <file> | save @outlook <words> | inventory | search <words> | meaning | recruiters | jobs [n] | <class> [n]]`.
///
/// Async so Tauri runs it off the window's thread: a search loads the model of meaning and reads every vector, and a
/// first open of the store migrates it (2026-11-25: run as a plain command, `/mail meaning` left the window "Not
/// Responding" for over 80 s).
#[tauri::command]
pub(crate) async fn mail_run(args: String, app: AppHandle) -> String {
    let args = args.trim();
    let (verb, rest) = args.split_once(char::is_whitespace).map_or((args, ""), |(v, r)| (v, r.trim()));
    if verb.eq_ignore_ascii_case("import") {
        let (file, all) = rest
            .split_once(char::is_whitespace)
            .filter(|(flag, _)| flag.eq_ignore_ascii_case("--all"))
            .map_or((rest, false), |(_, file)| (file.trim(), true));
        if file.is_empty() || file.eq_ignore_ascii_case("--all") {
            return "Use /mail import [--all] <file.mbox> on this computer.".to_owned();
        }
        return start(&app, PathBuf::from(file.trim_matches('"')), all);
    }
    if verb.eq_ignore_ascii_case("sync") || verb.eq_ignore_ascii_case("sincronizar") {
        return start_sync(&app, rest);
    }
    if verb.eq_ignore_ascii_case("save") || verb.eq_ignore_ascii_case("guardar") {
        if crate::outlook_range::asks(rest) {
            return crate::outlook_range::start(&app, rest);
        }
        return crate::outlook_save::run(&app, rest).await;
    }
    if verb.eq_ignore_ascii_case("list") || verb.eq_ignore_ascii_case("listar") {
        return crate::outlook_list::run(&app, rest).await;
    }
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return "This application's stores are not ready.".to_owned() };
    if verb.eq_ignore_ascii_case("inventory") || verb.eq_ignore_ascii_case("inventario") {
        return crate::mail_inventory::start(&app, &broker, rest);
    }
    if matches!(verb.to_ascii_lowercase().as_str(), "status" | "estado") {
        let query = if rest.is_empty() { ALL_GMAIL.to_owned() } else { format!("{ALL_GMAIL} {rest}") };
        if rest.eq_ignore_ascii_case("cached") {
            return format!("{}\n{}", archive(&broker), cached_gmail(&app, &broker));
        }
        if RUNNING.swap(true, Ordering::SeqCst) {
            // Nothing is read here either: the two reads took about 34 s while a comparison held the store (Codex review, 2026-12-22).
            return "A mail operation is running; /mail shows progress and /mail status cached says the saved Gmail inventory.".to_owned();
        }
        // The comparison lists every Gmail id: minutes to over forty of them. It is a job that answers at once and tells its
        // result as a note, like the sync; awaited here it held the panel and every agent line behind it for as long
        // (BUGS `B-mail-status-holds-the-channel-for-over-forty-minutes`, reproduced 2026-12-22).
        let answer = STATUS_STARTED.to_owned();
        let broker = Arc::clone(&broker);
        let spawned = std::thread::Builder::new().name("mail-status".into()).spawn(move || {
            let _running = Running;
            let started = crate::history::stamp(Utc::now());
            say("Comparing Gmail with the local archive.".to_owned());
            let report = gmail_status(&app, &broker, &query);
            say(report.clone());
            // The whole report: its counts and its file are on the second and third lines (BUGS `B-gmail-comparison-record-has-no-counts`).
            crate::app_state::note_ran(&app, "gmail", "status", &started, &report);
            let _ = app.emit_to("lumi", "mail-import", json!({ "text": report, "done": true }));
        });
        return match spawned {
            Ok(_) => answer,
            Err(why) => {
                RUNNING.store(false, Ordering::SeqCst);
                format!("The comparison with Gmail could not start: {why}")
            }
        };
    }
    if matches!(verb.to_ascii_lowercase().as_str(), "source" | "sources" | "fuente" | "fuentes") && rest.eq_ignore_ascii_case("verify") {
        // Not while a mail operation runs, so the store is not changing; the same flag refuses an import started meanwhile.
        if RUNNING.swap(true, Ordering::SeqCst) {
            return VERIFY_BUSY.to_owned();
        }
        // Reads and decompresses every source file: off the window's thread, like the status check above.
        let broker = Arc::clone(&broker);
        let result = tauri::async_runtime::spawn_blocking(move || {
            let _running = Running;
            say("Checking the message sources.".to_owned());
            let report = verify(&broker, &sources_root());
            say(report.clone());
            report
        })
        .await;
        return result.unwrap_or_else(|why| format!("The source check stopped: {why}"));
    }
    let limit = rest.parse::<u32>().unwrap_or(30).clamp(1, 500);
    match verb.to_ascii_lowercase().as_str() {
        "" => format!("{}\n{}\n{}", archive(&broker), last_read(&broker, *chrono::Local::now().offset()), counts(&broker)),
        "attachments" | "adjuntos" => attachments(&broker, &attachments_root(), rest),
        "source" | "sources" | "fuente" | "fuentes" => source(&broker, &sources_root(), rest),
        "page" | "pagina" | "página" => match rest.split_once(char::is_whitespace) {
            Some((sub, query)) if sub.eq_ignore_ascii_case("check") => crate::gmail_page::check(&app, query).await,
            _ if rest.eq_ignore_ascii_case("check") => crate::gmail_page::check(&app, "").await,
            _ => crate::gmail_page::list(&app, rest).await,
        },
        "search" | "buscar" => {
            if crate::mail_search::asks(rest) {
                let (broker, line) = (Arc::clone(&broker), rest.to_owned());
                let found = tauri::async_runtime::spawn_blocking(move || crate::mail_search::run(&broker, &line)).await;
                return found.unwrap_or_else(|why| format!("The search of the mail stopped: {why}"));
            }
            let meaning = if rest.trim().is_empty() { None } else { crate::meaning::query(rest).ok().flatten() };
            search(&broker, rest, 30, meaning)
        }
        "meaning" | "sentido" => crate::meaning::start(&app, false),
        "recruiters" | "hunters" | "reclutadores" => crate::recruiters::run(&broker, Utc::now().timestamp()),
        "jobs" | "empleo" => list(&broker, &[], limit),
        class if CLASSES.contains(&class) => list(&broker, &[class], limit),
        other => {
            format!(
                "/mail knows import, sync, save, list, inventory, status, search, attachments, source, meaning, recruiters, jobs and the classes {}; not `{other}`.",
                CLASSES.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    fn mail(from: &str, subject: &str, body: &str) -> mailbox::Mail {
        mailbox::Mail {
            id: format!("{subject}@test"),
            at: 1_795_168_800,
            from_address: from.into(),
            from_name: String::new(),
            reply_to: None,
            subject: subject.into(),
            body: body.into(),
            labels: vec!["Inbox".into()],
            list_unsubscribe: false,
            auth: mailbox::Auth { spf: mailbox::Verdict::Pass, dkim: mailbox::Verdict::Pass, dmarc: mailbox::Verdict::Pass },
            attachments: Vec::new(),
        }
    }

    #[test]
    fn an_import_thread_that_panics_does_not_leave_an_import_running() {
        RUNNING.store(true, Ordering::SeqCst);
        let ended = std::thread::spawn(|| {
            let _running = Running;
            panic!("a message the parser could not survive");
        })
        .join();
        assert!(ended.is_err());
        assert!(!RUNNING.load(Ordering::SeqCst));
    }

    #[test]
    fn a_personal_message_is_not_kept_and_an_interview_invitation_is() {
        assert_eq!(classified(mail("mom@gmail.com", "Dinner on Sunday", "Are you coming for dinner on Sunday?"), "x.mbox"), None);
        let kept = classified(
            mail(
                "talent@acme.com",
                "Interview invitation - Senior Rust Engineer",
                "We would like to invite you to an interview for the Senior Rust Engineer position. Please pick a time for the interview.",
            ),
            "x.mbox",
        )
        .expect("an invitation is kept");
        // Which class is the reference shell's call (an unverified sender stays `uncertain`); what is tested here is that it is kept.
        assert_ne!(kept.class, "other");
        assert_eq!((kept.source.as_str(), kept.received_at), ("x.mbox", 1_795_168_800));
    }

    #[test]
    fn an_import_keeps_the_employment_mail_of_the_window_once() {
        let folder = TestFolder::new("mail-import");
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let file = folder.0.join("all.mbox");
        let mut mbox = Vec::new();
        mbox.extend_from_slice(b"From 1795168800000000001@xxx Fri Nov 20 10:00:00 +0000 2026\r\nFrom: talent@acme.com\r\nSubject: Interview invitation - Senior Rust Engineer\r\nMessage-ID: <i1@acme.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n\r\nWe would like to invite you to an interview for the Senior Rust Engineer position. Please pick a time for the interview.\r\n\r\n");
        mbox.extend_from_slice(b"From 1795168900000000002@xxx Fri Nov 20 10:01:40 +0000 2026\r\nFrom: mom@gmail.com\r\nSubject: Dinner\r\nMessage-ID: <d1@gmail.com>\r\nDate: Fri, 20 Nov 2026 10:01:40 +0000\r\n\r\nAre you coming for dinner on Sunday?\r\n");
        std::fs::write(&file, mbox).unwrap();
        let now = 1_795_168_800 + 3_600;
        let first = import(&broker, &file, now, "t-1", false, &folder.0.join("files"), &folder.0.join("sources"), |_| {}).unwrap();
        assert_eq!((first.counts.read, first.counts.kept, first.job, first.written), (2, 2, 1, 1));
        let again = import(&broker, &file, now, "t-2", false, &folder.0.join("files"), &folder.0.join("sources"), |_| {}).unwrap();
        assert_eq!((again.job, again.written), (1, 0), "a second import keeps nothing twice");
        let listed = list(&broker, &[], 10);
        assert!(listed.starts_with("2026-11-20 · ") && listed.contains("Senior Rust Engineer") && !listed.contains("Dinner"), "{listed}");
        assert!(counts(&broker).starts_with("1 messages about employment are kept, 2026-11-20 to 2026-11-20:"));
        assert_eq!((first.archived, again.archived), (2, 0), "every message of the window is kept once in the mail store");
        assert!(search(&broker, "dinner sunday", 5, None).contains("Dinner"), "the mail store holds what the classifier left out");
        assert!(archive(&broker).starts_with("2 messages are kept in"));
        let audit = broker.audit(DOMAIN).unwrap();
        assert!(audit.iter().any(|row| row.operation == OPERATION), "each write leaves an audit row");
    }

    fn whole(id: &str, received: i64, labels: &[&str], source: &str) -> google::GmailWhole {
        google::GmailWhole {
            id: id.into(),
            received_ms: received * 1000,
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            rfc822: source.as_bytes().to_vec(),
        }
    }

    fn arrived_at(at: i64, from: &str, subject: &str) -> Arrived {
        Arrived { at, from: from.to_owned(), subject: subject.to_owned() }
    }

    #[test]
    fn a_new_message_is_told_of_and_one_sent_drafted_or_in_spam_is_not() {
        let mail = |labels: &[&str]| {
            let source = b"From: Ana Lima <ana@example.com>\r\nSubject: Reuniao\r\nMessage-ID: <1@x>\r\n\r\nola\r\n";
            mailbox::one(source, 1_766_000_000, labels.iter().map(|l| (*l).to_owned()).collect()).unwrap()
        };
        assert_eq!(arrived(&mail(&["Inbox", "Unread"])), Some(arrived_at(1_766_000_000, "Ana Lima", "Reuniao")));
        assert!(arrived(&mail(&["Unread"])).is_some(), "a filter that archives does not hide the message");
        for label in ["Sent", "Drafts", "Spam", "Trash", "Chat"] {
            assert_eq!(arrived(&mail(&[label])), None, "{label}");
        }
    }

    #[test]
    fn what_a_stranger_wrote_is_one_line_of_words_with_no_link_or_tag() {
        assert_eq!(plain("Click [here](x)\r\n<b>now</b> *a*", 120), "Click here (x) b now /b a");
        assert_eq!(plain(" \r\n ", 10), "-");
        assert_eq!(plain("abcd", 4), "abcd");
        assert_eq!(plain("abcde", 4), "abcd...");
    }

    #[test]
    fn the_result_counts_first_then_names_the_newest_ten() {
        let utc = chrono::FixedOffset::east_opt(0).unwrap();
        assert_eq!(new_mail_text("0 new".into(), &mut [], utc), "0 new");
        let mut two = [arrived_at(0, "A", "old"), arrived_at(3_600, "B", "late")];
        assert_eq!(new_mail_text("2 new".into(), &mut two, utc), "2 new\n- B - late (01/01 01:00)\n- A - old (01/01 00:00)");
        let mut ten: Vec<Arrived> = (0..10).map(|n| arrived_at(n, "A", "s")).collect();
        assert_eq!(new_mail_text("10 new".into(), &mut ten, utc).lines().count(), 11);
        ten.push(arrived_at(10, "A", "s"));
        assert!(new_mail_text("11 new".into(), &mut ten, utc).ends_with("\n- +1"));
        let cut = new_mail_text("stopped, since 42: Gmail stopped".into(), &mut ten[..1], utc);
        assert!(cut.starts_with("stopped, since 42: Gmail stopped\n- A - s "), "what was kept before the stop is named");
        assert_eq!(since(Some(("1970-01-01T00:01:00.000Z", &cut)), None), Some(42));
    }

    #[test]
    fn the_next_read_follows_one_that_ended_and_repeats_one_that_stopped() {
        assert_eq!(since(None, Some(7)), Some(7));
        assert_eq!(since(None, None), None);
        assert_eq!(since(Some(("1970-01-01T00:01:00.000Z", "2 new\n- A - s (01/01 00:00)")), Some(7)), Some(60));
        assert_eq!(since(Some(("1970-01-01T00:01:00.000Z", "stopped, since 42: Gmail stopped answering (x: y)")), Some(7)), Some(42));
        assert_eq!(since(Some(("no time", "0 new")), Some(7)), Some(7));
    }

    #[test]
    fn a_sync_keeps_what_gmail_hands_over_once_and_leaves_spam_and_the_unreadable_out() {
        let folder = TestFolder::new("mail-sync");
        let broker = broker_in(folder.0.join("data"));
        let now = 1_795_168_800 + 3_600;
        let messages = || {
            vec![
                whole("g1", 1_795_168_800, &["INBOX", "UNREAD"], "From: talent@acme.com\r\nSubject: Interview invitation - Senior Rust Engineer\r\nMessage-ID: <s1@acme.com>\r\n\r\nWe would like to invite you to an interview for the Senior Rust Engineer position. Please pick a time for the interview.\r\n"),
                whole("g2", 1_795_168_900, &["SENT"], "From: me@example.com\r\nSubject: Dinner\r\nMessage-ID: <s2@example.com>\r\n\r\nSunday dinner at home\r\n"),
                whole("g3", 1_795_169_000, &["SPAM"], "From: x@spam.test\r\nSubject: win\r\nMessage-ID: <s3@spam.test>\r\n\r\nwin\r\n"),
                whole("g4", 0, &["INBOX"], "From: a@b.c\r\nSubject: undated\r\n\r\nx\r\n"),
                // eleven years old: kept in the mail store, not as employment mail
                whole("g5", 1_448_000_000, &["INBOX"], "From: talent@old.com\r\nSubject: Interview invitation - Engineer\r\nMessage-ID: <s5@old.com>\r\n\r\nWe would like to invite you to an interview for the Engineer position. Please pick a time for the interview.\r\n"),
            ]
        };
        let walk = |each: Walk<'_>| -> Result<(usize, usize), String> {
            let mut handed = 0;
            for m in messages() {
                handed += 1;
                if each(ArchiveItem::Whole(m)).is_break() {
                    break;
                }
            }
            Ok((handed, 7))
        };
        let (first, left) =
            sync(&broker, now, "s-1", Some("me@example.com".to_owned()), false, &folder.0.join("files"), walk, |_| {}).unwrap();
        assert_eq!(left, 7);
        let c = first.counts;
        assert_eq!((c.read, c.kept, c.skipped, c.unreadable), (5, 3, 1, 1));
        assert_eq!((first.archived, first.job, first.written), (3, 1, 1), "the old invitation is kept, not as employment mail");
        let (again, _) =
            sync(&broker, now, "s-2", Some("me@example.com".to_owned()), false, &folder.0.join("files"), walk, |_| {}).unwrap();
        assert_eq!((again.archived, again.written), (0, 0), "a second sync keeps nothing twice");
        let linked = broker
            .shell_read(MAIL, |conn| {
                conn.query_row("SELECT count(*) FROM gmail_archive_message WHERE account = 'me@example.com'", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(linked, 3, "provider IDs are linked once for each archived message");

        assert!(search(&broker, "dinner sunday", 5, None).contains("Dinner"));
        let sent = broker.shell_read(MAIL, |conn| mail_store::own_addresses(conn).map_err(|e| e.to_string())).unwrap();
        assert_eq!(sent, ["me@example.com"], "SENT reads as the export's Sent");
        assert!(archive(&broker).starts_with("3 messages are kept in"), "{}", archive(&broker));
        assert!(broker.audit(MAIL).unwrap().iter().any(|row| row.operation == SYNC_OPERATION));
    }

    #[test]
    fn a_sync_that_gmail_stops_keeps_what_was_read() {
        let folder = TestFolder::new("mail-sync-stop");
        let broker = broker_in(folder.0.join("data"));
        let walk = |each: Walk<'_>| -> Result<(usize, usize), String> {
            let _ = each(ArchiveItem::Whole(whole(
                "g1",
                1_795_168_800,
                &["INBOX"],
                "From: a@b.c\r\nSubject: first\r\nMessage-ID: <f1@b.c>\r\n\r\nx\r\n",
            )));
            Err("the network is down".into())
        };
        let why = sync(&broker, 1_795_172_400, "s-1", None, false, &folder.0.join("files"), walk, |_| {}).unwrap_err();
        assert!(why.contains("the network is down") && why.contains("1 messages kept"), "{why}");
        assert!(archive(&broker).starts_with("1 messages are kept in"));
    }

    #[test]
    fn the_sync_query_leaves_chat_out_and_starts_a_day_before_the_newest_kept() {
        assert_eq!(sync_query(None), "in:anywhere -in:chats");
        assert_eq!(sync_query(Some(1_795_168_800)), "in:anywhere -in:chats after:1795082400");
        assert_eq!(sync_query(Some(i64::MIN)), format!("in:anywhere -in:chats after:{}", i64::MIN), "no overflow at the edge");
    }

    /// `%PDF-1.4` and a line break, base64.
    const PDF_B64: &str = "JVBERi0xLjQK";
    /// `second file`, base64.
    const TXT_B64: &str = "c2Vjb25kIGZpbGU=";

    fn mbox_message(id: &str, at_line: &str, with: &[(&str, &str)]) -> Vec<u8> {
        let mut out = format!(
            "{at_line}\r\nFrom: talent@acme.com\r\nSubject: {id}\r\nMessage-ID: <{id}@acme.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"BB\"\r\n\r\n--BB\r\nContent-Type: text/plain\r\n\r\nhello {id}\r\n"
        );
        for (name, b64) in with {
            out.push_str(&format!(
                "--BB\r\nContent-Type: application/octet-stream; name=\"{name}\"\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{b64}\r\n"
            ));
        }
        out.push_str("--BB--\r\n\r\n");
        out.into_bytes()
    }

    fn totals(broker: &Broker) -> mail_store::AttachmentTotals {
        broker.shell_read(MAIL, |conn| mail_store::attachment_totals(conn).map_err(|e| e.to_string())).unwrap()
    }

    fn files_under(root: &Path) -> usize {
        std::fs::read_dir(root)
            .map(|dirs| dirs.flatten().map(|d| std::fs::read_dir(d.path()).map(|f| f.flatten().count()).unwrap_or(0)).sum())
            .unwrap_or(0)
    }

    #[test]
    fn add_writes_each_distinct_content_once_and_keeps_only_facts_for_the_batch() {
        let folder = TestFolder::new("mail-attach-add");
        let broker = broker_in(folder.0.join("data"));
        let root = folder.0.join("files");
        let mut batches = Batches::new(&broker, "t-a", OPERATION, 1_795_172_400, &root);
        let att = |name: &str, bytes: &[u8]| mailbox::Attachment {
            name: name.into(),
            mime: "application/pdf".into(),
            inline: false,
            bytes: bytes.to_vec(),
        };
        let with =
            |subject: &str, list: Vec<mailbox::Attachment>| mailbox::Mail { attachments: list, ..mail("a@example.com", subject, "text") };
        batches.add(with("one", vec![att("cv.pdf", b"same bytes"), att("b.pdf", b"other bytes")]), "t.mbox", None).unwrap();
        batches.add(with("two", vec![att("copy.pdf", b"same bytes")]), "t.mbox", None).unwrap();
        batches.add(with("three", Vec::new()), "t.mbox", None).unwrap();
        assert!(batches.attached.iter().all(|(_, rows)| rows.iter().all(|r| r.size > 0)), "only facts wait for the write");
        batches.flush().unwrap();
        let d = batches.done;
        assert_eq!((d.with_attachments, d.attachments, d.files_written, d.bytes_written), (2, 3, 2, 21));
        assert_eq!(files_under(&root), 2, "one file per distinct content");
        let t = totals(&broker);
        assert_eq!((t.messages, t.rows, t.distinct, t.bytes, t.bytes_unshared), (2, 3, 2, 21, 31));
        let path = attachment_path(&root, &hash_of(b"same bytes"));
        assert_eq!(std::fs::read(&path).unwrap(), b"same bytes");
        assert_eq!(path.parent().unwrap().file_name().unwrap().to_string_lossy(), hash_of(b"same bytes")[..2]);
        assert!(!std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().any(|f| f.file_name().to_string_lossy().ends_with(".part")));
    }

    #[test]
    fn a_second_import_of_the_same_file_writes_no_file_and_no_row_and_a_kept_message_gets_its_attachments() {
        let folder = TestFolder::new("mail-attach-import");
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let root = folder.0.join("files");
        let now = 1_795_168_800 + 3_600;
        let sep = |n: u32| format!("From 17951688000000000{n:02}@xxx Fri Nov 20 10:00:00 +0000 2026");
        // The mail as an earlier version of Casement kept it: the messages, no attachment.
        let before = folder.0.join("before.mbox");
        let mut bare = mbox_message("m1", &sep(1), &[]);
        bare.extend(mbox_message("m2", &sep(2), &[]));
        std::fs::write(&before, bare).unwrap();
        let first = import(&broker, &before, now, "t-1", false, &root, &folder.0.join("sources"), |_| {}).unwrap();
        assert_eq!((first.archived, first.attachments), (2, 0));
        assert_eq!(totals(&broker), mail_store::AttachmentTotals::default());
        // The same messages again, now with their attachments (m1 and m2 share one content).
        let file = folder.0.join("all.mbox");
        let mut full = mbox_message("m1", &sep(1), &[("cv.pdf", PDF_B64), ("note.txt", TXT_B64)]);
        full.extend(mbox_message("m2", &sep(2), &[("cv-again.pdf", PDF_B64)]));
        std::fs::write(&file, &full).unwrap();
        let second = import(&broker, &file, now, "t-2", false, &root, &folder.0.join("sources"), |_| {}).unwrap();
        assert_eq!(second.archived, 0, "both messages were kept already");
        assert_eq!((second.with_attachments, second.attachments, second.files_written, second.bytes_written), (2, 3, 2, 20));
        let t = totals(&broker);
        assert_eq!((t.messages, t.rows, t.distinct, t.bytes), (2, 3, 2, 20));
        assert_eq!(files_under(&root), 2);
        // A third read of the same bytes adds nothing: no file, no row.
        let third = import(&broker, &file, now, "t-3", false, &root, &folder.0.join("sources"), |_| {}).unwrap();
        assert_eq!((third.attachments, third.files_written, third.bytes_written), (3, 0, 0));
        assert_eq!(totals(&broker), t);
        assert_eq!(files_under(&root), 2);
        // The command lists them with their paths.
        let listed = attachments(&broker, &root, "m1@acme.com");
        assert!(listed.starts_with("2 attachments of m1@acme.com:"), "{listed}");
        assert!(listed.contains("cv.pdf") && listed.contains("note.txt") && listed.contains(&root.display().to_string()), "{listed}");
        let totals_reply = attachments(&broker, &root, "");
        assert!(totals_reply.starts_with("2 messages carry attachments: 3 attachments, 2 distinct contents"), "{totals_reply}");
        assert!(totals_reply.contains("Latest with files: row "), "{totals_reply}");
        assert!(totals_reply.ends_with("lists one message's files."), "{totals_reply}");
        assert!(attachments(&broker, &root, "nobody@x").contains("No kept message"));
        assert!(progress_line(&third).contains("2 messages carry attachments: 3 attachments seen, 0 new files written (0.00 GiB)"));
    }

    /// An mbox with one message of each outcome (kept, Chat, Spam, outside the window, unreadable), and each message's bytes
    /// as they are in the file between its separator line and the next one. Made-up addresses only.
    fn five_sources() -> (Vec<u8>, Vec<Vec<u8>>) {
        let bodies: Vec<Vec<u8>> = vec![
            b"X-Gmail-Labels: Inbox,Opened\r\nFrom: a@example.com\r\nSubject: kept\r\nMessage-ID: <k1@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n\r\nkept body\r\n\r\n".to_vec(),
            b"X-Gmail-Labels: Chat\r\nFrom: b@example.com\r\nSubject: chat\r\nMessage-ID: <c1@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:01 +0000\r\n\r\nchat body\r\n\r\n".to_vec(),
            b"X-Gmail-Labels: Spam\r\nFrom: c@example.com\r\nSubject: spam\r\nMessage-ID: <s1@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:02 +0000\r\n\r\nspam body\r\n\r\n".to_vec(),
            b"From: d@example.com\r\nSubject: future\r\nMessage-ID: <o1@example.com>\r\nDate: Sat, 21 Nov 2026 10:00:00 +0000\r\n\r\nfuture body\r\n\r\n".to_vec(),
            b"From: e@example.com\r\nSubject: undated\r\n\r\nno date at all\r\n".to_vec(),
        ];
        let separators: [&[u8]; 5] = [
            b"From 1@xxx Fri Nov 20 10:00:00 +0000 2026\r\n",
            b"From 2@xxx Fri Nov 20 10:00:01 +0000 2026\r\n",
            b"From 3@xxx Fri Nov 20 10:00:02 +0000 2026\r\n",
            b"From 4@xxx Sat Nov 21 10:00:00 +0000 2026\r\n",
            b"From nobody@example.com\r\n",
        ];
        let mut file = Vec::new();
        for (separator, body) in separators.iter().zip(&bodies) {
            file.extend_from_slice(separator);
            file.extend_from_slice(body);
        }
        (file, bodies)
    }

    #[test]
    fn every_message_of_the_file_has_its_source_kept_once_and_the_account_closes() {
        let folder = TestFolder::new("mail-sources");
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let (mbox, bodies) = five_sources();
        let file = folder.0.join("all.mbox");
        std::fs::write(&file, &mbox).unwrap();
        let (files, sources) = (folder.0.join("files"), folder.0.join("sources"));
        let now = 1_795_168_800 + 3_600;
        let first = import(&broker, &file, now, "t-1", false, &files, &sources, |_| {}).unwrap();
        let len = |i: usize| bodies[i].len() as u64;
        let a = first.account;
        // SKIPPED_LABELS is Spam, Trash, Chat.
        assert_eq!(mailbox::SKIPPED_LABELS, ["Spam", "Trash", "Chat"]);
        assert_eq!(a.kept, Tally { count: 1, bytes: len(0) });
        assert_eq!(a.skipped, [Tally { count: 1, bytes: len(2) }, Tally::default(), Tally { count: 1, bytes: len(1) }]);
        assert_eq!(a.outside, Tally { count: 1, bytes: len(3) });
        assert_eq!(a.unreadable, Tally { count: 1, bytes: len(4) });
        let all: u64 = bodies.iter().map(|b| b.len() as u64).sum();
        assert_eq!(a.total().unwrap(), Tally { count: 5, bytes: all }, "the outcomes add up to every byte of every message");
        assert_eq!((first.counts.read, first.counts.bytes), (5, all), "and to what the reader counted");
        assert_eq!((a.file_bytes, a.read_bytes), (mbox.len() as u64, mbox.len() as u64));
        assert_eq!((a.sources_new, a.sources_present), (5, 0));
        assert_eq!((a.sources_repaired, a.sources_recorded, a.sources_unlinked), (0, 5, 0));
        assert_eq!(first.archived, 1, "only the kept message becomes a row, as before");
        assert_eq!(files_under(&sources), 5);
        for body in &bodies {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(File::open(source_path(&sources, &hash_of(body))).unwrap()).read_to_end(&mut out).unwrap();
            assert_eq!(&out, body, "the file decompresses to the message as the reader gave it");
        }
        let n =
            |sql: &str| broker.shell_read(MAIL, |conn| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())).unwrap();
        assert_eq!(
            (n("SELECT count(*) FROM message_source"), n("SELECT count(*) FROM message_source_link"), n("SELECT count(*) FROM message")),
            (5, 1, 1)
        );
        assert_eq!(n("SELECT sum(bytes) FROM mail_import_outcome WHERE run = 1"), all as i64);
        assert!(
            account_line(&first).contains("the outcomes add up to the messages and bytes the reader handed over"),
            "{}",
            account_line(&first)
        );
        assert!(
            account_line(&first).contains("Chat 1 messages") && account_line(&first).contains("5 messages"),
            "{}",
            account_line(&first)
        );

        // A second import of the same file adds no file and no source row; its account is another row.
        let second = import(&broker, &file, now, "t-2", false, &files, &sources, |_| {}).unwrap();
        assert_eq!((second.account.sources_new, second.account.sources_present, second.account.stored_bytes), (0, 5, 0));
        assert_eq!(second.account.total().unwrap(), a.total().unwrap());
        assert_eq!(
            (files_under(&sources), n("SELECT count(*) FROM message_source"), n("SELECT count(*) FROM message_source_link")),
            (5, 5, 1)
        );
        assert_eq!(n("SELECT count(*) FROM mail_import_run"), 2);
        let line = account_line(&second);
        assert!(line.contains("0 files written now") && line.contains("5 already there"), "{line}");

        // `/mail source`: by message id, by row, by hash start; and what finds nothing says so.
        let path = source_path(&sources, &hash_of(&bodies[0]));
        let by_id = source(&broker, &sources, "k1@example.com");
        assert!(by_id.contains(&path.display().to_string()) && by_id.contains("The file exists."), "{by_id}");
        assert!(by_id.contains(&format!("{} bytes original", bodies[0].len())), "{by_id}");
        assert_eq!(source(&broker, &sources, "1"), by_id, "row 1 is that message");
        let chat = source(&broker, &sources, &hash_of(&bodies[1])[..10]);
        assert!(chat.contains("skipped Chat") && chat.contains(&hash_of(&bodies[1])), "{chat}");
        assert!(source(&broker, &sources, "999999").starts_with("No kept source has"));
        assert!(source(&broker, &sources, "0000000000").starts_with("No kept source has"));
        let totals = source(&broker, &sources, "");
        assert!(totals.starts_with("5 sources are kept in") && totals.contains("1 kept messages are linked"), "{totals}");
        assert!(totals.contains("skipped Chat 1") && totals.contains("unreadable 1") && totals.contains("outside 1"), "{totals}");

        // A file that went missing is said so, and the same import writes it again.
        std::fs::remove_file(&path).unwrap();
        assert!(source(&broker, &sources, "k1@example.com").contains("The file does not exist"));
        let third = import(&broker, &file, now, "t-3", false, &files, &sources, |_| {}).unwrap();
        assert_eq!((third.account.sources_new, third.account.sources_present), (1, 4));
        assert!(source(&broker, &sources, "k1@example.com").contains("The file exists."));
    }

    fn run_sql(broker: &Broker, sql: &'static str) {
        broker
            .shell_write(MAIL, "t-sql", "test", |conn| {
                conn.execute_batch(sql).map_err(|e| e.to_string())?;
                Ok(((), 0))
            })
            .unwrap();
    }

    fn count_of(broker: &Broker, sql: &str) -> i64 {
        broker.shell_read(MAIL, |conn| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())).unwrap()
    }

    /// Five messages as in [`five_sources`], written to `all.mbox` in `folder`, imported once; the pieces a test needs.
    fn imported_five(name: &str) -> (TestFolder, Broker, PathBuf, PathBuf, Vec<Vec<u8>>, Imported) {
        let folder = TestFolder::new(name);
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let (mbox, bodies) = five_sources();
        let file = folder.0.join("all.mbox");
        std::fs::write(&file, &mbox).unwrap();
        let sources = folder.0.join("sources");
        let first = import(&broker, &file, 1_795_168_800 + 3_600, "t-1", false, &folder.0.join("files"), &sources, |_| {}).unwrap();
        (folder, broker, file, sources, bodies, first)
    }

    #[test]
    fn two_messages_with_one_message_id_keep_two_sources_both_linked_to_the_one_row() {
        let folder = TestFolder::new("mail-sources-dup");
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let one = |n: u32, body: &str| {
            format!("From {n}@xxx Fri Nov 20 10:00:0{n} +0000 2026\r\nFrom: a@example.com\r\nSubject: same id\r\nMessage-ID: <dup@example.com>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n\r\n{body}\r\n\r\n")
        };
        let file = folder.0.join("dup.mbox");
        std::fs::write(&file, format!("{}{}", one(1, "first body"), one(2, "second body, not the same"))).unwrap();
        let sources = folder.0.join("sources");
        let d = import(&broker, &file, 1_795_172_400, "t-1", false, &folder.0.join("files"), &sources, |_| {}).unwrap();
        assert_eq!((d.counts.read, d.counts.kept, d.archived), (2, 2, 1), "one message row for the repeated id");
        assert_eq!((count_of(&broker, "SELECT count(*) FROM message"), count_of(&broker, "SELECT count(*) FROM message_source")), (1, 2));
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message_source_link WHERE message_row = 1"), 2);
        assert_eq!((d.account.sources_recorded, d.account.sources_unlinked), (2, 0));
        let said = source(&broker, &sources, "dup@example.com");
        assert!(said.starts_with("`dup@example.com` names 2 sources"), "{said}");
    }

    #[test]
    fn a_message_the_store_cannot_write_keeps_its_source_and_the_error_says_how_many_were_recorded() {
        let folder = TestFolder::new("mail-sources-put-fails");
        let broker = broker_in(folder.0.join("data"));
        std::fs::create_dir_all(&folder.0).unwrap();
        let (mbox, bodies) = five_sources();
        let file = folder.0.join("all.mbox");
        std::fs::write(&file, &mbox).unwrap();
        // The text index the message table writes into is gone: `put` fails, as a damaged store can fail.
        run_sql(&broker, "DROP TABLE message_text");
        let sources = folder.0.join("sources");
        let why = import(&broker, &file, 1_795_172_400, "t-1", false, &folder.0.join("files"), &sources, |_| {}).unwrap_err();
        assert!(why.contains("a store refused a write after 0 messages were kept and 5 sources were recorded"), "{why}");
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message"), 0);
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message_source"), 5, "every source has its row though no message does");
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message_source_link"), 0);
        assert_eq!(files_under(&sources), 5);
        for body in &bodies {
            assert!(file_matches(&source_path(&sources, &hash_of(body)), &hash_of(body), body.len() as u64));
        }
        assert_eq!(count_of(&broker, "SELECT sources_unlinked FROM mail_import_run"), 1, "the account of the stopped import is kept");
    }

    #[test]
    fn an_existing_file_with_wrong_content_is_detected_rewritten_and_counted_as_repaired() {
        let (_folder, broker, file, sources, bodies, first) = imported_five("mail-sources-repair");
        assert_eq!(first.account.sources_repaired, 0);
        // A non-empty file that is not gzip, and a good gzip of another content, under two hashes.
        let (a, b) = (source_path(&sources, &hash_of(&bodies[0])), source_path(&sources, &hash_of(&bodies[1])));
        std::fs::write(&a, b"this is not gzip at all").unwrap();
        let mut other = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        other.write_all(b"another message entirely").unwrap();
        std::fs::write(&b, other.finish().unwrap()).unwrap();
        assert!(!file_matches(&a, &hash_of(&bodies[0]), bodies[0].len() as u64));
        assert!(!file_matches(&b, &hash_of(&bodies[1]), bodies[1].len() as u64));
        let again =
            import(&broker, &file, 1_795_172_400, "t-2", false, &sources.parent().unwrap().join("files"), &sources, |_| {}).unwrap();
        let acc = again.account;
        assert_eq!((acc.sources_new, acc.sources_repaired, acc.sources_present), (0, 2, 3));
        assert!(acc.stored_bytes > 0, "the rewritten files are counted");
        for body in &bodies {
            let p = source_path(&sources, &hash_of(body));
            assert!(file_matches(&p, &hash_of(body), body.len() as u64), "{}", p.display());
        }
        assert!(account_line(&again).contains("2 repaired"), "{}", account_line(&again));
        assert_eq!(count_of(&broker, "SELECT sources_repaired FROM mail_import_run WHERE run = 2"), 2);
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message_source"), 5);
    }

    #[test]
    fn verify_counts_the_right_the_missing_and_the_wrong_and_changes_nothing() {
        let (_folder, broker, _file, sources, bodies, _first) = imported_five("mail-sources-verify");
        let good = verify(&broker, &sources);
        assert!(good.starts_with("Checked 5 sources in "), "{good}");
        assert!(
            good.contains(
                "5 right, 0 files missing, 0 do not match; 0 files on disk have no row, 0 unfinished .part files, 0 folders or entries could not be read (what they hold is not counted). Nothing was changed."
            ),
            "{good}"
        );
        assert!(good.ends_with("it does not compare the store with the export file (the import's account does)."), "{good}");
        let (gone, bad, ok) = (hash_of(&bodies[1]), hash_of(&bodies[2]), source_path(&sources, &hash_of(&bodies[0])));
        std::fs::remove_file(source_path(&sources, &gone)).unwrap();
        std::fs::write(source_path(&sources, &bad), b"garbage that is not gzip").unwrap();
        let before = std::fs::read(&ok).unwrap();
        let said = verify(&broker, &sources);
        assert!(said.contains("3 right, 1 files missing (first: ") && said.contains("1 do not match (first: "), "{said}");
        assert!(said.contains(&format!("(first: {})", &gone[..12])) && said.contains(&format!("(first: {})", &bad[..12])), "{said}");
        assert!(!source_path(&sources, &gone).exists(), "verify does not write the missing file back");
        assert_eq!(std::fs::read(source_path(&sources, &bad)).unwrap(), b"garbage that is not gzip", "nor mend the wrong one");
        assert_eq!(std::fs::read(&ok).unwrap(), before);
    }

    fn gzip_of(bytes: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn a_file_matches_only_as_one_complete_gzip_member_and_nothing_else() {
        let folder = TestFolder::new("mail-sources-member");
        std::fs::create_dir_all(&folder.0).unwrap();
        let raw = b"Subject: whole\r\n\r\na body long enough to compress a little, a little, a little\r\n".to_vec();
        let (hash, len) = (hash_of(&raw), raw.len() as u64);
        let good = gzip_of(&raw);
        let check = |name: &str, content: &[u8]| {
            let path = folder.0.join(name);
            std::fs::write(&path, content).unwrap();
            file_matches(&path, &hash, len)
        };
        assert!(check("good.gz", &good), "a good file");
        assert!(!check("cut.gz", &good[..good.len() - 1]), "truncated by one byte");
        let mut trailing = good.clone();
        trailing.extend_from_slice(b"12345");
        assert!(!check("trailing.gz", &trailing), "five trailing bytes");
        let mut two = good.clone();
        two.extend_from_slice(&gzip_of(&raw));
        assert!(!check("two.gz", &two), "two members concatenated");
        assert!(!check("empty.gz", b""), "an empty file");
        assert!(!file_matches(&folder.0.join("good.gz"), &hash, len - 1), "more bytes than recorded");
        assert!(!file_matches(&folder.0.join("missing.gz"), &hash, len), "no file");
    }

    #[test]
    fn verify_names_a_file_no_row_names_and_an_unfinished_part_and_changes_nothing() {
        let (_folder, broker, _file, sources, bodies, _first) = imported_five("mail-sources-orphan");
        let stray = hash_of(b"written but never recorded");
        let dir = sources.join(&stray[..2]);
        std::fs::create_dir_all(&dir).unwrap();
        let (orphan, part) = (source_path(&sources, &stray), dir.join(format!("{}.part", hash_of(&bodies[0]))));
        std::fs::write(&orphan, gzip_of(b"written but never recorded")).unwrap();
        std::fs::write(&part, b"half a write").unwrap();
        let said = verify(&broker, &sources);
        assert!(said.contains("5 right, 0 files missing, 0 do not match; 1 files on disk have no row (first: "), "{said}");
        assert!(
            said.contains(&format!("(first: {})", &stray[..12]))
                && said.contains(", 1 unfinished .part files, 0 folders or entries could not be read"),
            "{said}"
        );
        assert!(orphan.exists() && part.exists(), "verify removes nothing");
        assert_eq!(std::fs::read(&part).unwrap(), b"half a write");
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message_source"), 5, "and records nothing");
    }

    #[test]
    fn a_file_size_that_differs_from_the_bytes_consumed_is_said_plainly() {
        let differs = Imported { account: Account { file_bytes: 10, read_bytes: 7, ..Account::default() }, ..Imported::default() };
        assert!(account_line(&differs).ends_with("The file is 10 bytes, the reader consumed 7."), "{}", account_line(&differs));
        let same = Imported { account: Account { file_bytes: 7, read_bytes: 7, ..Account::default() }, ..Imported::default() };
        assert!(!account_line(&same).contains("The file is"));
        let (_folder, _broker, _file, _sources, _bodies, first) = imported_five("mail-sources-size");
        assert_eq!(first.account.file_bytes, first.account.read_bytes, "a whole read consumes the whole file");
        assert!(!account_line(&first).contains("the reader consumed"));
    }

    #[test]
    fn a_reimport_after_an_import_without_sources_gives_the_old_rows_their_sources_and_links() {
        let (folder, broker, file, sources, bodies, _first) = imported_five("mail-sources-old-rows");
        // The state an earlier version left: the message rows, no source, no link, no file.
        run_sql(&broker, "DELETE FROM message_source_link; DELETE FROM message_source;");
        std::fs::remove_dir_all(&sources).unwrap();
        assert_eq!(count_of(&broker, "SELECT count(*) FROM message"), 1);
        let again = import(&broker, &file, 1_795_172_400, "t-2", false, &folder.0.join("files"), &sources, |_| {}).unwrap();
        assert_eq!(again.archived, 0, "the message row was there already: nothing new in `message`");
        assert_eq!((again.account.sources_new, again.account.sources_recorded, again.account.sources_unlinked), (5, 5, 0));
        assert_eq!(
            (count_of(&broker, "SELECT count(*) FROM message_source"), count_of(&broker, "SELECT count(*) FROM message_source_link")),
            (5, 1)
        );
        assert!(source(&broker, &sources, "k1@example.com").contains(&source_path(&sources, &hash_of(&bodies[0])).display().to_string()));
    }

    #[test]
    fn the_account_refuses_a_total_that_does_not_fit_in_64_bits() {
        let mut a = Account::default();
        a.kept.add(u64::MAX).unwrap();
        assert!(a.note(mailbox::Outcome::Kept, 1).unwrap_err().contains("64 bits"));
        a.outside.add(1).unwrap();
        assert!(a.total().unwrap_err().contains("64 bits"));
        assert!(Account::default().note(mailbox::Outcome::Skipped("Nope"), 1).is_err());
    }

    #[test]
    fn a_disk_that_refuses_a_file_stops_the_import_with_the_folder_named() {
        let folder = TestFolder::new("mail-attach-refused");
        std::fs::create_dir_all(&folder.0).unwrap();
        // A file where the attachments folder should be: nothing can be written under it.
        let blocked = folder.0.join("files");
        std::fs::write(&blocked, b"not a folder").unwrap();
        let why = keep_file(&blocked, &hash_of(b"x"), b"x").unwrap_err();
        assert!(why.contains("could not be written in") && why.contains(&blocked.display().to_string()), "{why}");
    }
}
