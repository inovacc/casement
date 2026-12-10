//! Agent to Lumi (BACKLOG B-90, BUGS B-agent-to-lumi-missing): a program of this Windows user hands Lumi one line and reads its answer as text.
//!
//! `casement --lumi "<line>" [--lumi-reply <name>]` started while Casement runs: the single-instance plugin hands the arguments to the running
//! instance (`lib.rs`), which sends the line to Lumi's panel as the event `agent-line`. The panel runs it as one of Casement's own commands or
//! as one turn (`src/agent.ts`), shows it with its answer in a note, and calls `agent_reply`, which writes the answer to
//! `agent\<name>.txt` under the data root (`paths.rs`; `D:\casement` on the operator's machine). The name is a plain word, never a path. A start with no instance running delivers nothing.
//!
//! Observed before this existed (2026-12-02, the self-check log of that day): the only way in was the global desktop hand typing into the
//! panel's box, 17.9 s for a 115-character line.

use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, Webview};

/// `--lumi <line>`: the line for Lumi.
pub(crate) const LINE_ARG: &str = "--lumi";
/// `--lumi-reply <name>`: the name of the answer's file in [`folder`].
pub(crate) const REPLY_ARG: &str = "--lumi-reply";
/// Where the answers are written: `agent` under the data root (`paths.rs`; `D:\casement\agent` on the operator's machine).
pub(crate) fn folder() -> std::path::PathBuf {
    crate::paths::data(&["agent"])
}
/// The longest line taken, in bytes.
const LINE_MAX: usize = 4096;

/// The answers still owed: the line's number and its file's name.
#[derive(Default)]
pub(crate) struct Pending {
    next: AtomicU64,
    replies: Mutex<HashMap<u64, String>>,
}

/// A reply name is 1 to 40 of `a-z`, `0-9` and `-`, starting with a letter or a digit: it cannot name a folder or another drive.
pub(crate) fn valid_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && name.as_bytes()[0] != b'-'
}

/// Why a line of `len` bytes is refused: empty or over [`LINE_MAX`].
pub(crate) fn size_refusal(len: usize) -> String {
    format!("the line must hold 1 to {LINE_MAX} bytes (it held {len})")
}

/// Writes `text` whole to the reply file `name`, through a temporary file so a reader never sees half of it.
pub(crate) fn write_reply(name: &str, text: &str) -> Result<(), String> {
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

/// The refusal of a line that arrived with characters already lost (U+FFFD): the sender's shell wrote it in another
/// encoding, and Lumi would act on a text its author did not write (BUGS B-text-reaches-a-page-with-its-accents-replaced).
pub(crate) fn broken_refusal(line: &str) -> Option<String> {
    let lost = intake::check(line, intake::Language::Unknown).replacement_chars;
    (lost > 0).then(|| {
        format!("the line holds {lost} broken characters (U+FFFD): it was not written in UTF-8 by its sender, and it was not delivered")
    })
}

/// Hands `line` to Lumi's panel; with `reply`, the answer is written to that name when the panel gives it.
pub(crate) fn deliver(app: &AppHandle, line: &str, reply: Option<&str>) -> Result<(), String> {
    let refused = if line.trim().is_empty() || line.len() > LINE_MAX { Some(size_refusal(line.len())) } else { broken_refusal(line) };
    if let Some(refusal) = refused {
        // A caller waiting for an answer file is told why there is none (BUGS B-agent-channel-drops-a-long-line-without-an-answer).
        if let Some(name) = reply.filter(|name| valid_name(name)) {
            if let Err(e) = write_reply(name, &format!("{refusal}.")) {
                eprintln!("casement --lumi: the refusal could not be written: {e}");
            }
        }
        return Err(refusal);
    }
    if reply.is_some_and(|name| !valid_name(name)) {
        return Err("the reply name takes a-z, 0-9 and -, 40 at most".into());
    }
    let pending = app.state::<Pending>();
    let id = pending.next.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(name) = reply {
        // An answer of an earlier line with this name is not read as this one's.
        let _ = std::fs::remove_file(folder().join(format!("{name}.txt")));
        pending.replies.lock().map_err(|_| "the reply table is unavailable".to_owned())?.insert(id, name.to_owned());
    }
    app.emit_to("lumi", "agent-line", json!({ "id": id, "text": line })).map_err(|e| e.to_string())
}

/// The panel's answer to line `id`: written whole to the reply file, through a temporary file so a reader never sees half of it.
#[tauri::command]
pub(crate) fn agent_reply(webview: Webview, id: u64, text: String, pending: State<'_, Pending>) -> Result<(), String> {
    if webview.label() != "lumi" {
        return Err("Only Lumi answers an agent line.".into());
    }
    let mut replies = pending.replies.lock().map_err(|_| "the reply table is unavailable".to_owned())?;
    let Some(name) = replies.get(&id).cloned() else { return Ok(()) };
    write_reply(&name, &text)?;
    replies.remove(&id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_name_is_a_plain_word_of_1_to_40() {
        assert!(valid_name("a"));
        assert!(valid_name("selfcheck-01"));
        assert!(valid_name(&"a".repeat(40)));
        assert!(!valid_name(&"a".repeat(41)));
        assert!(!valid_name(""));
        assert!(!valid_name("-a"));
        assert!(!valid_name("A"));
        assert!(!valid_name("a.txt"));
        assert!(!valid_name(r"..\a"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name("c:a"));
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
    fn the_arguments_carry_a_line_with_or_without_a_reply_name() {
        assert_eq!(asked(["casement", "--lumi", "/hand state"]), Some(("/hand state".to_owned(), None)));
        assert_eq!(asked(["--lumi=/tab url", "--lumi-reply", "r1"]), Some(("/tab url".to_owned(), Some("r1".to_owned()))));
        assert_eq!(asked(["--lumi-reply", "r1"]), None);
        assert_eq!(asked(["--lumi"]), None);
        assert_eq!(asked(["--open", "jobs"]), None);
    }
}
