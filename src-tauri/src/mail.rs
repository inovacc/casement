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
//! `/mail` gives the counts by class and the state of an import; `/mail jobs [n]` lists the newest kept messages but the
//! job alerts; `/mail <class> [n]` lists one class.

use std::fs::File;
use std::io::BufReader;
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

static RUNNING: AtomicBool = AtomicBool::new(false);
static LAST: Mutex<Option<String>> = Mutex::new(None);

fn say(text: String) {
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
}

/// The folder of the attachment files: `<data root>\mail\attachments`.
pub(crate) fn attachments_root() -> PathBuf {
    crate::paths::data(&["mail", "attachments"])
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
            done: Imported::default(),
        }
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
    format!("a store refused a write after {} messages were kept: {why}", done.archived)
}

/// Reads `file`: every message up to `now`, however old, goes to the mail store, the employment mail of the last
/// [`DAYS`] days to the jobs store too; `progress` hears every [`EVERY`] messages.
///
/// # Errors
/// The file could not be opened or read to its end, or a store refused a write. What was read before the stop is
/// written first (a refused write excepted), so a run again keeps nothing twice and loses nothing read.
pub(crate) fn import(
    broker: &Broker,
    file: &Path,
    now: i64,
    corr: &str,
    include_spam_trash: bool,
    files: &Path,
    mut progress: impl FnMut(&Imported),
) -> Result<Imported, String> {
    let source = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let reader = BufReader::with_capacity(4 << 20, File::open(file).map_err(|e| format!("the file could not be opened ({e})"))?);
    let mut batches = Batches::new(broker, corr, OPERATION, now, files);
    let mut refused: Option<String> = None;
    // The progress closure reads the counts the batch closure keeps.
    let seen = std::cell::Cell::new(Imported::default());
    let read = mailbox::read_scoped(
        reader,
        mailbox::Window::until(now),
        include_spam_trash,
        |mail| {
            if let Err(why) = batches.add(mail, &source, None) {
                refused = Some(why);
                return ControlFlow::Break(());
            }
            seen.set(batches.done);
            ControlFlow::Continue(())
        },
        EVERY,
        |counts| progress(&Imported { counts: *counts, ..seen.get() }),
    );
    if let Some(why) = refused {
        return Err(refused_after(why, &batches.done));
    }
    // What was read before a failed read is still written.
    batches.flush().map_err(|why| refused_after(why, &batches.done))?;
    let mut done = batches.done;
    done.counts =
        read.map_err(|e| format!("the file could not be read to its end ({e}); {} messages kept from what was read", done.archived))?;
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
struct Running;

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

fn day(at: i64) -> String {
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
        let result = import(&broker, &file, now.timestamp(), &corr, include_spam_trash, &attachments_root(), |d| notify(format!("Reading your mail: {}", progress_line(d)), false));
        let took = (Utc::now() - now).num_seconds();
        match result {
            Ok(d) => notify(
                format!(
                    "Mail read in {} min: {} Kept in {}: {} messages new or reclassified; about employment: {} new or reclassified ({} as they were). Excluded by the import scope: {}; unreadable: {}. /mail jobs lists them; /mail search <words> searches all.",
                    took / 60,
                    progress_line(&d),
                    crate::stores::mail_file().display(),
                    d.archived,
                    d.written,
                    d.job - d.written,
                    d.counts.skipped,
                    d.counts.unreadable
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
        let account = match crate::google_command::gmail_account(&app) {
            Some(account) => Some(account),
            None => {
                notify("Waiting for the Gmail account to finish loading.".to_owned(), false);
                match gmail_account_after_startup(&app) {
                    Some(account) => Some(account),
                    None => {
                        notify("Gmail account identity is still unavailable after startup; no mail was read. Retry /mail sync after the account is ready.".to_owned(), true);
                        return;
                    }
                }
            }
        };
        let known = match linked_gmail(&broker, account.as_deref()) {
            Ok(ids) => ids,
            Err(why) => {
                notify(format!("Local Gmail links could not be read: {why}"), true);
                return;
            }
        };
        let local_message_ids = match local_message_ids(&broker) {
            Ok(ids) => ids,
            Err(why) => {
                notify(format!("Local archive IDs could not be read: {why}"), true);
                return;
            }
        };
        let saved_ids = if resume {
            let Some(owner) = account.as_deref() else {
                notify("Casement has no Gmail account identity for resuming the inventory.".to_owned(), true);
                return;
            };
            match broker.shell_read(MAIL, |conn| mail_store::gmail_resume_ids(conn, owner).map_err(|e| e.to_string())) {
                Ok(Some(ids)) => {
                    notify(format!("Reusing {} saved Gmail IDs; already linked messages will be skipped.", ids.len()), false);
                    Some((owner.to_owned(), ids))
                }
                Ok(None) => {
                    notify("No uncapped inventory for this account. Use /mail sync all to list Gmail.".to_owned(), true);
                    return;
                }
                Err(why) => {
                    notify(format!("The saved inventory could not be read: {why}"), true);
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
        return "Use /mail search <words>: the subject, the sender and the text are searched, by words and by meaning.".to_owned();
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
    let local = broker.shell_read(MAIL, |conn| {
        let mut stmt = conn.prepare("SELECT message_id FROM message").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<std::collections::HashSet<_>, _>>().map_err(|e| e.to_string())
    });
    let local = match local {
        Ok(local) => local,
        Err(why) => return format!("Local archive could not be read: {why}"),
    };
    let (mut online, mut present, mut missing, mut unreadable, mut excluded) = (0u64, 0u64, 0u64, 0u64, 0u64);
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
        None,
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
                ArchiveItem::Existing { .. } => present += 1,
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
            (Some(total), links as u64, remaining == 0, coverage)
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

/// `/mail [import <file> | search <words> | meaning | recruiters | jobs [n] | <class> [n]]`.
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
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return "This application's stores are not ready.".to_owned() };
    if matches!(verb.to_ascii_lowercase().as_str(), "status" | "estado") {
        let query = if rest.is_empty() { ALL_GMAIL.to_owned() } else { format!("{ALL_GMAIL} {rest}") };
        if rest.eq_ignore_ascii_case("cached") {
            return format!("{}\n{}", archive(&broker), cached_gmail(&app, &broker));
        }
        if RUNNING.swap(true, Ordering::SeqCst) {
            return format!("A mail operation is running; /mail shows progress.\n{}\n{}", archive(&broker), cached_gmail(&app, &broker));
        }
        let broker = Arc::clone(&broker);
        let result = tauri::async_runtime::spawn_blocking(move || {
            let _running = Running;
            say("Comparing Gmail with the local archive.".to_owned());
            let report = gmail_status(&app, &broker, &query);
            say(report.clone());
            report
        })
        .await;
        return result.unwrap_or_else(|why| format!("Gmail status task stopped: {why}"));
    }
    let limit = rest.parse::<u32>().unwrap_or(30).clamp(1, 500);
    match verb.to_ascii_lowercase().as_str() {
        "" => format!("{}\n{}", archive(&broker), counts(&broker)),
        "attachments" | "adjuntos" => attachments(&broker, &attachments_root(), rest),
        "search" | "buscar" => {
            let meaning = if rest.trim().is_empty() { None } else { crate::meaning::query(rest).ok().flatten() };
            search(&broker, rest, 30, meaning)
        }
        "meaning" | "sentido" => crate::meaning::start(&app, false),
        "recruiters" | "hunters" | "reclutadores" => crate::recruiters::run(&broker, Utc::now().timestamp()),
        "jobs" | "empleo" => list(&broker, &[], limit),
        class if CLASSES.contains(&class) => list(&broker, &[class], limit),
        other => {
            format!(
                "/mail knows import, sync, status, search, attachments, meaning, recruiters, jobs and the classes {}; not `{other}`.",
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
        let first = import(&broker, &file, now, "t-1", false, &folder.0.join("files"), |_| {}).unwrap();
        assert_eq!((first.counts.read, first.counts.kept, first.job, first.written), (2, 2, 1, 1));
        let again = import(&broker, &file, now, "t-2", false, &folder.0.join("files"), |_| {}).unwrap();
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
        let first = import(&broker, &before, now, "t-1", false, &root, |_| {}).unwrap();
        assert_eq!((first.archived, first.attachments), (2, 0));
        assert_eq!(totals(&broker), mail_store::AttachmentTotals::default());
        // The same messages again, now with their attachments (m1 and m2 share one content).
        let file = folder.0.join("all.mbox");
        let mut full = mbox_message("m1", &sep(1), &[("cv.pdf", PDF_B64), ("note.txt", TXT_B64)]);
        full.extend(mbox_message("m2", &sep(2), &[("cv-again.pdf", PDF_B64)]));
        std::fs::write(&file, &full).unwrap();
        let second = import(&broker, &file, now, "t-2", false, &root, |_| {}).unwrap();
        assert_eq!(second.archived, 0, "both messages were kept already");
        assert_eq!((second.with_attachments, second.attachments, second.files_written, second.bytes_written), (2, 3, 2, 20));
        let t = totals(&broker);
        assert_eq!((t.messages, t.rows, t.distinct, t.bytes), (2, 3, 2, 20));
        assert_eq!(files_under(&root), 2);
        // A third read of the same bytes adds nothing: no file, no row.
        let third = import(&broker, &file, now, "t-3", false, &root, |_| {}).unwrap();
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
