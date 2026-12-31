//! The calls every page makes, kept with their answers (operator, 2026-12-18: "La captura tiene que ser algo que no dé para
//! desligar ... cargo una aplicación, todo el proceso de captura y extracción de operaciones web tiene que funcionar. Úsalo o no lo
//! use", "todo tiene que estar encendido"). Every page webview a tab makes is attached here when it is made, and there is no switch.
//! Who reads what is kept (operator, 2026-12-23: "Lumi puede leer las llamadas guardadas ... No Lumi, porque Lumi es un orquestador,
//! algún agente de Lumi"): an agent of Lumi, never the orchestrator itself, and only through the readers of this file.
//!
//! Mechanism: the engine's developer protocol, as `devtools.rs`: `Network.requestWillBeSent` and its `ExtraInfo` (only whether a
//! cookie went), `responseReceived`, `loadingFinished` and `loadingFailed`; when a data call or a document ends, `Network.getResponseBody`. The interface thread only folds the events
//! ([`Book`]); a writer thread takes the secrets out ([`clean`]) and writes the rows in batches to the `calls` domain of the broker.
//! Nothing else may send `Network.disable` to a page: it would end this capture (`observer.rs` and `diagnose.rs` no longer do).
//!
//! What is not kept, each with its reason in the row's `note`: the bodies of a sign-in address, the body of an answer that is not
//! text, what is past the size bounds. Of a form sent by going to another page the names of its fields are kept, nothing that was typed
//! and not the page that answered, which may repeat it. Values of cookies, tokens, passwords and the like are replaced by [`GONE`] before the write.
//! While a field of the page for a password or a code holds something, nothing of what the page sends or is answered is kept, whatever name
//! it goes under: the page says that one does, and not what ([`TOLD`], `adjust/inject/secret-fields.js`).
//! A locked account's page is not recorded at all (`lock.rs`: Casement does nothing with it).
//!
//! Not seen by this mechanism: WebSocket frames, an answer that never ends (a stream), what a service worker or a frame of another
//! process asks for by itself, and the sign-in popups, which are windows of their own.
//!
//! `unsafe`: as in `devtools.rs`; every block has its `SAFETY` line. Windows only; on another system nothing is captured.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use broker::Broker;
use chrono::Utc;
use regex::Regex;
use rusqlite::params;
use serde_json::Value;
use tauri::{AppHandle, Manager, Webview};

/// The domain's name in the broker.
pub(crate) const DOMAIN: &str = "calls";

/// The file's name inside the broker's folder: its own file, so what pages say never grows the applications' state.
pub(crate) const FILE: &str = "calls.sqlite";

/// One batch per version of the schema, in order.
pub(crate) const MIGRATIONS: &[&str] = &["
    CREATE TABLE page_call(
        seq              INTEGER PRIMARY KEY AUTOINCREMENT,
        at               TEXT NOT NULL,
        tab              INTEGER NOT NULL,
        app              TEXT NOT NULL,
        page             TEXT NOT NULL,
        kind             TEXT NOT NULL,
        method           TEXT NOT NULL,
        url              TEXT NOT NULL,
        status           INTEGER,
        mime             TEXT NOT NULL,
        request_headers  TEXT NOT NULL,
        request_body     TEXT,
        response_headers TEXT NOT NULL,
        response_body    TEXT,
        ms               INTEGER NOT NULL,
        wire_bytes       INTEGER NOT NULL,
        kept_bytes       INTEGER NOT NULL,
        note             TEXT NOT NULL
    );
    CREATE INDEX page_call_by_app ON page_call(app, kind, seq);
    "];

/// What stands where a secret was.
const GONE: &str = "[redacted]";
/// The note of a form's call.
const FORM: &str = "a form: what was typed and the answer are not kept";
/// Written beside a call of a page in which the person typed a value through Casement.
const TYPED: &str = "a value was typed in this page: what was sent and answered is not kept";
/// The event by which a page's script tells Casement something, and the name it calls. `Runtime.enable` is not sent: a site can notice it.
const TOLD: &str = "Runtime.bindingCalled";
const TELLS: &str = "__casementTold";
/// How long a page is believed that a field of it holds something. It says so once a second, and once a minute in a page out of sight; one
/// that went without a word is forgotten.
const BELIEVED: Duration = Duration::from_secs(90);
/// Bytes of an answer kept, after the secrets are out.
const ANSWER_MAX: usize = 8 * 1024 * 1024;
/// Characters of base64 that hold [`ANSWER_MAX`] bytes. A body longer than this is never decoded whole: a page that sends or
/// answers a very large body would otherwise make Casement allocate all of it (Codex review, 2026-12-22).
const PACKED_MAX: usize = ANSWER_MAX / 3 * 4 + 4;
/// Bytes of a sent body kept, after the secrets are out.
const SENT_MAX: usize = 256 * 1024;
/// An answer larger than this on the wire is not asked of the engine: it would cross the interface thread whole.
const WIRE_MAX: u64 = 8 * 1024 * 1024;
/// How long the end of the first document is waited for when it was not heard.
const FIRST_WAIT: Duration = Duration::from_secs(5);
/// Calls waiting for their end in one page; past it the waiting ones are written as they are.
const OPEN_MAX: usize = 2_000;
/// Calls waiting for the writer; past it a call is dropped and counted.
const QUEUE: usize = 4_000;
/// Calls written in one transaction.
const BATCH: usize = 200;
/// Days a call is kept, as the page log (`devtools.rs`).
const KEEP_DAYS: i64 = 7;
/// Bytes of calls kept; past it the oldest go.
const KEEP_BYTES: i64 = 1024 * 1024 * 1024;
/// Rows written between two prunings.
const PRUNE_EVERY: usize = 2_000;
/// Calls `/calls find` looks through, newest first.
const FIND_ROWS: i64 = 20_000;

/// One call as the events told it, before anything is taken out.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    began: Instant,
    kind: String,
    page: String,
    method: String,
    url: String,
    status: Option<i64>,
    mime: String,
    sent_headers: Value,
    sent: Option<String>,
    /// The sent body when it was compressed, as the engine gives its bytes (base64).
    packed: Option<String>,
    headers: Value,
    answer: Option<String>,
    ms: i64,
    wire: u64,
    note: String,
    /// A field of the page for a password or a code held something when the call began.
    secret: bool,
}

impl Call {
    fn new(kind: &str, url: &str) -> Self {
        Self {
            began: Instant::now(),
            kind: kind.to_owned(),
            page: String::new(),
            method: String::new(),
            url: url.to_owned(),
            status: None,
            mime: String::new(),
            sent_headers: Value::Null,
            sent: None,
            packed: None,
            headers: Value::Null,
            answer: None,
            ms: 0,
            wire: 0,
            note: String::new(),
            secret: false,
        }
    }

    fn noted(mut self, why: &str) -> Self {
        if !self.note.is_empty() {
            self.note.push_str("; ");
        }
        self.note.push_str(why);
        self
    }

    fn ended(mut self) -> Self {
        self.ms = i64::try_from(self.began.elapsed().as_millis()).unwrap_or(i64::MAX);
        self
    }

    fn response(&mut self, response: &Value) {
        self.status = response.get("status").and_then(Value::as_i64);
        self.mime = text(response, "mimeType");
        self.headers = response.get("headers").cloned().unwrap_or(Value::Null);
    }

    /// Keeps that a cookie went with the call, and never which: who reads the call has to know that it needs the session.
    fn with_cookie(&mut self) {
        if !self.sent_headers.is_object() {
            self.sent_headers = serde_json::json!({});
        }
        self.sent_headers["Cookie"] = Value::from(GONE);
    }
}

/// What one event asks of the caller.
#[derive(Debug)]
pub(crate) enum Step {
    Nothing,
    /// These calls are over as they are.
    Write(Vec<Call>),
    /// The answer of this request is to be asked of the engine, then the call written.
    Ask(String, Box<Call>),
}

/// The calls of one page that have begun and not ended.
#[derive(Default)]
pub(crate) struct Book {
    open: HashMap<String, Call>,
    /// The documents whose request was heard before the frame tree was read.
    documents: Vec<String>,
    /// The requests that ended before the frame tree was read.
    early: Vec<String>,
    adopted: bool,
    first: Option<First>,
    /// The requests that carry a cookie, told before the request itself.
    cookies: HashSet<String>,
    /// The frames whose page says that a field for a password or a code holds something, and when each last said it.
    secrets: HashMap<i64, Instant>,
}

/// The first document of a page, when its request began before the page was attached.
struct First {
    loader: String,
    frame: String,
    call: Call,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Whether a request went with a cookie, from what the engine tells of its headers on the wire.
fn sent_cookie(p: &Value) -> bool {
    let named = p.get("headers").and_then(Value::as_object).is_some_and(|h| h.keys().any(|name| name.eq_ignore_ascii_case("cookie")));
    let let_through = |c: &Value| c.get("blockedReasons").and_then(Value::as_array).is_none_or(Vec::is_empty);
    named || p.get("associatedCookies").and_then(Value::as_array).is_some_and(|all| all.iter().any(let_through))
}

fn web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Whether a call of this kind carries the page's data: its answer is kept.
fn carries_data(kind: &str) -> bool {
    matches!(kind, "XHR" | "Fetch" | "Document" | "EventSource")
}

/// Whether an answer of this type is text.
fn textual(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    m.is_empty()
        || m.starts_with("text/")
        || ["json", "xml", "javascript", "x-www-form-urlencoded", "graphql"].iter().any(|t| m.contains(t))
}

impl Book {
    /// The first document, when its request began before the page was attached: `tree` is the engine's frame tree, whose loader is
    /// that request's id. Answers it when its end has already passed.
    pub(crate) fn adopt(&mut self, tree: &Value) -> Option<(String, Call)> {
        let frame = tree.pointer("/frameTree/frame")?;
        let (loader, url) = (text(frame, "loaderId"), text(frame, "url"));
        self.adopted = true;
        let ended = std::mem::take(&mut self.early);
        if loader.is_empty() || !web(&url) || self.open.contains_key(&loader) || self.documents.contains(&loader) {
            return None;
        }
        let mut call = Call::new("Document", &url).noted("began before the page was attached");
        call.mime = text(frame, "mimeType");
        call.page = url;
        self.first = Some(First { loader: loader.clone(), frame: text(frame, "id"), call });
        if ended.contains(&loader) {
            return self.take_first();
        }
        None
    }

    /// The first document, once it is over: at its own end, or at any end past [`FIRST_WAIT`] when its own was missed.
    pub(crate) fn first_due(&mut self, event: &str, p: &Value) -> Option<(String, Call)> {
        let id = text(p, "requestId");
        if event == "Network.loadingFinished" && !self.adopted && self.early.len() < 200 {
            self.early.push(id.clone());
        }
        let first = self.first.as_ref()?;
        if event == "Network.responseReceived" && id == first.loader {
            // Its answer was heard after all: it goes the way of every call.
            self.first = None;
            return None;
        }
        let over = event == "Network.loadingFinished" && (id == first.loader || first.call.began.elapsed() > FIRST_WAIT);
        if over {
            self.take_first()
        } else {
            None
        }
    }

    fn take_first(&mut self) -> Option<(String, Call)> {
        self.first.take().map(|f| (f.frame, f.call.ended()))
    }
    /// What a page's script told: "1" or "0" (`adjust/inject/secret-fields.js`). A page can say it falsely; it then loses its own calls
    /// from what is kept, and nothing else.
    fn hear(&mut self, p: &Value) {
        let (Some(frame), word) = (p.get("executionContextId").and_then(Value::as_i64), text(p, "payload")) else { return };
        if text(p, "name") != TELLS {
            return;
        }
        if word == "1" {
            self.secrets.retain(|_, said| said.elapsed() < BELIEVED);
            self.secrets.insert(frame, Instant::now());
        } else {
            self.secrets.remove(&frame);
        }
    }

    /// Folds one protocol event.
    pub(crate) fn accept(&mut self, event: &str, p: &Value) -> Step {
        if event == TOLD {
            self.hear(p);
            return Step::Nothing;
        }
        let id = text(p, "requestId");
        if id.is_empty() {
            return Step::Nothing;
        }
        match event {
            // The request's own event leaves the cookie out, and either of the two may come first.
            "Network.requestWillBeSentExtraInfo" => {
                if sent_cookie(p) {
                    if let Some(call) = self.open.get_mut(&id) {
                        call.with_cookie();
                    } else {
                        if self.cookies.len() >= OPEN_MAX {
                            self.cookies.clear();
                        }
                        self.cookies.insert(id);
                    }
                }
                Step::Nothing
            }
            "Network.requestWillBeSent" => {
                let Some(request) = p.get("request") else { return Step::Nothing };
                let url = text(request, "url");
                let mut over = Vec::new();
                let mut cookie = self.cookies.remove(&id);
                // A redirect repeats the id: the call before it ended with the redirect's answer.
                if let (Some(mut before), Some(answer)) = (self.open.remove(&id), p.get("redirectResponse")) {
                    before.response(answer);
                    // One id for both: the cookie heard for the first may be the second's, so both say it.
                    let named = before.sent_headers.get("Cookie").is_some();
                    cookie |= named;
                    // The engine may tell of the first one's cookie after this, when it is already written.
                    over.push(before.ended().noted(if named { "redirected" } else { "redirected; a cookie heard late is not named" }));
                }
                if web(&url) {
                    let mut call = Call::new(&text(p, "type"), &url);
                    call.page = text(p, "documentURL");
                    call.method = text(request, "method");
                    call.secret = self.secrets.values().any(|said| said.elapsed() < BELIEVED);
                    call.sent_headers = request.get("headers").cloned().unwrap_or(Value::Null);
                    call.sent = request.get("postData").and_then(Value::as_str).map(str::to_owned);
                    if packed(&call.sent_headers) {
                        call.sent = None;
                        call.packed = request.pointer("/postDataEntries/0/bytes").and_then(Value::as_str).map(str::to_owned);
                    }
                    if cookie {
                        call.with_cookie();
                    }
                    if call.kind == "Document" && !self.adopted {
                        self.documents.push(id.clone());
                    }
                    if call.sent.is_none() && call.packed.is_none() && request.get("hasPostData").and_then(Value::as_bool) == Some(true) {
                        call = call.noted("the engine did not give the sent body");
                    }
                    if self.open.len() >= OPEN_MAX {
                        over.extend(self.open.drain().map(|(_, c)| c.ended().noted("not ended when written")));
                    }
                    self.open.insert(id, call);
                }
                if over.is_empty() {
                    Step::Nothing
                } else {
                    Step::Write(over)
                }
            }
            "Network.responseReceived" => {
                let Some(response) = p.get("response") else { return Step::Nothing };
                // A call that began before the page was attached (its first document) has no request here.
                let url = text(response, "url");
                if !self.open.contains_key(&id) && web(&url) {
                    let mut call = Call::new(&text(p, "type"), &url).noted("began before the page was attached");
                    if self.cookies.remove(&id) {
                        call.with_cookie();
                    }
                    self.open.insert(id.clone(), call);
                }
                if let Some(call) = self.open.get_mut(&id) {
                    call.response(response);
                }
                Step::Nothing
            }
            "Network.loadingFinished" => {
                let Some(mut call) = self.open.remove(&id) else { return Step::Nothing };
                call.wire = p.get("encodedDataLength").and_then(Value::as_f64).map_or(0, |n| n.max(0.0) as u64);
                let call = call.ended();
                if !carries_data(&call.kind) || call.method == "HEAD" || call.status == Some(204) {
                    return Step::Write(vec![call]);
                }
                if signs_in(&call.url) {
                    return Step::Write(vec![call]);
                }
                if !textual(&call.mime) {
                    return Step::Write(vec![call.noted("answer not kept: not text")]);
                }
                if call.wire > WIRE_MAX {
                    return Step::Write(vec![call.noted("answer not kept: too large")]);
                }
                Step::Ask(id, Box::new(call))
            }
            "Network.loadingFailed" => {
                let Some(call) = self.open.remove(&id) else { return Step::Nothing };
                let why = format!("failed: {}", text(p, "errorText"));
                Step::Write(vec![call.ended().noted(&why)])
            }
            _ => Step::Nothing,
        }
    }
}

/// The words that make a name a secret's.
const NAMES: &str = "passw|senha|secret|token|api[-_]?key|authorization|cookie|csrf|xsrf|credential|session[-_]?id|sessid|card[-_]?number|private[-_]?key|signature|jwt|code_verifier|pwd|psw|contrase|ACCESS";
/// The code a person signs in with where there is no password, as the fields of real pages name it (`txtCodigoAcesso`, a tax portal,
/// 2026-12-31). The code that proves an invoice (`codigoVerificacao`) is not one: anyone who holds the invoice reads it.
const ACCESS: &str = r"c(?:[oó]|%c3%(?:b3|93))d(?:igo)?(?:[-_.+ ]|%20)?(?:de(?:[-_.+ ]|%20)?)?(?:acc?ess?o|seguran|segurid)|(?:access|acesso|security|pass)[-_.]?cod(?:e|igo)";

fn made(pattern: &str) -> Regex {
    // The patterns are constants of this file; the first text `clean` reads makes them all, in the tests too.
    Regex::new(&pattern.replace("NAMES", NAMES).replace("ACCESS", ACCESS)).expect("a pattern of calls.rs")
}

/// Each place a secret is written, as the pattern and what replaces the match. A text that was JSON is still JSON afterwards: a
/// backslash that escapes the closing quote is never taken (web2api, 2026-12-23: what learns from the answers parses them).
static PLACES: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
    let name = r#"(?:[^"\\\s]{0,60}(?:NAMES)[^"\\\s]{0,40}|[^"\\\s]{0,60}pass|clave|pin|sid|otp|cvv|cvc)"#;
    let mut places = vec![
        // "name":"value" of JSON, in a JSON body or inside a page's script. A long answer may end before the closing quote.
        (made(&format!(r#"(?i)("{name}"\s*:\s*")(?:[^"\\]|\\.)*"?"#)), format!("${{1}}{GONE}\"")),
        // The same one level down, JSON written inside a JSON string, where a quote of the value is `\\\"`; and further down.
        (made(&format!(r#"(?i)(\\"{name}\\"\s*:\s*\\")(?:\\{{4}}|\\{{3}}"|\\[^"]|[^"\\])*"#)), format!("${{1}}{GONE}")),
        (made(&format!(r#"(?i)(\\{{3,}}"{name}\\{{3,}}"\s*:\s*\\{{3,}}")(?:[^"\\]|\\+[^"\\])*"#)), format!("${{1}}{GONE}")),
        // A code that is a number, whole: its fraction and its exponent too.
        (
            made(
                r#"(?i)("(?:[^"\\\s]{0,40}(?:passw|senha|card[-_]?number|ACCESS)[^"\\\s]{0,40}|pin|otp|cvv|cvc)"\s*:\s*)-?\d+(?:\.\d+)?(?:e[+-]?\d+)?"#,
            ),
            format!("${{1}}\"{GONE}\""),
        ),
        // JSON inside a form field, percent-encoded.
        (
            made(r"(?i)(%22[^%&\s]{0,60}(?:NAMES)[^%&\s]{0,40}%22%3A(?:%20)?%22)(?:[^%&\s]|%[013-9a-f][0-9a-f]|%2[013-9a-f])*"),
            format!("${{1}}{GONE}"),
        ),
        // name=value of an address or of a form, also where a script writes `&` and `=` as \u0026 and \u003d.
        (
            made(
                r#"(?i)((?:^|[?&;#$]|%24|%3A|\\+u0026)(?:[^=&?#\s]{0,60}(?:NAMES)[^=&\s]{0,40}|[^=&?#\s]{0,60}pass(?:\]|%5D)?|clave|pin|sid|otp|cvv|cvc|code)(?:=|\\+u003d))(?:[^&#\s"'<\\]|\\+[^"'\\\s])+"#,
            ),
            format!("${{1}}{GONE}"),
        ),
        // A field of a multipart form.
        (made(r#"(?i)(name="(?:[^"]*(?:NAMES)[^"]*|[^"]*pass\]?|clave)"\r?\n(?:[^\r\n]+\r?\n)*\r?\n)[^\r\n]+"#), format!("${{1}}{GONE}")),
        // By shape, wherever they are.
        (made(r"(?i)(bearer\s+)[a-z0-9._~+/=-]{12,}"), format!("${{1}}{GONE}")),
        (made(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]*)*"), GONE.to_owned()),
    ];
    // A field or a meta of a page, its name before its value or after it. The quotes are those of HTML, or those of HTML inside a JSON
    // string: `\"`, or \u0022 where a script escapes them.
    let named = r#"name=(?:\\*["']|\\+u0022)[^"'\\]{0,60}(?:NAMES)[^"'\\]{0,40}(?:\\*["']|\\+u0022)"#;
    for (quote, value) in [
        ("\"", r#"[^"]+"#),
        ("'", "[^']+"),
        (r#"\\+""#, r#"(?:[^"\\]|\\+[^"\\])+"#),
        (r"\\+u0022", r#"(?:[^"\\]|\\+[^"\\u]|\\+u(?:[^0]|0[^0]|00[^2]|002[^2]))+"#),
    ] {
        places.push((made(&format!(r"(?i)({named}[^>]{{0,300}}?(?:value|content)={quote}){value}")), format!("${{1}}{GONE}")));
        places.push((
            made(&format!(r"(?i)((?:value|content)={quote}){value}({quote}[^<>]{{0,300}}?{named})")),
            format!("${{1}}{GONE}${{2}}"),
        ));
    }
    places
});

static SECRET_HEADER: LazyLock<Regex> = LazyLock::new(|| made(r"(?i)NAMES|auth|session|key"));

static SIGN_IN: LazyLock<Regex> = LazyLock::new(|| {
    made(
        r"(?i)^https?://(?:accounts\.|[^?#]*[/._-](?:log-?[io]n|sign-?in|auth|oauth2?|openid[a-z-]*|sso|passwords?|senha|challenge|session|token|login-actions|autentica[a-z]*|controle-?acesso|entrar|ingresar|inicia[a-z]*-?ses[a-z]*)(?:[/._-]|$|\?|#)|(?:login|auth|sso|id)\.)",
    )
});

/// Whether an address is one a person signs in through: what is sent there and what it answers is not kept, only that it was called.
/// A sign-in form may send its password with no name beside it, so no pattern would find it.
fn signs_in(url: &str) -> bool {
    SIGN_IN.is_match(url)
}

/// Whether the sent body was compressed.
fn packed(headers: &Value) -> bool {
    headers.as_object().is_some_and(|all| all.keys().any(|k| k.eq_ignore_ascii_case("content-encoding")))
}

/// The text of a body sent as gzip; `None` for another compression, or one that opens past [`ANSWER_MAX`].
fn unpacked(bytes: &str) -> Option<String> {
    use base64::Engine as _;
    // Nothing longer than what [`ANSWER_MAX`] bytes take is decoded: the limit on what gzip opens does not bound this allocation.
    if bytes.len() > PACKED_MAX {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(bytes).ok()?;
    let text = gunzip(&bytes)?;
    // A page may send gzip twice, the inner one written as a JSON map of its bytes (YouTube's `log_event`, 2026-12-22).
    Some(byte_map(&text).and_then(|inner| gunzip(&inner)).unwrap_or(text))
}

/// The text gzip bytes hold; `None` when they are not gzip, not text, or open past [`ANSWER_MAX`].
fn gunzip(bytes: &[u8]) -> Option<String> {
    use std::io::Read as _;
    let mut out = String::new();
    let read = flate2::read::GzDecoder::new(bytes).take(ANSWER_MAX as u64 + 1).read_to_string(&mut out).ok()?;
    (read <= ANSWER_MAX).then_some(out)
}

/// The bytes of a JSON object written as `{"0":31,"1":139,…}` (a byte array a page turned into JSON), when every index from 0 is
/// there, each value is a byte and the first two are gzip's; `None` for any other text.
fn byte_map(text: &str) -> Option<Vec<u8>> {
    if !text.starts_with(r#"{"0":31,"1":139,"#) {
        return None;
    }
    let map = serde_json::from_str::<Value>(text).ok()?;
    let map = map.as_object()?;
    (0..map.len()).map(|i| map.get(&i.to_string())?.as_u64().and_then(|b| u8::try_from(b).ok())).collect()
}

/// The text with its secrets replaced.
pub(crate) fn clean(body: &str) -> String {
    let mut out = body.to_owned();
    for (place, with) in PLACES.iter() {
        if let std::borrow::Cow::Owned(changed) = place.replace_all(&out, with.as_str()) {
            out = changed;
        }
    }
    out
}

/// Whether the sent body is a form's `name=value&name=value`.
fn is_form(headers: &Value) -> bool {
    let kind = headers.as_object().and_then(|all| all.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")));
    kind.and_then(|(_, v)| v.as_str()).is_some_and(|v| v.trim_start().to_ascii_lowercase().starts_with("application/x-www-form-urlencoded"))
}

/// A sent form with the name of each field and none of the values; an empty field stays empty.
fn names_of(form: &str) -> String {
    let field = |part: &str| match part.split_once('=') {
        Some((name, "")) => format!("{name}="),
        Some((name, _)) => format!("{name}={GONE}"),
        None if part.is_empty() => String::new(),
        None => GONE.to_owned(),
    };
    form.split('&').map(field).collect::<Vec<_>>().join("&")
}

/// The headers as JSON: every name kept, the value of a secret one replaced.
fn clean_headers(headers: &Value) -> String {
    let Some(all) = headers.as_object() else { return "{}".to_owned() };
    let kept: serde_json::Map<String, Value> = all
        .iter()
        .map(|(name, value)| {
            let value = if SECRET_HEADER.is_match(name) { GONE.to_owned() } else { clean(value.as_str().unwrap_or_default()) };
            (name.clone(), Value::String(value))
        })
        .collect();
    Value::Object(kept).to_string()
}

/// The text cut to `max` bytes at a character's edge, and whether it was cut.
fn cut(mut body: String, max: usize) -> (String, bool) {
    if body.len() <= max {
        return (body, false);
    }
    let mut end = max;
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    body.truncate(end);
    (body, true)
}

/// The answer's text out of what `Network.getResponseBody` or `Page.getResourceContent` gave, and whether only its start was read.
fn body_of(answer: &str) -> Option<(String, bool)> {
    use base64::Engine as _;
    let v: Value = serde_json::from_str(answer).ok()?;
    let body = v.get("body").or_else(|| v.get("content"))?.as_str()?;
    if v.get("base64Encoded").and_then(Value::as_bool) != Some(true) {
        return Some((body.to_owned(), false));
    }
    // Only the start that fits [`ANSWER_MAX`] is decoded, in whole groups of four characters; the rest would be cut anyway.
    let start = body.get(..body.len().min(PACKED_MAX) / 4 * 4)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(start).ok()?;
    Some((String::from_utf8_lossy(&bytes).into_owned(), body.len() > PACKED_MAX))
}

/// A call of a tab, on its way to the writer.
pub(crate) struct Told {
    tab: u32,
    at: String,
    call: Call,
}

/// A call as it is stored: nothing secret in it.
struct Row {
    tab: u32,
    at: String,
    app: String,
    page: String,
    url: String,
    sent_headers: String,
    sent: Option<String>,
    headers: String,
    answer: Option<String>,
    note: String,
    call: Call,
}

impl Row {
    fn of(told: Told, app: String) -> Self {
        let Told { tab, at, mut call } = told;
        let mut notes = std::mem::take(&mut call.note);
        let mut note = |why: &str| {
            if !notes.is_empty() {
                notes.push_str("; ");
            }
            notes.push_str(why);
        };
        let read = call.answer.take().and_then(|a| body_of(&a));
        // Told here: a secret replaced may shorten what was read to less than the limit.
        let short = read.as_ref().is_some_and(|(_, short)| *short);
        let (mut sent, mut answer) = (call.sent.take(), read.map(|(text, _)| text));
        if let Some(bytes) = call.packed.take() {
            sent = unpacked(&bytes);
            if sent.is_none() {
                note("sent body not kept: it could not be unpacked");
            }
        }
        // Bytes written as text: no pattern finds a secret in them.
        if sent.as_ref().is_some_and(|s| s.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))) {
            sent = None;
            note("sent body not kept: not text");
        }
        if signs_in(&call.url) {
            (sent, answer) = (None, None);
            note("sign-in address: no body kept");
        }
        // What a person typed in a form of the page: only a form goes to another page with a body. The names are each site's own, so no
        // list of names finds every secret in it, and the page that answers may repeat what was typed.
        if call.kind == "Document" && (sent.is_some() || call.method == "POST") {
            answer = None;
            sent = sent.filter(|_| is_form(&call.sent_headers)).map(|s| names_of(&s));
            note(FORM);
        }
        let sent = sent.map(|s| {
            let (s, was_cut) = cut(clean(&s), SENT_MAX);
            if was_cut {
                note("sent body cut");
            }
            s
        });
        let answer = answer.map(|s| {
            let (s, was_cut) = cut(clean(&s), ANSWER_MAX);
            if was_cut || short {
                note("answer cut");
            }
            s
        });
        Self {
            tab,
            at,
            app,
            page: clean(&call.page),
            url: clean(&call.url),
            sent_headers: clean_headers(&call.sent_headers),
            sent,
            headers: clean_headers(&call.headers),
            answer,
            note: notes,
            call,
        }
    }

    fn kept(&self) -> usize {
        [self.page.len(), self.url.len(), self.sent_headers.len(), self.headers.len()].iter().sum::<usize>()
            + self.sent.as_ref().map_or(0, String::len)
            + self.answer.as_ref().map_or(0, String::len)
    }
}

/// Takes out of a call what a value the person typed in the page through Casement may have left in it (`page_value.rs`): of the calls of
/// the document that held it, everything but the method, the address up to its path and how it ended; of every later one, the page's
/// address, which a form may have given the value.
fn withhold(mut call: Call, typed: crate::page_value::Typed) -> Call {
    if call.began < typed.at {
        return call;
    }
    call.page = crate::page_value::without_query(&call.page).to_owned();
    if let Some(headers) = call.sent_headers.as_object_mut() {
        headers.retain(|name, _| !name.eq_ignore_ascii_case("referer"));
    }
    if typed.covers(call.began) {
        call = emptied(call);
    }
    call
}

/// A call without what it carried: its method, its address up to the path and how it ended stay.
fn emptied(mut call: Call) -> Call {
    call.url = crate::page_value::without_query(&call.url).to_owned();
    (call.sent, call.packed, call.answer) = (None, None, None);
    (call.sent_headers, call.headers) = (Value::Null, Value::Null);
    if call.note.contains(TYPED) {
        return call;
    }
    call.noted(TYPED)
}

/// What a call that began while a field of its page for a password or a code held something is kept as. A form that goes to another page
/// keeps the names of its fields, which [`Row::of`] leaves of any form.
fn unsaid(call: Call) -> Call {
    if !call.secret || (call.kind == "Document" && call.method == "POST") {
        return call;
    }
    emptied(call)
}

/// The way to the writer thread, held by the application.
pub(crate) struct Calls {
    to: SyncSender<Told>,
    dropped: Arc<AtomicU64>,
}

impl Calls {
    /// Starts the writer thread.
    pub(crate) fn start(app: &AppHandle) -> Self {
        let (to, from) = mpsc::sync_channel::<Told>(QUEUE);
        let app = app.clone();
        if let Err(e) = std::thread::Builder::new().name("page-calls".into()).spawn(move || write_all(&app, &from)) {
            eprintln!("calls: the writer thread was not made, no call is kept: {e}");
        }
        Self { to, dropped: Arc::default() }
    }

    fn tell(&self, tab: u32, call: Call) {
        let told = Told { tab, at: crate::history::stamp(Utc::now()), call };
        if self.to.try_send(told).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The writer: takes the calls as they come, a batch a transaction.
fn write_all(app: &AppHandle, from: &Receiver<Told>) {
    let broker = Arc::clone(&app.state::<Arc<Broker>>());
    if let Err(e) = prune(&broker) {
        eprintln!("calls: the old calls were not pruned: {e}");
    }
    if let Err(e) = forget_typed(&broker) {
        eprintln!("calls: what was typed in earlier forms was not removed: {e}");
    }
    let mut since = 0_usize;
    // The application of each tab, for a call that ends after its tab closed.
    let mut apps: HashMap<u32, String> = HashMap::new();
    while let Ok(first) = from.recv() {
        std::thread::sleep(Duration::from_millis(300));
        let mut rows = Vec::new();
        for mut told in std::iter::once(first).chain(from.try_iter().take(BATCH - 1)) {
            if crate::tabs::closed_tab(app, told.tab) {
                continue;
            }
            if let Some(id) = crate::tabs::app_for_page_label(app, &format!("page-{}", told.tab)) {
                apps.insert(told.tab, id);
            }
            if let Some(typed) = crate::page_value::last_in(told.tab) {
                told.call = withhold(told.call, typed);
            }
            told.call = unsaid(told.call);
            let id = apps.get(&told.tab).cloned().unwrap_or_default();
            rows.push(Row::of(told, id));
        }
        if rows.is_empty() {
            continue;
        }
        if let Err(e) = store(&broker, &rows) {
            eprintln!("calls: {} calls were not written: {e}", rows.len());
        }
        since += rows.len();
        if since >= PRUNE_EVERY {
            since = 0;
            if let Err(e) = prune(&broker) {
                eprintln!("calls: the old calls were not pruned: {e}");
            }
        }
    }
}

fn store(broker: &Broker, rows: &[Row]) -> Result<(), String> {
    let first = rows.first().map(|r| r.at.as_str()).unwrap_or_default();
    broker.shell_write(DOMAIN, &format!("calls-{first}"), "calls.kept", |conn| {
        let mut put = conn
            .prepare_cached(
                "INSERT INTO page_call(at, tab, app, page, kind, method, url, status, mime, request_headers, request_body,
                 response_headers, response_body, ms, wire_bytes, kept_bytes, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            )
            .map_err(|e| e.to_string())?;
        for r in rows {
            put.execute(params![
                r.at,
                r.tab,
                r.app,
                r.page,
                r.call.kind,
                r.call.method,
                r.url,
                r.call.status,
                r.call.mime,
                r.sent_headers,
                r.sent,
                r.headers,
                r.answer,
                r.call.ms,
                i64::try_from(r.call.wire).unwrap_or(i64::MAX),
                i64::try_from(r.kept()).unwrap_or(i64::MAX),
                r.note
            ])
            .map_err(|e| e.to_string())?;
        }
        Ok(((), rows.len() as u64))
    })
}

/// Takes out of the forms kept before 2026-12-31 what was typed in them (BUGS `B-typed-access-code-kept-with-the-calls`). It is not a
/// migration: that would first copy the file, with the values in it. To be removed once no such call is left ([`KEEP_DAYS`]).
fn forget_typed(broker: &Broker) -> Result<(), String> {
    broker.shell_write(DOMAIN, &format!("calls-{}", crate::history::stamp(Utc::now())), "calls.typed_removed", |conn| {
        let typed = "kind = 'Document' AND (request_body IS NOT NULL OR method = 'POST') AND instr(note, ?1) = 0";
        let gone = "request_body = NULL, response_body = NULL, note = ?1 || CASE note WHEN '' THEN '' ELSE '; ' || note END";
        // The bytes are overwritten with zeros, not only given back to the file.
        conn.pragma_update(None, "secure_delete", "ON").map_err(|e| e.to_string())?;
        let done = conn.execute(&format!("UPDATE page_call SET {gone} WHERE {typed}"), params![FORM]);
        conn.pragma_update(None, "secure_delete", "OFF").map_err(|e| e.to_string())?;
        done.map(|n| ((), n as u64)).map_err(|e| e.to_string())
    })?;
    // The log written before the file may still hold the page as it was. At every start: a reader may have kept it in use at the last.
    broker.empty_log(DOMAIN)
}

/// Removes the calls older than [`KEEP_DAYS`], and the oldest ones past [`KEEP_BYTES`].
fn prune(broker: &Broker) -> Result<(), String> {
    let now = Utc::now();
    let oldest = crate::history::stamp(now - chrono::Duration::days(KEEP_DAYS));
    broker.shell_write(DOMAIN, &format!("calls-{}", crate::history::stamp(now)), "calls.pruned", |conn| {
        let aged = conn.execute("DELETE FROM page_call WHERE at < ?1", params![oldest]).map_err(|e| e.to_string())?;
        let past = conn
            .execute(
                "DELETE FROM page_call WHERE seq <= COALESCE((SELECT MAX(seq) FROM
                 (SELECT seq, SUM(kept_bytes) OVER (ORDER BY seq DESC) AS total FROM page_call) WHERE total > ?1), 0)",
                params![KEEP_BYTES],
            )
            .map_err(|e| e.to_string())?;
        Ok(((), (aged + past) as u64))
    })
}

/// The JSON of an answer. Some sites put a guard line before it (`)]}'`).
fn json_of(body: &str) -> Option<Value> {
    serde_json::from_str(&body[body.find(['{', '['])?..]).ok()
}

/// The part of a place that goes to the name `k` of an object: `.name`, or `["a.b"]` for a name that would read as something else.
fn step(k: &str) -> String {
    let plain = !k.is_empty() && !k.contains(|c: char| c.is_whitespace() || matches!(c, '.' | '[' | ']' | '"'));
    if plain {
        format!(".{k}")
    } else {
        format!("[{}]", Value::from(k))
    }
}

/// What stands at the place `rest` of `v`, with `rest` written as [`places`] writes it after the `$`.
fn at_place<'a>(v: &'a Value, rest: &str) -> Option<&'a Value> {
    if rest.is_empty() {
        return Some(v);
    }
    match v {
        Value::Object(all) => all.iter().find_map(|(k, v)| at_place(v, rest.strip_prefix(step(k).as_str())?)),
        Value::Array(all) => {
            let (i, rest) = rest.strip_prefix('[')?.split_once(']')?;
            at_place(all.get(i.parse::<usize>().ok()?)?, rest)
        }
        _ => None,
    }
}

/// The places of a JSON answer whose value holds `words`, as paths (`$.items[0].name`), five at most.
fn places(body: &str, words: &str) -> Vec<String> {
    fn walk(v: &Value, at: &str, words: &str, out: &mut Vec<String>) {
        if out.len() >= 5 {
            return;
        }
        match v {
            Value::Object(all) => all.iter().for_each(|(k, v)| walk(v, &format!("{at}{}", step(k)), words, out)),
            Value::Array(all) => all.iter().enumerate().for_each(|(i, v)| walk(v, &format!("{at}[{i}]"), words, out)),
            Value::String(s) if s.to_lowercase().contains(words) => out.push(at.to_owned()),
            Value::Number(n) if n.to_string() == words => out.push(at.to_owned()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(v) = json_of(body) {
        walk(&v, "$", &words.to_lowercase(), &mut out);
    }
    out
}

/// One call on a line.
type Head = (i64, String, String, String, String, String, Option<i64>, i64, String);
const HEAD: &str = "seq, at, app, kind, method, url, status, COALESCE(LENGTH(response_body), -1), note";

fn head_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Head> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
}

fn line((seq, at, app, kind, method, url, status, chars, note): &Head) -> String {
    let status = status.map_or("-".to_owned(), |s| s.to_string());
    let answer = if *chars >= 0 { format!("{chars} characters") } else { "no body".to_owned() };
    let short: String = url.chars().take(140).collect();
    let note = if note.is_empty() { String::new() } else { format!(" ({note})") };
    format!("{seq} {} {app} {kind} {method} {status} {short} [{answer}]{note}", at.get(11..19).unwrap_or(at))
}

const USAGE: &str = "Usage: /calls [app] | /calls show <number> [place] | /calls find <text>";
/// Characters shown of each part of a call.
const PART_MAX: usize = 4_000;
/// Characters shown of one place of an answer.
const PLACE_MAX: usize = 40_000;

/// `/calls`: what is kept, the last data calls of an application, one call, one place of its answer, or the calls whose answer holds a text.
fn answer(broker: &Broker, args: &str, dropped: u64) -> Result<String, String> {
    let args = args.trim();
    let (word, rest) = args.split_once(char::is_whitespace).map_or((args, ""), |(a, b)| (a, b.trim()));
    match word {
        "" => summary(broker, dropped),
        "show" => {
            let (seq, place) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
            let seq = seq.parse().map_err(|_| USAGE.to_owned())?;
            if place.is_empty() {
                show(broker, seq)
            } else {
                show_place(broker, seq, place)
            }
        }
        "find" if rest.is_empty() => Err(USAGE.to_owned()),
        "find" => find(broker, rest),
        app if rest.is_empty() => of_app(broker, &app.to_lowercase()),
        _ => Err(USAGE.to_owned()),
    }
}

fn summary(broker: &Broker, dropped: u64) -> Result<String, String> {
    broker.shell_read(DOMAIN, |conn| {
        let e = |e: rusqlite::Error| e.to_string();
        let mut read = conn
            .prepare(
                "SELECT app, COUNT(*), SUM(kind IN ('XHR', 'Fetch')), SUM(kind IN ('XHR', 'Fetch') AND response_body IS NOT NULL),
                 SUM(kept_bytes), MAX(at) FROM page_call GROUP BY app ORDER BY 6 DESC",
            )
            .map_err(e)?;
        let rows = read
            .query_map([], |r| {
                let (app, all, data, bodies, bytes, last): (String, i64, i64, i64, i64, String) =
                    (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
                let app = if app.is_empty() { "-".to_owned() } else { app };
                Ok(format!("{app}: {all} calls, {data} of data, {bodies} with their answer, {} KB, last {last}", bytes / 1024))
            })
            .map_err(e)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(e)?;
        let head = format!("Every page's calls are kept, always; {KEEP_DAYS} days or 1 GB. Dropped in this run: {dropped}.");
        Ok(if rows.is_empty() { format!("{head}\nNothing kept yet.") } else { format!("{head}\n{}", rows.join("\n")) })
    })
}

fn of_app(broker: &Broker, app: &str) -> Result<String, String> {
    broker.shell_read(DOMAIN, |conn| {
        let e = |e: rusqlite::Error| e.to_string();
        let sql =
            format!("SELECT {HEAD} FROM page_call WHERE app = ?1 AND kind IN ('XHR', 'Fetch', 'Document') ORDER BY seq DESC LIMIT 30");
        let mut rows: Vec<Head> =
            conn.prepare(&sql).map_err(e)?.query_map(params![app], head_of).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        rows.reverse();
        Ok(if rows.is_empty() { format!("No call of `{app}` is kept.") } else { rows.iter().map(line).collect::<Vec<_>>().join("\n") })
    })
}

fn show(broker: &Broker, seq: i64) -> Result<String, String> {
    use rusqlite::OptionalExtension as _;
    broker.shell_read(DOMAIN, |conn| {
        let sql =
            format!("SELECT {HEAD}, request_headers, request_body, response_headers, response_body, ms FROM page_call WHERE seq = ?1");
        let found = conn
            .query_row(&sql, params![seq], |r| {
                let part = |name: &str, body: Option<String>| {
                    let body = body.unwrap_or_else(|| "none kept".to_owned());
                    let shown: String = body.chars().take(PART_MAX).collect();
                    let more = if shown.len() == body.len() {
                        String::new()
                    } else if name == "Answer" {
                        format!("\n[cut: `/calls show {seq} <place>` gives one place of a JSON answer, as `/calls find` writes it, such as $.items[0]; $ is all of it]")
                    } else {
                        "\n[cut: the rest is in the database]".to_owned()
                    };
                    format!("\n\n{name}:\n{shown}{more}")
                };
                let ms: i64 = r.get(13)?;
                Ok(format!(
                    "{}\n{ms} ms{}{}{}{}",
                    line(&head_of(r)?),
                    part("Request headers", r.get(9)?),
                    part("Sent", r.get(10)?),
                    part("Answer headers", r.get(11)?),
                    part("Answer", r.get(12)?)
                ))
            })
            .optional()
            .map_err(|e| e.to_string())?;
        found.ok_or_else(|| format!("No call {seq} is kept."))
    })
}

/// One place of the answer of call `seq`: a text as it is, anything else as JSON.
fn show_place(broker: &Broker, seq: i64, place: &str) -> Result<String, String> {
    use rusqlite::OptionalExtension as _;
    let kept: Option<Option<String>> = broker.shell_read(DOMAIN, |conn| {
        conn.query_row("SELECT response_body FROM page_call WHERE seq = ?1", params![seq], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())
    })?;
    let body = kept.ok_or_else(|| format!("No call {seq} is kept."))?.ok_or_else(|| format!("No answer of call {seq} is kept."))?;
    let whole = json_of(&body).ok_or_else(|| format!("The answer of call {seq} is not JSON, so it has no places."))?;
    let found = place
        .strip_prefix('$')
        .and_then(|rest| at_place(&whole, rest))
        .ok_or_else(|| format!("The answer of call {seq} has nothing at {place}. `/calls find <text>` says the places of a text."))?;
    let told = match found {
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).map_err(|e| e.to_string())?,
    };
    let shown: String = told.chars().take(PLACE_MAX).collect();
    let more = if shown.len() < told.len() {
        format!("\n[cut: {PLACE_MAX} characters of {}; ask for a place inside it]", told.chars().count())
    } else {
        String::new()
    };
    Ok(format!("{place} of call {seq}:\n{shown}{more}"))
}

fn find(broker: &Broker, words: &str) -> Result<String, String> {
    broker.shell_read(DOMAIN, |conn| {
        let e = |e: rusqlite::Error| e.to_string();
        let sql = format!(
            "SELECT {HEAD}, response_body FROM page_call WHERE seq > (SELECT COALESCE(MAX(seq), 0) FROM page_call) - ?2
             AND response_body IS NOT NULL AND INSTR(LOWER(response_body), LOWER(?1)) > 0 ORDER BY seq DESC LIMIT 10"
        );
        let rows = conn
            .prepare(&sql)
            .map_err(e)?
            .query_map(params![words, FIND_ROWS], |r| {
                let at = places(&r.get::<_, String>(9)?, words);
                let at = if at.is_empty() { String::new() } else { format!("\n   {}", at.join(", ")) };
                Ok(format!("{}{at}", line(&head_of(r)?)))
            })
            .map_err(e)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(e)?;
        Ok(if rows.is_empty() { format!("No kept answer holds `{words}`.") } else { rows.join("\n") })
    })
}

/// `/calls [app] | show <number> [place] | find <text>`.
#[tauri::command]
pub(crate) async fn calls_run(args: String, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dropped = app.try_state::<Calls>().map_or(0, |c| c.dropped.load(Ordering::Relaxed));
        let broker = Arc::clone(&app.state::<Arc<Broker>>());
        answer(&broker, &args, dropped)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Attaches a page webview made a moment ago: from here on its calls are kept for as long as it lives.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn attach(app: &AppHandle, page: &Webview, tab: u32) {
    use std::cell::RefCell;
    use std::rc::Rc;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
    use webview2_com::{take_pwstr, CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler};
    use windows::core::{HSTRING, PWSTR};

    const EVENTS: [&str; 6] = [
        TOLD,
        "Network.requestWillBeSentExtraInfo",
        "Network.requestWillBeSent",
        "Network.responseReceived",
        "Network.loadingFinished",
        "Network.loadingFailed",
    ];

    /// One protocol method asked of the engine, and what is done with its answer. On the interface thread only.
    fn ask(core: &ICoreWebView2, method: &str, params: &Value, done: impl FnOnce(Result<String, String>) + 'static) {
        let done = Rc::new(RefCell::new(Some(done)));
        let late = Rc::clone(&done);
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            let done = late.borrow_mut().take();
            if let Some(done) = done {
                done(result.map(|()| json).map_err(|e| e.message()));
            }
            Ok(())
        }));
        // SAFETY: `core` is live and this is its own thread; the strings outlive the call and the engine takes its own reference to
        // the handler, which it calls once.
        let sent =
            unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params.to_string().as_str()), &handler) };
        if let Err(e) = sent {
            let done = done.borrow_mut().take();
            if let Some(done) = done {
                done(Err(e.message()));
            }
        }
    }

    /// The answer of a call asked of the engine with `method`, then the call told.
    fn bring(core: &ICoreWebView2, app: &AppHandle, tab: u32, method: &str, params: &Value, mut call: Call) {
        let app = app.clone();
        ask(core, method, params, move |answer| {
            match answer {
                Ok(json) => call.answer = Some(json),
                Err(e) => call = call.noted(&format!("the engine did not give the answer: {e}")),
            }
            if let Some(calls) = app.try_state::<Calls>() {
                calls.tell(tab, call);
            }
        });
    }

    /// The first document's text, which the engine's page domain keeps even when its network events were missed.
    fn bring_first(core: &ICoreWebView2, app: &AppHandle, tab: u32, frame: &str, call: Call) {
        ask(core, "Page.enable", &serde_json::json!({}), |_| {});
        let params = serde_json::json!({ "frameId": frame, "url": call.url });
        bring(core, app, tab, "Page.getResourceContent", &params, call);
    }

    let app = app.clone();
    let asked = page.with_webview(move |platform| {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else {
            eprintln!("calls: tab {tab} has no engine object; its calls are not kept");
            return;
        };
        let book = Rc::new(RefCell::new(Book::default()));
        for name in EVENTS {
            let (app, book) = (app.clone(), Rc::clone(&book));
            let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |sender, args| {
                let (Some(core), Some(args)) = (sender.as_ref(), args.as_ref()) else { return Ok(()) };
                let mut out = PWSTR::null();
                // SAFETY: `args` is live for the call, `&mut out` is a valid out-parameter, and the string is the engine's
                // allocation, taken once by `take_pwstr`.
                let json = unsafe {
                    if args.ParameterObjectAsJson(&mut out).is_err() {
                        return Ok(());
                    }
                    take_pwstr(out)
                };
                let Ok(params) = serde_json::from_str::<Value>(&json) else { return Ok(()) };
                let Some(calls) = app.try_state::<Calls>() else { return Ok(()) };
                let (step, first) = {
                    let mut book = book.borrow_mut();
                    (book.accept(name, &params), book.first_due(name, &params))
                };
                match step {
                    Step::Nothing => {}
                    Step::Write(over) => over.into_iter().for_each(|c| calls.tell(tab, c)),
                    Step::Ask(id, call) => {
                        bring(core, &app, tab, "Network.getResponseBody", &serde_json::json!({ "requestId": id }), *call);
                    }
                }
                if let Some((frame, call)) = first {
                    bring_first(core, &app, tab, &frame, call);
                }
                Ok(())
            }));
            // SAFETY: as above; the handler is the engine's to keep for the webview's life and `&mut token` is a valid out-parameter.
            let added = unsafe {
                core.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)).and_then(|receiver| {
                    let mut token = 0_i64;
                    receiver.add_DevToolsProtocolEventReceived(&handler, &mut token)
                })
            };
            if let Err(e) = added {
                eprintln!("calls: tab {tab}: {name} is not heard: {e}");
            }
        }
        ask(&core, "Runtime.addBinding", &serde_json::json!({ "name": TELLS }), move |answer| {
            if let Err(e) = answer {
                eprintln!("calls: tab {tab}: the page cannot tell that a password is being typed: {e}");
            }
        });
        ask(&core, "Network.enable", &serde_json::json!({}), move |answer| {
            if let Err(e) = answer {
                eprintln!("calls: tab {tab}: Network.enable was refused: {e}");
            }
        });
        // The webview was already on its way to its first address when it was attached: the frame tree names the document whose
        // beginning was missed (YouTube's first page, 2026-12-18).
        let (again, app) = (core.clone(), app.clone());
        ask(&core, "Page.getFrameTree", &serde_json::json!({}), move |answer| {
            let tree = answer.ok().and_then(|json| serde_json::from_str::<Value>(&json).ok()).unwrap_or(Value::Null);
            let due = book.borrow_mut().adopt(&tree);
            if let Some((frame, call)) = due {
                bring_first(&again, &app, tab, &frame, call);
            }
        });
    });
    if let Err(e) = asked {
        eprintln!("calls: tab {tab} was not attached: {e}");
    }
}

#[cfg(not(windows))]
pub(crate) fn attach(_app: &AppHandle, _page: &Webview, _tab: u32) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sent(id: &str, kind: &str, url: &str) -> Value {
        json!({ "requestId": id, "type": kind, "documentURL": "https://s.example/", "request": { "url": url, "method": "GET", "headers": {} } })
    }

    fn answered(id: &str, mime: &str) -> Value {
        json!({ "requestId": id, "type": "Fetch", "response": { "url": "https://s.example/late", "status": 200, "mimeType": mime, "headers": {} } })
    }

    #[test]
    fn a_data_call_asks_for_its_answer_and_an_image_does_not() {
        let mut b = Book::default();
        assert!(matches!(b.accept("Network.requestWillBeSent", &sent("1", "Fetch", "https://s.example/list")), Step::Nothing));
        b.accept("Network.responseReceived", &answered("1", "application/json"));
        let Step::Ask(id, call) = b.accept("Network.loadingFinished", &json!({ "requestId": "1", "encodedDataLength": 12.0 })) else {
            panic!("the answer was not asked for")
        };
        assert_eq!((id.as_str(), call.status, call.wire), ("1", Some(200), 12));
        b.accept("Network.requestWillBeSent", &sent("2", "Image", "https://s.example/a.png"));
        assert!(matches!(b.accept("Network.loadingFinished", &json!({ "requestId": "2" })), Step::Write(c) if c.len() == 1));
        assert!(b.open.is_empty());
    }

    /// Until 2026-12-23 a call that went with the session's cookie was kept as one that needs no session.
    #[test]
    fn a_call_that_went_with_a_cookie_says_so_and_never_keeps_it() {
        let extra = |id: &str| json!({ "requestId": id, "headers": { "cookie": "sid=abc" }, "associatedCookies": [] });
        let blocked = json!({ "requestId": "3", "headers": {}, "associatedCookies": [{ "blockedReasons": ["SameSiteLax"] }] });
        let mut b = Book::default();
        b.accept("Network.requestWillBeSentExtraInfo", &extra("1"));
        for id in ["1", "2", "3"] {
            b.accept("Network.requestWillBeSent", &sent(id, "Fetch", "https://s.example/x"));
        }
        b.accept("Network.requestWillBeSentExtraInfo", &extra("2"));
        b.accept("Network.requestWillBeSentExtraInfo", &blocked);
        let kept = |id: &str| clean_headers(&b.open[id].sent_headers);
        assert_eq!([kept("1"), kept("2"), kept("3")], [r#"{"Cookie":"[redacted]"}"#, r#"{"Cookie":"[redacted]"}"#, "{}"]);
        assert!(b.cookies.is_empty());
    }

    #[test]
    fn a_redirect_a_failure_and_a_call_seen_late_are_each_a_call() {
        let mut b = Book::default();
        b.accept("Network.requestWillBeSent", &sent("1", "Document", "https://s.example/a"));
        let mut next = sent("1", "Document", "https://s.example/b");
        next["redirectResponse"] = json!({ "status": 302, "mimeType": "", "headers": {} });
        let Step::Write(over) = b.accept("Network.requestWillBeSent", &next) else { panic!("the redirect was lost") };
        assert_eq!((over[0].url.as_str(), over[0].status), ("https://s.example/a", Some(302)));
        let Step::Write(over) = b.accept("Network.loadingFailed", &json!({ "requestId": "1", "errorText": "net::ERR_ABORTED" })) else {
            panic!("the failure was lost")
        };
        assert!(over[0].note.contains("net::ERR_ABORTED"));
        b.accept("Network.responseReceived", &answered("9", "application/json"));
        assert!(matches!(b.accept("Network.loadingFinished", &json!({ "requestId": "9" })), Step::Ask(..)));
        assert!(matches!(b.accept("Network.loadingFinished", &json!({ "requestId": "never" })), Step::Nothing));
    }

    #[test]
    fn the_first_document_is_kept_when_its_beginning_was_missed() {
        let tree =
            json!({ "frameTree": { "frame": { "id": "F", "loaderId": "L", "url": "https://s.example/", "mimeType": "text/html" } } });
        let end = json!({ "requestId": "L" });
        // Its end is heard after the tree.
        let mut b = Book::default();
        assert!(b.adopt(&tree).is_none());
        assert!(b.first_due("Network.loadingFinished", &json!({ "requestId": "other" })).is_none());
        assert!(matches!(b.first_due("Network.loadingFinished", &end), Some((f, c)) if f == "F" && c.url == "https://s.example/"));
        assert!(b.first_due("Network.loadingFinished", &end).is_none());
        // Its end was heard before the tree.
        let mut b = Book::default();
        b.first_due("Network.loadingFinished", &end);
        assert!(b.adopt(&tree).is_some());
        // Its request or its answer was heard: it is a call like any other.
        let mut b = Book::default();
        b.accept("Network.requestWillBeSent", &sent("L", "Document", "https://s.example/"));
        assert!(b.adopt(&tree).is_none() && b.first.is_none());
        let mut b = Book::default();
        b.adopt(&tree);
        b.first_due("Network.responseReceived", &answered("L", "text/html"));
        assert!(b.first.is_none());
    }

    #[test]
    fn a_compressed_body_is_opened_before_its_secrets_are_looked_for() {
        use base64::Engine as _;
        use std::io::Write as _;
        let hidden = ["Zq", "91", "vK"].concat().repeat(3);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(format!(r#"{{"query":"rust","token":"{hidden}"}}"#).as_bytes()).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.encode(gz.finish().unwrap());
        let mut b = Book::default();
        let mut p = sent("1", "Fetch", "https://s.example/x");
        p["request"]["headers"] = json!({ "Content-Encoding": "gzip" });
        p["request"]["postData"] = json!("\u{1f}bytes");
        p["request"]["postDataEntries"] = json!([{ "bytes": bytes }]);
        b.accept("Network.requestWillBeSent", &p);
        let call = b.open.remove("1").unwrap();
        let row = Row::of(Told { tab: 1, at: "t".into(), call }, "x".into());
        let body = row.sent.unwrap();
        assert!(body.contains("rust") && !body.contains(&hidden), "{body}");
        let mut call = Call::new("Fetch", "https://s.example/x");
        call.sent = Some("\u{1f}bytes".into());
        assert!(Row::of(Told { tab: 1, at: "t".into(), call }, "x".into()).sent.is_none());
    }

    #[test]
    fn gzip_written_as_a_map_of_bytes_inside_gzip_is_opened_too() {
        use base64::Engine as _;
        use std::io::Write as _;
        let zip = |bytes: &[u8]| {
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            gz.write_all(bytes).unwrap();
            gz.finish().unwrap()
        };
        let inner = zip(br#"{"events":["page-shown"]}"#);
        let map = format!("{{{}}}", inner.iter().enumerate().map(|(i, b)| format!(r#""{i}":{b}"#)).collect::<Vec<_>>().join(","));
        assert_eq!(byte_map(&map).as_deref(), Some(inner.as_slice()));
        let outer = base64::engine::general_purpose::STANDARD.encode(zip(map.as_bytes()));
        assert_eq!(unpacked(&outer).as_deref(), Some(r#"{"events":["page-shown"]}"#));
        // A body past what the limit takes in base64 is not decoded at all; an answer is decoded only up to the limit.
        assert!(unpacked(&"A".repeat(PACKED_MAX + 4)).is_none());
        let long = format!(r#"{{"body":"{}","base64Encoded":true}}"#, "QUJD".repeat(PACKED_MAX / 4 + 10));
        let (read, short) = body_of(&long).unwrap();
        assert!(short, "the rest was not read, and it is said");
        assert_eq!(read.len(), PACKED_MAX / 4 * 3, "whole groups up to the limit, no more");
        assert!(read.starts_with("ABCABC"));
        assert_eq!(body_of(r#"{"body":"QUJD","base64Encoded":true}"#), Some(("ABC".to_owned(), false)));
        let edge = format!(r#"{{"body":"{}","base64Encoded":true}}"#, "QUJD".repeat(PACKED_MAX / 4));
        assert!(!body_of(&edge).unwrap().1, "read whole at the limit itself");
        // A map with an index missing, a value past a byte, or other first bytes stays the text it is.
        assert!(byte_map(r#"{"0":31,"1":139,"3":8}"#).is_none());
        assert!(byte_map(r#"{"0":31,"1":139,"2":256}"#).is_none());
        assert!(byte_map(r#"{"0":1,"1":2}"#).is_none());
        assert!(byte_map("").is_none());
        let plain = base64::engine::general_purpose::STANDARD.encode(zip(br#"{"0":31,"1":139,"2":8}"#));
        assert_eq!(unpacked(&plain).as_deref(), Some(r#"{"0":31,"1":139,"2":8}"#));
    }

    #[test]
    fn the_waiting_calls_are_written_when_they_are_too_many() {
        let mut b = Book::default();
        for i in 0..OPEN_MAX {
            assert!(matches!(b.accept("Network.requestWillBeSent", &sent(&i.to_string(), "Fetch", "https://s.example/x")), Step::Nothing));
        }
        assert!(
            matches!(b.accept("Network.requestWillBeSent", &sent("one more", "Fetch", "https://s.example/x")), Step::Write(c) if c.len() == OPEN_MAX)
        );
        assert_eq!(b.open.len(), 1);
    }

    #[test]
    fn every_place_a_secret_is_written_loses_it_and_the_rest_stays() {
        // The value is made here: no credential-shaped literal in the source.
        let hidden = ["Zq", "91", "vK"].concat().repeat(3);
        let jwt = format!("{}{}.{}.{}", "ey", "Jhbcdefgh", "abcdefghijk", "sigsigsig");
        for body in [
            format!(r#"{{"user":"ana","password":"{hidden}\"x","n":1}}"#),
            format!(r#"{{"inner":"{{\"user\":\"ana\",\"accessToken\":\"{hidden}\"}}"}}"#),
            format!("user=ana&senha={hidden}&n=1"),
            format!("f.req=%7B%22user%22%3A%22ana%22%2C%22password%22%3A%22{hidden}%22%7D"),
            format!("https://s.example/a?user=ana&access_token={hidden}#x"),
            format!("--b\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\n{hidden}\r\n--b user ana"),
            format!(r#"<p>ana</p><input type="hidden" name="csrf_token" value="{hidden}">"#),
            format!("ana {} {hidden}", "Bearer"),
            // Reported by web2api (2026-12-23): HTML and addresses inside JSON, whose quotes are escaped.
            format!(r#"{{"html":"<p>ana</p><input name=\"csrf_field\" value=\"{hidden}\/{hidden}\">"}}"#),
            format!(r#"{{"html":"\u003cp\u003eana\u003cinput name=\u0022csrf\u0022 value=\u0022{hidden}\/{hidden}\u0022"}}"#),
            format!(r#"{{"html":"<a href=\"/p?user=ana&code={hidden}\">x</a>"}}"#),
            format!(r#"{{"next":"/p?user=ana\u0026token={hidden}\/{hidden}\u0026n=1"}}"#),
            format!(r#"{{"next":"/p?user\u003dana\u0026token\u003d{hidden}"}}"#),
            // A quote and a slash inside the value, one level down, and a value two levels down.
            format!(r#"{{"inner":"{{\"user\":\"ana\",\"password\":\"x\\\"{hidden}\\/{hidden}\"}}"}}"#),
            format!(r#"{{"a":"{{\"b\":\"{{\\\"user\\\":\\\"ana\\\",\\\"token\\\":\\\"{hidden}\\\"}}\"}}"}}"#),
            // The value before the name, and the other quote inside a value.
            format!(r#"<p>ana</p><input value="{hidden}" type="hidden" name="csrf_token">"#),
            format!(r#"{{"html":"<p>ana</p><input value=\"{hidden}\" name=\"csrf_token\">"}}"#),
            format!(r#"<p>ana</p><input name="token" value="it's{hidden}">"#),
            // An answer cut before the closing quote.
            format!(r#"{{"user":"ana","token":"{hidden}"#),
        ] {
            let out = clean(&body);
            assert!(!out.contains(&hidden), "{out}");
            assert!(out.contains("ana") && out.contains(GONE), "{out}");
            if serde_json::from_str::<Value>(&body).is_ok() {
                assert!(serde_json::from_str::<Value>(&out).is_ok(), "no longer JSON: {out}");
            }
        }
        for (body, left) in [
            (r#"{"html":"<a href=\"/p?code=abc\">x</a>"}"#, r#"{"html":"<a href=\"/p?code=[redacted]\">x</a>"}"#),
            (r#"{"passwordScore":-0.85e-3,"n":1}"#, r#"{"passwordScore":"[redacted]","n":1}"#),
            // The end of the text that holds the address is not the end of the value.
            (r#"{"at":"/p?token=abc\\"}"#, r#"{"at":"/p?token=[redacted]\\"}"#),
            // Another field of the page, before the secret one, stays.
            (
                r#"<input name="q" value="rust"><input name="csrf" value="abc">"#,
                r#"<input name="q" value="rust"><input name="csrf" value="[redacted]">"#,
            ),
        ] {
            assert_eq!(clean(body), left);
        }
        assert!(!clean(&format!("ana {jwt}")).contains(&jwt));
        assert_eq!(clean(r#"{"cvv":123,"total":45}"#), format!(r#"{{"cvv":"{GONE}","total":45}}"#));
        let plain = r#"{"title":"Vaga","items":[{"id":7,"city":"São Paulo"}]}"#;
        assert_eq!(clean(plain), plain);
        let headers = clean_headers(&json!({ "Cookie": hidden, "X-Api-Key": hidden, "accept": "application/json" }));
        assert!(!headers.contains(&hidden) && headers.contains("application/json") && headers.contains("Cookie"));
    }

    #[test]
    fn a_sign_in_address_keeps_no_body() {
        for url in [
            "https://accounts.google.com/v3/anything",
            "https://login.s.example/x",
            "https://s.example/api/auth/session",
            "https://s.example/login",
            "https://s.example/oauth2?x=1",
            "https://s.example/SimplesNacional/controleAcesso/Autentica.aspx?id=6",
            "https://s.example/autenticacao/x",
            "https://s.example/iniciar-sesion",
            "https://s.example/entrar",
            "https://s.example/users/sign_in".replace("sign_in", "sign-in").as_str(),
        ] {
            assert!(signs_in(url), "{url}");
        }
        for url in [
            "https://s.example/authors",
            "https://s.example/acesso-a-informacao",
            "https://s.example/api/jobs?q=login",
            "https://s.example/blogin/x",
        ] {
            assert!(!signs_in(url), "{url}");
        }
        let mut call = Call::new("Fetch", "https://s.example/login");
        call.sent = Some("a positional value".into());
        call.answer = Some(json!({ "body": "b", "base64Encoded": false }).to_string());
        let row = Row::of(Told { tab: 1, at: "t".into(), call }, "x".into());
        assert!(row.sent.is_none() && row.answer.is_none() && row.note.contains("sign-in"));
    }

    #[test]
    fn a_call_of_a_page_where_the_person_typed_a_value_keeps_nothing_that_could_hold_it() {
        let mut typed = crate::page_value::Typed::new(Instant::now());
        let call = || {
            let mut call = Call::new("XHR", "https://site.test/in?otp=marca-1#marca-1");
            call.page = "https://site.test/login?otp=marca-1".into();
            call.sent = Some(r#"{"pin":"marca-1"}"#.into());
            call.answer = Some("you wrote marca-1".into());
            call.sent_headers = json!({ "Referer": "https://site.test/login?otp=marca-1", "x-pin": "marca-1" });
            call.headers = json!({ "location": "/home?otp=marca-1" });
            call
        };
        let held = withhold(call(), typed);
        assert!(!format!("{held:?}").contains("marca-1"), "{held:?}");
        assert_eq!((held.url.as_str(), held.note.as_str()), ("https://site.test/in", TYPED));
        // The document that followed: its calls are kept, without the address the form gave it.
        let gone = Instant::now();
        typed.next(gone);
        let mut later = call();
        later.began = gone + Duration::from_millis(1);
        let later = withhold(later, typed);
        assert_eq!((later.page.as_str(), later.sent_headers.get("Referer")), ("https://site.test/login", None));
        assert!(later.sent.is_some() && later.answer.is_some() && later.note.is_empty());
        // One made before the value was written is left as it was.
        let mut before = call();
        before.began = typed.at.checked_sub(Duration::from_millis(1)).unwrap_or(typed.at);
        if before.began < typed.at {
            assert!(withhold(before, typed).page.contains("otp"));
        }
    }

    #[test]
    fn while_a_field_for_a_password_holds_something_the_page_s_calls_keep_nothing_they_carried() {
        let told = |frame: i64, word: &str| json!({ "name": TELLS, "payload": word, "executionContextId": frame });
        let mut n = 0;
        let mut kept = |b: &mut Book, kind: &str, method: &str| {
            n += 1;
            let mut p = sent(&n.to_string(), kind, "https://s.example/in?q=marca-1");
            p["request"]["method"] = method.into();
            p["request"]["postData"] = "campo7=marca-1".into();
            p["request"]["headers"] = json!({ "content-type": "application/x-www-form-urlencoded" });
            b.accept("Network.requestWillBeSent", &p);
            let call = unsaid(b.open[&n.to_string()].clone());
            Row::of(Told { tab: 1, at: crate::history::stamp(Utc::now()), call }, "x".into())
        };
        let mut b = Book::default();
        assert_eq!(kept(&mut b, "Fetch", "POST").sent.as_deref(), Some("campo7=marca-1"));
        b.accept(TOLD, &json!({ "name": "other", "payload": "1", "executionContextId": 1 }));
        assert!(kept(&mut b, "Fetch", "POST").sent.is_some(), "another script's word was taken");
        b.accept(TOLD, &told(1, "1"));
        b.accept(TOLD, &told(2, "1"));
        b.accept(TOLD, &told(2, "0"));
        let row = kept(&mut b, "Fetch", "POST");
        assert_eq!((row.sent.as_deref(), row.url.as_str(), row.note.as_str()), (None, "https://s.example/in", TYPED));
        assert_eq!(kept(&mut b, "Document", "POST").sent, Some(format!("campo7={GONE}")), "a form keeps its names");
        b.accept(TOLD, &told(1, "0"));
        assert!(kept(&mut b, "Fetch", "POST").sent.is_some(), "the field was emptied and nothing is kept");
        // A frame that went without a word.
        b.accept(TOLD, &told(1, "1"));
        if let Some(long_ago) = Instant::now().checked_sub(BELIEVED) {
            b.secrets.insert(1, long_ago);
            assert!(kept(&mut b, "Fetch", "POST").sent.is_some());
        }
    }

    /// BUGS `B-typed-access-code-kept-with-the-calls`: a tax portal's form, its field names as read in the live page on 2026-12-31.
    #[test]
    fn a_form_sent_by_going_to_another_page_keeps_its_names_and_nothing_typed() {
        let form = |kind: &str, content: &str, body: &str| {
            let mut call = Call::new(kind, "https://www8.site.test/Servicos/Grupo.aspx?grp=4");
            call.sent_headers = json!({ "content-type": content });
            call.sent = Some(body.into());
            call.answer = Some(json!({ "body": "you wrote marca-1", "base64Encoded": false }).to_string());
            Row::of(Told { tab: 1, at: crate::history::stamp(Utc::now()), call }, "x".into())
        };
        let body = "__VIEWSTATE=%2FwEP&ctl00%24authForm%24txtCNPJ=123&ctl00%24authForm%24txtCodigoAcesso=456&campo7=a=b&vacio=&suelto";
        let row = form("Document", "application/x-www-form-urlencoded; charset=UTF-8", body);
        assert_eq!(
            row.sent.as_deref(),
            Some(format!("__VIEWSTATE={GONE}&ctl00%24authForm%24txtCNPJ={GONE}&ctl00%24authForm%24txtCodigoAcesso={GONE}&campo7={GONE}&vacio=&{GONE}").as_str())
        );
        assert_eq!((row.answer.as_deref(), row.note.as_str()), (None, FORM));
        assert!(form("Document", "multipart/form-data; boundary=b", "--b\r\n\r\nabc").sent.is_none());
        let own = form("XHR", "application/x-www-form-urlencoded", "q=rust&n=1");
        assert_eq!((own.sent.as_deref(), own.answer.as_deref()), (Some("q=rust&n=1"), Some("you wrote marca-1")));

        // One kept before the rule loses it at the next start, and the others stay as they are.
        let folder = crate::stores::TestFolder::new("calls-typed");
        let broker = crate::stores::broker_in(folder.0.clone());
        let mut old = form("Document", "application/x-www-form-urlencoded", body);
        (old.sent, old.note) = (Some("campo7=marca-1".into()), "redirected".into());
        store(&broker, &[old, row]).unwrap();
        let on_disk = || {
            let holds = |f: &str| std::fs::read(folder.0.join(f)).is_ok_and(|b| b.windows(7).any(|w| w == b"marca-1"));
            holds("calls.sqlite") || holds("calls.sqlite-wal")
        };
        assert!(on_disk());
        forget_typed(&broker).unwrap();
        assert!(!on_disk());
        store(&broker, &[form("XHR", "application/x-www-form-urlencoded", "q=rust")]).unwrap();
        forget_typed(&broker).unwrap();
        let first = answer(&broker, "show 1", 0).unwrap();
        assert!(!first.contains("marca-1") && first.contains(&format!("{FORM}; redirected")), "{first}");
        assert!(answer(&broker, "show 2", 0).unwrap().contains("txtCodigoAcesso"));
        assert!(answer(&broker, "show 3", 0).unwrap().contains("q=rust"));
    }

    #[test]
    fn a_code_of_access_and_a_short_name_for_a_password_lose_their_value_in_a_page_s_own_call() {
        for name in [
            "txtCodigoAcesso",
            "codigo_de_acesso",
            "c%C3%B3digoAcesso",
            "codAcceso",
            "codigoSeguranca",
            "access_code",
            "accessCode",
            "passcode",
            "pwd",
            "txtPass",
            "user%5Bpass%5D",
            "clave",
            "contrasena",
        ] {
            assert_eq!(clean(&format!("a=1&{name}=456789&b=2")), format!("a=1&{name}={GONE}&b=2"));
        }
        // A control inside many others: its whole name is longer than what is looked at before the word.
        let deep = format!("a=1&{}txtSenha=456789", "ctl00%24Conteudo%24".repeat(6));
        assert_eq!(clean(&deep), deep.replace("456789", GONE));
        assert_eq!(
            clean(r#"{"código de acesso":"456","codigoAcesso":456,"n":1}"#),
            format!(r#"{{"código de acesso":"{GONE}","codigoAcesso":"{GONE}","n":1}}"#)
        );
        let part = format!("--b\r\nContent-Disposition: form-data; name=\"user[pass]\"\r\n\r\n{}\r\n--b", 456);
        assert!(!clean(&part).contains("456"));
        for kept in [r#"{"codigoVerificacao":"AB12","pass":5,"passenger":"Ana","palabrasClave":"rust"}"#, "codigo=55&passo=2&compasso=3"] {
            assert_eq!(clean(kept), kept);
        }
    }

    #[test]
    fn a_text_is_cut_at_a_character() {
        assert_eq!(cut("abcd".into(), 4), ("abcd".into(), false));
        assert_eq!(cut("abcde".into(), 4), ("abcd".into(), true));
        assert_eq!(cut("abcã".into(), 4), ("abc".into(), true));
        assert_eq!(cut(String::new(), 0), (String::new(), false));
    }

    #[test]
    fn an_answer_is_stored_found_by_its_value_and_shown() {
        let folder = crate::stores::TestFolder::new("calls");
        let broker = crate::stores::broker_in(folder.0.clone());
        let mut call = Call::new("Fetch", "https://s.example/list");
        call.method = "GET".into();
        call.status = Some(200);
        call.answer = Some(
            json!({ "body": r#")]}'
{"items":[{"name":"Primera"},{"name":"Vaga Rust"}]}"#, "base64Encoded": false })
            .to_string(),
        );
        let row = Row::of(Told { tab: 3, at: crate::history::stamp(Utc::now()), call }, "s".into());
        store(&broker, &[row]).unwrap();
        prune(&broker).unwrap();
        let found = answer(&broker, "find vaga rust", 0).unwrap();
        assert!(found.contains("https://s.example/list") && found.contains("$.items[1].name"), "{found}");
        assert!(answer(&broker, "show 1", 0).unwrap().contains("Primera"));
        assert!(answer(&broker, "", 0).unwrap().contains("s: 1 calls, 1 of data, 1 with their answer"));
        assert!(answer(&broker, "find nada de esto", 0).unwrap().starts_with("No kept answer"));
        assert!(answer(&broker, "show x", 0).is_err());
        // BUGS `B-calls-show-cuts-the-answer`: a place `find` names is read with `show`.
        assert_eq!(answer(&broker, "show 1 $.items[1].name", 0).unwrap(), "$.items[1].name of call 1:\nVaga Rust");
        assert!(answer(&broker, "show 1 $", 0).unwrap().contains("Primera"));
        for nowhere in ["$.items[2]", "$.items[1].nam", "$.items[1].names", "$.items[-1]", "$.items[1", "items[1]", "$."] {
            assert!(answer(&broker, &format!("show 1 {nowhere}"), 0).unwrap_err().contains("has nothing at"), "{nowhere}");
        }
        assert!(answer(&broker, "show 9 $", 0).unwrap_err().contains("No call 9"));
    }

    /// Every place `places` gives leads back to its value and to no other, names with a dot, a bracket, a quote or a space in them too.
    #[test]
    fn a_place_leads_back_to_its_value() {
        let body = r#"{"a":{"b":"no"},"a.b":"here","l":[["x"],{"c[0]":"here 2"}],"":{"d":"here 3"},"q\"]":{"e f":"here 4"}}"#;
        let whole = json_of(body).unwrap();
        let mut found = places(body, "here");
        found.sort();
        assert_eq!(found, [r#"$.l[1]["c[0]"]"#, r#"$[""].d"#, r#"$["a.b"]"#, r#"$["q\"]"]["e f"]"#]);
        for place in found {
            let value = at_place(&whole, place.strip_prefix('$').unwrap()).and_then(Value::as_str);
            assert!(value.is_some_and(|v| v.starts_with("here")), "{place}");
        }
        assert_eq!(json_of("no json here"), None);
        assert_eq!(json_of(""), None);
    }
}
