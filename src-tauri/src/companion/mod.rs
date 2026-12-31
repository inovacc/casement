//! The companion page (Lumi `spec/26` section 22, PROPOSED), wired into Casement from the library crate `lumi::companion` (feature `q-26-22`):
//! while it is on, a phone on the same local network pairs with a one-time QR code over HTTPS (a certificate the crate issues for this machine's
//! private addresses), chats with Lumi in both directions, and sends voice notes and photos. The server, the certificate, the pairing and every
//! limit are the crate's; this module is what Casement does with what the crate hands it. The wiring guide is
//! `lumi/example/browser-host/src-tauri/src/companion/`; the distances from it are named below.
//!
//! **`/companion [on | off | status]`** is a host command typed in the panel (`src/lumi.tsx`, `companion_run`). `on` asks no card and no PIN: the
//! person typing it is the act. The step is recorded in the audit history (`history.rs`, an episode of its own) BEFORE the server starts, and a
//! step that cannot be recorded means no server (`Audit`). `off` works in every state: it stops the server, forgets the pairing (the devices
//! with their tokens, the address and the certificate) and never fails on a store or a history that does not answer.
//!
//! **Local network only.** The server binds one private IPv4 address of this machine (`lan_candidates`, the crate's `private_addresses`); the
//! crate answers only peers `acceptable_peer` allows. The crate's `loopback` feature is on in no build that ships (Cargo.toml: dev-dependency).
//!
//! **Secrets.** The pairing code is in the QR picture of one event (`companion-qr`) and nowhere else; a device's session token is in the
//! Credential Manager (`store.rs`) and the phone's cookie. Neither is in a log, a note's words, a command's answer, the history, the
//! conversation journal, or a file. Chat text is mirrored in memory for the phone (`chat.rs`), never written.
//!
//! **Chat.** A message from the phone (`POST /say`) passes the library's secret filter (a finding holds it on this computer), claims the turn and
//! runs through the same engine job channel as the panel's composer (`crate::phone_turn`, `Link`, `engine::Job`); the answer goes to the phone's
//! mirror and, as a note, to the panel. The panel's own messages and answers reach the mirror through `Companion::person` and `finished`.
//!
//! **Voice.** Casement has no transcription: no code here reads the audio, so a voice note is refused with a clear note and its state `refused`,
//! and the audio is dropped (nothing is transcribed, so there is nothing to pass the secret filter and nothing is sent to Lumi). **Photos** are
//! received as the guide does: drawn in a note in the panel, marked not sent, the text typed with a photo screened by the filter; no copy is kept.
//!
//! **Saving a login from the phone is ON** (operator, 2026-11-27, away from the computer: "poner la credencial en el cofre para que puedas
//! utilizarla"): a paired phone's login goes to the vault as `site:<host>` with its user name and password, and nowhere else; the vault's fill
//! signs in on that site at its next load (`vault/fill.rs`). Its note names the entry only.
//!
//! **One value a page waits for** (`page_value.rs`; `inovacc-shared/specs`, 26 section 22.6) is OFF until `/companion values on`: the phone is then
//! told which site waits and for what, and what the person types there goes to that field and nowhere else.
//!
//! Distances from the guide, named:
//! - the pairing is kept in the Credential Manager (as the guide's `store.rs`), but `/companion off` FORGETS it (the guide's `off` keeps it and has a
//!   separate `unpair`): the operator's decision for Casement. A server that ends on its own (idle) and the application's exit keep it;
//! - the server is started only by `/companion on`: there is no start at launch (the guide's `resume_at_launch`), so a pairing that survives a
//!   restart is served again by the next `/companion on`;
//! - the steps the crate's `Host` names for a pairing, an unpairing and an item are not recorded in the history (the guide does not either); only
//!   `/companion on` and `off` are. Open: record them;
//! - no `/companion code` or `unpair` verbs: `on` opens a code when a place is free, `off` forgets everything.

mod chat;
mod store;

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use lumi::companion::{
    draw_qr, lan_candidates, private_addresses, Candidate, Companion as Server, Config, End, Error, Host, Item, Kind, Start, SystemClock,
    Why, SAY_BUSY, SAY_HELD, VALUE_NOT_WAITED,
};
use lumi::host::secret_filter::{Filter, Screened, VaultState};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::history::{Actor, History, NewStep};
use chat::Chat;
use store::{os_vault, CertKeys, Persist, Vault};

/// The event of the panel's notes of this page, and the event of the one note that carries the pairing picture.
const NOTE_EVENT: &str = "companion-note";
const QR_EVENT: &str = "companion-qr";
/// The id of the one note that shows pairing.
const PAIRING_NOTE: &str = "companion-pairing";
const MARK: &str = "Companion page";
const MARK_NOT_SENT: &str = "From the companion page, not sent";
const MARK_FROM_DEVICE: &str = "From the companion page";
/// The picture's size: eight pixels a module and a four-module quiet zone.
const SCALE: usize = 8;
const QUIET: usize = 4;
/// What `save_login` answers: not a site, so the crate answers its generic refusal (503). Nothing is stored.
pub(crate) const LOGIN_OFF: &str = "companion.login_off";
const USAGE: &str = "Usage: /companion [on | off | status | values [on | off]]";

/// Where an event goes: the panel. A closure so a test can collect them.
type Notifier = Arc<dyn Fn(&'static str, Value) + Send + Sync>;
/// Starts the turn of a message the phone typed through the panel's own send path and returns at once; the answer arrives at
/// [`Companion::finished`]. A closure so a test can collect the texts.
type Turn = Arc<dyn Fn(String) + Send + Sync>;
/// This machine's addresses; a test hands its own.
type Lan = Arc<dyn Fn() -> Vec<Candidate> + Send + Sync>;

// ---- the audit step ---------------------------------------------------------------------------------------------------------------

/// The steps of this page that the history records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    On,
    Off,
    /// A paired phone may answer what a page waits for, or no longer.
    Values(bool),
    /// The person is asked for one value of a page (`page_value.rs`).
    AskValue,
    /// The value goes in its field: typed on the paired device of that number, or in the panel.
    PutValue(Option<u64>),
}

impl Step {
    /// The step's id in the history: the label key of the host's table.
    fn key(self) -> &'static str {
        match self {
            Step::On => "companion.on",
            Step::Off => "companion.off",
            Step::Values(true) => "companion.values_on",
            Step::Values(false) => "companion.values_off",
            Step::AskValue => "page_value.ask",
            Step::PutValue(_) => "page_value.put",
        }
    }

    fn text(self) -> String {
        match self {
            Step::On => "Turned the companion page on: a phone on the local network may pair".into(),
            Step::Off => "Turned the companion page off and forgot the pairing".into(),
            Step::Values(true) => "Let a paired phone answer what a page waits for".into(),
            Step::Values(false) => "A paired phone no longer answers what a page waits for".into(),
            Step::AskValue => "Asked the person for one value of a page".into(),
            Step::PutValue(None) => "Put in the page the value the person typed on this computer".into(),
            Step::PutValue(Some(device)) => format!("Put in the page the value the person typed on paired device {device}"),
        }
    }
}

/// Ends a recorded step: `None` is `ok`, `Some(code)` is `failed` with that code. Never a value of the page.
pub(crate) type Ended = Box<dyn FnOnce(Option<&str>) + Send>;

/// Where a step is recorded BEFORE it happens.
pub(crate) trait Audit: Send + Sync {
    /// # Errors
    /// Why the step was not recorded: it must then not happen.
    fn begin(&self, step: Step) -> Result<Ended, String>;
}

/// The history as the application holds it, found at each step (it is opened after the managed state of this page is made).
struct AppAudit(AppHandle);

impl Audit for AppAudit {
    fn begin(&self, step: Step) -> Result<Ended, String> {
        let shared = self.0.try_state::<crate::history::Shared>().ok_or("the history is not open yet")?;
        let history = shared.0.as_ref().map_err(Clone::clone)?;
        record(history, step)
    }
}

/// [`record`] in the application's own history.
pub(crate) fn begin(app: &AppHandle, step: Step) -> Result<Ended, String> {
    AppAudit(app.clone()).begin(step)
}

/// One step in an episode of its own: written before this returns, ended by the closure it gives back. It carries ids, times, the label, a
/// status and a code, never a word of what was typed or shown.
pub(crate) fn record(history: &Arc<History>, step: Step) -> Result<Ended, String> {
    let now = chrono::Utc::now();
    let episode = history.open_episode("request", "person", step.key(), now)?;
    let actor = Actor { kind: "person".into(), id: "person".into(), name: "You".into() };
    let begun = history
        .begin_step(&NewStep { episode: &episode, label_key: step.key(), label_text: &step.text(), actor: &actor, object_kind: None }, now);
    let id = match begun {
        Ok(id) => id,
        Err(e) => {
            let _ = history.close_episode(&episode, "failed", Some(crate::history::STEP_UNRECORDED), None, chrono::Utc::now());
            return Err(e);
        }
    };
    let history = Arc::clone(history);
    Ok(Box::new(move |code| {
        let (status, outcome) = if code.is_some() { ("failed", "failed") } else { ("ok", "done") };
        let _ = history.end_step(&id, status, code, None, chrono::Utc::now());
        let _ = history.close_episode(&episode, outcome, code, None, chrono::Utc::now());
    }))
}

// ---- the picture and the notes ----------------------------------------------------------------------------------------------------

/// A `NoteEvent` of kind `show` (`core/web/panel/src/host.ts`).
fn note_event(id: &str, text: &str, mark: &str, image: Option<(String, &str)>) -> Value {
    let mut note = json!({ "id": id, "text": text, "mark": mark });
    if let Some((src, alt)) = image {
        note["image"] = json!({ "src": src, "alt": alt });
    }
    json!({ "kind": "show", "note": note })
}

/// `data:<mime>;base64,<data>` of a JPEG or a PNG (by its first bytes, which the crate has checked), else nothing.
fn data_url(bytes: &[u8]) -> Option<String> {
    let mime = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else {
        return None;
    };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// The dark modules as `(x, y)` pairs, read back from the crate's SVG path (`M<x> <y>h1v1h-1z` for each): the panel's note draws a bitmap.
fn dark_modules(path: &str) -> Vec<(usize, usize)> {
    path.split('M')
        .filter_map(|square| {
            let (x, rest) = square.split_once(' ')?;
            let y = rest.strip_suffix("h1v1h-1z")?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect()
}

/// `text` as a QR code in a PNG data URL: the panel's note draws a PNG or JPEG, not an SVG path.
fn qr_png(text: &str) -> Result<String, String> {
    let qr = draw_qr(text)?;
    let side = (qr.size + 2 * QUIET) * SCALE;
    let mut pixels = vec![255_u8; side * side];
    for (mx, my) in dark_modules(&qr.path) {
        for dy in 0..SCALE {
            let start = ((QUIET + my) * SCALE + dy) * side + (QUIET + mx) * SCALE;
            pixels[start..start + SCALE].fill(0);
        }
    }
    let side = u32::try_from(side).map_err(|_| "could not draw the code".to_owned())?;
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| format!("could not write the picture: {e}"))?;
        writer.write_image_data(&pixels).map_err(|e| format!("could not write the picture: {e}"))?;
    }
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)))
}

/// The words of a failure to start, in place of the crate's stable code.
fn words_of(error: &Error) -> String {
    match error {
        Error::NoPrivateAddress => {
            "The companion page needs a private network address (10.x.x.x, 172.16-31.x.x or 192.168.x.x), and this machine has none."
                .to_owned()
        }
        other => format!("The companion page could not start ({}).", other.code()),
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()).unwrap_or(0)
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Voice => "Voice note",
        Kind::Photo => "Photo",
    }
}

// ---- the wiring -------------------------------------------------------------------------------------------------------------------

/// What Casement does at the points the crate hands to its host, and the one running server.
struct Wiring {
    notify: Notifier,
    audit: Arc<dyn Audit>,
    lan: Lan,
    keys: CertKeys,
    persist: Persist,
    slot: Mutex<Option<Arc<Server>>>,
    /// Items taken and refused, for `/companion status`.
    items: AtomicUsize,
    /// Numbers a note that no item names.
    seq: AtomicU64,
    /// The conversation the phone reads: memory only, empty at each start of the server.
    chat: Chat,
    /// Reads a message or a photo's text before anything shows it.
    filter: Filter,
    turn: Turn,
    /// Where a login sent from the phone is kept: the application's vault, set by [`Companion::wiring`]. Unset (tests, or no vault on
    /// this computer), a login is refused as before.
    login: Mutex<Option<SaveLogin>>,
    /// The value a page waits for, set by [`Companion::wiring`]. Unset (tests), nothing waits.
    values: Mutex<Option<Arc<dyn Values>>>,
}

/// What the phone may know and answer of the value a page waits for. A trait so a test can stand in for the page.
trait Values: Send + Sync {
    /// The open request, as the phone is told it; none while the person has not allowed it.
    fn want(&self) -> Option<Value>;
    /// Puts the value typed on `device` in the field that request `id` is for.
    fn put(&self, device: u64, id: u64, value: &str) -> Result<(), &'static str>;
}

struct PageValues(AppHandle);

impl PageValues {
    fn allowed(&self) -> bool {
        self.0.try_state::<crate::theme::Store>().is_some_and(|store| store.0.lock().is_ok_and(|s| s.phone_values()))
    }
}

impl Values for PageValues {
    fn want(&self) -> Option<Value> {
        self.allowed().then(|| crate::page_value::want(&self.0)).flatten()
    }

    fn put(&self, device: u64, id: u64, value: &str) -> Result<(), &'static str> {
        if !self.allowed() {
            return Err(VALUE_NOT_WAITED);
        }
        crate::page_value::put_value(&self.0, id, value, Some(device))
    }
}

/// Keeps one site login in the vault: (site, user name, password). Answers the entry's name, never a value.
type SaveLogin = Arc<dyn Fn(&str, &str, &str) -> Result<String, String> + Send + Sync>;

/// The vault entry a login from the phone goes to: `site:<host or app id>` in lower case, `www.` dropped, the scheme and path
/// dropped, as the vault's fill matches it (`vault/fill.rs`, `target_of`, `on_site`). None for anything else.
pub(crate) fn login_entry(site: &str) -> Option<String> {
    let s = site.trim().to_ascii_lowercase();
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(&s);
    let host = s.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host).trim_end_matches('.');
    let ok = !host.is_empty()
        && host.len() <= 43
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
    ok.then(|| format!("site:{host}"))
}

impl Wiring {
    fn new(notify: Notifier, vault: Arc<dyn Vault>, audit: Arc<dyn Audit>, lan: Lan, turn: Turn) -> Arc<Self> {
        Arc::new(Self {
            notify,
            audit,
            lan,
            keys: CertKeys(vault.clone()),
            persist: Persist::new(vault),
            slot: Mutex::new(None),
            items: AtomicUsize::new(0),
            seq: AtomicU64::new(0),
            chat: Chat::default(),
            filter: crate::secret_rules::filter(),
            turn,
            login: Mutex::new(None),
            values: Mutex::new(None),
        })
    }

    fn values(&self) -> Option<Arc<dyn Values>> {
        self.values.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn running(&self) -> Option<Arc<Server>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn live(&self) -> Option<Arc<Server>> {
        self.running().filter(|s| s.is_running())
    }

    fn note(&self, id: &str, text: &str, mark: &str) {
        (self.notify)(NOTE_EVENT, note_event(id, text, mark, None));
    }

    fn note_id(&self, prefix: &str) -> String {
        format!("{prefix}-{}", self.seq.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// The panel's own message, for the phone's mirror: only while the server runs.
    fn feed_person(&self, text: &str) {
        if self.live().is_some() {
            self.chat.person(text, false);
        }
    }

    /// A turn ended, for the mirror and, when the message came from the phone, as a note in the panel. `answer` is the text or the code the turn
    /// ended with. The mirror keeps it only for a turn it saw begin in the conversation still open.
    fn finished(&self, answer: Result<&str, &str>, to_phone: bool) {
        match answer {
            Ok(text) => self.chat.answer(text),
            Err(code) => self.chat.notice(code),
        }
        if to_phone {
            let id = self.note_id("companion-answer");
            match answer {
                Ok(text) => self.note(&id, text, MARK_FROM_DEVICE),
                Err(code) => self.note(
                    &id,
                    &format!("The turn for the message from the companion page ended without an answer ({code})."),
                    MARK_FROM_DEVICE,
                ),
            }
        }
    }

    /// The pairing note, with the picture when a code is live. The picture carries the address and the code; the words carry neither.
    fn show_pairing(&self, server: &Server) -> Result<(), String> {
        let minutes = Config::default().code_ttl.as_secs() / 60;
        let Some(url) = server.pairing_url() else {
            let text = format!(
                "The companion page is on at {}. {} of 2 places taken. No pairing code is live, and none is shown.",
                server.base_url(),
                server.devices().len()
            );
            (self.notify)(QR_EVENT, note_event(PAIRING_NOTE, &text, MARK, None));
            return Ok(());
        };
        let text = format!(
            "Scan the picture with a phone on the same network, or open the address. The picture carries the address and the pairing code.\n\
Address: {}\nCertificate fingerprint (SHA-256, first 8 bytes): {}\n\
The phone will warn that the certificate is not trusted: compare this fingerprint with the one it shows before you accept. \
The code is good for {minutes} minutes and for one device. Turn it off with /companion off.",
            server.base_url(),
            server.fingerprint()
        );
        let picture = qr_png(url.as_str())?;
        (self.notify)(
            QR_EVENT,
            note_event(PAIRING_NOTE, &text, MARK, Some((picture, "A QR code with the companion page's address and pairing code"))),
        );
        Ok(())
    }

    fn remove_pairing_note(&self) {
        (self.notify)(QR_EVENT, json!({ "kind": "remove", "id": PAIRING_NOTE }));
    }

    /// `/companion on`: the step is recorded first; no record, no server. Already on shows the note again.
    fn start(self: &Arc<Self>) -> Result<String, String> {
        if let Some(server) = self.live() {
            self.show_pairing(&server)?;
            return Ok(format!("The companion page is already on at {}/.", server.base_url()));
        }
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        let ended: Ended = match self.audit.begin(Step::On) {
            Ok(ended) => ended,
            Err(why) => return Err(format!("The companion page was not started: the history could not record the step ({why}).")),
        };
        let started = self.launch();
        ended(started.as_ref().err().map(|_| "companion.start_failed"));
        started
    }

    /// Starts the server: the kept devices are served again and the last port is bound again when the machine's first private address is still
    /// the kept one; a code opens at once when a place is free.
    fn launch(self: &Arc<Self>) -> Result<String, String> {
        let (kept, unreadable) = match self.persist.load() {
            Ok(kept) => (kept, false),
            Err(_) => (store::Loaded::default(), true),
        };
        let candidates = (self.lan)();
        let first = private_addresses(&candidates).first().map(|c| c.ip);
        let port = kept.addr.filter(|a| Some(*a.ip()) == first).map_or(0, |a| a.port());
        let host: Arc<dyn Host> = self.clone();
        // a new conversation for the phone: what was said before the server started is not shown
        self.chat.clear();
        let server = Server::start(Start {
            candidates,
            keys: &self.keys,
            host,
            clock: Arc::new(SystemClock::new()),
            config: Config::default(),
            now_unix: now_unix(),
            port,
            kept: kept.devices,
            open_code: true,
        })
        .map_err(|e| words_of(&e))?;
        // the crate binds a private address only; the same rule that answers its peers is asked of the bound address too, so a change in either
        // cannot put this page on a public one
        if !lumi::companion::acceptable_peer(IpAddr::V4(*server.addr().ip())) {
            server.stop();
            return Err("The companion page was not started: the address it would listen on is not a private one.".to_owned());
        }
        let server = Arc::new(server);
        if let Err(e) = self.show_pairing(&server) {
            server.stop();
            return Err(e);
        }
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(server.clone());
        self.items.store(0, Ordering::SeqCst);
        // the next start binds this port again when the address is the same; a failure only means a new port
        let _ = self.persist.save_addr(server.addr());
        let mut said =
            format!("The companion page is on at {}/. Scan the code in the panel with a phone on the same network.", server.base_url());
        if unreadable {
            said.push_str(" The kept pairing could not be read from the Credential Manager: pair again with the code shown.");
        }
        Ok(said)
    }

    /// Keeps the running server's devices in the Credential Manager; a store that refuses is said in a note and the run goes on.
    fn keep(&self) {
        let Some(server) = self.running() else { return };
        if self.persist.save(&server.kept()).is_err() {
            self.note(
                "companion-kept",
                "The paired devices could not be kept in the Credential Manager: they stay paired for this run only.",
                MARK,
            );
        }
    }

    /// Ends the server and its sessions. Whether it was on. The pairing is kept.
    fn stop_server(&self) -> bool {
        let Some(server) = self.slot.lock().unwrap_or_else(PoisonError::into_inner).take() else { return false };
        server.stop();
        // the mirror's text goes with the server: nothing of the conversation stays in this process for a phone to read later
        self.chat.clear();
        true
    }

    /// `/companion off`: in any state. Stops the server and forgets the pairing. A history or a store that does not answer is said, and changes
    /// neither.
    fn off(&self) -> String {
        let ended = self.audit.begin(Step::Off);
        let was_on = self.stop_server();
        let forgotten = self.persist.forget();
        self.remove_pairing_note();
        let mut said = String::from(if was_on { "The companion page is off." } else { "The companion page was already off." });
        match &forgotten {
            Ok(n) if *n > 0 => said.push_str(&format!(" {n} paired device(s) forgotten.")),
            Ok(_) => said.push_str(" No pairing was kept."),
            Err(_) => said.push_str(" The kept pairing could not be removed from the Credential Manager."),
        }
        match ended {
            Ok(ended) => ended(forgotten.as_ref().err().map(|_| "companion.forget_failed")),
            Err(_) => said.push_str(" The history could not record this step."),
        }
        said
    }

    /// What `/companion status` answers: no code and no token, only counts, labels and the address.
    fn status(&self) -> String {
        match self.live() {
            Some(server) => {
                let devices = server.devices();
                let labels: Vec<String> = devices.iter().map(|d| d.label.clone()).collect();
                format!(
                    "The companion page is on at {}/. Paired devices: {} of 2{}. A pairing code is {}. Items received: {}.",
                    server.base_url(),
                    devices.len(),
                    if labels.is_empty() { String::new() } else { format!(" ({})", labels.join(", ")) },
                    if server.pairing_url().is_some() { "open" } else { "closed" },
                    self.items.load(Ordering::SeqCst)
                )
            }
            None => match self.persist.listing().len() {
                0 => "The companion page is off. No pairing is kept.".to_owned(),
                n => format!(
                    "The companion page is off. {n} paired device(s) kept: /companion on serves them again, /companion off forgets them."
                ),
            },
        }
    }
}

impl Host for Wiring {
    fn pair(&self, attempt: &mut dyn FnMut() -> bool) -> Result<bool, String> {
        let ok = attempt();
        if ok {
            if let Some(server) = self.running() {
                let devices = server.devices();
                if let Some(last) = devices.iter().max_by_key(|d| d.id) {
                    let text = format!("Device paired: {}. {} of 2 places taken. It stays paired, across restarts of this application, until /companion off.", last.label, devices.len());
                    self.keep();
                    // the code is spent: its picture is taken away
                    self.remove_pairing_note();
                    self.note("companion-paired", &text, MARK);
                }
            }
        }
        Ok(ok)
    }

    fn unpair(&self, remove: &mut dyn FnMut()) -> Result<(), String> {
        remove();
        self.keep();
        self.note("companion-paired", "A device was forgotten.", MARK);
        Ok(())
    }

    fn receive(&self, item: Item) -> Result<(), String> {
        self.items.fetch_add(1, Ordering::SeqCst);
        let id = format!("companion-item-{}", item.id);
        match item.kind {
            Kind::Photo => {
                let Some(picture) = data_url(&item.bytes) else {
                    item.state.set("refused");
                    self.note(&id, "Photo refused: it is not a JPEG or a PNG.", MARK_NOT_SENT);
                    return Ok(());
                };
                // the text written beside the photo is read by the secret filter before it is shown; a finding (or a filter that failed) keeps it out
                let with = match item.caption.as_str() {
                    "" => String::new(),
                    caption => match self.filter.screen_message(caption, VaultState::Unavailable) {
                        Ok(Screened::Clean(text)) => format!(" Text with it: {text}"),
                        Ok(Screened::Held(_)) | Err(_) => {
                            " The text with it was held on this computer: it contains a secret, or could not be checked.".to_owned()
                        }
                    },
                };
                let text = format!("Photo received ({} KB).{with}", item.bytes.len().div_ceil(1024));
                (self.notify)(NOTE_EVENT, note_event(&id, &text, MARK_NOT_SENT, Some((picture, "A photo from the companion page"))));
                item.state.set("sent");
            }
            Kind::Voice => {
                // Casement has no transcription and none is invented here: the audio is counted and dropped, and the page shows `refused`.
                let text = format!(
                    "Voice note refused ({} KB): Casement has no transcription available, so nothing was transcribed and nothing was sent to Lumi. The audio was not kept.",
                    item.bytes.len().div_ceil(1024)
                );
                self.note(&id, &text, MARK_NOT_SENT);
                item.state.set("refused");
            }
        }
        Ok(())
    }

    fn guard(&self) -> bool {
        true
    }

    fn ended(&self, why: End) {
        let minutes = Config::default().idle.as_secs() / 60;
        let text = match why {
            End::Idle => {
                format!("The companion page went off: no item for {minutes} minutes. A pairing stays kept; /companion on serves it again.")
            }
            End::Guard => "The companion page went off.".to_owned(),
        };
        if self.stop_server() {
            self.remove_pairing_note();
            self.note("companion-off", &text, MARK);
        }
    }

    fn refused(&self, kind: Kind, why: Why) {
        self.items.fetch_add(1, Ordering::SeqCst);
        let reason = match why {
            Why::Type => "Only JPEG and PNG photos, or a voice note recorded by the page, are accepted.",
            Why::Size => "It is larger than the limit (a photo of up to 10 MB; a voice note of up to 120 seconds).",
            Why::Rate => "More than 6 items in a minute: wait and try again.",
        };
        self.note(&self.note_id("companion-refused"), &format!("{} refused: {reason}", label(kind)), MARK_NOT_SENT);
    }

    fn chat(&self, after: u64) -> String {
        self.chat.json(after, self.values().and_then(|v| v.want()))
    }

    /// One value typed on the paired phone for the page that waits for it. No note, no log and no message has it.
    fn put_value(&self, device: u64, id: u64, value: &str) -> Result<(), &'static str> {
        self.values().ok_or(VALUE_NOT_WAITED)?.put(device, id, value)
    }

    /// A message the phone typed: read by the secret filter first (a finding holds it on this computer and nothing is sent), then taken for a turn
    /// when none runs, shown in the panel marked as from the phone and run through the panel's send path.
    fn say(&self, _device: u64, text: String) -> Result<(), &'static str> {
        match self.filter.screen_message(&text, VaultState::Unavailable) {
            Err(_) => return Err("companion.filter_failed"),
            Ok(Screened::Held(held)) => {
                let kinds: Vec<String> = held.kinds().iter().map(|k| k.as_str().to_owned()).collect();
                let note = format!(
                    "A message typed on the companion page was held on this computer: it contains a secret ({}). Nothing was sent.",
                    kinds.join(", ")
                );
                self.note(&self.note_id("companion-held"), &note, MARK_FROM_DEVICE);
                return Err(SAY_HELD);
            }
            Ok(Screened::Clean(_)) => {}
        }
        if !self.chat.claim() {
            return Err(SAY_BUSY);
        }
        self.chat.person(&text, true);
        self.note(&self.note_id("companion-said"), &text, MARK_FROM_DEVICE);
        (self.turn)(text);
        Ok(())
    }

    /// A site login typed on the paired phone goes to the vault (operator, 2026-11-27: "poner la credencial en el cofre para que
    /// puedas utilizarla", away from the computer). Only a paired device reaches here (the crate checks its session). The values go
    /// to the vault and nowhere else: not to a note, the model, a log or the history; the note names the entry only. The vault's
    /// fill then signs in on that site by itself (`vault/fill.rs`).
    fn save_login(&self, _device: u64, site: &str, username: &str, password: &str) -> Result<(), &'static str> {
        let save = self.login.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let (Some(save), Some(entry)) = (save, login_entry(site)) else {
            self.note(
                &self.note_id("companion-login"),
                "A site login sent from the companion page was not stored: the site is not a plain address, or the vault is not available.",
                MARK_FROM_DEVICE,
            );
            return Err(LOGIN_OFF);
        };
        match save(&entry, username, password) {
            Ok(name) => {
                self.note(
                    &self.note_id("companion-login"),
                    &format!(
                        "Saved in the vault from the phone: {name} (user name and password). Its site signs in by itself at its next load."
                    ),
                    MARK_FROM_DEVICE,
                );
                Ok(())
            }
            Err(e) => {
                self.note(
                    &self.note_id("companion-login"),
                    &format!("A site login sent from the companion page was not stored: {e}"),
                    MARK_FROM_DEVICE,
                );
                Err(LOGIN_OFF)
            }
        }
    }
}

// ---- the Tauri side ---------------------------------------------------------------------------------------------------------------

/// The companion's wiring in managed state; empty until the first `/companion`, because it needs the application's handle.
#[derive(Default)]
pub struct Companion(Mutex<Option<Arc<Wiring>>>);

impl Companion {
    fn wiring(&self, app: &AppHandle) -> Result<Arc<Wiring>, String> {
        let mut slot = self.0.lock().map_err(|_| "The companion page is unavailable.".to_owned())?;
        Ok(slot
            .get_or_insert_with(|| {
                let notes = app.clone();
                let turns = app.clone();
                let vaults = app.clone();
                let save: SaveLogin = Arc::new(move |entry: &str, username: &str, password: &str| {
                    vaults.state::<crate::vault::Vaults>().put_login(entry, username, password)?;
                    Ok(entry.to_owned())
                });
                let wiring = Wiring::new(
                    Arc::new(move |event, payload| {
                        let _ = notes.emit_to("lumi", event, payload);
                    }),
                    os_vault(),
                    Arc::new(AppAudit(app.clone())),
                    Arc::new(lan_candidates),
                    // a phone's message runs through the same send path as the panel's, off the thread that answers the phone
                    Arc::new(move |text| {
                        let app = turns.clone();
                        tauri::async_runtime::spawn(async move {
                            crate::phone_turn(&app, text).await;
                        });
                    }),
                );
                *wiring.login.lock().unwrap_or_else(PoisonError::into_inner) = Some(save);
                *wiring.values.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(PageValues(app.clone())));
                wiring
            })
            .clone())
    }

    fn existing(&self) -> Option<Arc<Wiring>> {
        self.0.lock().ok().and_then(|slot| slot.clone())
    }

    /// The person's message sent from the panel, for the phone's mirror (a no-op while the companion is off).
    pub fn person(&self, text: &str) {
        if let Some(wiring) = self.existing() {
            wiring.feed_person(text);
        }
    }

    /// A turn ended: `answer` is the `TurnAnswer` the engine gave (`{"kind":"text","text":..}` or `{"kind":"failure","code":..}`) or the failure of
    /// reaching the engine. The mirror gets the answer or a quiet line with the code; a phone's message also gets a note in the panel.
    pub fn finished(&self, answer: &Result<Value, String>, to_phone: bool) {
        let Some(wiring) = self.existing() else { return };
        match answer {
            Ok(v) if v["kind"] == "text" => wiring.finished(Ok(v["text"].as_str().unwrap_or_default()), to_phone),
            Ok(v) => wiring.finished(Err(v["code"].as_str().unwrap_or("host.turn_failed")), to_phone),
            Err(_) => wiring.finished(Err("host.turn_failed"), to_phone),
        }
    }
}

/// The verb of `/companion` and what it answers.
fn run(wiring: &Arc<Wiring>, args: &str) -> String {
    match args {
        "on" => wiring.start().unwrap_or_else(|e| e),
        "off" => wiring.off(),
        "" | "status" => wiring.status(),
        _ => USAGE.to_owned(),
    }
}

/// `/companion values [on|off]`: whether a paired phone may answer what a page waits for.
fn values(app: &AppHandle, asked: &str) -> Result<String, String> {
    let store = app.try_state::<crate::theme::Store>().ok_or("The settings are unavailable.")?;
    let settings = || store.0.lock().map_err(|_| "The settings are unavailable right now.".to_owned());
    let on = match asked {
        "" => settings()?.phone_values(),
        "on" | "off" => {
            let on = asked == "on";
            let step = begin(app, Step::Values(on)).map_err(|e| format!("Nothing was changed: the history could not record it ({e})."))?;
            let saved = settings().and_then(|mut s| s.set_phone_values(on));
            step(saved.is_err().then_some("companion.values_not_saved"));
            saved?;
            on
        }
        _ => return Err(USAGE.to_owned()),
    };
    Ok(if on {
        "A value a page waits for (/tab ask) can be typed on the paired phone too. /companion values off ends it.".to_owned()
    } else {
        "A value a page waits for (/tab ask) is typed only on this computer. /companion values on lets the paired phone answer too."
            .to_owned()
    })
}

/// `/companion [on | off | status | values [on | off]]`.
#[tauri::command]
pub(crate) async fn companion_run(app: AppHandle, args: Option<String>, state: State<'_, Companion>) -> Result<String, String> {
    let wiring = state.wiring(&app)?;
    let args = args.unwrap_or_default().trim().to_owned();
    if let Some(asked) = args.strip_prefix("values") {
        let asked = asked.trim().to_owned();
        return tauri::async_runtime::spawn_blocking(move || values(&app, &asked)).await.map_err(|e| e.to_string())?;
    }
    // the certificate is made and the threads are started on the blocking pool, off the async workers
    tauri::async_runtime::spawn_blocking(move || run(&wiring, &args)).await.map_err(|e| e.to_string())
}

/// Ends the server at the application's exit. The pairing is kept: only `/companion off` forgets it.
pub(crate) fn stop_at_exit(app: &AppHandle) {
    if let Some(wiring) = app.try_state::<Companion>().and_then(|state| state.existing()) {
        wiring.stop_server();
    }
}

#[cfg(test)]
mod tests;
