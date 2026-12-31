//! `/consult <question>`: co-authoring between Lumi and ChatGPT, asked by the operator on 2026-11-27 ("revalidated, reverified
//! or refined ... interact between Lumi and the ChatGPT chat until the two of you reach a stable consensus").
//!
//! The person types the command, which is the send: Casement puts the question in a ChatGPT **temporary** chat of the ChatGPT
//! tab, reads the answer, hands it to Lumi as a turn (Lumi checks it with its tools and answers `ACUERDO:` or `OBJECIONES:`),
//! and, while there are objections, gives them back to ChatGPT, at most [`ROUNDS`] rounds. Every round is a note in the panel;
//! the whole exchange is kept in `consults\<time>.md` under the data root (`paths.rs`; `B:\casement` on the operator's machine).
//!
//! Each consult opens a ChatGPT tab of its own, in the background, on a temporary chat, and up to [`PARALLEL`] run at once
//! (operator, 2026-11-27). When it ends, the exchange is kept in its Markdown file and the tab is closed, which discards the
//! temporary chat.
//!
//! Every step in the page was first done by hand in the tab's console (2026-11-27, desktop-hand captures under the session's
//! tool-results): the "Temporary chat" button (`aria-label`), `?temporary-chat=true`, the `.ProseMirror` editor filled with
//! `execCommand('insertText')`, the "Send" button, a "Stop" button while ChatGPT writes, and each answer's text in a
//! `[data-response-body]` element (the old `[data-message-author-role]` matched nothing). A message is sent only while the tab
//! is in a temporary chat; anything else stops the consult before it sends.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, Webview};

use crate::site_map::run::eval;

/// Where the consults are kept: `consults` under the data root (`paths.rs`; `B:\casement\consults` on the operator's machine).
pub(crate) fn root() -> PathBuf {
    crate::paths::data(&["consults"])
}
/// Lumi's read tool for the consult running now: a Lumi turn takes at most 4 000 characters (the library's
/// `limits.message_chars`; measured 2026-11-27: a review message holding ChatGPT's answer was refused as
/// `turn.message_invalid`), so the answer is kept in `current.json` and Lumi reads it through this tool.
pub(crate) const CONSULT_READ: &str = "consult_read";
/// The characters of the answer one `consult_read` gives.
const READ_CAP: usize = 12_000;
/// The most rounds of one consult: ChatGPT answers, Lumi agrees or objects, ChatGPT answers the objections.
const ROUNDS: usize = 3;
/// The longest ChatGPT may take on one answer: its thinking level is High.
const ANSWER: Duration = Duration::from_secs(15 * 60);
/// The longest one Lumi turn may take.
const TURN: Duration = Duration::from_secs(10 * 60);
/// The characters of a ChatGPT answer kept. It was 30 000 until 2026-11-27, when the answer to a rule review stopped there,
/// mid-section (`B:\casement\consults\regla-ramas.answer.md`, exactly 30 000 characters).
const ANSWER_CAP: usize = 400_000;

/// The consults running now, each in its own ChatGPT tab.
static RUNNING: AtomicUsize = AtomicUsize::new(0);
/// The most consults at once (operator, 2026-11-27: several temporary chats for the demand). Each holds one ChatGPT tab and
/// its webview; Lumi reviews them one turn at a time through the engine's queue.
const PARALLEL: usize = 3;
/// Where each consult's own tab opens: a temporary chat from the start.
const TEMPORARY_URL: &str = "https://chatgpt.com/?temporary-chat=true";
/// The longest a fresh tab may take to show ChatGPT's editor.
pub(crate) const READY: Duration = Duration::from_secs(60);

/// Takes a consult slot; false when [`PARALLEL`] consults already run.
pub(crate) fn take_slot() -> bool {
    RUNNING.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < PARALLEL).then_some(n + 1)).is_ok()
}

pub(crate) fn free_slot() {
    let _ = RUNNING.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_sub(1)));
}

/// A ChatGPT tab of one consult's own, closed when the consult ends however it ends: closing a temporary chat's tab is
/// what discards the chat (it is in no history). The exchange is kept in a Markdown file before.
struct OwnTab {
    app: AppHandle,
    id: u32,
    page: Webview,
}

impl OwnTab {
    fn open(app: &AppHandle) -> Result<Self, String> {
        let url = tauri::Url::parse(TEMPORARY_URL).map_err(|e| e.to_string())?;
        let (id, page) = crate::tabs::open_background(app, "chatgpt", url)?;
        let tab = OwnTab { app: app.clone(), id, page };
        wait_editor(&tab.page)?;
        Ok(tab)
    }
}

/// Waits until the tab shows ChatGPT's editor, at most [`READY`] (shared with `refine.rs`).
pub(crate) fn wait_editor(page: &Webview) -> Result<(), String> {
    let until = Instant::now() + READY;
    loop {
        let ready = eval(page, "({r:!!document.querySelector('.ProseMirror[contenteditable=\"true\"]')})")
            .map(|v| v["r"] == Value::Bool(true))
            .unwrap_or(false);
        if ready {
            return Ok(());
        }
        if Instant::now() > until {
            return Err("the new ChatGPT tab did not show its editor within a minute; is ChatGPT signed in?".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

impl Drop for OwnTab {
    fn drop(&mut self) {
        let _ = tauri::async_runtime::block_on(crate::tabs::tab_close(self.id, self.app.clone()));
    }
}

/// The words Lumi starts its answer with when it agrees.
pub(crate) const AGREE: &str = "ACUERDO:";

/// Whether the tab is in a temporary chat; if it is on another page, it presses "Temporary chat" once and looks again.
fn temporary(page: &Webview) -> Result<(), String> {
    let is = |page: &Webview| eval(page, "({t:/temporary-chat=true/.test(location.search)})").map(|v| v["t"] == Value::Bool(true));
    if is(page)? {
        return Ok(());
    }
    let pressed = eval(page, "({p:(()=>{const b=[...document.querySelectorAll('button,a')].find(b=>b.getAttribute('aria-label')==='Temporary chat');if(!b)return false;b.click();return true})()})")?;
    if pressed["p"] != Value::Bool(true) {
        return Err("the ChatGPT tab shows no \"Temporary chat\" button; open ChatGPT's start page in its tab".into());
    }
    std::thread::sleep(Duration::from_secs(3));
    if is(page)? {
        Ok(())
    } else {
        Err("ChatGPT did not open a temporary chat; nothing was sent".into())
    }
}

/// How many answers the chat shows. An answer body with no text is not one: a finished 30955-character answer was followed by
/// an empty `[data-response-body]` (live page, 2026-12-11), and taking the last body read it as no answer at all.
pub(crate) fn answers(page: &Webview) -> Result<u64, String> {
    Ok(eval(page, "({n:[...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()).length})")?["n"]
        .as_u64()
        .unwrap_or(0))
}

/// Puts `text` in ChatGPT's editor and presses "Send", only in a temporary chat. Answers how many answers there were before.
fn send(page: &Webview, text: &str) -> Result<u64, String> {
    temporary(page)?;
    let before = answers(page)?;
    let text_js = serde_json::to_string(text).map_err(|e| e.to_string())?;
    // Each script answers an object: `eval` reads a bare text as JSON once more.
    let put = eval(page, &format!("({{r:(()=>{{if(!/temporary-chat=true/.test(location.search))return 'not temporary';const ed=document.querySelector('.ProseMirror[contenteditable=\"true\"]');if(!ed)return 'no editor';ed.focus();return document.execCommand('insertText',false,{text_js})?'put':'refused'}})()}})"))?;
    if put["r"] != "put" {
        return Err(format!("ChatGPT's editor did not take the text ({}); nothing was sent", put["r"]));
    }
    std::thread::sleep(Duration::from_millis(800));
    let sent = eval(page, "({r:(()=>{if(!/temporary-chat=true/.test(location.search))return 'not temporary';const b=[...document.querySelectorAll('button')].find(b=>b.getAttribute('aria-label')==='Send'&&!b.disabled);if(!b)return 'no send button';b.click();return 'sent'})()})")?;
    if sent["r"] != "sent" {
        return Err(format!("ChatGPT's send button could not be pressed ({})", sent["r"]));
    }
    Ok(before)
}

/// Waits until ChatGPT shows one more answer and no "Stop" button, and answers its text.
pub(crate) fn answer(page: &Webview, before: u64) -> Result<String, String> {
    let deadline = Instant::now() + ANSWER;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let state = eval(page, "({n:[...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()).length,busy:[...document.querySelectorAll('button')].some(b=>b.getAttribute('aria-label')==='Stop'),last:((x=>x?(x.innerText||x.textContent):'')([...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()).pop())).trim()})")?;
        let n = state["n"].as_u64().unwrap_or(0);
        let busy = state["busy"].as_bool().unwrap_or(true);
        let last = state["last"].as_str().unwrap_or_default();
        if n > before && !busy && !last.is_empty() {
            return Ok(last.chars().take(ANSWER_CAP).collect());
        }
        if Instant::now() > deadline {
            return Err("ChatGPT did not finish its answer in 15 minutes".into());
        }
    }
}

/// One Lumi turn through the engine, as the panel sends one; answers its text.
fn lumi(app: &AppHandle, text: String) -> Result<String, String> {
    let link = app.try_state::<crate::Link>().ok_or("Lumi's engine is not running")?;
    let (reply, rx) = mpsc::channel();
    link.0
        .lock()
        .map_err(|_| "Lumi's engine is unavailable")?
        .send(crate::engine::Job { work: crate::engine::Work::Turn(text, None, None), reply })
        .map_err(|_| "Lumi's engine is unavailable")?;
    let answer = rx.recv_timeout(TURN).map_err(|_| "Lumi did not answer in time".to_owned())?;
    match answer["kind"].as_str() {
        Some("text") => Ok(answer["text"].as_str().unwrap_or_default().to_owned()),
        _ => Err(format!("Lumi's turn failed ({})", answer["code"].as_str().unwrap_or("unknown"))),
    }
}

pub(crate) fn first_message(question: &str) -> String {
    format!("Coautoría con Lumi, el asistente de Casement (chat temporal). Pregunta del operador:\n\n{question}\n\nResponde con tu propuesta concreta y lo que no sabes. Termina con una línea \"POSICIÓN: …\" de una frase.")
}

/// Keeps the round for `consult_read`.
pub(crate) fn keep(root: &std::path::Path, question: &str, round: usize, chatgpt: &str) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let v = json!({ "question": question, "round": round, "rounds": ROUNDS, "answer": chatgpt });
    std::fs::write(root.join("current.json"), v.to_string()).map_err(|e| e.to_string())
}

/// `consult_read`: the question, the round and ChatGPT's answer from `offset`, at most [`READ_CAP`] characters.
pub(crate) fn read(root: &std::path::Path, args: &Value) -> Result<Value, lumi::tools::ToolError> {
    let none = || lumi::tools::ToolError::reason("consult.none", "no consult has an answer yet; /consult <pregunta> starts one");
    let v: Value = std::fs::read(root.join("current.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(none)?;
    let answer = v["answer"].as_str().unwrap_or_default();
    let offset = args["offset"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0));
    let total = answer.chars().count();
    let text: String = answer.chars().skip(offset).take(READ_CAP).collect();
    let mut read = json!({ "question": v["question"], "round": v["round"], "rounds": v["rounds"], "chars": total, "offset": offset, "answer": text, "more": offset + READ_CAP < total });
    crate::sources::note(&mut read, crate::sources::Source::kept("chat", v["question"].as_str().unwrap_or_default(), "ChatGPT"));
    Ok(read)
}

pub(crate) fn review_message(round: usize, chars: usize) -> String {
    let ask = "Comprueba con tus herramientas lo que puedas comprobar (repositorios, expedientes, chats guardados). Lee la respuesta entera antes de juzgar.";
    // The first consult (2026-11-27, B:\casement\consults\20261127-104805.md) agreed at round 1 with no objection: a
    // consensus nobody tested. Round 1 is always a review; agreement counts from round 2 (see `accepted`).
    let close = if round == 1 {
        "Esta es la primera ronda: empieza con \"OBJECIONES:\" y da al menos una objeción concreta (algo que la propuesta afirma y los repositorios contradicen, algo que falta, o un riesgo que no trata), citando lo que comprobaste.".to_owned()
    } else {
        format!("Si ChatGPT resolvió tus objeciones en lo esencial, empieza tu respuesta con \"{AGREE}\" y escribe la versión acordada. Si no, empieza con \"OBJECIONES:\" y enumera las que quedan, citando lo que comprobaste.")
    };
    format!("Consulta de coautoría con ChatGPT, ronda {round} de {ROUNDS}. ChatGPT respondió ({chars} caracteres): lee la pregunta del operador y la respuesta con {CONSULT_READ} (offset para seguir si more es true).\n\n{ask} {close}")
}

/// Whether Lumi's answer ends the consult: agreement, and only after a round of objections.
pub(crate) fn accepted(round: usize, lumi: &str) -> bool {
    round > 1 && agrees(lumi)
}

pub(crate) fn objections_message(lumi: &str) -> String {
    format!("Lumi (asistente de Casement, con acceso a los repositorios y expedientes del operador) revisó tu propuesta:\n\n{lumi}\n\nResponde a cada objeción: acéptala o argumenta. Termina con una línea \"POSICIÓN: …\" de una frase.")
}

/// Whether Lumi's answer is agreement.
pub(crate) fn agrees(lumi: &str) -> bool {
    lumi.trim_start().trim_start_matches(['*', '#', ' ']).to_uppercase().starts_with(AGREE)
}

/// What a consult ends with.
struct Outcome {
    /// The panel's last note.
    message: String,
    /// Lumi's agreed version, when there was consensus.
    agreed: Option<String>,
    /// ChatGPT's last answer.
    last: String,
    /// The whole exchange.
    log: PathBuf,
}

fn consult(app: &AppHandle, page: &Webview, question: &str, note: &dyn Fn(String)) -> Result<String, String> {
    consult_full(app, page, question, note).map(|o| o.message)
}

fn consult_full(app: &AppHandle, page: &Webview, question: &str, note: &dyn Fn(String)) -> Result<Outcome, String> {
    let started = chrono::Local::now();
    let mut log = format!("# Consulta {}\n\n## Pregunta\n\n{question}\n", started.format("%Y-%m-%d %H:%M"));
    let mut outgoing = first_message(question);
    let mut agreed = None;
    let mut last = String::new();
    for round in 1..=ROUNDS {
        // The library's secret filter reads every text before it leaves this computer, as it reads the composer's.
        crate::composer_screen(&outgoing)?;
        note(format!("Consulta, ronda {round}: enviado a ChatGPT (chat temporal); esperando su respuesta…"));
        let before = send(page, &outgoing)?;
        let from_chatgpt = answer(page, before)?;
        log.push_str(&format!("\n## Ronda {round} — a ChatGPT\n\n{outgoing}\n\n## Ronda {round} — ChatGPT\n\n{from_chatgpt}\n"));
        note(format!("Consulta, ronda {round}: ChatGPT respondió ({} caracteres); Lumi lo revisa…", from_chatgpt.chars().count()));
        keep(&root(), question, round, &from_chatgpt)?;
        last.clone_from(&from_chatgpt);
        let from_lumi = lumi(app, review_message(round, from_chatgpt.chars().count()))?;
        log.push_str(&format!("\n## Ronda {round} — Lumi\n\n{from_lumi}\n"));
        if accepted(round, &from_lumi) {
            agreed = Some(from_lumi);
            break;
        }
        note(format!("Consulta, ronda {round}: Lumi tiene objeciones; se las paso a ChatGPT."));
        outgoing = objections_message(&from_lumi);
    }
    std::fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let file = root().join(format!("{}.md", started.format("%Y%m%d-%H%M%S")));
    let head = if agreed.is_some() { "Consenso" } else { "Sin consenso" };
    log.push_str(&format!("\n## {head}\n"));
    std::fs::write(&file, &log).map_err(|e| e.to_string())?;
    let message = match &agreed {
        Some(text) => format!("Consenso entre Lumi y ChatGPT (guardado en {}):\n\n{}", file.display(), text.trim()),
        None => format!("Sin consenso tras {ROUNDS} rondas; el intercambio completo está en {}.", file.display()),
    };
    Ok(Outcome { message, agreed, last, log: file })
}

/// Where another program (a Claude Code session, through the `casement-enhance` skill) leaves an idea to improve: one
/// `.md` file per idea. Operator, 2026-11-27: a vague idea goes to Casement, Lumi and a ChatGPT temporary chat work it over,
/// and a file with the complete idea comes back for Claude Code to follow.
/// `inbox` in [`root`].
pub(crate) fn inbox() -> PathBuf {
    root().join("inbox")
}
/// Where the improved idea is written, under the inbox file's own name: `ideas` in [`root`].
pub(crate) fn ideas() -> PathBuf {
    root().join("ideas")
}

/// The question a consult is given for an idea from the inbox.
pub(crate) fn idea_question(idea: &str) -> String {
    format!("Idea del operador, todavía vaga, para mejorar antes de construirla:\n\n{idea}\n\nConviértela en una idea completa y construible: qué es y para quién, qué problema resuelve, el alcance de la primera versión y lo que queda fuera, cómo se sabe que funciona, riesgos y decisiones abiertas, y un orden de trabajo. Señala lo que la idea no dice y habría que preguntar al operador.")
}

/// The file the inbox answers with: the idea as it came, the improved version, and where the exchange is.
pub(crate) fn idea_result(idea: &str, agreed: Option<&str>, last: &str, log: &std::path::Path) -> String {
    let (state, body) = match agreed {
        Some(a) => ("consenso entre Lumi y ChatGPT", a.trim().trim_start_matches(AGREE).trim()),
        None => ("sin consenso: es la última propuesta de ChatGPT, con las objeciones de Lumi en el intercambio", last.trim()),
    };
    format!("# Idea mejorada\n\n- Estado: {state}\n- Intercambio completo: {}\n\n## La idea, como llegó\n\n{}\n\n## La idea, completa\n\n{body}\n", log.display(), idea.trim())
}

/// The inbox files waiting, oldest name first: a plain-named `.md` with no answer yet in [`ideas`].
pub(crate) fn waiting(inbox: &std::path::Path, ideas: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(inbox)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".md") && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !ideas.join(n).exists())
        .collect();
    names.sort();
    names
}

/// Watches the inbox every 10 seconds and runs one consult at a time for each idea left there. Needs the ChatGPT tab open
/// and its two grants; until then the idea waits and the panel says once why.
pub(crate) fn watch_inbox(app: AppHandle) {
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(inbox());
        let _ = std::fs::create_dir_all(ideas());
        let mut told: Option<String> = None;
        // The ideas being worked over now, so a second look at the inbox does not start one twice.
        let busy: Arc<Mutex<HashSet<String>>> = Arc::default();
        let note = {
            let app = app.clone();
            move |text: String| {
                let _ = app.emit_to("lumi", "consult", json!({ "text": text }));
            }
        };
        loop {
            std::thread::sleep(Duration::from_secs(10));
            let taken = busy.lock().map(|b| b.clone()).unwrap_or_default();
            let waiting: Vec<String> = waiting(&inbox(), &ideas()).into_iter().filter(|n| !taken.contains(n)).collect();
            let Some(first) = waiting.first() else { continue };
            let grants = app.try_state::<crate::theme::Store>().and_then(|s| {
                s.0.lock().ok().map(|p| (p.site_capability("chatgpt", "page_read"), p.site_capability("chatgpt", "page_actions")))
            });
            if grants != Some((true, true)) {
                if told.as_deref() != Some(first) {
                    note(format!(
                        "Idea {first} esperando en la bandeja: activa chatgpt.page-read y chatgpt.page-actions (/preference … on)."
                    ));
                    told = Some(first.clone());
                }
                continue;
            }
            for name in waiting {
                if !take_slot() {
                    break;
                }
                if let Ok(mut b) = busy.lock() {
                    b.insert(name.clone());
                }
                let (app, busy, note) = (app.clone(), busy.clone(), note.clone());
                std::thread::spawn(move || {
                    let idea = std::fs::read_to_string(inbox().join(&name)).unwrap_or_default();
                    note(format!("Idea {name} recibida de la bandeja: se abre su propio chat temporal de ChatGPT."));
                    let outcome = OwnTab::open(&app).and_then(|tab| consult_full(&app, &tab.page, &idea_question(&idea), &note));
                    let text = match outcome {
                        Ok(o) => {
                            note(format!("Idea {name}: {}", o.message));
                            idea_result(&idea, o.agreed.as_deref(), &o.last, &o.log)
                        }
                        Err(e) => {
                            note(format!("Idea {name}: consulta detenida: {e}."));
                            format!(
                                "# Idea no mejorada\n\n- Estado: la consulta se detuvo: {e}\n\n## La idea, como llegó\n\n{}\n",
                                idea.trim()
                            )
                        }
                    };
                    let _ = std::fs::write(ideas().join(&name), text);
                    if let Ok(mut b) = busy.lock() {
                        b.remove(&name);
                    }
                    free_slot();
                });
            }
        }
    });
}

/// The most characters `once` sends.
const ONCE_CAP: usize = 20_000;

/// The text `once <name>` sends: a `.md` or `.txt` file directly in `root`, by its plain name, not empty, at most [`ONCE_CAP`].
pub(crate) fn once_text(root: &std::path::Path, name: &str) -> Result<String, String> {
    let plain = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !name.starts_with('.')
        && (name.ends_with(".md") || name.ends_with(".txt"));
    if !plain {
        return Err(format!("Use /consult once <name>.md, a file directly in {}; nothing was sent.", root.display()));
    }
    let text = std::fs::read_to_string(root.join(name)).map_err(|_| format!("{name} is not in {}; nothing was sent.", root.display()))?;
    let text = text.trim().to_owned();
    if text.is_empty() || text.chars().count() > ONCE_CAP {
        return Err(format!("{name} is empty or longer than {ONCE_CAP} characters; nothing was sent."));
    }
    Ok(text)
}

/// The last answer the ChatGPT tab shows, whole, kept in `<name>.answer.md`.
fn keep_last(page: &Webview, name: &str) -> Result<String, String> {
    let v = eval(page, "({t:((x=>x?(x.innerText||x.textContent):'')([...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()).pop())).trim()})")?;
    let text = v["t"].as_str().unwrap_or_default();
    if text.is_empty() {
        return Err("the ChatGPT tab shows no answer".into());
    }
    std::fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let file = root().join(format!("{name}.answer.md"));
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    Ok(format!("ChatGPT's last answer ({} caracteres) kept in {}; nothing was sent.", text.chars().count(), file.display()))
}

/// Sends `text` once to a temporary chat and keeps ChatGPT's answer whole in `<name>.answer.md`.
fn ask_once(page: &Webview, name: &str, text: &str, note: &dyn Fn(String)) -> Result<String, String> {
    crate::composer_screen(text)?;
    note(format!(
        "Consulta única: {name} ({} caracteres) enviado a ChatGPT (chat temporal); esperando su respuesta…",
        text.chars().count()
    ));
    let before = send(page, text)?;
    let answer = answer(page, before)?;
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    std::fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let file = root().join(format!("{stem}.answer.md"));
    std::fs::write(&file, &answer).map_err(|e| e.to_string())?;
    Ok(format!("ChatGPT respondió ({} caracteres); su respuesta, tal cual, está en {}.", answer.chars().count(), file.display()))
}

/// `/consult <question>`: starts a consult on a thread of its own; the panel shows each round.
pub(crate) fn start(app: &AppHandle, question: &str) -> String {
    let question = question.trim().to_owned();
    if question.is_empty() {
        return "Use /consult <pregunta>: Lumi y ChatGPT (chat temporal, pensamiento High) la revisan hasta un consenso.".into();
    }
    // The same two grants `/chat2chat` asks for: reading ChatGPT's page and acting in it.
    let grants = app
        .try_state::<crate::theme::Store>()
        .and_then(|s| s.0.lock().ok().map(|p| (p.site_capability("chatgpt", "page_read"), p.site_capability("chatgpt", "page_actions"))));
    if grants != Some((true, true)) {
        return "Turn on `/preference chatgpt.page-read on` and `/preference chatgpt.page-actions on` first; nothing was sent.".into();
    }
    // `last <name>`: keeps the answer the ChatGPT tab shows last, whole, in `<name>.answer.md`; sends nothing. It reads the
    // tab the person sees, not a consult's own.
    if let Some(name) = question.strip_prefix("last ") {
        let Some(page) = crate::tabs::page_of(app, &["chatgpt"]) else { return "No ChatGPT tab is open; nothing was kept.".into() };
        let name = name.trim();
        let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        let result = if plain { keep_last(&page, name) } else { Err("use /consult last <name>, letters, digits, - and _ only".into()) };
        return result.unwrap_or_else(|e| format!("Nothing was kept: {e}."));
    }
    // `once <file>`: the text of one file under the consults folder, sent as it is, and ChatGPT's answer kept as it is, with no
    // Lumi round (asked 2026-11-27 for a rule text of 5 872 characters: the panel's box holds 4 000, and the repository-tool session
    // wanted ChatGPT's own answer, with nothing added to what was sent).
    let once = match question.strip_prefix("once ") {
        Some(name) => match once_text(&root(), name.trim()) {
            Ok(text) => Some((name.trim().to_owned(), text)),
            Err(e) => return e,
        },
        None => None,
    };
    if !take_slot() {
        return format!("{PARALLEL} consults are running already, each in its own ChatGPT tab; try again when one ends.");
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let note = |text: String| {
            let _ = app.emit_to("lumi", "consult", json!({ "text": text }));
        };
        // Each consult in its own ChatGPT tab, a temporary chat from the start; the tab closes when the consult ends, after
        // the exchange is kept, and the temporary chat goes with it.
        let result = OwnTab::open(&app).and_then(|tab| match &once {
            Some((name, text)) => ask_once(&tab.page, name, text, &note),
            None => consult(&app, &tab.page, &question, &note),
        });
        note(result.map(|r| format!("{r} El chat temporal se cerró.")).unwrap_or_else(|e| format!("Consulta detenida: {e}.")));
        free_slot();
    });
    "Consulta iniciada en una pestaña de ChatGPT propia (chat temporal); Lumi revisa cada respuesta y la pestaña se cierra al terminar."
        .into()
}

#[tauri::command]
pub fn consult_run(args: String, app: AppHandle) -> String {
    start(&app, &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_parallel_consults_hold_a_slot_and_a_freed_one_is_taken_again() {
        for _ in 0..PARALLEL {
            assert!(take_slot());
        }
        assert!(!take_slot());
        free_slot();
        assert!(take_slot());
        for _ in 0..PARALLEL {
            free_slot();
        }
        free_slot();
        assert_eq!(RUNNING.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_inbox_takes_plain_md_files_without_an_answer_and_the_answer_holds_both_versions() {
        let base = std::env::temp_dir().join(format!("casement-inbox-{}", ulid::Ulid::new()));
        let (inbox, ideas) = (base.join("inbox"), base.join("ideas"));
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::create_dir_all(&ideas).unwrap();
        for n in ["b-idea.md", "a-idea.md", "notas.txt", "mal nombre.md"] {
            std::fs::write(inbox.join(n), "x").unwrap();
        }
        std::fs::write(ideas.join("b-idea.md"), "hecho").unwrap();
        assert_eq!(waiting(&inbox, &ideas), vec!["a-idea.md".to_owned()]);
        let q = idea_question("una app de notas");
        assert!(q.contains("una app de notas") && q.contains("alcance"));
        let r = idea_result("una app de notas", Some("ACUERDO: Notas v1"), "otra", std::path::Path::new("log.md"));
        assert!(
            r.contains("consenso")
                && r.contains("Notas v1")
                && !r.contains("ACUERDO:")
                && r.contains("una app de notas")
                && r.contains("log.md")
        );
        assert!(idea_result("i", None, "propuesta de ChatGPT", std::path::Path::new("l")).contains("propuesta de ChatGPT"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn once_sends_only_a_plain_named_file_of_the_consults_folder() {
        let root = std::env::temp_dir().join(format!("casement-once-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("regla.md"), "  ## Regla\ntexto  ").unwrap();
        std::fs::write(root.join("vacio.md"), "   ").unwrap();
        assert_eq!(once_text(&root, "regla.md").unwrap(), "## Regla\ntexto");
        for bad in ["../regla.md", "sub/regla.md", "regla.exe", "", ".md", "vacio.md", "falta.md"] {
            assert!(once_text(&root, bad).is_err(), "{bad} must be refused");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lumi_agrees_only_when_its_answer_opens_with_the_word() {
        assert!(agrees("ACUERDO: la versión es…"));
        assert!(agrees("  **ACUERDO:** sí"));
        assert!(agrees("acuerdo: en lo esencial"));
        assert!(!agrees("OBJECIONES: 1. …"));
        assert!(!agrees("No hay ACUERDO: falta X"));
    }

    #[test]
    fn every_message_carries_the_question_and_asks_for_a_position() {
        let q = "¿Webwrap en otra herramienta o en Casement?";
        assert!(first_message(q).contains(q) && first_message(q).contains("POSICIÓN"));
        let r = review_message(2, 9_000);
        assert!(r.contains(CONSULT_READ) && r.contains(AGREE) && r.contains("ronda 2 de 3"));
        // Round 1 asks for objections and offers no agreement.
        let first = review_message(1, 9_000);
        assert!(first.contains("OBJECIONES:") && !first.contains(AGREE));
        assert!(!accepted(1, "ACUERDO: todo bien") && accepted(2, "ACUERDO: todo bien") && !accepted(2, "OBJECIONES: 1."));
        assert!(objections_message("1. falta Y").contains("1. falta Y"));
    }

    #[test]
    fn a_long_answer_stays_out_of_lumis_message_and_is_read_whole_through_consult_read() {
        let root = std::env::temp_dir().join(format!("casement-consult-{}", ulid::Ulid::new()));
        assert!(read(&root, &json!({})).is_err());
        let long: String = "x".repeat(READ_CAP + 500);
        keep(&root, "¿Pregunta?", 1, &long).unwrap();
        // The message Lumi is sent stays under the library's 4 000 characters whatever ChatGPT wrote.
        assert!(review_message(1, long.chars().count()).chars().count() < 4_000);
        let first = read(&root, &json!({})).unwrap();
        assert_eq!(
            (first["question"].as_str(), first["more"].as_bool(), first["answer"].as_str().unwrap().len()),
            (Some("¿Pregunta?"), Some(true), READ_CAP)
        );
        let rest = read(&root, &json!({ "offset": READ_CAP })).unwrap();
        assert_eq!((rest["answer"].as_str().unwrap().len(), rest["more"].as_bool()), (500, Some(false)));
        let _ = std::fs::remove_dir_all(&root);
    }
}
