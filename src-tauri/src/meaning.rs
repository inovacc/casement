//! The meaning of the kept mail (operator, 2026-11-25: "some kind of semantic search" over the mail in
//! `database.sqlite` in the data root (`paths.rs`; `D:\casement` on the operator's machine); the model approved the same day: intfloat's multilingual-e5-small, fp32, about 470 MB).
//!
//! Every kept message gets a vector of its subject, sender and the start of its text, computed on this computer by
//! `fastembed` (ONNX Runtime) with multilingual-e5-small, and kept beside the message (`mail_store::put_vectors`). A
//! search by meaning embeds the words asked and takes the nearest vectors. Nothing is sent anywhere: the model is
//! downloaded once from Hugging Face to [`models`] and read from there afterwards.
//!
//! e5 reads a stored text after `passage: ` and a question after `query: ` (its model card); fastembed adds neither, so
//! [`passages`] and [`query`] do.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use broker::Broker;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::stores::MAIL;

/// The name the vectors are kept under: a vector of another model is never compared with these.
pub(crate) const MODEL: &str = "multilingual-e5-small";
/// Where the model is kept once downloaded: `models` under the data root (`paths.rs`; `D:\casement\models` on the operator's
/// machine). [`load`] creates it.
pub(crate) fn models() -> PathBuf {
    crate::paths::data(&["models"])
}
/// The characters of a message's text that go into its vector, after its subject and sender.
const CHARS: usize = 1_000;
/// The tokens the model reads of a text (e5 reads up to 512; 256 holds the subject, the sender and the first lines).
const TOKENS: usize = 256;
/// The threads the model computes on: half of this computer's, so the window and the rest of the machine keep the others
/// (2026-11-25: on all 8 the window stopped answering while a run started).
fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1))
}
/// Messages read and written per store write.
const BATCH: u32 = 256;
/// Texts the model reads per hold of it: a search waits at most one chunk for the model (about two seconds).
const CHUNK: usize = 16;
const OPERATION: &str = "mail_embed";

/// What turns texts into vectors: the model, or a stand-in in tests.
pub(crate) trait Embed {
    fn vectors(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
}

struct Model(fastembed::TextEmbedding);

impl Embed for Model {
    fn vectors(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.0.embed(texts, Some(CHUNK)).map_err(|e| format!("the model could not read the text ({e})"))
    }
}

/// The model once loaded. The indexer holds it one chunk at a time and lets a waiting search go first, so a search never
/// waits on the indexing as a whole (operator, 2026-11-25: the embeddings live apart from the application and stop
/// nothing; a search may only say that indexing is not finished).
static LOADED: Mutex<Option<Model>> = Mutex::new(None);
/// Searches waiting for the model: the indexer takes no chunk while one waits.
static WAITING: AtomicUsize = AtomicUsize::new(0);
/// The indexer is running; it is loading the model (a search then goes by words rather than wait on a load or a download).
static RUNNING: AtomicBool = AtomicBool::new(false);
static LOADING: AtomicBool = AtomicBool::new(false);
/// How far the running indexer is: vectors written, of the messages that had none when it began.
static DONE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);

fn load() -> Result<Model, String> {
    let cache = models();
    std::fs::create_dir_all(&cache).map_err(|e| format!("{} could not be made ({e})", cache.display()))?;
    let options = fastembed::TextInitOptions::new(fastembed::EmbeddingModel::MultilingualE5Small)
        .with_cache_dir(cache)
        .with_max_length(TOKENS)
        .with_intra_threads(threads())
        .with_show_download_progress(false);
    fastembed::TextEmbedding::try_new(options).map(Model).map_err(|e| format!("the model of meaning could not be loaded ({e})"))
}

/// Whether the model's files are already on this computer, so loading it downloads nothing.
fn downloaded() -> bool {
    std::fs::read_dir(models())
        .map(|mut entries| entries.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().contains(MODEL))))
        .unwrap_or(false)
}

/// The texts as e5 reads stored passages.
pub(crate) fn passages(texts: Vec<String>) -> Vec<String> {
    texts.into_iter().map(|t| format!("passage: {t}")).collect()
}

/// Computes and keeps the vector of every kept message that has none, `embed` asked [`CHUNK`] texts at a time;
/// `progress` hears the running total after each write. The count is of the vectors written.
///
/// # Errors
/// A store refused, or the model failed on a chunk; what was written before stays.
pub(crate) fn embed_all(
    broker: &Broker,
    mut embed: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>, String>,
    corr: &str,
    mut progress: impl FnMut(u64),
) -> Result<u64, String> {
    let mut done = 0u64;
    // A message whose vector was written comes back only if the store does not see it: the run stops, never loops.
    let mut seen = std::collections::HashSet::new();
    loop {
        let todo = broker.shell_read(MAIL, |conn| mail_store::unembedded(conn, MODEL, BATCH, CHARS).map_err(|e| e.to_string()))?;
        if todo.is_empty() {
            return Ok(done);
        }
        if todo.iter().any(|(row, _)| !seen.insert(*row)) {
            return Err(format!("the store still lists as without a vector a message given one in this run, after {done}"));
        }
        let (rows, texts): (Vec<i64>, Vec<String>) = todo.into_iter().unzip();
        let texts = passages(texts);
        let mut vectors = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(CHUNK) {
            vectors.extend(embed(chunk)?);
        }
        if vectors.len() != rows.len() {
            return Err(format!("the model gave {} vectors for {} messages", vectors.len(), rows.len()));
        }
        let pairs: Vec<(i64, Vec<f32>)> = rows.into_iter().zip(vectors).collect();
        let written = broker.shell_write(MAIL, corr, OPERATION, |conn| {
            let n = mail_store::put_vectors(conn, MODEL, &pairs).map_err(|e| e.to_string())?;
            Ok((n, n))
        })?;
        done += written;
        progress(done);
    }
}

/// One chunk through the loaded model, after every waiting search.
fn chunk(texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
    while WAITING.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut guard = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let model = guard.as_mut().ok_or("the model of meaning is not loaded")?;
    model.vectors(texts)
}

/// The vector of a question. It waits at most for the chunk the indexer is computing; `None` while the model is being
/// loaded or downloaded by the indexer, or before its files were ever downloaded: a search never waits on those.
///
/// # Errors
/// The model failed to load or to read the question.
pub(crate) fn query(text: &str) -> Result<Option<Vec<f32>>, String> {
    if LOADING.load(Ordering::SeqCst) {
        return Ok(None);
    }
    struct Waiting;
    impl Drop for Waiting {
        fn drop(&mut self) {
            WAITING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    WAITING.fetch_add(1, Ordering::SeqCst);
    let _waiting = Waiting;
    let mut guard = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        if !downloaded() || LOADING.load(Ordering::SeqCst) {
            return Ok(None);
        }
        *guard = Some(load()?);
    }
    let Some(model) = guard.as_mut() else { return Ok(None) };
    Ok(model.vectors(&[format!("query: {}", text.trim())])?.into_iter().next())
}

/// The vectors of stored texts other than the mail (the Instagram posts), [`CHUNK`] at a time after every waiting search;
/// loads the model when nothing loaded it yet.
///
/// # Errors
/// The model failed to load or to read a text.
pub(crate) fn passage_vectors(texts: Vec<String>) -> Result<Vec<Vec<f32>>, String> {
    {
        let mut guard = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(load()?);
        }
    }
    let texts = passages(texts);
    let mut out = Vec::with_capacity(texts.len());
    for c in texts.chunks(CHUNK) {
        out.extend(chunk(c)?);
    }
    Ok(out)
}

/// The vector of a question about stored texts (`query: `), loading the model when needed.
///
/// # Errors
/// The model failed to load or to read the question.
pub(crate) fn query_vector(text: &str) -> Result<Vec<f32>, String> {
    let mut guard = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        *guard = Some(load()?);
    }
    let model = guard.as_mut().ok_or("the model of meaning is not loaded")?;
    model.vectors(&[format!("query: {}", text.trim())])?.into_iter().next().ok_or_else(|| "the model gave no vector".to_owned())
}

/// While the indexer runs: the vectors written and the messages it began with.
pub(crate) fn indexing() -> Option<(u64, u64)> {
    RUNNING.load(Ordering::SeqCst).then(|| (DONE.load(Ordering::SeqCst), TOTAL.load(Ordering::SeqCst)))
}

struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        LOADING.store(false, Ordering::SeqCst);
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// How many kept messages have no vector yet.
pub(crate) fn pending(broker: &Broker) -> Result<u64, String> {
    broker.shell_read(MAIL, |conn| mail_store::unembedded_count(conn, MODEL).map_err(|e| e.to_string()))
}

/// Starts the indexer on a thread of its own and returns at once: nothing is read on the caller's thread. It computes the
/// vectors the kept mail lacks and ends; a run cut short (the application closed) goes on from the same place at the next
/// start, since every written batch is kept. `quiet` says nothing to Lumi unless there is work (the start of the
/// application).
pub(crate) fn start(app: &AppHandle, quiet: bool) -> String {
    let Some(broker) = app.try_state::<Arc<Broker>>().map(|b| Arc::clone(&b)) else {
        return "This application's stores are not ready.".to_owned();
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        let (done, total) = indexing().unwrap_or_default();
        return format!("The mail is being indexed by meaning in the background ({done} of {total}); nothing waits on it.");
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("mail-meaning".into()).spawn(move || {
        let _running = Running;
        let notify = |text: String, done: bool| {
            let _ = app.emit_to("lumi", "mail-import", json!({ "text": text, "done": done }));
        };
        let todo = match pending(&broker) {
            Ok(0) => return,
            Ok(n) => n,
            Err(why) => return notify(format!("The mail could not be indexed by meaning: {why}."), true),
        };
        DONE.store(0, Ordering::SeqCst);
        TOTAL.store(todo, Ordering::SeqCst);
        let started = chrono::Utc::now();
        let corr = format!("mail-embed-{}", started.timestamp());
        let first = if downloaded() { "" } else { " The model (multilingual-e5-small, about 470 MB) is downloaded first, once." };
        notify(format!("Indexing {todo} messages by meaning in the background.{first} Searches go by words until it ends."), false);
        let loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner).is_some();
        if !loaded {
            // Loaded outside the lock: a search meanwhile goes by words instead of waiting on a load or a download.
            LOADING.store(true, Ordering::SeqCst);
            let model = load();
            LOADING.store(false, Ordering::SeqCst);
            match model {
                Ok(model) => *LOADED.lock().unwrap_or_else(PoisonError::into_inner) = Some(model),
                Err(why) => return notify(format!("The search by meaning could not start: {why}."), true),
            }
        }
        let mut said = 0u64;
        let result = embed_all(&broker, chunk, &corr, |done| {
            DONE.store(done, Ordering::SeqCst);
            if done - said >= 2_000 {
                said = done;
                notify(format!("Indexed by meaning: {done} of {todo} messages."), false);
            }
        });
        let took = (chrono::Utc::now() - started).num_seconds();
        match result {
            Ok(n) => {
                notify(format!("Indexed by meaning: {n} messages in {} min; searches now go by words and by meaning.", took / 60), true)
            }
            Err(why) => {
                notify(format!("The indexing by meaning stopped: {why}. What was indexed stays; /mail meaning goes on from there."), true)
            }
        }
    });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        return "The indexing by meaning could not be started.".to_owned();
    }
    if quiet {
        String::new()
    } else {
        "Indexing the kept mail by meaning in the background; nothing waits on it, and searches go by words until it ends.".to_owned()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    /// A stand-in model: a text's vector says whether it speaks of interviews, of jobs, or of neither.
    struct Words(usize);

    impl Embed for Words {
        fn vectors(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.0 += 1;
            Ok(texts
                .iter()
                .map(|t| {
                    assert!(t.starts_with("passage: "), "{t}");
                    let t = t.to_lowercase();
                    vec![f32::from(u8::from(t.contains("interview"))), f32::from(u8::from(t.contains("job"))), 0.1]
                })
                .collect())
        }
    }

    fn message(id: &str, at: i64, subject: &str) -> mail_store::Message {
        mail_store::Message {
            message_id: id.into(),
            received_at: at,
            from_address: "x@y.z".into(),
            from_name: String::new(),
            reply_to: None,
            subject: subject.into(),
            body: String::new(),
            labels: Vec::new(),
            unsubscribe: false,
            spf: "pass".into(),
            dkim: "pass".into(),
            dmarc: "pass".into(),
            class: "other".into(),
            source: "t.mbox".into(),
        }
    }

    #[test]
    fn every_kept_message_gets_one_vector_and_a_second_run_computes_nothing() {
        let folder = TestFolder::new("meaning");
        let broker = broker_in(folder.0.join("data"));
        broker
            .shell_write(MAIL, "t", "put", |conn| {
                let n = mail_store::put(
                    conn,
                    &[message("a@x", 1, "Umbrella interview"), message("b@x", 2, "Five new jobs"), message("c@x", 3, "Dinner")],
                )
                .map_err(|e| e.to_string())?;
                Ok((n, n))
            })
            .unwrap();
        let mut model = Words(0);
        let mut heard = Vec::new();
        assert_eq!(embed_all(&broker, |t| model.vectors(t), "t", |n| heard.push(n)).unwrap(), 3);
        assert_eq!(heard, [3]);
        assert_eq!(pending(&broker).unwrap(), 0);
        assert_eq!(embed_all(&broker, |t| model.vectors(t), "t", |_| ()).unwrap(), 0);
        assert_eq!(model.0, 1, "the second run asked the model nothing");
        let near =
            broker.shell_read(MAIL, |conn| mail_store::nearest(conn, MODEL, &[1.0, 0.0, 0.1], 1).map_err(|e| e.to_string())).unwrap();
        assert_eq!(near[0].0.message_id, "a@x");
    }
}
