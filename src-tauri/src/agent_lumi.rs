//! Agent to Lumi (BACKLOG B-90, BUGS B-agent-to-lumi-missing): a program of this Windows user hands Lumi one line and reads its answer as text.
//!
//! `casement --lumi "<line>" [--lumi-reply <name>]` started while Casement runs: the single-instance plugin hands the arguments to the running
//! instance (`lib.rs`), which sends the line to Lumi's panel as the event `agent-line`. The panel runs it as one of Casement's own commands or
//! as one turn (`src/agent.ts`), shows it with its answer in a note, and calls `agent_reply`, which writes the answer to
//! `agent\<name>.txt` under the data root (`paths.rs`; `B:\casement` on the operator's machine). The name is a plain word, never a path. A start with no instance running delivers nothing.
//!
//! Observed before this existed (2026-12-02, the self-check log of that day): the only way in was the global desktop hand typing into the
//! panel's box, 17.9 s for a 115-character line.

use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, State, Webview};

/// `--lumi <line>`: the line for Lumi.
pub(crate) const LINE_ARG: &str = "--lumi";
/// `--lumi-reply <name>`: the name of the answer's file in [`folder`].
pub(crate) const REPLY_ARG: &str = "--lumi-reply";
/// Where the answers are written: `agent` under the data root (`paths.rs`; `B:\casement\agent` on the operator's machine).
pub(crate) fn folder() -> std::path::PathBuf {
    crate::paths::data(&["agent"])
}
/// The longest line taken, in bytes.
const LINE_MAX: usize = 4096;

/// One line handed in and not yet answered. Kept here, not only in the panel's event, so a line that arrives while the panel
/// is not listening (a remount, a page still loading) still runs once it listens, and its state can be read without the
/// panel (BUGS B-agent-line-reply-file-missing).
struct Line {
    text: String,
    reply: Option<String>,
    at: Instant,
    /// When the panel took it to run; `None` while it waits.
    taken: Option<Instant>,
    /// Answered [`LOST_TO_A_RESTART`] because a new panel started while it ran; kept so the earlier panel's answer, if it
    /// still comes, replaces that notice.
    lost: bool,
}

/// The lines still owed an answer, by number.
#[derive(Default)]
pub(crate) struct Pending {
    next: AtomicU64,
    lines: Mutex<BTreeMap<u64, Line>>,
}

/// The most lines kept unanswered; past it the oldest is dropped, so a panel that never answers cannot grow the table.
const KEPT_MAX: usize = 200;

/// `/agent status`: answered here, from this table, even while a turn holds the panel.
pub(crate) const STATUS_LINE: &str = "/agent status";

/// `/quit`: answered here and never handed to the panel. It starts the same quit as the tray, in its one order, so a
/// program that has to put another build in this one's place need not end the process by its number
/// (BUGS B-no-quit-from-the-agent-channel).
pub(crate) const QUIT_LINE: &str = "/quit";

/// `/quit anyway`: closes over downloads that have not ended, whose files the web engine then deletes.
const QUIT_ANYWAY: &str = "/quit anyway";

/// What the caller of [`QUIT_LINE`] reads in its answer file, written before the quit starts.
pub(crate) const QUIT_ANSWER: &str = "Casement is closing.";

/// Whether `line` is a quit line and nothing else.
pub(crate) fn asks_quit(line: &str) -> bool {
    [QUIT_LINE, QUIT_ANYWAY].contains(&line.trim())
}

/// `/agent cancel <n>`: answered here like [`STATUS_LINE`], so it works while line `n` holds the panel.
pub(crate) const CANCEL_LINE: &str = "/agent cancel";

/// The number `/agent cancel <n>` names, `Some(None)` when the number is missing or not one, `None` for any other line.
fn cancel_arg(line: &str) -> Option<Option<u64>> {
    let line = line.trim();
    let head = line.get(..CANCEL_LINE.len())?;
    if !head.eq_ignore_ascii_case(CANCEL_LINE) {
        return None;
    }
    let rest = &line[CANCEL_LINE.len()..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim().parse().ok())
}

/// `/agent clean`: answered here like [`STATUS_LINE`].
const CLEAN_LINE: &str = "/agent clean";
/// An answer younger than this may still be waited for by its caller, so it is never cleaned.
const CLEAN_AFTER: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// `Some(true)` for `/agent clean confirm`, `Some(false)` for `/agent clean`, `None` for any other line.
fn clean_arg(line: &str) -> Option<bool> {
    let words: Vec<String> = line.split_whitespace().map(str::to_lowercase).collect();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["/agent", "clean"] => Some(false),
        ["/agent", "clean", "confirm"] => Some(true),
        _ => None,
    }
}

/// Whether a file of the answers folder is an answer (`<name>.txt`, or the `.part` a write that ended badly left) or a picture
/// `/tab look` took. Anything else there was put by someone and stays.
fn is_answer(name: &str) -> bool {
    let answer = name.strip_suffix(".txt").or_else(|| name.strip_suffix(".part"));
    answer.is_some_and(valid_name) || (name.starts_with("look-") && name.ends_with(".png"))
}

/// The answers and page pictures older than [`CLEAN_AFTER`] in `folder`: counted, and deleted only when `confirmed` (BACKLOG B-154).
fn clean(folder: &std::path::Path, confirmed: bool, now: std::time::SystemTime) -> String {
    let (mut files, mut bytes, mut left) = (0_usize, 0_u64, 0_usize);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(about) = entry.metadata() else { continue };
        let old = about.modified().ok().and_then(|at| now.duration_since(at).ok()).is_some_and(|age| age >= CLEAN_AFTER);
        if !about.is_file() || !old || !entry.file_name().to_str().is_some_and(is_answer) {
            continue;
        }
        if confirmed && std::fs::remove_file(entry.path()).is_err() {
            left += 1;
            continue;
        }
        files += 1;
        bytes += about.len();
    }
    let kb = bytes.div_ceil(1024);
    if !confirmed {
        return format!(
            "{files} answers and page pictures older than an hour, {kb} KB, in {}. {CLEAN_LINE} confirm deletes them; it cannot be undone.",
            folder.display()
        );
    }
    let kept = if left == 0 { String::new() } else { format!(" {left} could not be deleted.") };
    format!("Deleted {files} answers and page pictures, {kb} KB.{kept}")
}

/// What cancelling line `id` did: the answer to the caller of the cancel, and, when a line was cancelled, its reply name and
/// whether the panel was running it. The line leaves the table, so a late answer from the panel writes nothing (BUGS
/// B-agent-line-without-time-limit-blocks-the-channel b).
fn cancel(lines: &mut BTreeMap<u64, Line>, id: u64) -> (String, Option<(Option<String>, bool)>) {
    match lines.remove(&id) {
        None => (format!("No agent line {id} is owed an answer; /agent status lists them."), None),
        Some(line) => {
            let running = line.taken.is_some();
            let said = if running { "cancelled while it ran; the command may still be running" } else { "cancelled before it ran" };
            (format!("Line {id} {said}."), Some((line.reply, running)))
        }
    }
}

/// A reply name is 1 to 40 of `a-z`, `0-9`, `-` and `_`, starting with a letter or a digit: it cannot name a folder or another
/// drive. `_` was refused until 2026-12-11 and the refusal reached no one: the Planchet session's `sso_check` and `adp_open`
/// never ran and left no file.
pub(crate) fn valid_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && name.as_bytes()[0].is_ascii_alphanumeric()
}

/// Whether `name` is where an answer can go: a file of the answers folder, or the pipe of the program that asked.
fn takes_answers(name: &str) -> bool {
    valid_name(name) || crate::answer_pipe::pipe_id(name).is_some()
}

/// The state of the lines owed an answer, one per line: number, reply name, waiting or running, and for how long.
fn status_text(lines: &BTreeMap<u64, Line>, now: Instant) -> String {
    if lines.is_empty() {
        return "No agent line is waiting or running.".into();
    }
    let rows: Vec<String> = lines
        .iter()
        .map(|(id, l)| {
            let reply = match l.reply.as_deref() {
                None => "(no reply file)",
                Some(name) if valid_name(name) => name,
                Some(_) => "(answered to its caller)",
            };
            let state = match l.taken {
                Some(t) if l.lost => {
                    format!("taken {} s ago by a panel that restarted; told to send it again", now.saturating_duration_since(t).as_secs())
                }
                Some(t) => format!("running for {} s", now.saturating_duration_since(t).as_secs()),
                None => format!("waiting for the panel for {} s", now.saturating_duration_since(l.at).as_secs()),
            };
            let words: String = l.text.chars().take(60).collect();
            format!("{id} {reply}: {state}; {words}")
        })
        .collect();
    format!("{} agent line(s) owed an answer:\n{}", lines.len(), rows.join("\n"))
}

/// Why a line of `len` bytes is refused: empty or over [`LINE_MAX`].
pub(crate) fn size_refusal(len: usize) -> String {
    format!("the line must hold 1 to {LINE_MAX} bytes (it held {len})")
}

/// What a reply file may hold of `text`: the secret filter's redaction of it, or one line saying the answer was withheld when
/// the filter could not run. A reply file is read by another program, usually a model, so it is a way out of this computer
/// (R-10.60).
pub(crate) fn screened_reply(text: &str) -> String {
    match crate::secret_rules::filter().redact_outbound(text) {
        Ok(redacted) => redacted.text,
        Err(_) => "The answer was withheld: the secret filter could not run.".to_owned(),
    }
}

/// Writes `text`, screened by [`screened_reply`], whole to the reply file `name`, through a temporary file so a reader never
/// sees half of it.
/// A name that is a pipe (`answer_pipe.rs`) gets the answer there, and no file is written.
pub(crate) fn write_reply(name: &str, text: &str) -> Result<(), String> {
    let text = screened_reply(text);
    if let Some(id) = crate::answer_pipe::pipe_id(name) {
        return crate::answer_pipe::give(id, &text);
    }
    let folder = folder();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let part = folder.join(format!("{name}.part"));
    std::fs::write(&part, text).map_err(|e| e.to_string())?;
    std::fs::rename(&part, folder.join(format!("{name}.txt"))).map_err(|e| e.to_string())
}

/// The line and the reply name the arguments carry, when they carry a line.
pub(crate) fn asked<I, S>(args: I) -> Option<(String, Option<String>)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    let line = crate::shell::valued(args.iter(), LINE_ARG)?;
    Some((line, crate::shell::valued(args.iter(), REPLY_ARG)))
}

/// Why a line and its reply name are refused before they reach the running instance, or `None` when both are taken: the size
/// and the broken characters of [`deliver`], and a reply name the reply folder refuses (wave 2 item 2.5 of
/// `docs/waves/2026-12-13-waves.md`).
pub(crate) fn refusal(line: &str, reply: Option<&str>) -> Option<String> {
    if line.trim().is_empty() || line.len() > LINE_MAX {
        return Some(size_refusal(line.len()));
    }
    if let Some(broken) = broken_refusal(line) {
        return Some(broken);
    }
    if let Some(path) = path_refusal(line, std::env::var_os("MSYSTEM").is_some()) {
        return Some(path);
    }
    reply.filter(|name| !takes_answers(name)).map(|name| format!("the reply name {name:?} takes a-z, 0-9, - and _, 40 at most"))
}

/// `casement --lumi <line> [--lumi-reply <name>]` refused in the process that carries it, before any window: the refusal is
/// written to the reply file when the name is valid, said on standard error, and the process ends with 2, so the caller is
/// not told its line was handed in (BUGS B-agent-line-4096, B-agent-line-over-a-few-thousand-characters-is-dropped,
/// B-agent-channel-drops-a-long-line-without-an-answer: no reply file, exit 0). `None` for any other arguments and for a
/// line that is taken, which the running instance receives as before.
pub(crate) fn command_line(args: impl Iterator<Item = String>) -> Option<i32> {
    let (line, reply) = asked(args)?;
    let refused = refusal(&line, reply.as_deref())?;
    if let Some(name) = reply.as_deref().filter(|name| takes_answers(name)) {
        if let Err(e) = write_reply(name, &format!("{refused}.")) {
            eprintln!("casement {LINE_ARG}: the refusal could not be written: {e}");
        }
    }
    eprintln!("casement {LINE_ARG}: {refused}");
    Some(2)
}

/// What a line is answered when no Casement runs to take it.
pub(crate) const NO_INSTANCE: &str = "no Casement is running to take this line; start Casement, then send it again";

/// `casement --lumi ...` that became the first instance: the line is refused in its reply file and on standard error, and
/// the process ends with 3 instead of starting the application. `None` for a start that carries no line.
pub(crate) fn no_instance(args: impl Iterator<Item = String>) -> Option<i32> {
    let (_, reply) = asked(args)?;
    if let Some(name) = reply.as_deref().filter(|name| takes_answers(name)) {
        if let Err(e) = write_reply(name, &format!("{NO_INSTANCE}.")) {
            eprintln!("casement {LINE_ARG}: the refusal could not be written: {e}");
        }
    }
    eprintln!("casement {LINE_ARG}: {NO_INSTANCE}");
    Some(3)
}

/// The refusal of a line that arrived with characters already lost (U+FFFD): the sender's shell wrote it in another
/// encoding, and Lumi would act on a text its author did not write (BUGS B-text-reaches-a-page-with-its-accents-replaced).
pub(crate) fn broken_refusal(line: &str) -> Option<String> {
    let lost = intake::check(line, intake::Language::Unknown).replacement_chars;
    (lost > 0).then(|| {
        format!("the line holds {lost} broken characters (U+FFFD): it was not written in UTF-8 by its sender, and it was not delivered")
    })
}

/// The refusal of a line that begins with a path when Git Bash (`git_bash`: it sets MSYSTEM) started this process: it writes a command
/// such as `/refine status` as `C:/Program Files/Git/refine status`, and Lumi took that for a question and answered something else
/// (BUGS B-git-bash-turns-a-command-into-a-path).
fn path_refusal(line: &str, git_bash: bool) -> Option<String> {
    let line = line.trim_start().as_bytes();
    let path = line.len() > 2 && line[0].is_ascii_alphabetic() && &line[1..3] == b":/";
    (git_bash && path).then(|| {
        "the line begins with a path: Git Bash turns a leading / into the folder it is installed in; send it again with MSYS_NO_PATHCONV=1 before the command, or put a word before the path if a path is meant".to_owned()
    })
}

/// Hands `line` to Lumi's panel; with `reply`, the answer is written to that name when the panel gives it.
pub(crate) fn deliver(app: &AppHandle, line: &str, reply: Option<&str>) -> Result<(), String> {
    let refused = if line.trim().is_empty() || line.len() > LINE_MAX { Some(size_refusal(line.len())) } else { broken_refusal(line) };
    if let Some(refusal) = refused {
        // A caller waiting for an answer file is told why there is none (BUGS B-agent-channel-drops-a-long-line-without-an-answer).
        if let Some(name) = reply.filter(|name| takes_answers(name)) {
            if let Err(e) = write_reply(name, &format!("{refusal}.")) {
                eprintln!("casement --lumi: the refusal could not be written: {e}");
            }
        }
        return Err(refusal);
    }
    if reply.is_some_and(|name| !takes_answers(name)) {
        return Err("the reply name takes a-z, 0-9, - and _, 40 at most".into());
    }
    if asks_quit(line) {
        let lost = if line.trim() == QUIT_ANYWAY { None } else { crate::downloads::lost_by_a_close() };
        if let Some(name) = reply {
            if let Err(e) = write_reply(name, lost.as_deref().unwrap_or(QUIT_ANSWER)) {
                eprintln!("casement --lumi: the quit answer could not be written: {e}");
            }
        }
        if let Some(lost) = lost {
            return Err(lost);
        }
        crate::shell::quit_now(app, "a line on the agent channel");
        return Ok(());
    }
    let pending = app.state::<Pending>();
    if let Some(name) = reply.filter(|name| valid_name(name)) {
        // An answer of an earlier line with this name is not read as this one's.
        let _ = std::fs::remove_file(folder().join(format!("{name}.txt")));
    }
    let mut lines = pending.lines.lock().map_err(|_| "the line table is unavailable".to_owned())?;
    // Answered here, not by the panel, on purpose: it must answer while a turn holds the panel. It only reads this table.
    if line.trim().eq_ignore_ascii_case(STATUS_LINE) {
        let mut text = status_text(&lines, Instant::now());
        drop(lines);
        // The tabs jobs hold (BACKLOG B-136): which one is busy, with what, since when.
        for busy in crate::tabs::busy_lines(app) {
            text.push('\n');
            text.push_str(&busy);
        }
        // Where each long command was when it last told a step: the panel shows it, a session cannot see the panel
        // (BUGS `B-agent-cannot-read-a-running-command`).
        if let Some(steps) = crate::progress::steps_text(&crate::progress::last_steps(Instant::now())) {
            text.push('\n');
            text.push_str(&steps);
        }
        return match reply {
            Some(name) => write_reply(name, &text),
            None => Ok(()),
        };
    }
    if let Some(confirmed) = clean_arg(line) {
        drop(lines);
        let said = clean(&folder(), confirmed, std::time::SystemTime::now());
        return reply.map_or(Ok(()), |name| write_reply(name, &said));
    }
    if let Some(asked_id) = cancel_arg(line) {
        let Some(asked_id) = asked_id else {
            drop(lines);
            return reply.map_or(Ok(()), |name| write_reply(name, "Use /agent cancel <n>, n from /agent status."));
        };
        let (said, cancelled) = cancel(&mut lines, asked_id);
        drop(lines);
        if let Some((cancelled_reply, running)) = cancelled {
            if let Some(name) = cancelled_reply {
                let _ = write_reply(&name, &format!("{said} (/agent cancel)"));
            }
            // The panel stops waiting for it and takes the next line.
            if running {
                if let Err(e) = app.emit_to("lumi", "agent-cancel", json!({ "id": asked_id })) {
                    eprintln!("casement --lumi: the cancel of line {asked_id} did not reach the panel: {e}");
                }
            }
        }
        return reply.map_or(Ok(()), |name| write_reply(name, &said));
    }
    let id = pending.next.fetch_add(1, Ordering::SeqCst) + 1;
    lines.insert(id, Line { text: line.to_owned(), reply: reply.map(str::to_owned), at: Instant::now(), taken: None, lost: false });
    let mut dropped = Vec::new();
    while lines.len() > KEPT_MAX {
        if let Some((_, old)) = lines.pop_first() {
            dropped.extend(old.reply);
        }
    }
    drop(lines);
    // A line dropped to keep the table bounded is told so, so its caller does not wait with no end (Codex review, PR 41).
    for name in dropped {
        let _ = write_reply(&name, &format!("dropped: more than {KEPT_MAX} agent lines were owed an answer; send it again."));
    }
    // A failed event is not a failed line: the line stays in the table and the panel reads it when it starts listening
    // (`agent_waiting`), so the caller is not told it failed when it will still run (Codex review, PR 41).
    if let Err(e) = app.emit_to("lumi", "agent-line", json!({ "id": id })) {
        eprintln!("casement --lumi: line {id} kept for the panel; its event failed: {e}");
    }
    Ok(())
}

/// The reply names of every line still owed an answer; the table is left empty, so a late answer writes nothing.
fn owed_replies(lines: &mut BTreeMap<u64, Line>) -> Vec<String> {
    std::mem::take(lines).into_values().filter_map(|line| line.reply).collect()
}

/// Answers every line still owed an answer with `text`, before an act that ends this instance (the restart after an update):
/// the panel's own answer would never be written, and the caller would wait with no end (BUGS
/// `B-update-install-no-agent-reply`). A name that cannot be written is said on standard error and stops nothing.
pub(crate) fn answer_all(app: &AppHandle, text: &str) {
    let Some(pending) = app.try_state::<Pending>() else { return };
    let names = owed_replies(&mut pending.lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    for name in names {
        if let Err(e) = write_reply(&name, text) {
            eprintln!("casement --lumi: the answer to {name} could not be written: {e}");
        }
    }
}

/// What a line taken by a panel that is gone is answered: run it again by sending it again, never twice by itself.
const LOST_TO_A_RESTART: &str = "the Lumi panel restarted while this line was running; it may or may not have finished. Send it again.";

/// The panel takes line `id` to run it: its text, once. `None` when it was taken already or is no longer owed, so a line
/// reaching two listeners (the event and the start-up read) runs once.
#[tauri::command]
pub(crate) fn agent_take(webview: Webview, id: u64, pending: State<'_, Pending>) -> Result<Option<String>, String> {
    if webview.label() != "lumi" {
        return Err("Only Lumi takes an agent line.".into());
    }
    let mut lines = pending.lines.lock().map_err(|_| "the line table is unavailable".to_owned())?;
    Ok(lines.get_mut(&id).filter(|l| l.taken.is_none()).map(|l| {
        l.taken = Some(Instant::now());
        l.text.clone()
    }))
}

/// The numbers of the lines handed in and not yet taken, oldest first: read by a panel when it starts listening. A panel that
/// starts listening is a new one, so a line an earlier panel took and has not answered is answered [`LOST_TO_A_RESTART`]
/// (Codex review, PR 41): it is not run a second time by itself, and its caller does not wait with no end. The line is kept,
/// marked lost, so when the earlier panel was only remounted and still finishes it, that answer replaces the notice.
#[tauri::command]
pub(crate) fn agent_waiting(webview: Webview, pending: State<'_, Pending>) -> Result<Vec<u64>, String> {
    if webview.label() != "lumi" {
        return Err("Only Lumi reads the agent lines.".into());
    }
    let mut lines = pending.lines.lock().map_err(|_| "the line table is unavailable".to_owned())?;
    let mut lost_names = Vec::new();
    for line in lines.values_mut().filter(|l| l.taken.is_some() && !l.lost) {
        line.lost = true;
        lost_names.extend(line.reply.clone());
    }
    let waiting = lines.iter().filter(|(_, l)| l.taken.is_none()).map(|(id, _)| *id).collect();
    drop(lines);
    for name in lost_names {
        let _ = write_reply(&name, LOST_TO_A_RESTART);
    }
    Ok(waiting)
}

/// The panel's answer to line `id`: written whole to the reply file, through a temporary file so a reader never sees half of it.
/// The row is taken out first, so a second answer to the same line writes nothing, and the file is written with no lock held.
/// Off the interface thread: a program that is slow to take its answer from its pipe holds no window.
#[tauri::command(async)]
pub(crate) fn agent_reply(webview: Webview, id: u64, text: String, pending: State<'_, Pending>) -> Result<(), String> {
    if webview.label() != "lumi" {
        return Err("Only Lumi answers an agent line.".into());
    }
    let Some(line) = pending.lines.lock().map_err(|_| "the line table is unavailable".to_owned())?.remove(&id) else {
        return Ok(());
    };
    let Some(name) = line.reply.clone() else { return Ok(()) };
    if !valid_name(&name) {
        // A program that is gone from its pipe will not come back for the answer: there is nothing to try again.
        if let Err(e) = write_reply(&name, &text) {
            eprintln!("casement --lumi: an answer was not taken by the program that asked: {e}");
        }
        return Ok(());
    }
    // A write that fails puts the row back, so the panel's retry writes it and is not told it was saved (Codex re-check, PR 41).
    write_reply(&name, &text).inspect_err(|_| {
        pending.lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, line);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A token built at run time, so no credential-shaped literal sits in the source.
    fn token() -> String {
        format!("gh{}{}", "p_", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8")
    }

    #[test]
    fn a_reply_file_never_holds_a_token_and_keeps_the_rest() {
        let token = token();
        let left = screened_reply(&format!("the page answered {token} and 3 rows"));
        assert!(!left.contains(&token), "{left}");
        assert!(left.starts_with("the page answered ") && left.ends_with(" and 3 rows"), "{left}");
        assert_eq!(screened_reply("3 rows, no secret"), "3 rows, no secret");
        assert_eq!(screened_reply(""), "");
    }

    #[test]
    fn clean_counts_first_and_deletes_only_old_answers_when_confirmed() {
        assert_eq!(clean_arg("/agent clean"), Some(false));
        assert_eq!(clean_arg(" /AGENT  clean confirm "), Some(true));
        assert_eq!(clean_arg("/agent clean confirm now"), None);
        assert_eq!(clean_arg("/agent cleaning"), None);
        let folder = std::env::temp_dir().join(format!("casement-clean-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["r1.txt", "r2.part", "look-1-a.png", "mine.png", "rows.csv", "My notes.txt"] {
            std::fs::write(folder.join(name), "0123456789").unwrap();
        }
        let now = std::time::SystemTime::now();
        let later = now + CLEAN_AFTER + std::time::Duration::from_secs(60);
        assert!(clean(&folder, true, now).starts_with("Deleted 0 "), "an answer of this hour may still be waited for");
        assert!(clean(&folder, false, later).starts_with("3 answers and page pictures older than an hour, 1 KB"));
        assert!(folder.join("r1.txt").exists(), "counting deletes nothing");
        assert_eq!(clean(&folder, true, later), "Deleted 3 answers and page pictures, 1 KB.");
        let mut kept: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        kept.sort();
        assert_eq!(kept, ["My notes.txt", "mine.png", "rows.csv"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_reply_name_is_a_plain_word_of_1_to_40() {
        assert!(valid_name("a"));
        assert!(valid_name("selfcheck-01"));
        assert!(valid_name(&"a".repeat(40)));
        assert!(valid_name("sso_check"));
        assert!(!valid_name(&"a".repeat(41)));
        assert!(!valid_name(""));
        assert!(!valid_name("-a"));
        assert!(!valid_name("_a"));
        assert!(!valid_name("A"));
        assert!(!valid_name("a.txt"));
        assert!(!valid_name(r"..\a"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name("c:a"));
    }

    #[test]
    fn the_status_says_each_line_waiting_or_running_and_for_how_long() {
        let now = Instant::now();
        let at = now.checked_sub(std::time::Duration::from_secs(30)).unwrap_or(now);
        let mut lines = BTreeMap::new();
        assert_eq!(status_text(&lines, now), "No agent line is waiting or running.");
        lines.insert(1, Line { text: "hola".into(), reply: Some("ping1".into()), at, taken: None, lost: false });
        lines.insert(2, Line { text: "/kb list".into(), reply: None, at, taken: Some(at), lost: false });
        let text = status_text(&lines, now);
        assert!(text.starts_with("2 agent line(s) owed an answer:"), "{text}");
        assert!(text.contains("1 ping1: waiting for the panel for 30 s; hola"), "{text}");
        assert!(text.contains("2 (no reply file): running for 30 s; /kb list"), "{text}");
    }

    #[test]
    fn a_refused_line_says_its_size_and_the_limit() {
        assert_eq!(size_refusal(5000), "the line must hold 1 to 4096 bytes (it held 5000)");
        assert!(size_refusal(0).contains("(it held 0)"));
    }

    #[test]
    fn a_line_that_lost_characters_is_refused_with_their_count() {
        assert!(broken_refusal("mensajer\u{FFFD}a de p\u{FFFD}gina").unwrap().contains("2 broken characters"));
        assert_eq!(broken_refusal("/kb about día"), None);
        assert_eq!(broken_refusal("/tab run https://a.test/?a=b"), None);
    }

    #[test]
    fn a_command_that_git_bash_turned_into_a_path_is_refused() {
        for line in ["C:/Program Files/Git/refine status", " d:/scoop/git/tab url", "C:/x"] {
            assert!(path_refusal(line, true).unwrap().contains("MSYS_NO_PATHCONV=1"), "{line}");
            assert_eq!(path_refusal(line, false), None, "another shell writes what was typed: {line}");
        }
        for line in ["/refine status", "lee C:/notas/a.md", "C:", "http://a.test/", "a:b", ""] {
            assert_eq!(path_refusal(line, true), None, "{line}");
        }
    }

    #[test]
    fn a_first_start_carrying_a_line_ends_with_3_and_any_other_start_goes_on() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>().into_iter();
        assert_eq!(no_instance(args(&[])), None);
        assert_eq!(no_instance(args(&["--hidden"])), None);
        assert_eq!(no_instance(args(&["refine", "seed.md"])), None);
        // No reply name: nothing is written, the start still ends.
        assert_eq!(no_instance(args(&["--lumi", "/tab url"])), Some(3));
    }

    #[test]
    fn agent_cancel_names_a_line_and_takes_it_out() {
        assert_eq!(cancel_arg("/agent cancel 3"), Some(Some(3)));
        assert_eq!(cancel_arg("  /AGENT CANCEL   12 "), Some(Some(12)));
        assert_eq!(cancel_arg("/agent cancel"), Some(None));
        assert_eq!(cancel_arg("/agent cancel x"), Some(None));
        assert_eq!(cancel_arg("/agent cancel -1"), Some(None));
        assert_eq!(cancel_arg("/agent cancellation 3"), None);
        assert_eq!(cancel_arg("/agent status"), None);
        let now = Instant::now();
        let line = |reply: Option<&str>, taken: bool| Line {
            text: "/kb sync chat".into(),
            reply: reply.map(str::to_owned),
            at: now,
            taken: taken.then_some(now),
            lost: false,
        };
        let mut lines = BTreeMap::from([(1, line(Some("a1"), true)), (2, line(Some("a2"), false)), (3, line(None, false))]);
        assert_eq!(
            cancel(&mut lines, 1),
            ("Line 1 cancelled while it ran; the command may still be running.".into(), Some((Some("a1".into()), true)))
        );
        assert_eq!(cancel(&mut lines, 2), ("Line 2 cancelled before it ran.".into(), Some((Some("a2".into()), false))));
        assert_eq!(cancel(&mut lines, 3).1, Some((None, false)));
        assert!(cancel(&mut lines, 1).0.starts_with("No agent line 1 is owed"));
        assert!(lines.is_empty());
    }

    #[test]
    fn a_start_refuses_a_long_broken_or_badly_named_line_before_any_window() {
        // At the limit and one past it; empty and blank.
        assert_eq!(refusal(&"a".repeat(LINE_MAX), Some("w25")), None);
        assert_eq!(refusal(&"a".repeat(LINE_MAX + 1), Some("w25")), Some(size_refusal(LINE_MAX + 1)));
        assert_eq!(refusal("", None), Some(size_refusal(0)));
        assert_eq!(refusal("   ", None), Some(size_refusal(3)));
        assert!(refusal("a\u{FFFD}b", Some("w25b")).unwrap().contains("1 broken characters"));
        assert!(refusal("/tab url", Some("../w25c")).unwrap().contains("\"../w25c\""));
        assert_eq!(refusal("/tab url", Some("w25d")), None);
        assert_eq!(refusal("/tab url", None), None);
        // Arguments with no line are not this command's, and a taken line goes on to the running instance.
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>().into_iter();
        assert_eq!(command_line(args(&["refine", "x"])), None);
        assert_eq!(command_line(args(&["--lumi", "/tab url"])), None);
        assert_eq!(command_line(args(&["--lumi", "/tab url", "--lumi-reply", "../x"])), Some(2));
    }

    #[test]
    fn the_arguments_carry_a_line_with_or_without_a_reply_name() {
        assert_eq!(asked(["casement", "--lumi", "/hand state"]), Some(("/hand state".to_owned(), None)));
        assert_eq!(asked(["--lumi=/tab url", "--lumi-reply", "r1"]), Some(("/tab url".to_owned(), Some("r1".to_owned()))));
        assert_eq!(asked(["--lumi-reply", "r1"]), None);
        assert_eq!(asked(["--lumi"]), None);
        assert_eq!(asked(["--open", "jobs"]), None);
    }

    #[test]
    fn the_lines_owed_an_answer_give_their_reply_names_once_and_leave_the_table_empty() {
        let line = |reply: Option<&str>| Line {
            text: "/update install".into(),
            reply: reply.map(str::to_owned),
            at: Instant::now(),
            taken: None,
            lost: false,
        };
        let mut lines = BTreeMap::from([(1, line(Some("uins2"))), (2, line(None)), (3, line(Some("later")))]);
        assert_eq!(owed_replies(&mut lines), vec!["uins2".to_owned(), "later".to_owned()]);
        assert!(lines.is_empty());
        assert!(owed_replies(&mut lines).is_empty(), "a second call has nothing to answer");
    }

    #[test]
    fn only_the_quit_line_alone_asks_for_the_quit() {
        assert!(asks_quit("/quit"));
        assert!(asks_quit("  /quit\n"));
        assert!(asks_quit("/quit anyway"));
        assert!(!asks_quit("/quit now"));
        assert!(!asks_quit("/quitx"));
        assert!(!asks_quit("say /quit"));
        assert!(!asks_quit(""));
    }
}
