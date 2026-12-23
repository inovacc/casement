//! The knowledge base of a video, made by the platform (`/kb video <address> [language]`, `/kb status [id]`; BACKLOG
//! B-102 slice 1, BUGS `B-video-kb-by-hand`; operator, 2026-12-08: "verifica con la herramienta de navegador todas las tools que él usa para
//! viabilizar eso. Tráelas para acá y hazlo").
//!
//! The same path the media tool's video knowledge-base tool takes (its `video_summary.rs`),
//! with the pieces the media tool uses:
//!
//! 1. **The file**: the media tool's own extractor (shared submodule, crate `ytdlp`, feature `net`) resolves a YouTube address; its
//!    picture and sound streams are downloaded and joined into one file in the job's folder ([`fetch`]). No browser, no cookie.
//! 2. **The platform**: the reference shell's client (`platformknowledge`): the price estimate (free, recorded, never a gate), the
//!    upload in parts, the knowledge job with the frames read ([`platformknowledge::Toggle`]), polled at the pace the
//!    platform asks, and the result ZIP.
//! 3. **What is kept**: the ZIP unpacked under [`root`]`\<video id>\kb\` (`kb.json`, `kb.md`, the frames), and
//!    `job.json` beside it: state, stage, estimate, what the platform charged, the error. The video file is removed when
//!    the job ends, however it ends.
//!
//! What leaves this computer: the video (public on its site) and nothing of the person. The JSON calls are recorded by
//! the outbound collector (`outbound.rs`); the parts and the ZIP are not, they are the video and the result themselves.
//!
//! # Not covered
//!
//! A YouTube address is resolved by the media tool's extractor; a stream whose address needs YouTube's signature is refused (the
//! media tool resolves it in its service crate). `/kb video "<path>"` sends a recording on a local drive of this computer
//! (.mp4, .mkv, .webm, .mov, .m4a, .mp3, .wav; up to [`MAX_MEDIA`]) as it is: it is read part by part and never moved, copied or
//! removed, and when the job ends well its `kb.md` is kept as an item of the source `meeting` (`knowledge::keep_meeting`).
//! A job still running when Casement closes is taken up at the next start ([`take_up`]): it is not sent again.
//! Instagram and a meeting joined live are later slices of B-102. The page's captions are not sent as the job's transcript
//! reference.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use platformknowledge::{Client, JobRequest, PlatformError, Toggle};
use serde_json::{json, Value};
use tauri::AppHandle;

/// Where the bases are kept, one folder per video id: `kb\video` under the data root (`paths.rs`; `D:\casement\kb\video` on the
/// operator's machine). A job's folder is created with its first write.
pub(crate) fn root() -> PathBuf {
    crate::paths::data(&["kb", "video"])
}
/// The most one job may cost, sent to the platform as its ceiling (operator, 2026-12-08: "sube el techo a $5"). Not a
/// budget: the estimate and the charge are recorded. Measured the same day on one video of 15 minutes with the frames
/// read: `10.00` was refused as above the organization's cap per job; twice the estimate (`1.10` for `0.548458`) was
/// accepted and reached before the job ended, so the estimate is not a base for the ceiling; `5.00` was refused too.
/// The organization's cap per job, read by the operator that day, is `3.00`: the ceiling is that cap.
const MAX_PRICE_USD: &str = "3.00";

/// An error's text with every web address cut to its host: a file address carries this machine's network address and
/// a signature, and neither belongs in `job.json` or in a status line.
pub(crate) fn without_addresses(text: &str) -> String {
    text.split(' ')
        .map(|word| match word.strip_prefix("https://").or_else(|| word.strip_prefix("http://")) {
            Some(rest) => format!("https://{}/…", rest.split(['/', '?']).next().unwrap_or("")),
            None => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}
/// A job that has not ended by now is given up (the media tool's limit).
const JOB_TIMEOUT: Duration = Duration::from_secs(90 * 60);
/// The most one member of the result is unpacked.
const MAX_MEMBER: u64 = 256 * 1024 * 1024;
/// The wait between two status calls when the platform names none.
const POLL: Duration = Duration::from_secs(10);

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn folder(id: &str) -> PathBuf {
    root().join(id)
}

/// The folder of a job that starts: made when missing, and its `kb` result folder emptied. A job reaches a start only when it is not
/// `done` (`already`), so a `kb` folder there is the partial output of an attempt that ended mid-way, never mixed with the new one
/// (Codex review of pull request 23). Nothing outside the job's folder is touched.
fn fresh_folder(id: &str) -> Result<PathBuf, String> {
    let dir = folder(id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    match std::fs::remove_dir_all(dir.join("kb")) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(dir),
        Err(e) => Err(format!("the result folder of an earlier attempt could not be emptied: {e}")),
    }
}

/// Writes `job.json`: the one record of a job, replaced whole at every step.
fn save(dir: &Path, record: &Value) {
    let staged = dir.join("job.json.part");
    if std::fs::write(&staged, serde_json::to_vec_pretty(record).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&staged, dir.join("job.json"));
    }
}

/// The record of the job in `dir`, when there is one that can be read.
fn recorded(dir: &Path) -> Option<Value> {
    std::fs::read_to_string(dir.join("job.json")).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// The platform's word for why a job ended badly, as a sentence that says whether sending it again makes sense.
fn reason(kind: &str) -> String {
    match kind {
        "invalid_input" => "it does not take this file".to_owned(),
        "budget_exceeded" => format!("it reached the most one job may cost, {MAX_PRICE_USD} USD"),
        "interrupted" => "it stopped before the end; it can be sent again".to_owned(),
        _ => "it could not process the recording and did not say why; sending it again is charged again".to_owned(),
    }
}

/// Writes what an ended job cost into its `job.json`, then says whether it ended well. The write comes first: a failed job is
/// charged too, and after an error [`spawn_job`] reads the record again from the file, not from memory.
fn settle(dir: &Path, record: &mut Value, status: &platformknowledge::JobStatus) -> Result<(), String> {
    if let Some(actual) = &status.actual {
        record["charged_usd"] = json!(actual.price_usd);
        save(dir, record);
    }
    if status.state == "done" {
        return Ok(());
    }
    let kind = status.error_kind.as_deref().unwrap_or_default();
    Err(format!("the platform ended the job as {}: {} ({kind})", status.state, reason(kind)))
}

/// A language tag the platform takes (`es`, `pt-BR`): letters and `-`, 2 to 12 characters.
pub(crate) fn language(word: &str) -> Option<&str> {
    let ok = (2..=12).contains(&word.len()) && word.chars().all(|c| c.is_ascii_alphabetic() || c == '-') && !word.starts_with('-');
    ok.then_some(word)
}

fn client<T: platformknowledge::Transport>(app: &AppHandle, transport: T) -> Result<Client<T>, String> {
    let secret = crate::credential::PlatformCredential::new().secret().ok_or("no platform credential")?;
    let credential = platformknowledge::Credential::new(&secret).ok_or("the platform credential is not usable")?;
    let cfg = crate::platform_config::path(app).ok().map(|p| crate::platform_config::read(&p)).unwrap_or_default();
    let base = cfg.base_address.filter(|a| !a.is_empty()).unwrap_or_else(|| platformknowledge::DEFAULT_BASE_URL.to_owned());
    Ok(Client::new(transport, &base, credential))
}

/// Unpacks the result into `dest`, each member under its own enclosed name; a member that would leave `dest` is skipped.
pub(crate) fn unpack(bytes: &[u8], dest: &Path) -> Result<usize, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("the result is not a ZIP: {e}"))?;
    let mut written = 0usize;
    for i in 0..zip.len() {
        let member = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = member.enclosed_name() else { continue };
        let target = dest.join(name);
        if member.is_dir() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = std::fs::File::create(&target).map_err(|e| e.to_string())?;
        std::io::copy(&mut member.take(MAX_MEMBER), &mut out).map_err(|e| e.to_string())?;
        written += 1;
    }
    Ok(written)
}

/// The tallest picture worth sending (the media tool's `TARGET_HEIGHT`).
const TARGET_HEIGHT: i64 = 480;
/// One range of a YouTube stream and its deadline (the media tool's `YOUTUBE_CHUNK_BYTES` and `YOUTUBE_CHUNK_DEADLINE`).
const CHUNK: u64 = 10 * 1024 * 1024;
const CHUNK_DEADLINE: Duration = Duration::from_secs(120);

fn direct(format: &ytdlp::youtube::YoutubeFormat) -> Result<&str, String> {
    match (&format.url, format.is_directly_playable()) {
        (Some(url), true) => Ok(url),
        _ => Err("the stream's address needs YouTube's signature, which this slice does not resolve".to_owned()),
    }
}

/// The video as one file with sound and picture: `(bytes, height)`.
///
/// YouTube serves most videos as a picture stream and a sound stream (measured 2026-12-08: 18 formats, 18 adaptive, for
/// the first video asked). They are joined into one file, a stream copy, by the shared crate `mux` (`shared/media`,
/// the media tool's own libav join moved there). A progressive format, when there is one and no pair, is taken as it is.
fn fetch(
    http: &ytdlp::http::HttpClient,
    video: &ytdlp::youtube::YoutubeVideo,
    dir: &Path,
    file: &Path,
) -> Result<(u64, Option<i64>), String> {
    let headers = ytdlp::networking::HTTPHeaderDict::new();
    let Some(pair) = ytdlp::youtube::best_adaptive_pair(video, TARGET_HEIGHT) else {
        let format = ytdlp::youtube::best_progressive(video)
            .ok_or_else(|| format!("YouTube offered no usable format ({}; {})", video.playability_status, video.attempts.join(", ")))?;
        let size = http.download_to_file_chunked(direct(format)?, file, &headers, CHUNK, CHUNK_DEADLINE)?;
        return Ok((size, format.height));
    };
    let (picture, sound) = (dir.join(format!("picture.{}", pair.container)), dir.join(format!("sound.{}", pair.container)));
    let joined = (|| {
        http.download_to_file_chunked(direct(pair.video)?, &picture, &headers, CHUNK, CHUNK_DEADLINE)?;
        http.download_to_file_chunked(direct(pair.audio)?, &sound, &headers, CHUNK, CHUNK_DEADLINE)?;
        mux::merge(&picture, &sound, file).map_err(|e| format!("the streams could not be joined: {e}"))?;
        std::fs::metadata(file).map(|m| m.len()).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&picture);
    let _ = std::fs::remove_file(&sound);
    joined.map(|size| (size, pair.video.height))
}

/// The whole job for one video, on the calling thread. Every step replaces `job.json`.
fn run(app: &AppHandle, id: &str, address: &str, lang: Option<&str>) -> Result<Value, String> {
    let dir = fresh_folder(id)?;
    let mut record = json!({"id": id, "address": address, "started": now(), "state": "running", "stage": "video"});
    save(&dir, &record);

    // 1. the file, by the media tool's extractor
    let http = ytdlp::http::HttpClient::new(Some(Duration::from_secs(600)))?;
    let video = ytdlp::youtube::extract_video(&http, id)?;
    let file = dir.join("video.mp4");
    let (size, height) = fetch(&http, &video, &dir, &file)?;
    let duration = video.duration_seconds.and_then(|s| u64::try_from(s).ok()).unwrap_or(0);
    record["title"] = json!(video.title);
    record["author"] = json!(video.author);
    record["duration_seconds"] = json!(duration);
    record["size_bytes"] = json!(size);
    record["height"] = json!(height);
    record["stage"] = json!("estimate");
    save(&dir, &record);

    let media = Upload { file: &file, size, duration, content_type: "video/mp4", remove_after_upload: true };
    process(app, &dir, &mut record, &media, lang)?;
    Ok(record)
}

/// The file a job sends and what is known of it.
struct Upload<'a> {
    /// The file read part by part.
    file: &'a Path,
    size: u64,
    /// Seconds; 0 when unknown, in which case no price estimate is asked.
    duration: u64,
    content_type: &'a str,
    /// Whether `file` is removed once the upload is complete: true for a file this module made, never for a person's recording.
    remove_after_upload: bool,
}

/// Steps 2 to 5 of a job, on the calling thread: the estimate, the upload of `media`, the knowledge job, the result unpacked under
/// `dir\kb`. Every step replaces `job.json` from `record`.
fn process(app: &AppHandle, dir: &Path, record: &mut Value, media: &Upload, lang: Option<&str>) -> Result<(), String> {
    let (file, size, duration) = (media.file, media.size, media.duration);
    let inner = || platformknowledge::http::ReqwestTransport::new().map_err(|e| e.to_string());
    let calls = client(app, crate::outbound::Recording { inner: inner()?, purpose: "knowledge.video" })?;
    let transfer = client(app, inner()?)?;

    // 2. the estimate: recorded, never a gate
    if duration > 0 {
        match calls.estimate(duration, size) {
            Ok(price) => record["estimate_usd"] = json!(price.price_usd),
            Err(e) => record["estimate_error"] = json!(e.to_string()),
        }
    }
    record["stage"] = json!("upload");
    save(dir, record);

    // 3. the upload, part by part
    let upload = platformknowledge::fresh_operation_id("casement-kb-up").map_err(|e| e.to_string())?;
    let plan = calls.start_upload(&upload, size, media.content_type).map_err(|e| e.to_string())?;
    let part = usize::try_from(plan.part_size).map_err(|_| "the part size does not fit")?;
    if part == 0 || part > MAX_PART {
        return Err(format!("the platform named a part size of {part} bytes; 1 to {MAX_PART} are taken"));
    }
    let mut source = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut buffer = vec![0u8; part];
    for n in 1..=plan.part_count {
        let mut filled = 0usize;
        while filled < part {
            let read = source.read(&mut buffer[filled..]).map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            filled += read;
        }
        transfer.put_part(&upload, n, &buffer[..filled]).map_err(|e| format!("part {n}: {e}"))?;
        record["parts_sent"] = json!(n);
        record["parts"] = json!(plan.part_count);
        save(dir, record);
    }
    calls.complete_upload(&upload).map_err(|e| e.to_string())?;
    drop(source);
    if media.remove_after_upload {
        let _ = std::fs::remove_file(file);
    }

    // 4. the job, with the frames read
    let job = platformknowledge::fresh_operation_id("casement-kb-job").map_err(|e| e.to_string())?;
    let request = JobRequest {
        upload_id: upload,
        max_price_usd: MAX_PRICE_USD.to_owned(),
        output_language: lang.map(str::to_owned),
        adaptive_evidence_extraction: Some(Toggle { enabled: true }),
        ..JobRequest::default()
    };
    // Written before it is asked for: from here on the job may exist there and be charged, whatever happens to this process.
    record["platform_job_id"] = json!(job);
    record["stage"] = json!("job");
    save(dir, record);
    let started = calls.start_job(&job, &request).map_err(|e| {
        // A refusal is an answer: no job was made. After anything else it may be there.
        if !e.is_transient() && !matches!(e, PlatformError::Malformed | PlatformError::Transport(_)) {
            record["platform_job_id"] = Value::Null;
            save(dir, record);
        }
        e.to_string()
    })?;
    follow(app, dir, record, &job, started.poll_after_seconds)
}

/// The sentence for a job that could not be asked for. When the platform no longer has it, its id is dropped and a new one may be
/// sent; otherwise the id stays, and asking for the same video again goes on with it ([`begin`]).
fn lost(dir: &Path, record: &mut Value, e: &PlatformError) -> String {
    if matches!(e, PlatformError::NoJob | PlatformError::Expired) {
        record["platform_job_id"] = Value::Null;
        save(dir, record);
        return format!("{e}; it can be sent again");
    }
    format!("{e}; the job may still be there, and asking for this video again goes on with it")
}

/// The end of steps 4 and 5, for a job the platform already has: asked for until it ends, then its result unpacked. It is paid for
/// by now, so a network that fails for a moment is waited out.
fn follow(app: &AppHandle, dir: &Path, record: &mut Value, job: &str, first_wait: Option<u64>) -> Result<(), String> {
    let inner = || platformknowledge::http::ReqwestTransport::new().map_err(|e| e.to_string());
    let calls = client(app, crate::outbound::Recording { inner: inner()?, purpose: "knowledge.video" })?;
    let clock = Instant::now();
    let mut wait = first_wait.map_or(POLL, Duration::from_secs);
    let status = loop {
        std::thread::sleep(wait.clamp(Duration::from_secs(2), Duration::from_secs(120)));
        let status = match calls.job(job) {
            Ok(status) => status,
            Err(e) if e.is_transient() && clock.elapsed() <= JOB_TIMEOUT => continue,
            Err(e) => return Err(lost(dir, record, &e)),
        };
        record["platform_state"] = json!(status.state);
        record["platform_stage"] = json!(status.stage);
        save(dir, record);
        if status.is_final() {
            break status;
        }
        if clock.elapsed() > JOB_TIMEOUT {
            return Err("the job did not end in 90 minutes; asking for this video again goes on with it".to_owned());
        }
        wait = status.poll_after_seconds.map_or(POLL, Duration::from_secs);
    };
    settle(dir, record, &status)?;

    // 5. the result
    record["stage"] = json!("result");
    save(dir, record);
    let bytes = client(app, inner()?)?.download(job).map_err(|e| lost(dir, record, &e))?;
    let files = unpack(&bytes, &dir.join("kb"))?;
    record["files"] = json!(files);
    record["zip_bytes"] = json!(bytes.len());
    Ok(())
}

/// What `/kb video` was asked to send.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    /// A YouTube address (or whatever was typed in its place, which `start` refuses when it is not one).
    YouTube { address: String, lang: Option<String> },
    /// A recording on this computer, by its absolute path.
    Local { path: PathBuf, lang: Option<String> },
}

/// The language word of `/kb video`, when there is one: `None` for no word, the error sentence for a word that is not a tag.
fn language_word(word: Option<&str>) -> Result<Option<String>, String> {
    match word {
        Some(w) => Ok(Some(language(w).ok_or("The language is a tag such as `es` or `pt-BR`.")?.to_owned())),
        None => Ok(None),
    }
}

/// The arguments after the word `video`: an address or a path (a path with spaces is written between double quotes), then an
/// optional language. An absolute path is a local recording; anything else is taken for a YouTube address.
fn video_arguments(rest: &str) -> Result<Target, String> {
    let rest = rest.trim();
    if rest.is_empty() {
        return Err(USAGE.to_owned());
    }
    let (first, tail) = if rest.starts_with('"') {
        crate::kb_files::split_path(rest).ok_or("The path's closing quote is missing.")?
    } else {
        let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        (word.to_owned(), tail)
    };
    let mut words = tail.split_whitespace();
    let lang = language_word(words.next())?;
    if words.next().is_some() {
        return Err(USAGE.to_owned());
    }
    if Path::new(&first).is_absolute() {
        Ok(Target::Local { path: PathBuf::from(first), lang })
    } else {
        Ok(Target::YouTube { address: first, lang })
    }
}

/// The content type of a recording by its extension (ASCII case-insensitive), or the sentence naming the extensions that can be sent.
fn media_type(path: &Path) -> Result<&'static str, String> {
    let extension = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("mp4") => Ok("video/mp4"),
        Some("mkv") => Ok("video/x-matroska"),
        Some("webm") => Ok("video/webm"),
        Some("mov") => Ok("video/quicktime"),
        Some("m4a") => Ok("audio/mp4"),
        Some("mp3") => Ok("audio/mpeg"),
        Some("wav") => Ok("audio/wav"),
        _ => Err("Only .mp4, .mkv, .webm, .mov, .m4a, .mp3 and .wav recordings can be sent.".to_owned()),
    }
}

/// The most bytes of one recording that is sent.
const MAX_MEDIA: u64 = 2 * 1024 * 1024 * 1024;

/// A recording of `len` bytes can be sent: not empty, at most [`MAX_MEDIA`].
fn check_media_size(len: u64) -> Result<(), String> {
    if len == 0 {
        return Err("The file is empty.".to_owned());
    }
    if len > MAX_MEDIA {
        return Err(format!("The file is larger than {} GiB, the most that is sent.", MAX_MEDIA / (1024 * 1024 * 1024)));
    }
    Ok(())
}

/// The id of the job of a local recording: `file-` and 16 hex characters of the SHA-256 of its lower-cased path, size and modified
/// time. The same file unchanged gives the same id; the path is not recoverable from it.
fn local_id(path: &Path, size: u64, modified: Option<i64>) -> String {
    use sha2::{Digest, Sha256};
    let text = format!("{}|{}|{}", path.to_string_lossy().to_lowercase(), size, modified.unwrap_or(0));
    let digest = Sha256::digest(text.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("file-{hex}")
}

/// Checks a local recording before any job starts and answers `(size, modified as Unix seconds, content type)`. Each refusal is one
/// sentence and does not quote the path.
fn local_file(path: &Path) -> Result<(u64, Option<i64>, &'static str), String> {
    let content_type = media_type(path)?;
    if !crate::kb_files::on_local_drive(path) {
        return Err("Only a file on a local drive of this computer can be sent.".to_owned());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "There is no file at that path.".to_owned())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("That path is not a regular file.".to_owned());
    }
    check_media_size(meta.len())?;
    let modified =
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).and_then(|d| i64::try_from(d.as_secs()).ok());
    Ok((meta.len(), modified, content_type))
}

/// The whole job for a recording on this computer, on the calling thread. The recording is read part by part and never changed,
/// moved or removed; when the job ends well its `kb.md` is kept as an item of the source `meeting`, and neither outcome of that keep
/// fails the job (`kept` or `keep_error` in `job.json`).
fn run_local(
    app: &AppHandle,
    id: &str,
    path: &Path,
    size: u64,
    modified: Option<i64>,
    content_type: &str,
    lang: Option<&str>,
) -> Result<Value, String> {
    let dir = fresh_folder(id)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut record = json!({"id": id, "file": name, "started": now(), "state": "running", "stage": "estimate", "size_bytes": size});
    // For `take_up`: what the keep needs when another process ends this job.
    record["path"] = json!(path);
    record["modified"] = json!(modified);
    save(&dir, &record);
    let media = Upload { file: path, size, duration: 0, content_type, remove_after_upload: false };
    process(app, &dir, &mut record, &media, lang)?;
    keep(app, &dir, &mut record, path, modified);
    Ok(record)
}

/// Keeps the `kb.md` of a recording's result as an item of the source `meeting`, and writes into `record` how that went.
fn keep(app: &AppHandle, dir: &Path, record: &mut Value, path: &Path, modified: Option<i64>) {
    match std::fs::read_to_string(dir.join("kb").join("kb.md")) {
        Ok(text) => match crate::knowledge::keep_meeting(app, path, &text, modified) {
            Ok(sentence) => record["kept"] = json!(sentence),
            Err(e) => record["keep_error"] = json!(e),
        },
        Err(_) => record["keep_error"] = json!("the result holds no kb.md"),
    }
}

/// The platform's id of a job it was not heard to end badly, with its result not here yet: it may be running or over there, and it
/// is paid for. `None` when there is none, so a new one may be sent.
fn open_job(record: &Value) -> Option<&str> {
    let ended = matches!(record["platform_state"].as_str(), Some("failed" | "refused"));
    record["platform_job_id"].as_str().filter(|_| record["state"] != "done" && !ended)
}

/// Goes on with the job of `record` where it was left: it is asked for until it ends, and nothing is sent or charged again.
fn resume(app: &AppHandle, claim: Claim, mut record: Value) -> Result<(), String> {
    let dir = folder(&claim.0);
    record["state"] = json!("running");
    record["error"] = Value::Null;
    record["ended"] = Value::Null;
    save(&dir, &record);
    spawn_job(app, claim, true, move |app| {
        let job = open_job(&record).map(str::to_owned);
        let job = job.ok_or("Casement closed before the platform had this job, so nothing was charged; send it again")?;
        follow(app, &dir, &mut record, &job, None)?;
        if let Some(path) = record["path"].as_str().map(PathBuf::from) {
            let modified = record["modified"].as_i64();
            keep(app, &dir, &mut record, &path, modified);
        }
        Ok(record)
    })
}

/// Called once when Casement starts: the jobs that were running when it closed go on.
pub(crate) fn take_up(app: &AppHandle) {
    for entry in std::fs::read_dir(root()).into_iter().flatten().flatten() {
        // The claim comes before the reading: a request for the same video finds it taken.
        let Some(claim) = Claim::take(&entry.file_name().to_string_lossy()) else { continue };
        let Some(record) = recorded(&entry.path()).filter(|r| r["state"] == "running") else { continue };
        if let Err(e) = resume(app, claim, record) {
            eprintln!("video_kb: a job left running was not taken up: {e}");
        }
    }
}

/// The platform's id of a failed job whose record does not say what it cost: until 2026-12-23 that was lost.
fn uncharged(record: &Value) -> Option<&str> {
    record["platform_job_id"].as_str().filter(|_| record["state"] == "failed" && record["charged_usd"].is_null())
}

/// Writes what a failed job cost into its record when it is missing there, from what `ask` answers for the job.
fn ask_charge(
    dir: &Path,
    record: &mut Value,
    ask: impl FnOnce(&str) -> Result<platformknowledge::JobStatus, String>,
) -> Result<(), String> {
    let Some(job) = uncharged(record) else { return Ok(()) };
    if let Some(actual) = ask(job)?.actual {
        record["charged_usd"] = json!(actual.price_usd);
        save(dir, record);
    }
    Ok(())
}

/// The state and price of `job`, asked of the platform. Asking is free.
fn asked(app: &AppHandle, job: &str) -> Result<platformknowledge::JobStatus, String> {
    let inner = platformknowledge::http::ReqwestTransport::new().map_err(|e| e.to_string())?;
    client(app, crate::outbound::Recording { inner, purpose: "knowledge.video" })?.job(job).map_err(|e| e.to_string())
}

/// The claim of `id` when a new job may start for it, or the sentence that answers instead: it is being made, it is kept already, or
/// the platform has a job of it that was not heard to end, which goes on.
fn begin(app: &AppHandle, id: &str) -> Result<Result<Claim, String>, String> {
    let Some(claim) = Claim::take(id) else { return Ok(Err(format!("The knowledge base of {id} is already being made."))) };
    let dir = folder(id);
    let Some(record) = recorded(&dir) else { return Ok(Ok(claim)) };
    if record["state"] == "done" {
        return Ok(Err(format!("The knowledge base of {id} is already kept in {}.", dir.join("kb").display())));
    }
    if open_job(&record).is_none() {
        return Ok(Ok(claim));
    }
    resume(app, claim, record)?;
    Ok(Err(format!("The platform has a job of {id} already. Casement asks for it, and nothing is sent or charged again. `/kb status {id}` says where it is.")))
}

/// `/kb video <address | path> [language]`: starts the job on a thread of its own and answers at once. A local recording is checked
/// first, so a refusal is answered before any thread starts.
fn start(app: &AppHandle, target: Target) -> Result<String, String> {
    match target {
        Target::YouTube { address, lang } => {
            let id = ytdlp::youtube_misc::extract_id(&address)
                .map_err(|_| "That is not a YouTube video address. Only YouTube is brought so far (BACKLOG B-102).".to_owned())?;
            let claim = match begin(app, &id)? {
                Ok(claim) => claim,
                Err(said) => return Ok(said),
            };
            let thread_id = id.clone();
            spawn_job(app, claim, true, move |app| run(app, &thread_id, &address, lang.as_deref()))?;
            Ok(format!("Making the knowledge base of {id} on the platform. `/kb status {id}` says where it is."))
        }
        Target::Local { path, lang } => {
            let (size, modified, content_type) = local_file(&path)?;
            let id = local_id(&path, size, modified);
            let claim = match begin(app, &id)? {
                Ok(claim) => claim,
                Err(said) => return Ok(said),
            };
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let thread_id = id.clone();
            spawn_job(app, claim, false, move |app| run_local(app, &thread_id, &path, size, modified, content_type, lang.as_deref()))?;
            Ok(format!("Sending {name} to the platform's knowledge job. `/kb status {id}` says where it is."))
        }
    }
}

/// The largest upload part taken from the platform's plan: the buffer of one part is held in memory.
const MAX_PART: usize = 256 * 1024 * 1024;

/// The ids of the jobs this process is running. `begin` reads `job.json`, which a second request can read before the first
/// thread writes it (Codex review of pull request 23); the claim is taken under this lock, so one id runs once.
static RUNNING: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// A job id held in [`RUNNING`] while its thread lives; dropping it, on success, failure or panic, frees the id.
struct Claim(String);

impl Claim {
    /// The claim of `id`, or `None` when this process already runs it.
    fn take(id: &str) -> Option<Self> {
        let mut running = RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        running.insert(id.to_owned()).then(|| Self(id.to_owned()))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.0);
    }
}

/// Runs `work` on a thread named `video-kb` and writes the job's end into its `job.json` (`done`, or `failed` with the error; a
/// panic of `work` is a failure too, so the record never stays `running`). `remove_video` removes the `video.mp4` this module made
/// in the job's folder; it is false for a person's recording, which no code of the thread removes. `claim` is held until the end.
fn spawn_job(
    app: &AppHandle,
    claim: Claim,
    remove_video: bool,
    work: impl FnOnce(&AppHandle) -> Result<Value, String> + Send + 'static,
) -> Result<(), String> {
    let (app, thread_id) = (app.clone(), claim.0.clone());
    std::thread::Builder::new()
        .name("video-kb".into())
        .spawn(move || {
            let _claim = claim;
            let dir = folder(&thread_id);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&app)))
                .unwrap_or_else(|_| Err("the job's thread stopped on an internal error".to_owned()))
                .map_err(|e| without_addresses(&e));
            if remove_video {
                let _ = std::fs::remove_file(dir.join("video.mp4"));
            }
            let record = match outcome {
                Ok(mut r) => {
                    r["state"] = json!("done");
                    r["ended"] = json!(now());
                    r
                }
                Err(e) => {
                    let mut r = recorded(&dir).unwrap_or_else(|| json!({"id": thread_id}));
                    r["state"] = json!("failed");
                    r["error"] = json!(e);
                    r["ended"] = json!(now());
                    r
                }
            };
            let _ = std::fs::create_dir_all(&dir);
            save(&dir, &record);
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn line_of(v: &Value) -> String {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_owned();
    let mut line = format!("{} · {}", text("id"), text("state"));
    if v["state"] == "running" {
        line.push_str(&format!(" · {}", text("stage")));
        if let (Some(sent), Some(all)) = (v["parts_sent"].as_u64(), v["parts"].as_u64()) {
            line.push_str(&format!(" {sent}/{all}"));
        }
        if !text("platform_state").is_empty() {
            line.push_str(&format!(" · platform: {}", text("platform_state")));
        }
    }
    for (label, key) in [("estimate USD", "estimate_usd"), ("charged USD", "charged_usd"), ("error", "error")] {
        if !text(key).is_empty() {
            line.push_str(&format!(" · {label} {}", text(key)));
        }
    }
    if let Some(files) = v["files"].as_u64() {
        line.push_str(&format!(" · {files} files"));
    }
    if !text("title").is_empty() {
        line.push_str(&format!(" · {}", text("title")));
    }
    if !text("kept").is_empty() {
        line.push_str(" · kept");
    }
    if !text("keep_error").is_empty() {
        line.push_str(&format!(" · not kept: {}", text("keep_error")));
    }
    line
}

/// `/kb status [id]`: one line per job, from its `job.json`. For one job, a cost its record lacks is asked of the platform.
fn status(app: &AppHandle, id: Option<&str>) -> String {
    if let Some(id) = id {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return "That is not a video id.".to_owned();
        }
        let dir = folder(id);
        let Some(mut record) = recorded(&dir) else { return format!("No knowledge base of {id} was started.") };
        let charge = ask_charge(&dir, &mut record, |job| asked(app, job));
        let line = line_of(&record);
        return match charge {
            Ok(()) => line,
            Err(e) => format!("{line} · what it cost could not be asked: {}", without_addresses(&e)),
        };
    }
    let mut lines: Vec<String> =
        std::fs::read_dir(root()).into_iter().flatten().flatten().filter_map(|e| recorded(&e.path())).map(|v| line_of(&v)).collect();
    lines.sort();
    if lines.is_empty() {
        "No video knowledge base was started.".to_owned()
    } else {
        lines.join("\n")
    }
}

const USAGE: &str = "Use `/kb video <YouTube address | \"path of a recording\"> [language]` or `/kb status [id]`.";

#[tauri::command]
pub(crate) async fn kb_run(args: String, app: AppHandle) -> Result<String, String> {
    let mut words = args.split_whitespace();
    match words.next() {
        Some("video") => {
            let rest = args.trim_start().strip_prefix("video").unwrap_or("");
            let target = video_arguments(rest)?;
            tauri::async_runtime::spawn_blocking(move || start(&app, target)).await.map_err(|e| e.to_string())?
        }
        Some("status") => {
            let id = words.next().map(str::to_owned);
            tauri::async_runtime::spawn_blocking(move || status(&app, id.as_deref())).await.map_err(|e| e.to_string())
        }
        _ => Err(USAGE.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_language_is_a_short_tag_of_letters() {
        assert_eq!(language("es"), Some("es"));
        assert_eq!(language("pt-BR"), Some("pt-BR"));
        for bad in ["", "e", "-es", "es;rm", "abcdefghijklm", "e1"] {
            assert_eq!(language(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_result_is_unpacked_inside_its_folder_only() {
        let mut bytes = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("kb.json", options).unwrap();
            zip.write_all(b"{}").unwrap();
            zip.start_file("images/a.jpg", options).unwrap();
            zip.write_all(b"x").unwrap();
            zip.start_file("../escape.txt", options).unwrap();
            zip.write_all(b"no").unwrap();
            zip.finish().unwrap();
        }
        let dir = std::env::temp_dir().join(format!("casement-kb-test-{}", std::process::id()));
        let dest = dir.join("kb");
        assert_eq!(unpack(&bytes, &dest).unwrap(), 2);
        assert!(dest.join("kb.json").is_file() && dest.join("images").join("a.jpg").is_file());
        assert!(!dir.join("escape.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(unpack(b"not a zip", &dest).is_err());
    }

    #[test]
    fn an_error_keeps_the_host_of_an_address_and_nothing_after_it() {
        let said =
            without_addresses("download https://rr2.example.com/videoplayback?ip=2804%3A7f0&sig=AE0 returned HTTP 403 for bytes from 0");
        assert_eq!(said, "download https://rr2.example.com/… returned HTTP 403 for bytes from 0");
        assert_eq!(without_addresses("no address here"), "no address here");
    }
    /// The answer the platform gave for a meeting on 2026-12-22: failed, and charged.
    #[test]
    fn a_failed_job_keeps_what_it_cost_in_its_file() {
        let dir = std::env::temp_dir().join(format!("casement-kb-settle-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let status: platformknowledge::JobStatus = serde_json::from_value(json!({
            "job_id": "casement-kb-job-1", "state": "failed", "error_kind": "processing_error", "actual": {"price_usd": "0.064527"}
        }))
        .unwrap();
        let mut record = json!({"id": "file-1", "state": "running"});
        let said = settle(&dir, &mut record, &status);
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("job.json")).unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let said = said.unwrap_err();
        assert!(said.starts_with("the platform ended the job as failed: ") && said.ends_with("(processing_error)"), "{said}");
        assert!(said.contains("charged again"), "{said}");
        assert_eq!(kept["charged_usd"], "0.064527");
    }

    #[test]
    fn only_a_failed_job_that_does_not_say_its_cost_is_asked_about() {
        let failed = json!({"state": "failed", "platform_job_id": "casement-kb-job-1"});
        assert_eq!(uncharged(&failed), Some("casement-kb-job-1"));
        for known in [
            json!({"state": "failed", "platform_job_id": "casement-kb-job-1", "charged_usd": "0.06"}),
            json!({"state": "running", "platform_job_id": "casement-kb-job-1"}),
            json!({"state": "failed"}),
        ] {
            assert_eq!(uncharged(&known), None, "{known}");
        }
    }

    /// A charge asked for later is written in the file, and one already there is not asked for.
    #[test]
    fn a_charge_asked_for_later_is_kept_in_the_file() {
        let dir = std::env::temp_dir().join(format!("casement-kb-charge-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut record = json!({"id": "file-1", "state": "failed", "platform_job_id": "casement-kb-job-1"});
        let said =
            |job: &str| Ok(serde_json::from_value(json!({"job_id": job, "state": "failed", "actual": {"price_usd": "0.02"}})).unwrap());
        ask_charge(&dir, &mut record, said).unwrap();
        let kept = recorded(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(kept.unwrap()["charged_usd"], "0.02");
        ask_charge(&dir, &mut record, |_| panic!("asked again")).unwrap();
    }

    /// Codex review of 2026-12-23: a question that failed made a job already paid for start again from nothing.
    #[test]
    fn a_job_not_heard_to_end_badly_goes_on() {
        let of = |state: &str, platform: Value| json!({"state": state, "platform_job_id": "casement-kb-job-1", "platform_state": platform});
        for left in
            [of("running", json!("running")), of("failed", json!("running")), of("failed", Value::Null), of("failed", json!("done"))]
        {
            assert_eq!(open_job(&left), Some("casement-kb-job-1"), "{left}");
        }
        for over in [of("done", json!("done")), of("failed", json!("failed")), of("failed", json!("refused")), json!({"state": "failed"})] {
            assert_eq!(open_job(&over), None, "{over}");
        }
    }

    #[test]
    fn a_status_line_names_the_stage_and_the_money() {
        let v = json!({"id": "abc", "state": "running", "stage": "upload", "parts_sent": 2, "parts": 5, "estimate_usd": "0.40"});
        assert_eq!(line_of(&v), "abc · running · upload 2/5 · estimate USD 0.40");
        let v = json!({"id": "abc", "state": "failed", "error": "no progressive format"});
        assert_eq!(line_of(&v), "abc · failed · error no progressive format");
    }

    #[test]
    fn a_status_line_says_whether_the_result_was_kept() {
        let v = json!({"id": "file-1", "state": "done", "files": 3, "kept": "Kept the minutes."});
        assert_eq!(line_of(&v), "file-1 · done · 3 files · kept");
        let v = json!({"id": "file-1", "state": "done", "keep_error": "the result holds no kb.md"});
        assert_eq!(line_of(&v), "file-1 · done · not kept: the result holds no kb.md");
    }

    fn youtube(address: &str, lang: Option<&str>) -> Target {
        Target::YouTube { address: address.to_owned(), lang: lang.map(str::to_owned) }
    }

    #[test]
    fn the_arguments_of_video_name_an_address_or_a_path_and_a_language() {
        assert_eq!(video_arguments("  "), Err(USAGE.to_owned()));
        assert_eq!(video_arguments("https://youtu.be/abc"), Ok(youtube("https://youtu.be/abc", None)));
        assert_eq!(video_arguments("https://youtu.be/abc es"), Ok(youtube("https://youtu.be/abc", Some("es"))));
        assert_eq!(video_arguments("https://youtu.be/abc e1"), Err("The language is a tag such as `es` or `pt-BR`.".to_owned()));
        assert_eq!(video_arguments("https://youtu.be/abc es extra"), Err(USAGE.to_owned()));
        assert_eq!(video_arguments("\"C:\\rec\\a b.mp4"), Err("The path's closing quote is missing.".to_owned()));
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_path_is_a_local_recording() {
        let local = |path: &str, lang: Option<&str>| Target::Local { path: PathBuf::from(path), lang: lang.map(str::to_owned) };
        assert_eq!(video_arguments("\"C:\\rec\\team call.mp4\""), Ok(local("C:\\rec\\team call.mp4", None)));
        assert_eq!(video_arguments("\"C:\\rec\\team call.mp4\" pt-BR"), Ok(local("C:\\rec\\team call.mp4", Some("pt-BR"))));
        assert_eq!(video_arguments("C:\\rec\\a.mp4"), Ok(local("C:\\rec\\a.mp4", None)));
        assert_eq!(video_arguments("C:\\rec\\a.mp4 es"), Ok(local("C:\\rec\\a.mp4", Some("es"))));
    }

    #[test]
    fn a_recording_type_comes_from_its_extension() {
        for (name, kind) in [
            ("a.mp4", "video/mp4"),
            ("a.mkv", "video/x-matroska"),
            ("a.webm", "video/webm"),
            ("a.mov", "video/quicktime"),
            ("a.m4a", "audio/mp4"),
            ("a.mp3", "audio/mpeg"),
            ("a.wav", "audio/wav"),
            ("A.MP4", "video/mp4"),
        ] {
            assert_eq!(media_type(Path::new(name)), Ok(kind), "{name}");
        }
        for bad in ["a", "a.txt", "mp4"] {
            assert!(media_type(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_recording_is_not_empty_and_not_above_the_limit() {
        assert!(check_media_size(0).is_err());
        assert!(check_media_size(1).is_ok());
        assert!(check_media_size(MAX_MEDIA).is_ok());
        assert!(check_media_size(MAX_MEDIA + 1).is_err());
    }

    #[test]
    fn a_local_id_follows_the_path_the_size_and_the_time() {
        let path = Path::new("C:\\rec\\a.mp4");
        let id = local_id(path, 10, Some(5));
        assert_eq!(id, local_id(path, 10, Some(5)));
        assert!(id.starts_with("file-"));
        assert_eq!(id.len(), 21);
        assert_ne!(id, local_id(path, 11, Some(5)));
        assert_ne!(id, local_id(path, 10, Some(6)));
        assert_ne!(id, local_id(path, 10, None));
    }

    #[test]
    fn one_id_is_claimed_once_until_its_claim_is_dropped() {
        let first = Claim::take("claim-test-a").expect("a free id is claimed");
        assert!(Claim::take("claim-test-a").is_none());
        let other = Claim::take("claim-test-b");
        assert!(other.is_some());
        drop(first);
        assert!(Claim::take("claim-test-a").is_some());
    }

    #[test]
    fn a_claim_is_freed_when_its_thread_panics() {
        let claim = Claim::take("claim-test-panic").expect("a free id is claimed");
        let joined = std::thread::spawn(move || {
            let _claim = claim;
            panic!("on purpose");
        })
        .join();
        assert!(joined.is_err());
        assert!(Claim::take("claim-test-panic").is_some());
    }
}
