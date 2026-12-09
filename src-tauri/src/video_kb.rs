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
//! Only YouTube. A stream whose address needs YouTube's signature is refused (the media tool resolves it in its service crate).
//! Instagram, an uploaded file and a meeting are later slices of B-102. The page's captions
//! are not sent as the job's transcript reference. Lumi does not search the kept base yet.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use platformknowledge::{Client, JobRequest, Toggle};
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

/// Writes `job.json`: the one record of a job, replaced whole at every step.
fn save(dir: &Path, record: &Value) {
    let staged = dir.join("job.json.part");
    if std::fs::write(&staged, serde_json::to_vec_pretty(record).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&staged, dir.join("job.json"));
    }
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
    let dir = folder(id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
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
    save(&dir, &record);

    // 3. the upload, part by part
    let upload = platformknowledge::fresh_operation_id("casement-kb-up").map_err(|e| e.to_string())?;
    let plan = calls.start_upload(&upload, size, "video/mp4").map_err(|e| e.to_string())?;
    let part = usize::try_from(plan.part_size).map_err(|_| "the part size does not fit")?;
    if part == 0 {
        return Err("the platform named a part size of zero".to_owned());
    }
    let mut source = std::fs::File::open(&file).map_err(|e| e.to_string())?;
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
        save(&dir, &record);
    }
    calls.complete_upload(&upload).map_err(|e| e.to_string())?;
    drop(source);
    let _ = std::fs::remove_file(&file);

    // 4. the job, with the frames read
    let job = platformknowledge::fresh_operation_id("casement-kb-job").map_err(|e| e.to_string())?;
    let request = JobRequest {
        upload_id: upload,
        max_price_usd: MAX_PRICE_USD.to_owned(),
        output_language: lang.map(str::to_owned),
        adaptive_evidence_extraction: Some(Toggle { enabled: true }),
        ..JobRequest::default()
    };
    let started = calls.start_job(&job, &request).map_err(|e| e.to_string())?;
    record["platform_job_id"] = json!(started.job_id);
    record["stage"] = json!("job");
    save(&dir, &record);
    let clock = Instant::now();
    let mut wait = started.poll_after_seconds.map_or(POLL, Duration::from_secs);
    let status = loop {
        std::thread::sleep(wait.clamp(Duration::from_secs(2), Duration::from_secs(120)));
        let status = calls.job(&job).map_err(|e| e.to_string())?;
        record["platform_state"] = json!(status.state);
        record["platform_stage"] = json!(status.stage);
        save(&dir, &record);
        if status.is_final() {
            break status;
        }
        if clock.elapsed() > JOB_TIMEOUT {
            return Err("the job did not end in 90 minutes".to_owned());
        }
        wait = status.poll_after_seconds.map_or(POLL, Duration::from_secs);
    };
    if let Some(actual) = &status.actual {
        record["charged_usd"] = json!(actual.price_usd);
    }
    if status.state != "done" {
        return Err(format!("the platform ended the job as {} ({})", status.state, status.error_kind.unwrap_or_default()));
    }

    // 5. the result
    record["stage"] = json!("result");
    save(&dir, &record);
    let bytes = transfer.download(&job).map_err(|e| e.to_string())?;
    let files = unpack(&bytes, &dir.join("kb"))?;
    record["files"] = json!(files);
    record["zip_bytes"] = json!(bytes.len());
    Ok(record)
}

/// `/kb video <address> [language]`: starts the job on a thread of its own and answers at once.
fn start(app: &AppHandle, address: &str, lang: Option<&str>) -> Result<String, String> {
    let id = ytdlp::youtube_misc::extract_id(address)
        .map_err(|_| "That is not a YouTube video address. Only YouTube is brought so far (BACKLOG B-102).".to_owned())?;
    let dir = folder(&id);
    if let Some(v) = std::fs::read_to_string(dir.join("job.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        match v["state"].as_str() {
            Some("running") => {
                return Ok(format!("The knowledge base of {id} is already being made (stage: {}).", v["stage"].as_str().unwrap_or("?")))
            }
            Some("done") => return Ok(format!("The knowledge base of {id} is already kept in {}.", dir.join("kb").display())),
            _ => {}
        }
    }
    let (app, address, lang, thread_id) = (app.clone(), address.to_owned(), lang.map(str::to_owned), id.clone());
    std::thread::Builder::new()
        .name("video-kb".into())
        .spawn(move || {
            let dir = folder(&thread_id);
            let outcome = run(&app, &thread_id, &address, lang.as_deref()).map_err(|e| without_addresses(&e));
            let _ = std::fs::remove_file(dir.join("video.mp4"));
            let record = match outcome {
                Ok(mut r) => {
                    r["state"] = json!("done");
                    r["ended"] = json!(now());
                    r
                }
                Err(e) => {
                    let mut r = std::fs::read_to_string(dir.join("job.json"))
                        .ok()
                        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                        .unwrap_or_else(|| json!({"id": thread_id}));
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
    Ok(format!("Making the knowledge base of {id} on the platform. `/kb status {id}` says where it is."))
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
    line
}

/// `/kb status [id]`: one line per job, from its `job.json`.
fn status(id: Option<&str>) -> String {
    let read = |dir: &Path| std::fs::read_to_string(dir.join("job.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Some(id) = id {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return "That is not a video id.".to_owned();
        }
        return read(&folder(id)).map_or_else(|| format!("No knowledge base of {id} was started."), |v| line_of(&v));
    }
    let mut lines: Vec<String> =
        std::fs::read_dir(root()).into_iter().flatten().flatten().filter_map(|e| read(&e.path())).map(|v| line_of(&v)).collect();
    lines.sort();
    if lines.is_empty() {
        "No video knowledge base was started.".to_owned()
    } else {
        lines.join("\n")
    }
}

const USAGE: &str = "Use `/kb video <YouTube address> [language]` or `/kb status [video id]`.";

#[tauri::command]
pub(crate) async fn kb_run(args: String, app: AppHandle) -> Result<String, String> {
    let mut words = args.split_whitespace();
    match words.next() {
        Some("video") => {
            let address = words.next().ok_or(USAGE)?.to_owned();
            let lang = match words.next() {
                Some(w) => Some(language(w).ok_or("The language is a tag such as `es` or `pt-BR`.")?.to_owned()),
                None => None,
            };
            tauri::async_runtime::spawn_blocking(move || start(&app, &address, lang.as_deref())).await.map_err(|e| e.to_string())?
        }
        Some("status") => {
            let id = words.next().map(str::to_owned);
            Ok(status(id.as_deref()))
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
    #[test]
    fn a_status_line_names_the_stage_and_the_money() {
        let v = json!({"id": "abc", "state": "running", "stage": "upload", "parts_sent": 2, "parts": 5, "estimate_usd": "0.40"});
        assert_eq!(line_of(&v), "abc · running · upload 2/5 · estimate USD 0.40");
        let v = json!({"id": "abc", "state": "failed", "error": "no progressive format"});
        assert_eq!(line_of(&v), "abc · failed · error no progressive format");
    }
}
