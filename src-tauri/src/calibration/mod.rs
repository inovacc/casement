//! The calibration lab: a loopback-only web server that hosts test pages (buttons, forms, captchas, backend calls, a clock-driven
//! page) which report what they received, so a run of the browser host is visible from both sides: what the page did, and what
//! the server saw.
//!
//! Ported from a host application's calibration lab. PROPOSED as test equipment for the example, not part of the Lumi
//! specification. Deviations from the source, named (each file names its own as well):
//! - the source served a byte-for-byte mirror of a third-party demo site beside the lab pages, with sessions, uploads, an
//!   autofill store and embedded assets. None of that came: only the lab pages, the captcha pages, the scheduler pages, the
//!   request log and the gate. `routes/`, `upstream/`, `assets.rs`, `page.rs` and `autofill.rs` are not here.
//! - the source ran as its own process and was supervised by the host's service; here it runs on its own thread with its own
//!   tokio runtime inside the example, started and stopped by the Tauri commands below. It is never started at launch.
//! - the source's product-prefixed path prefix is `/__lab/` and its product-prefixed operation-id header is `x-operation-id`.
//! - the source's `AppState` carried sessions and uploads for the mirrored site; here [`AppState`] holds only the request log,
//!   the lab's store and the captcha store (the source kept the captcha store in a process-wide static; here it is in the state,
//!   so two labs never share challenges).
//! - ids come from `rand` instead of the `uuid` crate; the cookie, session and static-asset code is not here.
//! - an index page at `/` is new: it lists every page with a line and a link.
//!
//! In Casement (docs/BACKLOG.md B-140): this module is the example's, copied from `shared/specs/lumi/example/browser-host` at the
//! submodule's pinned commit. Deviations here: the bench run that maps the lab's pages (`../bench.rs` of the example) did not come, so
//! `ensure_started` and the re-export of `BENCH_PAGES` are not here; the bench pages themselves are served. The panel's `/calibrate on`
//! opens the index in a Browser tab of its own (`app_open`), not in the selected page. `lab.rs` bounds the runs that hold a token (`MAX_RUNS`).
//!
//! Loopback only: the listener is bound to `127.0.0.1`, never `0.0.0.0`; port 0 is refused; the default port is 8530.
//! Everything is in memory; stopping the lab forgets it.

mod bench;
mod captcha;
mod gate;
mod lab;
mod request_log;
mod scheduler;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::middleware;
use axum::response::Html;
use axum::routing::get;
use axum::Router;
use rand::Rng;
use serde::Serialize;
use tauri::State;

/// The port the lab listens on when none is given.
pub const DEFAULT_PORT: u16 = 8530;
/// How long a stop waits for open connections to finish before the server thread is let go.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// How long a start waits for the listener to be bound.
const START_WAIT: Duration = Duration::from_secs(5);

/// What every page and endpoint shares: the request log, the lab's events and tokens, the captcha challenges.
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

struct Inner {
    log: request_log::RequestLog,
    lab: lab::LabStore,
    captcha: captcha::CaptchaStore,
}

impl AppState {
    pub fn new() -> Self {
        Self(Arc::new(Inner {
            log: request_log::RequestLog::new(),
            lab: lab::LabStore::default(),
            captcha: captcha::CaptchaStore::default(),
        }))
    }

    pub fn log(&self) -> &request_log::RequestLog {
        &self.0.log
    }

    pub fn lab(&self) -> &lab::LabStore {
        &self.0.lab
    }

    pub fn captcha(&self) -> &captcha::CaptchaStore {
        &self.0.captcha
    }
}

/// A 32-character random hex id (the source used a v4 UUID).
pub(crate) fn random_id() -> String {
    format!("{:032x}", rand::thread_rng().gen::<u128>())
}

const INDEX: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Calibration lab</title>\
<style>body{font:15px system-ui;margin:24px;max-width:46rem}li{margin:6px 0}</style></head><body>\
<h1>Calibration lab</h1>\
<p>Test pages served from this machine only. Each page takes <code>?run=&lt;label&gt;</code> and reports what happened on it; the \
server keeps it and answers one verdict per run.</p><ul>\
<li><a href=\"/__lab\">lab</a>: the index of the lab pages below</li>\
<li><a href=\"/__lab/actions\">actions</a>: approve, reject, a confirm dialog, a text field, a select and a checkbox; every interaction reports whether it was trusted</li>\
<li><a href=\"/__lab/seen\">seen</a>: whether the tab was visible and focused, which sections reached the viewport, frames per second</li>\
<li><a href=\"/__lab/gap\">gap</a>: a Confirm button that accepts only a trusted click that follows real pointer movement</li>\
<li><a href=\"/__lab/injection\">injection</a>: scripts and elements added to the page, new globals, wrapped native functions, CSP reports</li>\
<li><a href=\"/__lab/detect\">detect</a>: the automation signals a bot-detection script reads</li>\
<li><a href=\"/__lab/protected\">protected</a>: files that answer only with a bearer token kept in sessionStorage</li>\
<li><a href=\"/__lab/api\">api</a>: every kind of backend call: fetch, XHR, GraphQL, WebSocket attempt, event stream, beacon</li>\
<li><a href=\"/__lab/captcha\">captcha</a>: an image challenge and a distorted-text challenge, three answers each</li>\
<li><a href=\"/__lab/scheduler/ping?name=demo\">scheduler ping</a>: a page a routine visits; every visit is counted</li>\
<li><a href=\"/__lab/scheduler/changing?name=demo&amp;every=1\">scheduler changing</a>: a page whose content changes every N minutes</li>\
<li><a href=\"/__lab/scheduler/hits?name=demo\">scheduler hits</a>: the visits counted for a label, as JSON</li>\
<li><a href=\"/__lab/report?run=default\">report</a>: the verdict of a run, as JSON</li>\
<li><a href=\"/__lab/requests\">requests</a>: the last 2000 requests the server answered, as JSON (cookie and authorization values reduced to their length)</li>\
<li><a href=\"/__lab/bench\">bench</a>: pages that declare their own truth, for scoring what the host's map gives a model (data-truth-key on each element)</li>\n<li><a href=\"/__lab/permissions\">permissions</a>: buttons that ask for the camera, the microphone, the position, notifications, the clipboard, a new window and three downloads at once</li>\n<li><a href=\"/__lab/health\">health</a>: the server answers</li></ul></body></html>";

async fn index() -> Html<&'static str> {
    Html(INDEX)
}

/// The full router: the index, the request log, the lab pages, the captcha pages and the scheduler pages, with the record
/// middleware around all of them.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .merge(request_log::router())
        .merge(scheduler::router())
        .merge(lab::router())
        .merge(bench::router())
        .merge(captcha::router())
        .layer(middleware::from_fn_with_state(state.clone(), request_log::record_request))
        .with_state(state)
}

/// A port the lab may listen on, or the refusal.
pub fn validate_port(port: u16) -> Result<u16, String> {
    if port == 0 {
        return Err("the port must be 1 to 65535".to_owned());
    }
    Ok(port)
}

/// A running lab. Dropping it (or [`Handle::stop`]) asks the server to finish and clears the gate.
pub struct Handle {
    addr: SocketAddr,
    state: AppState,
    shutdown: tokio::sync::watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    pub fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Requests the server has answered since it started (the ring's size, at most 2000).
    pub fn requests(&self) -> usize {
        self.state.log().len()
    }

    /// Graceful stop: the listener closes at once, open requests get [`STOP_GRACE`] to finish, then the thread is let go.
    pub fn stop(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        gate::set_running_port(None);
        let _ = self.shutdown.send(true);
        if let Some(thread) = self.thread.take() {
            // The server thread ends within STOP_GRACE of the signal; wait for it a little longer than that.
            let deadline = std::time::Instant::now() + STOP_GRACE + Duration::from_secs(1);
            while !thread.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Starts the lab on `127.0.0.1:<port>` on its own thread and returns once the listener is bound.
pub fn start(port: u16) -> Result<Handle, String> {
    let port = validate_port(port)?;
    let state = AppState::new();
    let app = router(state.clone());
    let (shutdown, mut stop_signal) = tokio::sync::watch::channel(false);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<SocketAddr, String>>();

    let thread = std::thread::Builder::new()
        .name("calibration-lab".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("could not start the lab's runtime: {e}")));
                    return;
                }
            };
            runtime.block_on(async move {
                let addr = SocketAddr::from(([127, 0, 0, 1], port));
                let listener = match tokio::net::TcpListener::bind(addr).await {
                    Ok(l) => l,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("could not listen on {addr}: {e}")));
                        return;
                    }
                };
                let bound = listener.local_addr().unwrap_or(addr);
                let _ = ready_tx.send(Ok(bound));
                let mut graceful = stop_signal.clone();
                let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
                    let _ = graceful.wait_for(|stop| *stop).await;
                });
                // Graceful, but bounded: once the signal came, open connections get STOP_GRACE to finish.
                let bounded = async {
                    let _ = stop_signal.wait_for(|stop| *stop).await;
                    tokio::time::sleep(STOP_GRACE).await;
                };
                tokio::select! {
                    _ = std::future::IntoFuture::into_future(serve) => {}
                    _ = bounded => {}
                }
            });
            runtime.shutdown_background();
        })
        .map_err(|e| format!("could not start the lab's thread: {e}"))?;

    match ready_rx.recv_timeout(START_WAIT) {
        Ok(Ok(addr)) => {
            gate::set_running_port(Some(addr.port()));
            Ok(Handle { addr, state, shutdown, thread: Some(thread) })
        }
        Ok(Err(message)) => {
            let _ = thread.join();
            Err(message)
        }
        Err(_) => {
            let _ = shutdown.send(true);
            Err(format!("the lab did not answer on port {port} in time"))
        }
    }
}

// ---- the Tauri commands ---------------------------------------------------------------------------------------------

/// The lab's handle in managed state; empty until `calibrate_start`.
#[derive(Default)]
pub struct Lab(pub Mutex<Option<Handle>>);

#[derive(Serialize)]
pub struct Started {
    pub url: String,
}

#[derive(Serialize)]
pub struct Status {
    pub running: bool,
    pub url: Option<String>,
    pub requests: usize,
}

/// Starts the lab (on `port`, default 8530) and returns its address. Already running on the same port: the same address.
/// Already running on another port: refused, stop it first.
#[tauri::command]
pub async fn calibrate_start(port: Option<u16>, lab: State<'_, Lab>) -> Result<Started, String> {
    let mut slot = lab.0.lock().map_err(|_| "the calibration lab is unavailable".to_owned())?;
    if let Some(running) = slot.as_ref() {
        return match port {
            Some(asked) if asked != running.port() => {
                Err(format!("the calibration lab already runs on port {}: stop it before starting on {asked}", running.port()))
            }
            _ => Ok(Started { url: running.url() }),
        };
    }
    let handle = start(port.unwrap_or(DEFAULT_PORT))?;
    let url = handle.url();
    *slot = Some(handle);
    Ok(Started { url })
}

/// Stops the lab, if it runs; stopping a stopped lab is not an error.
#[tauri::command]
pub async fn calibrate_stop(lab: State<'_, Lab>) -> Result<(), String> {
    let handle = lab.0.lock().map_err(|_| "the calibration lab is unavailable".to_owned())?.take();
    if let Some(handle) = handle {
        handle.stop();
    }
    Ok(())
}

#[tauri::command]
pub async fn calibrate_status(lab: State<'_, Lab>) -> Result<Status, String> {
    let slot = lab.0.lock().map_err(|_| "the calibration lab is unavailable".to_owned())?;
    Ok(match slot.as_ref() {
        Some(h) => Status { running: true, url: Some(h.url()), requests: h.requests() },
        None => Status { running: false, url: None, requests: 0 },
    })
}

// ---- test support -----------------------------------------------------------------------------------------------------

/// A minimal HTTP/1.1 client over a TCP stream, so the tests drive the real server without another dependency.
#[cfg(test)]
pub(crate) mod testutil {
    use std::net::SocketAddr;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::{router, AppState};

    pub struct Reply {
        pub status: u16,
        /// The header block, lower-cased.
        pub headers: String,
        pub body: Vec<u8>,
    }

    impl Reply {
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.body).into_owned()
        }

        pub fn json(&self) -> serde_json::Value {
            serde_json::from_slice(&self.body).expect("the body is JSON")
        }
    }

    /// Serves a fresh lab on a free loopback port for the rest of the test.
    pub async fn serve() -> (SocketAddr, AppState) {
        let state = AppState::new();
        let app = router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (addr, state)
    }

    pub async fn send(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
        stream.write_all(request.as_bytes()).await.expect("write head");
        stream.write_all(body).await.expect("write body");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.expect("read");
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("a header block");
        let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
        let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).expect("a status line");
        let mut body = raw[split + 4..].to_vec();
        if head.contains("transfer-encoding: chunked") {
            body = unchunk(&body);
        }
        Reply { status, headers: head, body }
    }

    fn unchunk(mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(eol) = data.windows(2).position(|w| w == b"\r\n") {
            let size = usize::from_str_radix(String::from_utf8_lossy(&data[..eol]).trim(), 16).unwrap_or(0);
            if size == 0 {
                break;
            }
            let start = eol + 2;
            out.extend_from_slice(&data[start..start + size]);
            data = &data[start + size + 2..];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_zero_is_refused_and_the_default_is_allowed() {
        assert!(validate_port(0).is_err());
        assert_eq!(validate_port(DEFAULT_PORT), Ok(8530));
    }

    #[tokio::test]
    async fn the_index_lists_every_lab_page() {
        let (addr, _) = testutil::serve().await;
        let reply = testutil::send(addr, "GET", "/", &[], b"").await;
        assert_eq!(reply.status, 200);
        let html = reply.text();
        for link in [
            "/__lab/actions",
            "/__lab/seen",
            "/__lab/gap",
            "/__lab/injection",
            "/__lab/detect",
            "/__lab/protected",
            "/__lab/api",
            "/__lab/captcha",
        ] {
            assert!(html.contains(link), "the index lacks {link}");
        }
        assert!(!html.contains("http://") && !html.contains("https://"), "the index loads nothing from outside");
    }

    #[test]
    fn the_lab_starts_on_loopback_answers_and_stops() {
        let handle = start(free_port()).expect("start");
        assert!(handle.url().starts_with("http://127.0.0.1:"));
        let port = handle.port();
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
        handle.stop();
        assert!(gate::running_port().is_none());
    }

    /// A free loopback port, found by binding 0 and letting go.
    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port()
    }
}
