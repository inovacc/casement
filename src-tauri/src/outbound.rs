//! The outbound collector: everything Casement sends to the cloud, kept on this machine for debugging (operator,
//! 2026-11-25: "un sistema de colector de debugger donde colectaba absolutamente todos los datos que iban para la nube,
//! imágenes y todo eso"). the reference shell had the embryo (`src-tauri/src/model_log.rs`: one log line per model call while its
//! Debugger is on, no body, no answer, no image); this keeps the whole exchange.
//!
//! Every request that leaves through one of Casement's own clients is recorded: `https.rs` (`HttpsPost`, every Lumi
//! round) and the platform client of `consent.rs` ([`Recording`]). Each exchange gets a folder under [`folder`]
//! (`<day>/<time>-<n>-<purpose>/`) holding:
//! - `request.json` or `request.bin`: the body exactly as sent;
//! - `response.json` or `response.bin`: the body exactly as received;
//! - `image-<n>.<ext>`: each image, PDF or audio carried inside either body (a `data:` address, or an object with
//!   `mime_type`/`mimeType` and base64 `data`), decoded, or the body itself when it is one;
//! - `exchange.json`: when, what for, method, address, headers, operation id, duration, status or failure, sizes, and
//!   where in the body each image was.
//!
//! and one line in `index.jsonl`, which `/outbound` in the panel reads.
//!
//! The credential is never written: its header is recorded by name with [`REDACTED`], and any header named like a
//! credential is too. What the pages of the tabs load themselves (the sites' own traffic) is not Casement's sending and
//! is not recorded. Nothing is deleted: the folder grows until the person clears it. It is on unless the file
//! `outbound\.off` exists (`/outbound off`). A recording that cannot be written never fails the request; it is counted
//! and `/outbound` says so.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

/// Where the collector writes: `outbound` under the data root (`paths.rs`; `D:\casement\outbound` on the operator's machine).
/// `record_in` makes each exchange's own folder, parents included.
pub(crate) fn folder() -> PathBuf {
    crate::paths::data(&["outbound"])
}
pub(crate) const REDACTED: &str = "[credential, not recorded]";
const INDEX: &str = "index.jsonl";
const OFF: &str = ".off";
/// A base64 text shorter than this is never taken for a file.
const SMALLEST: usize = 64;

static SEQ: AtomicU64 = AtomicU64::new(0);
static UNWRITTEN: AtomicU64 = AtomicU64::new(0);
static APPEND: Mutex<()> = Mutex::new(());

/// One exchange with the cloud.
pub(crate) struct Exchange<'a> {
    /// What it was for: `lumi.infer`, `decide.consent`…
    pub purpose: &'a str,
    pub method: &'a str,
    pub url: &'a str,
    /// The headers as sent; a credential's value is replaced here before anything is written.
    pub headers: Vec<(String, String)>,
    pub operation_id: Option<&'a str>,
    pub request: &'a [u8],
    pub started: chrono::DateTime<chrono::Utc>,
    pub elapsed: Duration,
    pub status: Option<u16>,
    pub response: Option<&'a [u8]>,
    /// Why no answer came.
    pub failure: Option<String>,
}

fn on_in(root: &Path) -> bool {
    !root.join(OFF).exists()
}

/// Records `x` under [`folder`] when the collector is on. Never fails the caller. A test run never writes there (the
/// tests of `https.rs` send through `HttpsPost`; found 2026-11-25 when four of them landed in the real folder).
pub(crate) fn record(x: &Exchange<'_>) {
    if cfg!(test) {
        return;
    }
    let root = folder();
    if on_in(&root) && record_in(&root, x).is_err() {
        UNWRITTEN.fetch_add(1, Ordering::Relaxed);
    }
}

/// Whether a header carries a credential.
fn secret_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["authorization", "cookie", "api-key", "apikey", "token", "secret", "credential", "password"].iter().any(|w| n.contains(w))
}

fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).take(40).collect()
}

/// The extension of a media type.
fn extension(mime: &str) -> &'static str {
    match mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "application/pdf" => "pdf",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/webm" | "video/webm" => "webm",
        "video/mp4" | "audio/mp4" => "mp4",
        _ => "bin",
    }
}

/// The media type of bytes, by their first bytes; `None` when they are not a known file.
fn sniff(b: &[u8]) -> Option<&'static str> {
    let starts = |p: &[u8]| b.starts_with(p);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if starts(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if starts(b"GIF8") {
        Some("image/gif")
    } else if b.len() > 12 && starts(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.len() > 12 && starts(b"RIFF") && &b[8..12] == b"WAVE" {
        Some("audio/wav")
    } else if starts(b"%PDF-") {
        Some("application/pdf")
    } else if starts(b"ID3") {
        Some("audio/mpeg")
    } else {
        None
    }
}

/// A file found inside a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Carried {
    /// The JSON pointer of the text that held it, or `""` for the whole body.
    pub at: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

fn decode(text: &str) -> Option<Vec<u8>> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(&t)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&t))
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&t))
        .ok()
}

/// Every file a JSON body carries.
pub(crate) fn carried(value: &Value) -> Vec<Carried> {
    let mut out = Vec::new();
    walk(value, String::new(), &mut out);
    out
}

fn walk(value: &Value, at: String, out: &mut Vec<Carried>) {
    match value {
        Value::String(s) => {
            if let Some(rest) = s.strip_prefix("data:") {
                if let Some((head, data)) = rest.split_once(',') {
                    let mime = head.split(';').next().unwrap_or_default().to_owned();
                    let bytes = if head.ends_with(";base64") { decode(data) } else { Some(data.as_bytes().to_vec()) };
                    if let Some(bytes) = bytes {
                        out.push(Carried { at, mime, bytes });
                    }
                }
            } else if s.len() >= SMALLEST {
                // A long base64 text that decodes to a known file, wherever it is.
                if let Some(bytes) = decode(s).filter(|b| sniff(b).is_some()) {
                    let mime = sniff(&bytes).unwrap_or_default().to_owned();
                    out.push(Carried { at, mime, bytes });
                }
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                walk(v, format!("{at}/{i}"), out);
            }
        }
        Value::Object(map) => {
            let declared = map.get("mime_type").or_else(|| map.get("mimeType")).or_else(|| map.get("media_type")).and_then(Value::as_str);
            for (k, v) in map {
                let here = format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
                match (declared, k.as_str(), v.as_str()) {
                    (Some(mime), "data", Some(text)) if text.len() >= SMALLEST && !text.starts_with("data:") => {
                        if let Some(bytes) = decode(text) {
                            out.push(Carried { at: here, mime: mime.to_owned(), bytes });
                        }
                    }
                    _ => walk(v, here, out),
                }
            }
        }
        _ => {}
    }
}

/// The files of a body: those a JSON body carries, or the body itself when it is a file.
fn files_of(body: &[u8]) -> (bool, Vec<Carried>) {
    match serde_json::from_slice::<Value>(body) {
        Ok(v) => (true, carried(&v)),
        Err(_) => match sniff(body) {
            Some(mime) => (false, vec![Carried { at: String::new(), mime: mime.to_owned(), bytes: body.to_vec() }]),
            None => (false, Vec::new()),
        },
    }
}

/// Writes `x` under `root`; answers the exchange's folder.
pub(crate) fn record_in(root: &Path, x: &Exchange<'_>) -> std::io::Result<PathBuf> {
    let local = x.started.with_timezone(&chrono::Local);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = format!("{}-{:04}-{}", local.format("%H%M%S%3f"), n % 10_000, slug(x.purpose));
    let dir = root.join(local.format("%Y-%m-%d").to_string()).join(&name);
    std::fs::create_dir_all(&dir)?;

    let mut images = Vec::new();
    let mut body = |side: &str, bytes: &[u8]| -> std::io::Result<Value> {
        let (is_json, files) = files_of(bytes);
        let file = format!("{side}.{}", if is_json { "json" } else { "bin" });
        std::fs::write(dir.join(&file), bytes)?;
        for c in files {
            let f = format!("image-{}.{}", images.len() + 1, extension(&c.mime));
            std::fs::write(dir.join(&f), &c.bytes)?;
            images.push(json!({ "file": f, "in": side, "at": c.at, "mime": c.mime, "bytes": c.bytes.len() }));
        }
        Ok(json!({ "file": file, "bytes": bytes.len() }))
    };
    let request = body("request", x.request)?;
    let response = match x.response {
        Some(r) => body("response", r)?,
        None => Value::Null,
    };
    let headers: Vec<Value> = x.headers.iter().map(|(k, v)| json!([k, if secret_header(k) { REDACTED } else { v.as_str() }])).collect();
    let at = x.started.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let ms = u64::try_from(x.elapsed.as_millis()).unwrap_or(u64::MAX);
    let exchange = json!({
        "at": at, "purpose": x.purpose, "method": x.method, "url": x.url, "headers": headers,
        "operation_id": x.operation_id, "ms": ms, "status": x.status, "failure": x.failure,
        "request": request, "response": response, "images": images,
    });
    std::fs::write(dir.join("exchange.json"), serde_json::to_vec_pretty(&exchange).unwrap_or_default())?;

    let line = json!({
        "at": at, "purpose": x.purpose, "method": x.method, "url": x.url, "status": x.status, "failure": x.failure,
        "out": x.request.len(), "in": x.response.map_or(0, <[u8]>::len), "images": images.len(), "ms": ms,
        "folder": dir.strip_prefix(root).unwrap_or(&dir).to_string_lossy(),
    });
    let _held = APPEND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut index = std::fs::OpenOptions::new().create(true).append(true).open(root.join(INDEX))?;
    writeln!(index, "{line}")?;
    Ok(dir)
}

/// The last `n` lines of the index, newest last, and the totals.
pub(crate) fn recent_in(root: &Path, n: usize) -> Value {
    let text = std::fs::read_to_string(root.join(INDEX)).unwrap_or_default();
    let lines: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let (mut out, mut inn) = (0u64, 0u64);
    for l in &lines {
        out += l["out"].as_u64().unwrap_or(0);
        inn += l["in"].as_u64().unwrap_or(0);
    }
    let last = lines[lines.len().saturating_sub(n)..].to_vec();
    json!({
        "on": on_in(root), "folder": root.to_string_lossy(), "count": lines.len(), "sent_bytes": out, "received_bytes": inn,
        "unwritten": UNWRITTEN.load(Ordering::Relaxed), "last": last,
    })
}

/// `/outbound [n | on | off]` in the panel.
#[tauri::command]
pub(crate) fn outbound(args: Option<String>) -> Result<Value, String> {
    let root = folder();
    let arg = args.unwrap_or_default().trim().to_ascii_lowercase();
    match arg.as_str() {
        "off" => {
            std::fs::create_dir_all(&root).and_then(|()| std::fs::write(root.join(OFF), b"")).map_err(|e| e.to_string())?;
        }
        "on" if root.join(OFF).exists() => {
            std::fs::remove_file(root.join(OFF)).map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    let n = arg.parse::<usize>().unwrap_or(15).clamp(1, 500);
    Ok(recent_in(&root, n))
}

/// the reference shell's platform transport, recorded (`consent.rs`).
pub(crate) struct Recording<T> {
    pub inner: T,
    pub purpose: &'static str,
}

impl<T: platformknowledge::Transport> platformknowledge::Transport for Recording<T> {
    fn send(&self, request: &platformknowledge::Request<'_>) -> Result<platformknowledge::Response, platformknowledge::TransportError> {
        let started = chrono::Utc::now();
        let clock = std::time::Instant::now();
        let answer = self.inner.send(request);
        let body: &[u8] = match &request.body {
            platformknowledge::Body::Empty => &[],
            platformknowledge::Body::Json(b) => b,
            platformknowledge::Body::Bytes(b) => b,
        };
        let method = match request.method {
            platformknowledge::Method::Get => "GET",
            platformknowledge::Method::Post => "POST",
            platformknowledge::Method::Put => "PUT",
        };
        let mut headers = vec![("authorization".to_owned(), "Bearer".to_owned())];
        if let Some(op) = &request.operation_id {
            headers.push(("x-operation-id".to_owned(), op.clone()));
        }
        record(&Exchange {
            purpose: self.purpose,
            method,
            url: &request.url,
            headers,
            operation_id: request.operation_id.as_deref(),
            request: body,
            started,
            elapsed: clock.elapsed(),
            status: answer.as_ref().ok().map(|r| r.status),
            response: answer.as_ref().ok().map(|r| r.body.as_slice()),
            failure: answer.as_ref().err().map(ToString::to_string),
        });
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR-made-up-image-bytes-long-enough-to-count-as-one-file-0123456789";

    fn b64(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(b)
    }

    fn exchange<'a>(request: &'a [u8], response: Option<&'a [u8]>) -> Exchange<'a> {
        Exchange {
            purpose: "lumi.infer",
            method: "POST",
            url: "https://api.example.test/v1/run",
            headers: vec![("content-type".into(), "application/json".into()), ("Authorization".into(), "Bearer made-up".into())],
            operation_id: Some("op-1"),
            request,
            started: chrono::Utc::now(),
            elapsed: Duration::from_millis(12),
            status: response.map(|_| 200),
            response,
            failure: None,
        }
    }

    #[test]
    fn images_are_found_as_data_addresses_inline_data_and_bare_base64_never_in_short_texts() {
        let body = json!({
            "contents": [{"parts": [
                {"text": "hello"},
                {"inline_data": {"mime_type": "image/png", "data": b64(PNG)}},
            ]}],
            "shot": format!("data:image/png;base64,{}", b64(PNG)),
            "loose": b64(PNG),
            "short": "aGVsbG8=",
            "prose": "a long text that is not base64 at all, said in words and long enough to be looked at",
        });
        let found = carried(&body);
        let mut at: Vec<&str> = found.iter().map(|c| c.at.as_str()).collect();
        at.sort_unstable();
        assert_eq!(at, ["/contents/0/parts/1/inline_data/data", "/loose", "/shot"]);
        assert!(found.iter().all(|c| c.bytes == PNG && c.mime == "image/png"));
    }

    #[test]
    fn an_exchange_is_written_whole_with_its_images_and_never_its_credential() {
        let root = std::env::temp_dir().join(format!("casement-outbound-{}", rand::random::<u64>()));
        let request = serde_json::to_vec(&json!({"input": {"image": format!("data:image/png;base64,{}", b64(PNG))}})).unwrap();
        let dir = record_in(&root, &exchange(&request, Some(b"{\"ok\":true}"))).unwrap();
        assert_eq!(std::fs::read(dir.join("request.json")).unwrap(), request, "the body exactly as sent");
        assert_eq!(std::fs::read(dir.join("response.json")).unwrap(), b"{\"ok\":true}");
        assert_eq!(std::fs::read(dir.join("image-1.png")).unwrap(), PNG);
        let meta = std::fs::read_to_string(dir.join("exchange.json")).unwrap();
        assert!(!meta.contains("made-up"), "the credential is never written");
        assert!(meta.contains(REDACTED));
        // A raw image body is itself the file; a failure has no response.
        let mut failed = exchange(PNG, None);
        failed.failure = Some("the platform could not be reached".into());
        let second = record_in(&root, &failed).unwrap();
        assert_eq!(std::fs::read(second.join("image-1.png")).unwrap(), PNG);
        assert!(second.join("request.bin").exists() && !second.join("response.json").exists());
        let recent = recent_in(&root, 10);
        assert_eq!(recent["count"], 2);
        assert_eq!(recent["last"][0]["images"], 1);
        assert_eq!(recent["last"][1]["failure"], "the platform could not be reached");
        std::fs::write(root.join(OFF), b"").unwrap();
        assert_eq!(recent_in(&root, 1)["on"], false);
        let _ = std::fs::remove_dir_all(&root);
    }
}
