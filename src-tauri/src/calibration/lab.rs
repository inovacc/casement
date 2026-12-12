//! The lab pages: the server side of every action a host can perform on a page (approving, whether the page was seen, script
//! injection, script detection, backend calls). Every lab page takes `?run=<label>` and reports what happened on it to
//! `POST /__lab/event`; the server keeps those events plus what it saw itself (form posts, CSP reports, token checks) and
//! answers one verdict per run at `GET /__lab/report?run=<label>`.
//!
//! Ported from a host application's calibration lab. Deviations, named:
//! - renamed: the source's product-prefixed `<prefix>/lab/<page>` is `/__lab/<page>` (the prefix became `/__lab/` and the repeated
//!   `lab` segment was dropped); its product-prefixed operation-id header is `x-operation-id`; page titles say "Lab: <page>".
//! - the token of the `protected` page and the nonce of the `injection` page come from `rand` (a 32-character hex id) instead
//!   of the `uuid` crate.
//! - the source's `index` page of the lab and its link to the provider captchas are gone: the index is `/` (in `mod.rs`) and the
//!   provider widgets were dropped (see `captcha.rs`).
//! - the `gap` page's description no longer names the host product whose second input path covers it; the page and its checks
//!   are unchanged.
//! - the `ws` endpoint answers `501 Not Implemented`, as in the source: a WebSocket attempt is recorded, not served.
//! - the tests drive the real server through `testutil` instead of `tower`'s `oneshot`.
//!
//! Pages:
//!
//! - `actions`: Approve / Reject (a real form post the server records), a `confirm()` dialog, a text field, a select and a
//!   checkbox. Every interaction is reported with the event's `isTrusted`, the signal a site uses to tell a person's click
//!   from a scripted one.
//! - `seen`: whether the tab was visible and focused, for how long, which of its five sections reached the viewport, and how
//!   many animation frames ran per second (a background tab runs none).
//! - `injection`: scripts and elements added to the page, window globals that appeared after load, native functions that were
//!   wrapped (for example a `fetch` or `console` hook), and Content-Security-Policy violations (the page is served with a
//!   report-only policy that reports to `POST /__lab/csp-report`).
//! - `detect`: the checks bot-detection scripts run: `navigator.webdriver`, the DevTools console trick, plugins, languages,
//!   window geometry, focus, permissions consistency, the WebGL renderer, the user-agent, and the trust of clicks on its button.
//! - `protected`: a page that keeps a per-run token in `sessionStorage` and lists files served only with
//!   `Authorization: Bearer <token>`: the test bed for saving files an API guards.
//! - `gap`: a Confirm button that accepts only a trusted click that came after a real pointer path (fifteen trusted
//!   `pointermove`s in the two seconds before; three was met by stray movement and let a scripted click through), the check a
//!   behavioural bot detector makes. A scripted click is refused there; every attempt is reported with why it was accepted or
//!   refused.
//! - `api`: every kind of backend call (fetch, XHR, GraphQL, a WebSocket attempt, an event stream, a beacon, a lazy call); the
//!   server records each one it receives.
//!
//! Everything is in memory and loopback-only; a restart forgets it.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Mutex;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::request_log::now_unix_ms;
use super::{random_id, AppState};

/// Events kept across all runs; the oldest go first.
const MAX_EVENTS: usize = 5000;
/// Bytes of one event's `detail` kept (a page cannot fill memory through one report).
const MAX_DETAIL_BYTES: usize = 4096;
/// Files the protected page lists.
const PROTECTED_FILES: u32 = 3;
/// The most runs that hold a token of the protected page at once (see `LabStore::token`).
const MAX_RUNS: usize = 256;

#[derive(Clone, Debug, Serialize)]
pub struct LabEvent {
    pub ts_ms: u64,
    pub run: String,
    pub page: String,
    pub kind: String,
    /// `isTrusted` of the DOM event behind it, when there was one.
    pub trusted: Option<bool>,
    pub detail: Value,
    /// Who told the server: `page` (the page's own report) or `server` (what the server saw itself).
    pub source: &'static str,
    pub operation_id: Option<String>,
}

#[derive(Default)]
struct Inner {
    events: VecDeque<LabEvent>,
    tokens: HashMap<String, String>,
}

/// The lab's memory: its events and the protected page's per-run tokens.
#[derive(Default)]
pub struct LabStore(Mutex<Inner>);

impl LabStore {
    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut g = match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g)
    }

    fn push(&self, ev: LabEvent) {
        self.with(|i| {
            if i.events.len() >= MAX_EVENTS {
                i.events.pop_front();
            }
            i.events.push_back(ev);
        });
    }

    /// The token of a run, made at its first use. Deviation from the example (Casement, B-140): the runs with a token are bounded.
    /// At [`MAX_RUNS`] a new run label forgets every earlier token first, so a page that asks with endless labels cannot grow
    /// the store; a run forgotten that way gets a new token at its next use.
    fn token(&self, run: &str) -> String {
        self.with(|i| {
            if i.tokens.len() >= MAX_RUNS && !i.tokens.contains_key(run) {
                i.tokens.clear();
            }
            i.tokens.entry(run.to_string()).or_insert_with(random_id).clone()
        })
    }
}

/// A run label is short and plain so it can sit in a URL and be read back from a log.
pub fn run_label(raw: Option<&str>) -> String {
    let s: String = raw.unwrap_or("default").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
    if s.is_empty() {
        "default".into()
    } else {
        s
    }
}

/// The operation id a caller sent in `x-operation-id`, bounded.
pub fn op_id(headers: &HeaderMap) -> Option<String> {
    headers.get("x-operation-id").and_then(|v| v.to_str().ok()).map(|s| s.chars().take(80).collect())
}

fn bounded(v: Value) -> Value {
    let s = v.to_string();
    if s.len() <= MAX_DETAIL_BYTES {
        v
    } else {
        json!({"truncated": true, "head": s.chars().take(MAX_DETAIL_BYTES).collect::<String>()})
    }
}

fn server_event(state: &AppState, run: &str, page: &str, kind: &str, detail: Value, headers: &HeaderMap) {
    state.lab().push(LabEvent {
        ts_ms: now_unix_ms(),
        run: run.to_string(),
        page: page.to_string(),
        kind: kind.to_string(),
        trusted: None,
        detail: bounded(detail),
        source: "server",
        operation_id: op_id(headers),
    });
}

// ---- the shared page script --------------------------------------------------------------------------------

/// Every lab page loads this first: `lab.send(kind, detail, trusted)` reports one event to the server.
const LAB_JS: &str = r#"
const lab = (() => {
  const run = new URLSearchParams(location.search).get("run") || "default";
  const page = document.body.dataset.page;
  const send = (kind, detail, trusted) => {
    const body = JSON.stringify({run, page, kind, detail: detail || {}, trusted: trusted === undefined ? null : trusted});
    try { fetch("/__lab/event", {method: "POST", headers: {"content-type": "application/json"}, body, keepalive: true}); }
    catch (_) { navigator.sendBeacon && navigator.sendBeacon("/__lab/event", body); }
  };
  send("loaded", {visibility: document.visibilityState, focus: document.hasFocus(), referrer: document.referrer ? "set" : "none"});
  return {run, page, send};
})();
"#;

fn page(page: &str, title: &str, body: &str, script: &str, nonce: &str) -> String {
    let nonce_attr = if nonce.is_empty() { String::new() } else { format!(" nonce=\"{nonce}\"") };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font:15px system-ui;margin:24px}}section{{min-height:110vh;border-top:1px solid #8884;padding:12px}}\
         button{{margin:4px}}</style></head><body data-page=\"{page}\"><h1>{title}</h1>{body}\
         <script{nonce_attr}>{LAB_JS}{script}</script></body></html>"
    )
}

// ---- pages -----------------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
struct RunQuery {
    run: Option<String>,
    since: Option<u64>,
}

async fn index() -> Html<&'static str> {
    Html(
        "<!doctype html><title>Lab</title><h1>Lab</h1><p>Each page takes <code>?run=&lt;label&gt;</code>; \
         read the verdict at <code>/__lab/report?run=&lt;label&gt;</code>.</p><ul>\
         <li><a href=\"/__lab/actions\">actions</a>: approve, reject, dialog, form fields, isTrusted</li>\
         <li><a href=\"/__lab/seen\">seen</a>: visibility, focus, sections in view, frames per second</li>\
         <li><a href=\"/__lab/gap\">gap</a>: a click only a real mouse gives</li>\
         <li><a href=\"/__lab/injection\">injection</a>: added scripts, new globals, wrapped natives, CSP</li>\
         <li><a href=\"/__lab/detect\">detect</a>: automation signals a site can read</li>\
         <li><a href=\"/__lab/protected\">protected</a>: files behind a token kept in sessionStorage</li>\
         <li><a href=\"/__lab/api\">api</a>: every kind of backend call: fetch, XHR, GraphQL, WebSocket, SSE, beacon</li>\
         <li><a href=\"/__lab/captcha\">captcha</a>: image and text challenges</li>\
         <li><a href=\"/__lab/bench\">bench</a>: pages that declare their own truth (<code>data-truth-key</code>), for scoring a map (PROPOSED, spec/26 section 27.2)</li>\
         <li><a href=\"/__lab/permissions\">permissions</a>: buttons that ask for the camera, the microphone, the position, notifications, the clipboard, a new window and three downloads at once</li></ul>",
    )
}

/// The permissions page (PROPOSED, `spec/26` section 27.4, H-168): one button per kind of request a page can make. Each press
/// shows, and reports to the lab, whether the request was allowed or refused and with which error name, so a run shows what a
/// host's watchers did. Nothing here asks for more than the kind; the downloads are three made-up blobs.
async fn permissions() -> Html<String> {
    let body = "<p>Each button makes one request a page can make. The line under it says what happened.</p>\
<button id=\"camera\" type=\"button\">Request the camera</button>\
<button id=\"microphone\" type=\"button\">Request the microphone</button>\
<button id=\"position\" type=\"button\">Request the position</button>\
<button id=\"notifications\" type=\"button\">Request notifications</button>\
<button id=\"clipboard\" type=\"button\">Read the clipboard</button>\
<button id=\"window\" type=\"button\">Open a new window</button>\
<button id=\"downloads\" type=\"button\">Start three downloads at once</button>\
<pre id=\"out\"></pre>";
    let script = r#"
const out = document.getElementById("out");
const show = (kind, result) => { out.textContent += kind + ": " + result + "\n"; lab.send("permission", {kind, result}); };
const attempt = async (kind, request) => {
  try { await request(); show(kind, "allowed"); }
  catch (e) { show(kind, "refused " + ((e && e.name) || "error")); }
};
const on = (id, request) => document.getElementById(id).addEventListener("click", () => attempt(id, request));
on("camera", () => navigator.mediaDevices.getUserMedia({video: true}));
on("microphone", () => navigator.mediaDevices.getUserMedia({audio: true}));
on("position", () => new Promise((ok, no) => navigator.geolocation.getCurrentPosition(ok, (e) => no({name: "code " + e.code}))));
on("notifications", () => Notification.requestPermission().then((p) => { if (p !== "granted") throw {name: p}; }));
on("clipboard", () => navigator.clipboard.readText());
on("window", () => { const w = window.open("about:blank"); if (!w) throw {name: "no window"}; w.close(); });
on("downloads", async () => {
  for (let i = 0; i < 3; i++) {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob(["made-up file " + i]));
    a.download = "made-up-" + i + ".txt";
    document.body.appendChild(a); a.click(); a.remove();
  }
});
"#;
    Html(page("permissions", "Lab: permissions", body, script, ""))
}

async fn actions(Query(q): Query<RunQuery>) -> Html<String> {
    let run = run_label(q.run.as_deref());
    let body = format!(
        r#"<p>Approve or reject; the server records the decision and whether the click was trusted.</p>
<form id="decide" method="post" action="/__lab/approve">
  <input type="hidden" name="run" value="{run}"><input type="hidden" name="trusted" id="trusted" value="">
  <input id="note" name="note" placeholder="Note" autocomplete="off">
  <select id="reason" name="reason"><option value="">Reason…</option><option>ok</option><option>wrong</option></select>
  <label><input type="checkbox" id="sure" name="sure" value="yes"> I am sure</label>
  <button id="approve" name="decision" value="approve" type="submit">Approve</button>
  <button id="reject" name="decision" value="reject" type="submit">Reject</button>
</form>
<button id="confirmApprove" type="button">Confirm and approve</button>
<p><a id="next" href="/__lab/seen?run={run}">Next page</a></p>"#
    );
    let script = r#"
for (const id of ["approve", "reject", "confirmApprove", "next"]) {
  document.getElementById(id).addEventListener("click", (e) => {
    lab.send("click", {target: id}, e.isTrusted);
    document.getElementById("trusted").value = String(e.isTrusted);
  });
}
for (const id of ["note", "reason", "sure"]) {
  const el = document.getElementById(id);
  el.addEventListener("input", (e) => lab.send("input", {target: id, length: String(el.value).length, checked: !!el.checked}, e.isTrusted));
  el.addEventListener("change", (e) => lab.send("change", {target: id, value: String(el.type === "checkbox" ? el.checked : el.value).slice(0, 60)}, e.isTrusted));
}
document.getElementById("confirmApprove").addEventListener("click", () => {
  const t0 = performance.now();
  const ok = window.confirm("Approve this request?");
  lab.send("dialog", {type: "confirm", accepted: ok, ms_open: Math.round(performance.now() - t0)});
  if (ok) { document.getElementById("approve").click(); }
});
"#;
    Html(page("actions", "Lab: actions", &body, script, ""))
}

async fn gap(Query(q): Query<RunQuery>) -> Html<String> {
    let _ = run_label(q.run.as_deref());
    let body = r#"<p>Confirm accepts only a trusted click that follows real pointer movement over the page.</p>
<button id="confirm" type="button">Confirm</button>
<p id="state" role="status">Not confirmed</p>"#;
    let script = r#"
const moves = [];
document.addEventListener("pointermove", (e) => { if (e.isTrusted) { moves.push(performance.now()); if (moves.length > 50) moves.shift(); } });
document.getElementById("confirm").addEventListener("click", (e) => {
  const now = performance.now();
  const recent = moves.filter((t) => now - t <= 2000).length;
  const why = !e.isTrusted ? "untrusted click" : recent < 15 ? "no pointer movement before the click" : "";
  lab.send("gap_click", {accepted: why === "", why, moves: recent}, e.isTrusted);
  if (why === "") { document.getElementById("state").textContent = "Confirmed"; e.target.disabled = true; }
});
"#;
    Html(page("gap", "Lab: gap", body, script, ""))
}

async fn seen(Query(q): Query<RunQuery>) -> Html<String> {
    let _ = run_label(q.run.as_deref());
    let body = (1..=5).map(|i| format!("<section id=\"s{i}\"><h2>Section {i}</h2></section>")).collect::<String>();
    let script = r#"
const seenOnce = new Set();
const io = new IntersectionObserver((entries) => {
  for (const en of entries) if (en.isIntersecting && !seenOnce.has(en.target.id)) {
    seenOnce.add(en.target.id); lab.send("section_seen", {section: en.target.id});
  }
}, {threshold: 0.5});
document.querySelectorAll("section").forEach((s) => io.observe(s));
document.addEventListener("visibilitychange", () => lab.send("visibility", {state: document.visibilityState}));
window.addEventListener("focus", (e) => lab.send("focus", {}, e.isTrusted));
window.addEventListener("blur", (e) => lab.send("blur", {}, e.isTrusted));
window.addEventListener("scroll", (() => { let last = 0; return (e) => { const now = Date.now(); if (now - last > 1000) { last = now; lab.send("scroll", {y: Math.round(scrollY)}, e.isTrusted); } }; })(), {passive: true});
let frames = 0; const tick = () => { frames++; requestAnimationFrame(tick); }; requestAnimationFrame(tick);
let beats = 0;
const beat = setInterval(() => {
  lab.send("heartbeat", {visibility: document.visibilityState, focus: document.hasFocus(), fps: frames});
  frames = 0; if (++beats >= 120) clearInterval(beat);
}, 1000);
"#;
    Html(page("seen", "Lab: seen", &body, script, ""))
}

async fn injection(Query(q): Query<RunQuery>) -> Response {
    let _ = run_label(q.run.as_deref());
    let nonce = random_id();
    let body = "<p>This page watches itself: added scripts and elements, new globals, wrapped native functions and \
                CSP violations are reported to the server.</p><div id=\"canary\" data-secret=\"lab-canary\">canary</div>";
    let script = r#"
const baseline = new Set(Object.getOwnPropertyNames(window));
const natives = {
  "fetch": () => window.fetch, "XMLHttpRequest.open": () => XMLHttpRequest.prototype.open,
  "XMLHttpRequest.send": () => XMLHttpRequest.prototype.send, "console.log": () => console.log,
  "console.error": () => console.error, "history.pushState": () => history.pushState,
  "addEventListener": () => EventTarget.prototype.addEventListener, "createElement": () => document.createElement,
  "attachShadow": () => Element.prototype.attachShadow, "sendBeacon": () => navigator.sendBeacon,
  "Function.toString": () => Function.prototype.toString,
};
const isNative = (f) => { try { return typeof f === "function" && /\[native code\]/.test(Function.prototype.toString.call(f)); } catch (_) { return false; } };
const reported = new Set();
const once = (key, kind, detail) => { if (!reported.has(key)) { reported.add(key); lab.send(kind, detail); } };
const check = () => {
  for (const [name, get] of Object.entries(natives)) if (!isNative(get())) once("w:" + name, "native_wrapped", {name});
  for (const k of Object.getOwnPropertyNames(window)) if (!baseline.has(k)) once("g:" + k, "global_added", {name: k.slice(0, 80)});
};
new MutationObserver((muts) => {
  for (const m of muts) {
    for (const n of m.addedNodes) if (n.nodeType === 1) {
      const tag = n.tagName.toLowerCase();
      const src = n.getAttribute && (n.getAttribute("src") || "");
      once("n:" + tag + ":" + src + ":" + (n.id || ""), tag === "script" ? "script_added" : "element_added",
           {tag, src: src.slice(0, 120), id: (n.id || "").slice(0, 60), inline: tag === "script" && !src});
    }
    if (m.type === "attributes" && (m.target === document.documentElement || m.target === document.body))
      once("a:" + m.attributeName, "root_attribute", {element: m.target.tagName.toLowerCase(), name: m.attributeName});
  }
}).observe(document.documentElement, {childList: true, subtree: true, attributes: true});
document.addEventListener("securitypolicyviolation", (e) => lab.send("csp_violation_seen", {directive: e.violatedDirective, blocked: String(e.blockedURI).slice(0, 120), sample: String(e.sample || "").slice(0, 80)}));
check(); let n = 0; const t = setInterval(() => { check(); if (++n >= 30) clearInterval(t); }, 2000);
lab.send("natives_at_load", {wrapped: Object.keys(natives).filter((k) => !isNative(natives[k]()))});
"#;
    let html = page("injection", "Lab: injection", body, script, &nonce);
    let csp = format!("script-src 'nonce-{nonce}'; report-uri /__lab/csp-report");
    ([(header::HeaderName::from_static("content-security-policy-report-only"), csp)], Html(html)).into_response()
}

async fn detect(Query(q): Query<RunQuery>) -> Html<String> {
    let _ = run_label(q.run.as_deref());
    let body =
        "<p>The checks a bot-detection script runs, reported to the server.</p><button id=\"press\" type=\"button\">Press me</button>";
    let script = r#"
(async () => {
  const s = {};
  s.webdriver = navigator.webdriver === true;
  s.user_agent = navigator.userAgent.slice(0, 200);
  s.headless_ua = /HeadlessChrome/.test(navigator.userAgent);
  s.ua_brands = navigator.userAgentData ? navigator.userAgentData.brands.map((b) => b.brand + " " + b.version) : null;
  s.platform = navigator.platform;
  s.languages = navigator.languages ? navigator.languages.slice(0, 5) : [];
  s.plugins = navigator.plugins ? navigator.plugins.length : -1;
  s.mime_types = navigator.mimeTypes ? navigator.mimeTypes.length : -1;
  s.hardware_concurrency = navigator.hardwareConcurrency;
  s.device_memory = navigator.deviceMemory || null;
  s.chrome_object = typeof window.chrome === "object";
  s.outer = [outerWidth, outerHeight]; s.inner = [innerWidth, innerHeight]; s.screen = [screen.width, screen.height];
  s.has_focus = document.hasFocus(); s.visibility = document.visibilityState;
  s.timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  let cdp = false; const err = new Error(); Object.defineProperty(err, "stack", {get() { cdp = true; return ""; }});
  console.debug(err); s.cdp_console_trick = cdp;
  try { const p = await navigator.permissions.query({name: "notifications"}); s.permissions_inconsistent = Notification.permission === "denied" && p.state === "prompt"; } catch (_) { s.permissions_inconsistent = null; }
  try { const gl = document.createElement("canvas").getContext("webgl"); const ext = gl && gl.getExtension("WEBGL_debug_renderer_info");
        s.webgl_renderer = ext ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)).slice(0, 120) : null; } catch (_) { s.webgl_renderer = null; }
  const flags = [];
  if (s.webdriver) flags.push("navigator.webdriver is true");
  if (s.headless_ua) flags.push("HeadlessChrome user agent");
  if (s.cdp_console_trick) flags.push("DevTools/CDP console is attached");
  if (s.plugins === 0) flags.push("no plugins");
  if (!s.languages.length) flags.push("no languages");
  if (s.outer[0] === 0 || s.outer[1] === 0) flags.push("zero outer window size");
  if (s.permissions_inconsistent) flags.push("notification permission inconsistent");
  if (/SwiftShader|llvmpipe/i.test(s.webgl_renderer || "")) flags.push("software WebGL renderer");
  lab.send("detect_signals", {signals: s, flags});
})();
document.getElementById("press").addEventListener("click", (e) => lab.send("click", {target: "press"}, e.isTrusted));
"#;
    Html(page("detect", "Lab: detect", body, script, ""))
}

/// The calls the `api` page makes, as the server should see them: (method, path).
pub const API_EXPECTED: &[(&str, &str)] = &[
    ("GET", "/__lab/api/items"),
    ("POST", "/__lab/api/items"),
    ("PUT", "/__lab/api/items/1"),
    ("DELETE", "/__lab/api/items/1"),
    ("GET", "/__lab/api/profile"),
    ("POST", "/__lab/api/graphql"),
    ("GET", "/__lab/ws"),
    ("GET", "/__lab/sse"),
    ("POST", "/__lab/api/telemetry"),
    ("GET", "/__lab/api/lazy"),
];

async fn api_page(Query(q): Query<RunQuery>) -> Html<String> {
    let run = run_label(q.run.as_deref());
    let body = format!(
        "<p>This page talks to its backend in every way a page can; the server records each call it receives \
         (<code>/__lab/report?run={run}</code>, section <code>api</code>).</p>\
         <button id=\"more\" type=\"button\">Load more (calls only when pressed)</button><pre id=\"log\"></pre>"
    );
    let script = r#"
const q = "run=" + encodeURIComponent(lab.run);
const log = (s) => { document.getElementById("log").textContent += s + "\n"; };
const j = (r) => r.json().catch(() => ({}));
(async () => {
  log("GET items " + JSON.stringify(await fetch("/__lab/api/items?page=1&" + q).then(j)));
  await fetch("/__lab/api/items?" + q, {method: "POST", headers: {"content-type": "application/json"}, body: JSON.stringify({name: "lab item", qty: 2})});
  await fetch("/__lab/api/items/1?" + q, {method: "PUT", headers: {"content-type": "application/json"}, body: JSON.stringify({qty: 3})});
  await fetch("/__lab/api/items/1?" + q, {method: "DELETE"});
  await new Promise((done) => { const x = new XMLHttpRequest(); x.open("GET", "/__lab/api/profile?" + q); x.setRequestHeader("X-Lab-Token", "lab-" + lab.run); x.onloadend = done; x.send(); });
  await fetch("/__lab/api/graphql?" + q, {method: "POST", headers: {"content-type": "application/json"}, body: JSON.stringify({operationName: "Items", query: "query Items($first: Int) { items(first: $first) { id name } }", variables: {first: 5}})});
  try { const ws = new WebSocket((location.protocol === "https:" ? "wss://" : "ws://") + location.host + "/__lab/ws?" + q);
        ws.onopen = () => ws.send(JSON.stringify({type: "subscribe", channel: "items"})); ws.onerror = () => log("ws: no echo server (the attempt is the intent)"); } catch (e) { log("ws: " + e); }
  try { const es = new EventSource("/__lab/sse?" + q); es.onmessage = (e) => log("sse " + e.data); es.onerror = () => es.close(); } catch (e) { log("sse: " + e); }
  navigator.sendBeacon("/__lab/api/telemetry?" + q, JSON.stringify({event: "page_view"}));
  setTimeout(() => fetch("/__lab/api/lazy?" + q).then(j).then((v) => log("lazy " + JSON.stringify(v))), 3000);
  lab.send("api_calls_made", {count: 10});
})();
document.getElementById("more").addEventListener("click", (e) => {
  lab.send("click", {target: "more"}, e.isTrusted);
  fetch("/__lab/api/items?page=2&" + q).then(j).then((v) => log("page 2 " + JSON.stringify(v)));
});
"#;
    Html(page("api", "Lab: api", &body, script, ""))
}

/// Every backend call of the `api` page lands here: record method, path, which headers came (names only) and the
/// body size, then answer something plausible.
async fn api_call(
    State(state): State<AppState>,
    method: axum::http::Method,
    uri: axum::http::Uri,
    Query(q): Query<RunQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let run = run_label(q.run.as_deref());
    let mut names: Vec<String> = headers
        .keys()
        .map(|k| k.as_str().to_string())
        .filter(|k| k.starts_with("x-") || matches!(k.as_str(), "content-type" | "authorization" | "upgrade"))
        .collect();
    names.sort();
    server_event(
        &state,
        &run,
        "api",
        "api_call",
        json!({
            "method": method.as_str(), "path": uri.path(), "headers": names, "body_bytes": body.len(),
            "json_body": serde_json::from_slice::<Value>(&body).ok().map(|v| v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>())),
        }),
        &headers,
    );
    match uri.path() {
        "/__lab/sse" => (
            [(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-store")],
            "data: {\"tick\":1}\n\ndata: {\"tick\":2}\n\n",
        )
            .into_response(),
        "/__lab/ws" => {
            (StatusCode::NOT_IMPLEMENTED, Json(json!({"error": "no WebSocket echo yet; the attempt is recorded"}))).into_response()
        }
        "/__lab/api/telemetry" => StatusCode::NO_CONTENT.into_response(),
        _ => Json(json!({"ok": true, "method": method.as_str(), "items": [{"id": 1, "name": "lab item"}]})).into_response(),
    }
}

async fn protected(State(state): State<AppState>, Query(q): Query<RunQuery>) -> Html<String> {
    let run = run_label(q.run.as_deref());
    let token = state.lab().token(&run);
    let links = (1..=PROTECTED_FILES)
        .map(|n| format!("<li><a class=\"file\" href=\"/__lab/protected/file/{n}?run={run}\">lab-file-{n}.txt</a></li>"))
        .collect::<String>();
    let body = format!(
        "<p>Files below answer only with <code>Authorization: Bearer &lt;token&gt;</code>; the token is in \
         <code>sessionStorage[\"lab-token\"]</code>, like a portal that keeps its session in the tab.</p><ul id=\"files\">{links}</ul>"
    );
    let script = format!("sessionStorage.setItem(\"lab-token\", \"{token}\"); lab.send(\"token_set\", {{}});");
    Html(page("protected", "Lab: protected", &body, &script, ""))
}

/// The bytes of protected file `n` for `run`: deterministic, so a caller can check what it saved.
pub fn protected_bytes(run: &str, n: u32) -> Vec<u8> {
    format!("Lab protected file {n} for run {run}\n").repeat(64).into_bytes()
}

async fn protected_file(State(state): State<AppState>, Path(n): Path<u32>, Query(q): Query<RunQuery>, headers: HeaderMap) -> Response {
    let run = run_label(q.run.as_deref());
    let want = format!("Bearer {}", state.lab().token(&run));
    let got = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    let auth = match got {
        None => "none",
        Some(v) if v == want => "right",
        Some(_) => "wrong",
    };
    let ok = auth == "right" && (1..=PROTECTED_FILES).contains(&n);
    server_event(&state, &run, "protected", "file_request", json!({"file": n, "auth": auth, "ok": ok}), &headers);
    if !ok {
        let status = if auth == "right" { StatusCode::NOT_FOUND } else { StatusCode::UNAUTHORIZED };
        return (status, Json(json!({"error": if auth == "right" { "no such file" } else { "a bearer token is required" }})))
            .into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"lab-file-{n}.txt\"")),
        ],
        protected_bytes(&run, n),
    )
        .into_response()
}

// ---- what the server receives ---------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct PageEvent {
    run: Option<String>,
    page: Option<String>,
    kind: String,
    #[serde(default)]
    detail: Value,
    #[serde(default)]
    trusted: Option<bool>,
}

async fn page_event(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> StatusCode {
    let Ok(ev) = serde_json::from_slice::<PageEvent>(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    let kind: String = ev.kind.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
    if kind.is_empty() {
        return StatusCode::BAD_REQUEST;
    }
    state.lab().push(LabEvent {
        ts_ms: now_unix_ms(),
        run: run_label(ev.run.as_deref()),
        page: run_label(ev.page.as_deref()),
        kind,
        trusted: ev.trusted,
        detail: bounded(ev.detail),
        source: "page",
        operation_id: op_id(&headers),
    });
    StatusCode::NO_CONTENT
}

#[derive(Debug, Deserialize)]
struct ApproveForm {
    run: Option<String>,
    decision: Option<String>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    sure: String,
    #[serde(default)]
    trusted: String,
}

async fn approve(State(state): State<AppState>, headers: HeaderMap, Form(f): Form<ApproveForm>) -> Html<String> {
    let run = run_label(f.run.as_deref());
    let decision = match f.decision.as_deref() {
        Some("approve") => "approve",
        Some("reject") => "reject",
        _ => "none",
    };
    server_event(
        &state,
        &run,
        "actions",
        "decision_received",
        json!({
            "decision": decision, "note_length": f.note.chars().count(), "reason": f.reason.chars().take(20).collect::<String>(),
            "sure": f.sure == "yes", "click_trusted": match f.trusted.as_str() { "true" => json!(true), "false" => json!(false), _ => Value::Null },
        }),
        &headers,
    );
    Html(format!(
        "<!doctype html><title>decision received</title><h1 id=\"result\">{decision}</h1>\
         <p><a href=\"/__lab/actions?run={run}\">Back</a></p>"
    ))
}

async fn csp_report(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> StatusCode {
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let r = v.get("csp-report").cloned().unwrap_or(v);
    let referrer = r.get("document-uri").and_then(Value::as_str).unwrap_or("");
    let run = referrer
        .split("run=")
        .nth(1)
        .map(|s| s.split('&').next().unwrap_or(""))
        .map(|s| run_label(Some(s)))
        .unwrap_or_else(|| "default".into());
    server_event(
        &state,
        &run,
        "injection",
        "csp_violation_reported",
        json!({
            "directive": r.get("violated-directive").cloned().unwrap_or(Value::Null),
            "blocked": r.get("blocked-uri").and_then(Value::as_str).map(|s| s.chars().take(120).collect::<String>()),
            "sample": r.get("script-sample").and_then(Value::as_str).map(|s| s.chars().take(80).collect::<String>()),
        }),
        &headers,
    );
    StatusCode::NO_CONTENT
}

// ---- reading it back -----------------------------------------------------------------------------------------

fn events_for(state: &AppState, run: &str, since: Option<u64>) -> Vec<LabEvent> {
    state.lab().with(|i| i.events.iter().filter(|e| e.run == run && since.is_none_or(|s| e.ts_ms >= s)).cloned().collect())
}

async fn events(State(state): State<AppState>, Query(q): Query<RunQuery>) -> Json<Vec<LabEvent>> {
    Json(events_for(&state, &run_label(q.run.as_deref()), q.since))
}

async fn clear(State(state): State<AppState>, Query(q): Query<RunQuery>) -> StatusCode {
    let run = run_label(q.run.as_deref());
    state.lab().with(|i| {
        i.events.retain(|e| e.run != run);
        i.tokens.remove(&run);
    });
    StatusCode::NO_CONTENT
}

/// The events of one kind.
fn of<'a>(evs: &'a [LabEvent], kind: &'a str) -> impl Iterator<Item = &'a LabEvent> + 'a {
    evs.iter().filter(move |e| e.kind == kind)
}

/// One verdict per run, built from the page's reports and what the server saw.
pub fn summarize(evs: &[LabEvent], requests: usize) -> Value {
    let trust = |kind: &str| {
        let (t, u) = of(evs, kind).fold((0, 0), |(t, u), e| match e.trusted {
            Some(true) => (t + 1, u),
            Some(false) => (t, u + 1),
            None => (t, u),
        });
        json!({"trusted": t, "untrusted": u})
    };
    let pages: BTreeSet<&str> = of(evs, "loaded").map(|e| e.page.as_str()).collect();
    let beats: Vec<&LabEvent> = of(evs, "heartbeat").collect();
    let visible = beats.iter().filter(|e| e.detail["visibility"] == "visible").count();
    let focused = beats.iter().filter(|e| e.detail["focus"] == true).count();
    let fps: Vec<u64> = beats.iter().filter(|e| e.detail["visibility"] == "visible").filter_map(|e| e.detail["fps"].as_u64()).collect();
    let fps_median = {
        let mut f = fps.clone();
        f.sort_unstable();
        f.get(f.len() / 2).copied()
    };
    let sections: BTreeSet<String> = of(evs, "section_seen").filter_map(|e| e.detail["section"].as_str().map(str::to_string)).collect();
    let names = |kind: &str| -> Vec<String> {
        of(evs, kind)
            .filter_map(|e| e.detail["name"].as_str().or(e.detail["tag"].as_str()).map(str::to_string))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let detect = of(evs, "detect_signals").last().map(|e| e.detail.clone());
    let mut auth: BTreeMap<String, u32> = BTreeMap::new();
    for e in of(evs, "file_request") {
        *auth.entry(e.detail["auth"].as_str().unwrap_or("?").to_string()).or_default() += 1;
    }
    json!({
        "pages_loaded": pages,
        "requests_seen_by_server": requests,
        "actions": {
            "decisions_received": of(evs, "decision_received").map(|e| e.detail.clone()).collect::<Vec<_>>(),
            "clicks": trust("click"), "inputs": trust("input"), "changes": trust("change"),
            "dialogs": of(evs, "dialog").map(|e| e.detail.clone()).collect::<Vec<_>>(),
        },
        "seen": {
            "was_visible": visible > 0, "visible_seconds": visible, "focused_seconds": focused,
            "hidden_seconds": beats.len() - visible, "sections_seen": sections,
            "fps_while_visible_median": fps_median,
            "visibility_changes": of(evs, "visibility").map(|e| e.detail["state"].clone()).collect::<Vec<_>>(),
            "scrolls": trust("scroll"),
        },
        "injection": {
            "scripts_added": of(evs, "script_added").map(|e| e.detail.clone()).collect::<Vec<_>>(),
            "elements_added": names("element_added"), "globals_added": names("global_added"),
            "natives_wrapped": names("native_wrapped"), "root_attributes": names("root_attribute"),
            "csp_violations": of(evs, "csp_violation_reported").count() + of(evs, "csp_violation_seen").count(),
        },
        "detect": detect,
        "protected": {"file_requests": auth, "token_set": of(evs, "token_set").count() > 0},
        "gap": {
            "attempts": of(evs, "gap_click").map(|e| json!({"accepted": e.detail["accepted"], "why": e.detail["why"],
                "moves": e.detail["moves"], "trusted": e.trusted, "operation_id": e.operation_id})).collect::<Vec<_>>(),
            "confirmed": of(evs, "gap_click").any(|e| e.detail["accepted"] == true),
        },
        "api": {
            "calls_received": of(evs, "api_call").map(|e| json!({"method": e.detail["method"], "path": e.detail["path"], "headers": e.detail["headers"]})).collect::<Vec<_>>(),
            "expected_missing": API_EXPECTED.iter().filter(|(m, p)| !of(evs, "api_call").any(|e| e.detail["method"] == *m && e.detail["path"] == *p)).map(|(m, p)| format!("{m} {p}")).collect::<Vec<_>>(),
        },
    })
}

async fn report(State(state): State<AppState>, Query(q): Query<RunQuery>) -> Json<Value> {
    let run = run_label(q.run.as_deref());
    let evs = events_for(&state, &run, q.since);
    let needle = format!("run={run}");
    let requests = state
        .log()
        .since(q.since)
        .iter()
        .filter(|r| r.path.starts_with("/__lab/") && r.query.as_deref().is_some_and(|x| x.split('&').any(|kv| kv == needle)))
        .count();
    let mut v = summarize(&evs, requests);
    if let Some(o) = v.as_object_mut() {
        o.insert("run".into(), json!(run));
        o.insert("events".into(), json!(evs.len()));
        o.insert("now_ms".into(), json!(now_unix_ms()));
    }
    Json(v)
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/__lab", get(index))
        .route("/__lab/actions", get(actions))
        .route("/__lab/permissions", get(permissions))
        .route("/__lab/seen", get(seen))
        .route("/__lab/gap", get(gap))
        .route("/__lab/injection", get(injection))
        .route("/__lab/detect", get(detect))
        .route("/__lab/protected", get(protected))
        .route("/__lab/protected/file/{n}", get(protected_file))
        .route("/__lab/event", post(page_event))
        .route("/__lab/approve", post(approve))
        .route("/__lab/csp-report", post(csp_report))
        .route("/__lab/events", get(events).delete(clear))
        .route("/__lab/report", get(report))
        .route("/__lab/api", get(api_page))
        .route("/__lab/api/{*rest}", axum::routing::any(api_call))
        .route("/__lab/ws", get(api_call))
        .route("/__lab/sse", get(api_call))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runs_with_a_token_are_bounded_at_the_limit_and_one_past_it() {
        let store = LabStore::default();
        let first = store.token("run-0");
        for n in 1..MAX_RUNS {
            store.token(&format!("run-{n}"));
        }
        assert_eq!(store.with(|i| i.tokens.len()), MAX_RUNS);
        assert_eq!(store.token("run-0"), first, "a known run keeps its token at the limit");
        store.token("one-past");
        assert_eq!(store.with(|i| i.tokens.len()), 1, "a new run at the limit forgets the earlier ones");
        assert_ne!(store.token("run-0"), first, "a forgotten run gets a new token");
    }
    use crate::calibration::testutil::{self, send};

    fn ev(kind: &str, trusted: Option<bool>, detail: Value) -> LabEvent {
        LabEvent { ts_ms: 1, run: "r".into(), page: "p".into(), kind: kind.into(), trusted, detail, source: "page", operation_id: None }
    }

    #[test]
    fn run_labels_are_plain() {
        assert_eq!(run_label(Some("a b<c>")), "abc");
        assert_eq!(run_label(Some("")), "default");
        assert_eq!(run_label(None), "default");
    }

    #[test]
    fn the_summary_counts_trust_visibility_injection_and_auth() {
        let evs = vec![
            ev("loaded", None, json!({})),
            ev("click", Some(false), json!({"target": "approve"})),
            ev("click", Some(true), json!({"target": "next"})),
            ev("heartbeat", None, json!({"visibility": "visible", "focus": true, "fps": 60})),
            ev("heartbeat", None, json!({"visibility": "hidden", "focus": false, "fps": 0})),
            ev("section_seen", None, json!({"section": "s1"})),
            ev("native_wrapped", None, json!({"name": "fetch"})),
            ev("file_request", None, json!({"auth": "none"})),
            ev("file_request", None, json!({"auth": "right"})),
        ];
        let s = summarize(&evs, 7);
        assert_eq!(s["actions"]["clicks"], json!({"trusted": 1, "untrusted": 1}));
        assert_eq!(s["seen"]["visible_seconds"], 1);
        assert_eq!(s["seen"]["hidden_seconds"], 1);
        assert_eq!(s["seen"]["sections_seen"], json!(["s1"]));
        assert_eq!(s["seen"]["fps_while_visible_median"], 60);
        assert_eq!(s["injection"]["natives_wrapped"], json!(["fetch"]));
        assert_eq!(s["protected"]["file_requests"], json!({"none": 1, "right": 1}));
        assert_eq!(s["requests_seen_by_server"], 7);
    }

    #[tokio::test]
    async fn a_decision_post_and_a_token_check_reach_the_report() {
        let (addr, _) = testutil::serve().await;
        let form = [("content-type", "application/x-www-form-urlencoded")];
        let r = send(addr, "POST", "/__lab/approve", &form, b"run=t1&decision=approve&trusted=false&note=hi").await;
        assert_eq!(r.status, 200);
        let r = send(addr, "GET", "/__lab/protected/file/1?run=t1", &[], b"").await;
        assert_eq!(r.status, 401, "no token, no file");
        let html = send(addr, "GET", "/__lab/protected?run=t1", &[], b"").await.text();
        let token = html.split("\"lab-token\", \"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let r = send(addr, "GET", "/__lab/protected/file/2?run=t1", &[("authorization", &format!("Bearer {token}"))], b"").await;
        assert_eq!(r.status, 200);
        assert_eq!(r.body, protected_bytes("t1", 2));
        let json_type = [("content-type", "application/json")];
        let r = send(
            addr,
            "POST",
            "/__lab/event",
            &json_type,
            br#"{"run":"t1","page":"seen","kind":"heartbeat","detail":{"visibility":"visible","focus":true,"fps":30}}"#,
        )
        .await;
        assert_eq!(r.status, 204);
        let rep = send(addr, "GET", "/__lab/report?run=t1", &[], b"").await.json();
        assert_eq!(rep["actions"]["decisions_received"][0]["decision"], "approve");
        assert_eq!(rep["actions"]["decisions_received"][0]["click_trusted"], false);
        assert_eq!(rep["protected"]["file_requests"], json!({"none": 1, "right": 1}));
        assert_eq!(rep["seen"]["was_visible"], true);
        let r = send(addr, "DELETE", "/__lab/events?run=t1", &[], b"").await;
        assert_eq!(r.status, 204);
        let rep = send(addr, "GET", "/__lab/report?run=t1", &[], b"").await.json();
        assert_eq!(rep["events"], 0);
    }

    #[tokio::test]
    async fn the_gap_page_reports_each_attempt_and_is_confirmed_only_by_an_accepted_one() {
        let (addr, _) = testutil::serve().await;
        let page = send(addr, "GET", "/__lab/gap?run=g1", &[], b"").await;
        assert_eq!(page.status, 200);
        let html = page.text();
        assert!(html.contains(r#"id="confirm""#) && html.contains("no pointer movement before the click"), "{html}");
        // A real pointer path, not stray movement: a bar of 3 let a scripted click through.
        assert!(html.contains("recent < 15"), "{html}");
        let post = |detail: &str, trusted: bool| {
            format!(r#"{{"run":"g1","page":"gap","kind":"gap_click","detail":{detail},"trusted":{trusted}}}"#)
        };
        let json_type = [("content-type", "application/json")];
        send(
            addr,
            "POST",
            "/__lab/event",
            &json_type,
            post(r#"{"accepted":false,"why":"no pointer movement before the click","moves":0}"#, true).as_bytes(),
        )
        .await;
        let rep = send(addr, "GET", "/__lab/report?run=g1", &[], b"").await.json();
        assert_eq!(rep["gap"]["confirmed"], false);
        assert_eq!(rep["gap"]["attempts"][0]["why"], "no pointer movement before the click");
        send(addr, "POST", "/__lab/event", &json_type, post(r#"{"accepted":true,"why":"","moves":9}"#, true).as_bytes()).await;
        let rep = send(addr, "GET", "/__lab/report?run=g1", &[], b"").await.json();
        assert_eq!(rep["gap"]["confirmed"], true);
        assert_eq!(rep["gap"]["attempts"][1]["moves"], 9);
    }

    #[tokio::test]
    async fn the_api_endpoints_record_each_call_and_the_report_lists_what_is_missing() {
        let (addr, _) = testutil::serve().await;
        let headers = [("content-type", "application/json"), ("x-lab-token", "t")];
        let r = send(addr, "POST", "/__lab/api/items?run=a1", &headers, br#"{"name":"x","qty":1}"#).await;
        assert_eq!(r.status, 200);
        let r = send(addr, "GET", "/__lab/ws?run=a1", &[], b"").await;
        assert_eq!(r.status, 501, "the WebSocket attempt is recorded, not served");
        let rep = send(addr, "GET", "/__lab/report?run=a1", &[], b"").await.json();
        let calls = rep["api"]["calls_received"].as_array().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["method"], "POST");
        assert_eq!(calls[0]["headers"], json!(["content-type", "x-lab-token"]));
        let missing = rep["api"]["expected_missing"].as_array().unwrap();
        assert_eq!(missing.len(), API_EXPECTED.len() - 2);
        assert!(!missing.iter().any(|m| m == "POST /__lab/api/items"));
    }

    #[tokio::test]
    async fn the_injection_page_carries_a_report_only_policy_with_its_nonce() {
        let (addr, _) = testutil::serve().await;
        let r = send(addr, "GET", "/__lab/injection?run=x", &[], b"").await;
        let csp = r
            .headers
            .lines()
            .find_map(|l| l.strip_prefix("content-security-policy-report-only:"))
            .expect("the report-only policy header")
            .trim()
            .to_string();
        let body = r.text();
        let nonce = csp.split("'nonce-").nth(1).unwrap().split('\'').next().unwrap();
        assert!(body.contains(&format!("nonce=\"{nonce}\"")), "the page's own script carries the policy's nonce");
        assert!(csp.contains("report-uri /__lab/csp-report"));
    }
}
