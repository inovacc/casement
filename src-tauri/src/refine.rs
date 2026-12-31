//! `/refine <text>`, `/refine file <path>` and `casement refine <file or text>`: the owner refines a design idea in a chat of a
//! named ChatGPT project, in the application's own ChatGPT tab (operator's request, 2026-12-10).
//!
//! The smallest form: open the project, send the saved prompt plus the seed as ONE first message (the page has no separate
//! system turn), wait for the answer and keep it under `consults\<tag>\answer.md` in the data root (`paths.rs`). The chat stays
//! in the ChatGPT tab for the owner to continue in; the tab is not closed. `/refine say <tag> <text>` goes on in it from here: each later
//! message is a row of `refine_turn` and its answer is kept as `answer-NN.md`. `/refine deliver [<tag>]` is the way back for the final
//! file: it makes ChatGPT deliver it in the run's chat and keeps it under `consults\<tag>\file\` (`page_download.rs` captures the
//! page's own blob download; observed 2026-12-10).
//!
//! The saved prompt is the constant [`PROMPT`] for this slice; letting the owner set it in a row is a later slice.
//!
//! Every step in the page was first done by hand in the live ChatGPT tab through `/tab run @chatgpt` on 2026-12-10: the
//! sidebar's `a[href*="/g/g-p-"]` links, `/g/<id>/project` and its `ChatGPT - <name>` title, the message box
//! `form .ProseMirror[contenteditable="true"]`, `execCommand('insertText')` over a Range, the `Send` button of the form, the chat
//! path `/g/g-p-…/c/<id>` after it and `[data-response-body]` for the answer. What a page supplies (a title, a path) is untrusted:
//! bounded, control characters removed, never markup.
//!
//! One run is one row of `refine_run` (migration 10 of `app_state.rs`): `started`, then `sent`, then `answered`, or `failed`.
//! The run's `tag` is a ULID (`ulid`, already a dependency; no workspace crate makes a UUID v7).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use broker::Broker;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, Webview};

use crate::chatgpt_consult::{answer, answers, free_slot, root, take_slot, wait_editor, READY};
use crate::site_map::run::eval;

/// The saved prompt: sent before the seed in the one first message.
pub(crate) const PROMPT: &str = "Eres un grupo de expertos en el tema de la semilla que sigue. Todo lo que se escriba en esta conversación tiene un solo fin: producir al final UN archivo descargable (Markdown) con el diseño refinado. No escribas el archivo hasta que yo diga «ok, generar archivo». Mientras tanto: critica, pregunta lo que falte, propone, y desglosa por entregables, olas y criterios de aceptación.\n\n# Semilla\n\n";
/// The project used when none is named.
const DEFAULT_PROJECT: &str = "Casement";
/// The fewest and the most characters of a seed, after trimming.
const SEED_MAX: usize = 60_000;
/// The most bytes of a seed file.
const FILE_MAX: u64 = 200_000;
/// The most characters put in the message box at once.
const PIECE_MAX: usize = 3_000;
/// The most projects whose page is visited to find one by its title.
const PROJECTS_MAX: usize = 12;
/// The most characters of a project name.
const NAME_MAX: usize = 60;
/// The first word of the command line.
const CLI_WORD: &str = "refine";
/// What the page's title starts with on a project's page.
const TITLE_PREFIX: &str = "ChatGPT - ";
/// Where a fresh ChatGPT tab opens when none is open.
const CHATGPT_URL: &str = "https://chatgpt.com/";
/// The audit name of the run's writes.
const WRITTEN: &str = "refine_run.written";

const USAGE: &str =
    "Use /refine <text>, /refine file <path>, /refine story <KEY>, /refine status [<tag>], /refine say <tag> <text or file path> (one more message in that run's chat) or /refine deliver [<tag>] [again]; put project=<name> first to choose the ChatGPT project (default Casement), and attach=<file or folder> (a whole path with no spaces; it may be repeated) to send files with the message.";
/// The text sent to a run's chat to make ChatGPT deliver the file (the saved prompt's own trigger).
const DELIVER_TEXT: &str = "ok, generar archivo";
/// The most characters of a run's tag given to `deliver`.
const TAG_MAX: usize = 40;
/// The longest a started download may take to finish.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(60);
const CLI_USAGE: &str = "Use casement refine [--project <name>] <file or text>.";
const BUSY: &str = "A refine is running already, or the ChatGPT slots are all taken; try again when one ends. Nothing was sent.";
const GRANTS: &str = "Turn on `/preference chatgpt.page-read on` and `/preference chatgpt.page-actions on` first; nothing was sent.";
const NO_DATABASE: &str = "The database is not available; nothing was sent.";
const BUSY_CHAT: &str = "ChatGPT is still writing in the run's chat; nothing was sent.";
const SEND_UNCONFIRMED: &str =
    "ChatGPT did not confirm the send: the message box did not empty or the page did not move to a project chat. Check the ChatGPT tab.";

/// The one refine at a time; a run also holds a consult slot.
static REFINING: AtomicBool = AtomicBool::new(false);

/// The hold on the one refine and its consult slot, given back when the run ends however it ends.
struct Held;

impl Held {
    fn take() -> Option<Self> {
        if REFINING.swap(true, Ordering::SeqCst) {
            return None;
        }
        if !take_slot() {
            REFINING.store(false, Ordering::SeqCst);
            return None;
        }
        Some(Held)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        free_slot();
        REFINING.store(false, Ordering::SeqCst);
    }
}

// ---- arguments -------------------------------------------------------------------------------------------------------------

/// Where the seed comes from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Seed {
    Text(String),
    File(PathBuf),
}

/// What `/refine` was asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
    /// `status [<tag>]`: the run tagged, or the latest.
    Status { tag: Option<String> },
    /// `deliver [<tag>] [again]`: the file of a run's chat; no tag is the latest run; `again` asks for the file once more.
    Deliver { tag: Option<String>, again: bool },
    /// `say <tag> <text>` or `say <tag> file <path>`: one more message in a run's chat.
    Say { tag: String, seed: Seed, attach: Vec<PathBuf> },
    Run {
        project: String,
        seed: Seed,
        /// The `attach=<file or folder>` words before the seed, as typed: what the message carries as attached files.
        attach: Vec<PathBuf>,
    },
    /// `story <KEY>`: the Jira story gathered with the knowledge base and sent as one run (`refine_story.rs`).
    Story { project: String, key: String },
}

/// A page-supplied or typed name: control characters removed, trimmed, at most [`NAME_MAX`] characters.
pub(crate) fn clean_name(raw: &str) -> String {
    let kept: String = raw.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(NAME_MAX).collect::<String>().trim().to_owned()
}

/// A page-supplied text: control characters removed, at most `max` characters.
fn clean_text(raw: &str, max: usize) -> String {
    raw.chars().filter(|c| !c.is_control()).take(max).collect()
}

fn split_word(text: &str) -> (&str, &str) {
    match text.find(char::is_whitespace) {
        Some(i) => (&text[..i], &text[i..]),
        None => (text, ""),
    }
}

/// `text` trimmed, when it holds 1 to [`SEED_MAX`] characters.
pub(crate) fn check_seed(text: &str) -> Result<String, String> {
    let seed = text.trim();
    let n = seed.chars().count();
    if n == 0 {
        return Err("The seed is empty; nothing was sent.".into());
    }
    if n > SEED_MAX {
        return Err(format!("The seed holds {n} characters; the most is {SEED_MAX}; nothing was sent."));
    }
    // A text that already lost characters is not sent as if its author had written it
    // (BUGS B-text-reaches-a-page-with-its-accents-replaced). Nothing is altered here: `check` only reports.
    let report = intake::check(seed, SEED_LANGUAGE);
    if report.replacement_chars > 0 {
        return Err(format!(
            "The seed holds {} broken characters (U+FFFD): it reached Casement in another encoding; nothing was sent.",
            report.replacement_chars
        ));
    }
    if report.suspicious {
        return Err(
            "The seed looks damaged (letters replaced by ? or by pairs such as Ã©); nothing was sent. Give it as a file: /refine file <path>."
                .into(),
        );
    }
    Ok(seed.to_owned())
}

/// The language a seed is expected in when its bytes are not UTF-8 and a code page has to be chosen: the owner's.
pub(crate) const SEED_LANGUAGE: intake::Language = intake::Language::Spanish;

/// The seed a file holds, at most [`FILE_MAX`] bytes: UTF-8 or UTF-16, else the legacy code page that reads as the expected
/// language, with certain mojibake repaired (`intake`). A refusal never quotes the file.
pub(crate) fn read_seed(path: &Path) -> Result<String, String> {
    let unreadable = |e: std::io::Error| format!("The file could not be read ({e}); nothing was sent.");
    let meta = std::fs::metadata(path).map_err(unreadable)?;
    if !meta.is_file() {
        return Err("That is a folder, not a file; nothing was sent.".to_owned());
    }
    if meta.len() > FILE_MAX {
        return Err(format!("The file holds {} bytes; the most is {FILE_MAX}; nothing was sent.", meta.len()));
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    check_seed(&intake::from_bytes(&bytes, SEED_LANGUAGE).text)
}

/// A run's tag as typed: letters and digits, one to [`TAG_MAX`] characters.
fn is_tag(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= TAG_MAX && text.chars().all(|c| c.is_ascii_alphanumeric())
}

/// The word that asks for the file once more after it was asked for.
fn is_again(word: &str) -> bool {
    word.eq_ignore_ascii_case("again") || word.eq_ignore_ascii_case("otra")
}

/// A text or `file <path>`, as typed.
fn seed_words(rest: &str) -> Result<Seed, String> {
    let (word, tail) = split_word(rest);
    if word.eq_ignore_ascii_case("file") {
        let path = tail.trim().trim_matches('"').trim();
        if path.is_empty() {
            return Err("Use /refine file <path>; nothing was sent.".into());
        }
        return Ok(Seed::File(PathBuf::from(path)));
    }
    Ok(Seed::Text(check_seed(rest)?))
}

/// `/refine`'s words: `[project=<name>] <text>`, `[project=<name>] file <path>` or `status`.
pub(crate) fn parse_args(args: &str) -> Result<Parsed, String> {
    let mut rest = args.trim();
    let mut project = DEFAULT_PROJECT.to_owned();
    let mut attach = Vec::new();
    // `project=<name>` and `attach=<path>` words come first, in any order; `attach=` may be repeated.
    loop {
        let (first, after) = split_word(rest);
        if let Some(name) = first.get(..8).filter(|p| p.eq_ignore_ascii_case("project=")).map(|_| &first[8..]) {
            project = clean_name(name);
            if project.is_empty() {
                return Err(format!("The project name is empty. {USAGE}"));
            }
        } else if let Some(path) = first.get(..7).filter(|p| p.eq_ignore_ascii_case("attach=")).map(|_| &first[7..]) {
            if path.is_empty() {
                return Err(format!("attach= needs a path. {USAGE}"));
            }
            attach.push(PathBuf::from(path));
        } else {
            break;
        }
        rest = after.trim_start();
    }
    if rest.is_empty() {
        return Err(USAGE.into());
    }
    if let Some(story) = crate::refine_story::parse(rest) {
        return story.map(|key| Parsed::Story { project, key });
    }
    let (word, tail) = split_word(rest);
    if word.eq_ignore_ascii_case("status") {
        let named = tail.trim();
        if named.is_empty() {
            return Ok(Parsed::Status { tag: None });
        }
        // `status <tag>`; any other words after it are a seed that starts with the word "status".
        if is_tag(named) {
            return Ok(Parsed::Status { tag: Some(named.to_owned()) });
        }
    }
    if ["deliver", "entregar", "archivo"].iter().any(|w| word.eq_ignore_ascii_case(w)) {
        let bad_tag = || Err(format!("A run's tag is letters and digits, at most {TAG_MAX}; `again` may follow it. {USAGE}"));
        let words: Vec<&str> = tail.split_whitespace().collect();
        let (tag, again) = match words.as_slice() {
            [] => (None, false),
            [one] if is_again(one) => (None, true),
            [one] => (Some(*one), false),
            [tag, again] if is_again(again) => (Some(*tag), true),
            _ => return bad_tag(),
        };
        return match tag {
            None => Ok(Parsed::Deliver { tag: None, again }),
            Some(t) if is_tag(t) => Ok(Parsed::Deliver { tag: Some(t.to_owned()), again }),
            Some(_) => bad_tag(),
        };
    }
    if word.eq_ignore_ascii_case("say") {
        let (tag, said) = split_word(tail.trim_start());
        // A mistyped tag is refused: its text would go to a new chat as a seed.
        if !(is_tag(tag) && tag.len() == ulid::ULID_LEN) {
            return Err(format!("`say` takes the run's tag first, the {} letters and digits /refine gave when it started; a seed that begins with \"say\" goes in a file. Nothing was sent. {USAGE}", ulid::ULID_LEN));
        }
        return Ok(Parsed::Say { tag: tag.to_ascii_uppercase(), seed: seed_words(said.trim())?, attach });
    }
    Ok(Parsed::Run { project, seed: seed_words(rest)?, attach })
}

/// What `casement refine ...` carries.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Cli {
    pub(crate) project: Option<String>,
    pub(crate) arg: String,
    pub(crate) reply: Option<String>,
}

/// The command line after the program's name: `refine [--project <name>] [--lumi-reply <name>] <file or text>`. None when it
/// is not a refine; an error when the argument is missing.
pub(crate) fn parse_cli<I, S>(args: I) -> Option<Result<Cli, String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut args = args.into_iter().map(|a| a.as_ref().to_owned());
    if args.next().as_deref() != Some(CLI_WORD) {
        return None;
    }
    let (mut project, mut reply, mut words) = (None, None, Vec::new());
    while let Some(a) = args.next() {
        if a == "--project" || a == "--lumi-reply" {
            let Some(value) = args.next().filter(|v| !v.trim().is_empty()) else { return Some(Err(CLI_USAGE.into())) };
            if a == "--project" {
                project = Some(value);
            } else {
                reply = Some(value);
            }
        } else if let Some(v) = a.strip_prefix("--project=") {
            if v.trim().is_empty() {
                return Some(Err(CLI_USAGE.into()));
            }
            project = Some(v.to_owned());
        } else if let Some(v) = a.strip_prefix("--lumi-reply=") {
            if v.trim().is_empty() {
                return Some(Err(CLI_USAGE.into()));
            }
            reply = Some(v.to_owned());
        } else if a == "-h" || a.starts_with("--") {
            // `--help`, `-h` or a flag it does not know answer the usage and send nothing: a flag is never a seed
            // (B-refine-takes-an-unknown-flag-as-its-seed, run `01M9TXX8FZACNHG2RWHHZFYMZ1` sent "--help" to ChatGPT).
            return Some(Err(CLI_USAGE.into()));
        } else {
            words.push(a);
        }
    }
    let arg = words.join(" ");
    if arg.trim().is_empty() {
        return Some(Err(CLI_USAGE.into()));
    }
    Some(Ok(Cli { project, arg, reply }))
}

/// The argument of the command line as a seed: a file when it names an existing one (relative to `cwd`), else the text itself.
pub(crate) fn seed_of(arg: &str, cwd: &Path) -> Seed {
    let named = arg.trim();
    if !named.is_empty() && named.len() <= 1024 && !named.contains('\n') && cwd.join(named).is_file() {
        return Seed::File(cwd.join(named));
    }
    Seed::Text(arg.to_owned())
}

// ---- the message -----------------------------------------------------------------------------------------------------------

/// The one first message: the saved prompt, then the seed.
pub(crate) fn message(seed: &str) -> String {
    format!("{PROMPT}{seed}")
}

/// `text` cut into pieces of at most `max` characters, each cut at a paragraph break when the window holds one, else at a line
/// break, else at the character `max`; never inside a character. The pieces joined are `text`.
pub(crate) fn split_pieces(text: &str, max: usize) -> Vec<&str> {
    let max = max.max(1);
    let mut pieces = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some((limit, _)) = rest.char_indices().nth(max) else {
            pieces.push(rest);
            break;
        };
        let window = &rest[..limit];
        let cut = window.rfind("\n\n").map(|i| i + 2).or_else(|| window.rfind('\n').map(|i| i + 1)).filter(|&c| c > 0).unwrap_or(limit);
        let (piece, tail) = rest.split_at(cut);
        pieces.push(piece);
        rest = tail;
    }
    pieces
}

/// Whether JavaScript's `\s` matches `c` (the ECMAScript white space and line terminators).
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(c, '\u{9}'..='\u{D}' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

/// What the page's `innerText.replace(/\s/g,'').length` reads for `text`: the UTF-16 units of the characters `\s` does not match.
pub(crate) fn nonspace_len(text: &str) -> usize {
    text.chars().filter(|c| !is_js_space(*c)).try_fold(0usize, |n, c| n.checked_add(c.len_utf16())).unwrap_or(usize::MAX)
}

/// Whether the box holds exactly what the message holds, spaces not counted.
pub(crate) fn fill_ok(expected: usize, got: usize) -> bool {
    expected == got
}

/// FNV-1a, 32 bits, over the UTF-16 units of `text`'s characters that `\s` does not match: what the page computes with
/// `Math.imul(h, 0x01000193) >>> 0`. The multiplication wraps by the algorithm's definition (it is a hash, not a count).
pub(crate) fn fnv_nonspace(text: &str) -> u32 {
    fnv_nonspace_from(text, 0x811c_9dc5)
}

/// The same hash started from `basis`. A second basis gives a second, independent 32 bits for the mark.
pub(crate) fn fnv_nonspace_from(text: &str, basis: u32) -> u32 {
    let mut h: u32 = basis;
    for c in text.chars().filter(|c| !is_js_space(*c)) {
        let mut buf = [0u16; 2];
        for unit in c.encode_utf16(&mut buf).iter() {
            h ^= u32::from(*unit);
            h = h.wrapping_mul(0x0100_0193);
        }
    }
    h
}

/// The second basis of the mark.
const SECOND_BASIS: u32 = 0x9e37_79b9;

/// The mark of a text: its non-space count and two hashes of it, `"<count>:<hash>:<second hash>"`, as the page reads them
/// from the message box. A text of another content has to agree in length and in 64 bits to carry the same mark.
pub(crate) fn mark_of(message: &str) -> String {
    format!("{}:{}:{}", nonspace_len(message), fnv_nonspace(message), fnv_nonspace_from(message, SECOND_BASIS))
}

/// Whether a box's mark is that of a text an earlier run of this project sent (and ChatGPT put back as the page's draft).
pub(crate) fn own_leftover(mark: &str, marks: &[String]) -> bool {
    // Three parts, none of them 0: an empty box, and a hash the page did not give (read as 0), match nothing.
    let parts: Vec<&str> = mark.split(':').collect();
    parts.len() == 3 && parts.iter().all(|p| *p != "0") && marks.iter().any(|m| m == mark)
}

// ---- what a page says ------------------------------------------------------------------------------------------------------

/// A project's id from a sidebar link: `g-p-` and letters, digits and `-`, at most 160 characters.
fn valid_id(id: &str) -> bool {
    id.len() <= 160 && id.starts_with("g-p-") && id.len() > 4 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The part of an id that names the project: `g-p-` and the hex before any slug.
fn project_key(id: &str) -> Option<String> {
    let hex = id.strip_prefix("g-p-")?.split('-').next().filter(|h| !h.is_empty())?;
    Some(format!("g-p-{hex}"))
}

/// The name as the slug ChatGPT puts after a project's id: lower case, letters and digits, `-` between.
pub(crate) fn slug(name: &str) -> String {
    let mapped: String =
        name.chars().map(|c| if c.is_alphanumeric() { c.to_lowercase().collect::<String>() } else { "-".into() }).collect();
    mapped.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

/// The distinct projects of the sidebar's links (by their whole `g-p-<hex>` key), up to 200; those whose slug ends with
/// `-<slug of name>` first. Only [`to_visit`] of them are visited.
pub(crate) fn project_ids(raw: &[String], name: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for id in raw.iter().filter(|id| valid_id(id)) {
        let Some(key) = project_key(id) else { continue };
        if !seen.contains(&key) {
            seen.push(key);
            ids.push(id.clone());
        }
    }
    let want = slug(name);
    if !want.is_empty() {
        let suffix = format!("-{want}");
        ids.sort_by_key(|id| !id.ends_with(&suffix));
    }
    ids.truncate(200);
    ids
}

/// The projects visited: the first [`PROJECTS_MAX`].
pub(crate) fn to_visit(ids: &[String]) -> &[String] {
    &ids[..ids.len().min(PROJECTS_MAX)]
}

/// How many of the projects are named `name` by their slug (`...-<slug of name>`).
pub(crate) fn same_name_count(ids: &[String], name: &str) -> usize {
    let want = slug(name);
    if want.is_empty() {
        return 0;
    }
    let suffix = format!("-{want}");
    ids.iter().filter(|id| id.ends_with(&suffix)).count()
}

/// Whether a page title is `ChatGPT - <name>`, the name compared without regard to case.
pub(crate) fn title_matches(title: &str, name: &str) -> bool {
    title.strip_prefix(TITLE_PREFIX).is_some_and(|rest| rest.trim().to_lowercase() == name.trim().to_lowercase())
}

/// Whether `path` is the new-chat page of the project `id` names.
pub(crate) fn path_is_project(path: &str, id: &str) -> bool {
    let Some(key) = project_key(id) else { return false };
    let Some(after) = path.strip_prefix(&format!("/g/{key}")) else { return false };
    (after.starts_with('/') || after.starts_with('-')) && path.ends_with("/project")
}

/// The path of a project's chat, `/g/g-p-…/c/<id>`, when `path` is one; bounded and plain.
pub(crate) fn chat_path(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let [empty, g, id, c, chat] = parts.as_slice() else { return None };
    let plain = !chat.is_empty() && chat.len() <= 100 && chat.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (empty.is_empty() && *g == "g" && valid_id(id) && *c == "c" && plain).then(|| path.to_owned())
}

// ---- sentences -------------------------------------------------------------------------------------------------------------

fn started_sentence(tag: &str, project: &str) -> String {
    format!("Refine {tag} started for project {project}: the message goes to a new chat in the ChatGPT tab and the answer is kept when it arrives.")
}

fn done_sentence(tag: &str, project: &str, sent_chars: usize, answer_chars: usize) -> String {
    format!("Refine {tag}: sent to project {project} ({sent_chars} characters), answered ({answer_chars} characters), kept in {tag}. Continue in the ChatGPT tab; when the design is ready, /refine deliver {tag} sends \"ok, generar archivo\" there and brings the file in.")
}

fn deliver_started_sentence(tag: &str) -> String {
    format!("Refine {tag}: ChatGPT is being asked for the file in the run's chat; it is kept when it arrives.")
}

fn no_run_sentence(tag: Option<&str>) -> String {
    match tag {
        Some(tag) => format!("No refine run is tagged {tag}; nothing was sent."),
        None => "No refine has run yet; nothing was sent.".to_owned(),
    }
}

fn no_chat_sentence(tag: &str) -> String {
    format!("Refine {tag} has no chat (it never reached the send); nothing was sent.")
}

fn off_chat_sentence() -> &'static str {
    "ChatGPT's tab did not reach the run's chat within a minute; nothing was sent."
}

fn empty_chat_sentence() -> &'static str {
    "The run's chat shows no answer; nothing was sent."
}

fn no_file_sentence(chars: usize) -> String {
    format!("ChatGPT answered ({chars} characters) but delivered no file; nothing was downloaded.")
}

fn nothing_captured_sentence() -> String {
    format!("The page was asked for the file and no file was captured in {} seconds; nothing was kept.", DOWNLOAD_WAIT.as_secs())
}

fn download_changed_sentence() -> &'static str {
    "The page's download button changed before it was pressed; nothing was downloaded."
}

fn stale_hook_sentence() -> &'static str {
    "This ChatGPT tab still carries an earlier capture script; reload the tab (or restart Casement) and run /refine deliver again; nothing was sent."
}

fn already_asked_sentence(tag: &str, at: &str) -> String {
    format!(
        "Refine {tag}: the file was already asked for in this run's chat at {at} and the last answer offers none; nothing was sent. `/refine deliver {tag} again` asks once more."
    )
}

/// The ask could not be recorded, so nothing was sent; `left` says whether the typed phrase is still in the box.
fn not_recorded_sentence(left: bool) -> String {
    let box_state = if left { "the phrase typed is still in the chat's box" } else { "the chat's box was emptied" };
    format!("The request for the file could not be recorded in the database, so nothing was sent; {box_state}.")
}

fn other_chat_sentence() -> &'static str {
    "The message was sent but the ChatGPT tab is on another chat; nothing was downloaded or kept."
}

fn left_chat_sentence() -> &'static str {
    "The ChatGPT tab left the run's chat; nothing was sent or downloaded from it."
}

/// Whether a chat's last answer offers a file: exactly one `Download file` button and a file name.
fn offers_file(downloads: u64, name: &str) -> bool {
    downloads == 1 && !name.trim().is_empty()
}

fn skipped_sentence(tag: &str, name: &str, mime: &str, bytes: u64, why: &str) -> String {
    format!("Refine {tag}: ChatGPT delivered {name} ({mime}, {bytes} bytes); it was not brought back ({why}); nothing was kept.")
}

fn size_mismatch_sentence(tag: &str, got: u64, expected: u64) -> String {
    format!("Refine {tag}: the captured text holds {got} bytes where the file is {expected} bytes; nothing was kept.")
}

/// What is added to the file sentence when the text reads as damaged; the text itself is kept as it came.
fn damage_note(replacement_chars: usize, suspicious: bool) -> String {
    if replacement_chars > 0 {
        format!(" The text holds {replacement_chars} broken characters (U+FFFD); it was kept as it came.")
    } else if suspicious {
        " The text looks damaged (letters replaced by ? or by pairs such as Ã©); it was kept as it came.".to_owned()
    } else {
        String::new()
    }
}

fn file_sentence(tag: &str, name: &str, bytes: u64, path: &Path) -> String {
    format!("Refine {tag}: file {name} ({bytes} bytes) kept in {}.", path.display())
}

fn not_found_sentence(project: &str) -> String {
    format!("No project named {project} was found in ChatGPT's sidebar.")
}

fn box_held_sentence(chars: usize) -> String {
    format!("The project's message box already holds an unsent text of {chars} characters; nothing was sent.")
}

fn mismatch_sentence(got: usize, expected: usize) -> String {
    format!(
        "The message box holds {got} characters where {expected} were expected (spaces not counted); the text was left in the box and nothing was sent."
    )
}

const BOX_CHANGED: &str = "The message box changed while it was being filled; nothing was sent.";

/// Added to a failure's sentence when what the run had typed was taken out of the box again.
const TYPED_CLEARED: &str = " What this run had typed was taken out of the box.";

fn partial_sentence(chars: usize) -> String {
    format!("{chars} characters of the message were left in the project's message box; nothing was sent.")
}

fn ambiguous_sentence(n: usize, project: &str) -> String {
    format!("{n} projects in ChatGPT's sidebar are named {project}; nothing was sent.")
}

fn unchecked_sentence(project: &str, unchecked: usize) -> String {
    format!("The project {project} could not be checked: ChatGPT did not finish loading {unchecked} of its project pages.")
}

/// What a search that matched no project ends with: the note and the sentence. Unchecked pages are not "not found".
pub(crate) fn no_match(project: &str, unchecked: usize) -> (&'static str, String) {
    if unchecked > 0 {
        ("project-unchecked", unchecked_sentence(project, unchecked))
    } else {
        ("project-not-found", not_found_sentence(project))
    }
}

// ---- the run's row ---------------------------------------------------------------------------------------------------------

/// A row of `refine_run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) tag: String,
    pub(crate) project: String,
    pub(crate) seed_chars: i64,
    pub(crate) prompt_chars: i64,
    pub(crate) state: String,
    pub(crate) chat_path: String,
    pub(crate) answer_chars: i64,
    pub(crate) started_at: i64,
    pub(crate) ended_at: i64,
    pub(crate) note: String,
    /// The file `deliver` brought in: its path (empty when none) and its size.
    pub(crate) file_path: String,
    pub(crate) file_bytes: i64,
    /// When the phrase asking for the file was sent (empty when it was not).
    pub(crate) file_asked_at: String,
}

fn to_i64(n: usize) -> Result<i64, String> {
    i64::try_from(n).map_err(|_| "a count is too large to keep".to_owned())
}

/// Records that run `tag` started.
pub(crate) fn begin(conn: &Connection, tag: &str, project: &str, seed_chars: usize, prompt_chars: usize, at: i64) -> Result<(), String> {
    conn.execute(
        "INSERT INTO refine_run(tag, project, seed_chars, prompt_chars, state, started_at) VALUES (?1, ?2, ?3, ?4, 'started', ?5)",
        params![tag, project, to_i64(seed_chars)?, to_i64(prompt_chars)?, at],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn moved(changed: usize, tag: &str, from: &str) -> Result<(), String> {
    if changed == 1 {
        Ok(())
    } else {
        Err(format!("refine run {tag} is not in state {from}"))
    }
}

/// `started` to `sent`, with the chat's path and the mark of the text sent.
pub(crate) fn sent(conn: &Connection, tag: &str, chat_path: &str, mark: &str) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE refine_run SET state = 'sent', chat_path = ?2, sent_mark = ?3 WHERE tag = ?1 AND state = 'started'",
            params![tag, chat_path, mark],
        )
        .map_err(|e| e.to_string())?;
    moved(n, tag, "started")
}

/// The marks of what the runs and their later messages sent, newest first, at most 20, whatever their project: ChatGPT
/// keeps a sent text as the composer's draft across projects, so a text sent from one project is found in another's box
/// (B-refine-refuses-its-own-draft-from-another-project: run `01M9TXX8FZACNHG2RWHHZFYMZ1` of Casement, then the box of Unravel).
pub(crate) fn sent_marks(conn: &Connection) -> Result<Vec<String>, String> {
    let mut statement = conn
        .prepare("SELECT sent_mark FROM (SELECT sent_mark, started_at, id FROM refine_run WHERE sent_mark IS NOT NULL AND state IN ('sent', 'answered') UNION ALL SELECT sent_mark, started_at, id FROM refine_turn WHERE sent_mark IS NOT NULL) ORDER BY started_at DESC, id DESC LIMIT 20")
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// `sent` to `answered`, with the answer's length.
pub(crate) fn answered(conn: &Connection, tag: &str, answer_chars: usize, at: i64) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE refine_run SET state = 'answered', answer_chars = ?2, ended_at = ?3 WHERE tag = ?1 AND state = 'sent'",
            params![tag, to_i64(answer_chars)?, at],
        )
        .map_err(|e| e.to_string())?;
    moved(n, tag, "sent")
}

/// `started` or `sent` to `failed`, with a short fixed note.
pub(crate) fn failed(conn: &Connection, tag: &str, note: &str, at: i64) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE refine_run SET state = 'failed', note = ?2, ended_at = ?3 WHERE tag = ?1 AND state IN ('started', 'sent')",
            params![tag, note, at],
        )
        .map_err(|e| e.to_string())?;
    moved(n, tag, "started or sent")
}

/// A row of `refine_turn`: a message after the run's first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Turn {
    turn: i64,
    state: String,
    sent_chars: i64,
    answer_chars: i64,
    started_at: i64,
    note: String,
}

/// Records that one more message of run `tag` starts; answers its number, 2 for the first after the run's own.
fn begin_turn(conn: &Connection, tag: &str, sent_chars: usize, at: i64) -> Result<i64, String> {
    conn.query_row(
        "INSERT INTO refine_turn(tag, turn, state, sent_chars, started_at) SELECT ?1, COALESCE(MAX(turn), 1) + 1, 'started', ?2, ?3 FROM refine_turn WHERE tag = ?1 RETURNING turn",
        params![tag, to_i64(sent_chars)?, at],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

fn turn_sent(conn: &Connection, tag: &str, turn: i64, mark: &str) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE refine_turn SET state = 'sent', sent_mark = ?3 WHERE tag = ?1 AND turn = ?2 AND state = 'started'",
            params![tag, turn, mark],
        )
        .map_err(|e| e.to_string())?;
    moved(n, tag, "started")
}

fn turn_answered(conn: &Connection, tag: &str, turn: i64, answer_chars: usize, at: i64) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE refine_turn SET state = 'answered', answer_chars = ?3, ended_at = ?4 WHERE tag = ?1 AND turn = ?2 AND state = 'sent'",
            params![tag, turn, to_i64(answer_chars)?, at],
        )
        .map_err(|e| e.to_string())?;
    moved(n, tag, "sent")
}

fn turn_failed(conn: &Connection, tag: &str, turn: i64, note: &str, at: i64) -> Result<(), String> {
    let n = conn
        .execute(
            "UPDATE refine_turn SET state = 'failed', note = ?3, ended_at = ?4 WHERE tag = ?1 AND turn = ?2 AND state IN ('started', 'sent')",
            params![tag, turn, note, at],
        )
        .map_err(|e| e.to_string())?;
    moved(n, tag, "started or sent")
}

/// The newest later message of run `tag`.
fn last_turn(conn: &Connection, tag: &str) -> Result<Option<Turn>, String> {
    conn.query_row(
        "SELECT turn, state, sent_chars, answer_chars, started_at, note FROM refine_turn WHERE tag = ?1 ORDER BY turn DESC LIMIT 1",
        params![tag],
        |r| {
            Ok(Turn {
                turn: r.get(0)?,
                state: r.get(1)?,
                sent_chars: r.get(2)?,
                answer_chars: r.get(3)?,
                started_at: r.get(4)?,
                note: r.get(5)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

const ROW_SELECT: &str = "SELECT tag, project, seed_chars, prompt_chars, state, chat_path, answer_chars, started_at, ended_at, note, COALESCE(file_path, ''), COALESCE(file_bytes, 0), COALESCE(file_asked_at, '') FROM refine_run";

fn row_from(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        tag: r.get(0)?,
        project: r.get(1)?,
        seed_chars: r.get(2)?,
        prompt_chars: r.get(3)?,
        state: r.get(4)?,
        chat_path: r.get(5)?,
        answer_chars: r.get(6)?,
        started_at: r.get(7)?,
        ended_at: r.get(8)?,
        note: r.get(9)?,
        file_path: r.get(10)?,
        file_bytes: r.get(11)?,
        file_asked_at: r.get(12)?,
    })
}

/// The newest run.
pub(crate) fn last(conn: &Connection) -> Result<Option<Row>, String> {
    conn.query_row(&format!("{ROW_SELECT} ORDER BY id DESC LIMIT 1"), [], row_from).optional().map_err(|e| e.to_string())
}

/// The run tagged `tag`.
pub(crate) fn row_of(conn: &Connection, tag: &str) -> Result<Option<Row>, String> {
    conn.query_row(&format!("{ROW_SELECT} WHERE tag = ?1"), params![tag], row_from).optional().map_err(|e| e.to_string())
}

/// Records that the phrase asking for the file was sent in run `tag`'s chat, at `at`: the time as `status` shows it.
pub(crate) fn asked(conn: &Connection, tag: &str, at: i64) -> Result<(), String> {
    let n = conn.execute("UPDATE refine_run SET file_asked_at = ?2 WHERE tag = ?1", params![tag, when(at)]).map_err(|e| e.to_string())?;
    if n == 1 {
        Ok(())
    } else {
        Err(format!("refine run {tag} was not found"))
    }
}

/// When the file was asked for in run `tag`'s chat; empty when it was not.
pub(crate) fn file_asked(conn: &Connection, tag: &str) -> Result<String, String> {
    let at: Option<String> = conn
        .query_row("SELECT COALESCE(file_asked_at, '') FROM refine_run WHERE tag = ?1", params![tag], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(at.unwrap_or_default())
}

/// The run `deliver` is for: the one tagged `tag`, or the newest; its tag, project and chat path (empty when it never reached
/// the send).
pub(crate) fn run_for_delivery(conn: &Connection, tag: Option<&str>) -> Result<Option<(String, String, String)>, String> {
    let read = |r: &rusqlite::Row<'_>| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?));
    match tag {
        Some(tag) => conn.query_row("SELECT tag, project, chat_path FROM refine_run WHERE tag = ?1", params![tag], read),
        None => conn.query_row("SELECT tag, project, chat_path FROM refine_run ORDER BY id DESC LIMIT 1", [], read),
    }
    .optional()
    .map_err(|e| e.to_string())
}

/// Records the file `deliver` kept for run `tag`: its path and size in bytes.
pub(crate) fn delivered(conn: &Connection, tag: &str, path: &str, bytes: u64) -> Result<(), String> {
    let bytes = i64::try_from(bytes).map_err(|_| "a count is too large to keep".to_owned())?;
    let n = conn
        .execute("UPDATE refine_run SET file_path = ?2, file_bytes = ?3 WHERE tag = ?1", params![tag, path, bytes])
        .map_err(|e| e.to_string())?;
    if n == 1 {
        Ok(())
    } else {
        Err(format!("refine run {tag} was not found"))
    }
}

fn when(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(|| at.to_string(), |d| d.format("%Y-%m-%d %H:%M UTC").to_string())
}

/// What `/refine status` answers.
pub(crate) fn status_text(row: Option<&Row>) -> String {
    let Some(r) = row else { return "No refine has run yet; start one with /refine <text>.".into() };
    let mut parts = vec![
        format!("project {}", r.project),
        format!("prompt {} + seed {} characters", r.prompt_chars, r.seed_chars),
        format!("started {}", when(r.started_at)),
    ];
    if !r.chat_path.is_empty() {
        parts.push(format!("chat {}", r.chat_path));
    }
    if r.state == "answered" {
        parts.push(format!("answer {} characters, kept in {}", r.answer_chars, r.tag));
    }
    if !r.file_asked_at.is_empty() {
        parts.push(format!("file asked {}", r.file_asked_at));
    }
    if !r.file_path.is_empty() {
        parts.push(format!("file {} ({} bytes)", r.file_path, r.file_bytes));
    }
    if r.ended_at > 0 {
        parts.push(format!("ended {}", when(r.ended_at)));
    }
    if !r.note.is_empty() {
        parts.push(format!("note {}", r.note));
    }
    format!("Refine {}: {}, {}.", r.tag, r.state, parts.join(", "))
}

/// The file of the answer to message `turn` of a run.
fn answer_file(turn: i64) -> String {
    if turn < 2 {
        "answer.md".into()
    } else {
        format!("answer-{turn:02}.md")
    }
}

/// What `/refine status` adds for the run's newest later message.
fn turn_text(t: &Turn, folder: &Path) -> String {
    let end = match t.state.as_str() {
        "answered" => format!("answered ({} characters), kept in {}", t.answer_chars, folder.join(answer_file(t.turn)).display()),
        "failed" => format!("failed, note {}", t.note),
        "sent" => "sent, its answer has not arrived".into(),
        _ => "not sent yet".into(),
    };
    format!(" Message {} ({} characters, {}): {end}.", t.turn, t.sent_chars, when(t.started_at))
}

/// Keeps the answer to message `turn` whole in `folder`, through a temporary file.
pub(crate) fn keep_answer(folder: &Path, turn: i64, answer: &str) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let part = folder.join("answer.part");
    std::fs::write(&part, answer).map_err(|e| e.to_string())?;
    std::fs::rename(&part, folder.join(answer_file(turn))).map_err(|e| e.to_string())
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

fn write_db<T>(app: &AppHandle, work: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    let broker = app.try_state::<Arc<Broker>>().ok_or("the database is not available")?;
    let stamp = crate::app_state::stamp_now();
    broker.shell_write(crate::app_state::DOMAIN, &format!("refine-{stamp}"), WRITTEN, |conn| Ok((work(conn)?, 1)))
}

// ---- the run ---------------------------------------------------------------------------------------------------------------

/// Why a run stopped: a short fixed note for its row and the sentence for the person.
struct Fail {
    note: &'static str,
    sentence: String,
}

fn fail(note: &'static str, sentence: impl Into<String>) -> Fail {
    Fail { note, sentence: sentence.into() }
}

/// A ChatGPT tab held for `job` while the run lasts: a free one, else a new one behind the selected tab that stays open (the chat
/// is continued in it). A tab another job is working in is never taken (BACKLOG B-136).
fn chatgpt_page(app: &AppHandle, job: &str) -> Result<(Webview, crate::tabs::Lease), Fail> {
    let url = tauri::Url::parse(CHATGPT_URL).map_err(|e| fail("no-tab", e.to_string()))?;
    let (page, lease, _) = crate::tabs::take_page(app, "chatgpt", job, Some(url))
        .map_err(|e| fail("no-tab", format!("The ChatGPT tab could not be opened ({e}); nothing was sent.")))?;
    wait_editor(&page).map_err(|e| fail("no-editor", format!("ChatGPT did not show its editor ({e}); nothing was sent.")))?;
    Ok((page, lease))
}

/// The project of the page that is open, then the sidebar's project ids, read up to ten times a second apart until there are
/// some. A project with no chat yet has no link in the sidebar (a project made in the page answered `project-not-found`,
/// 2026-12-11); the page open on it, `/g/g-p-<id>/project`, gives its id (proven in the live page the same day).
const IDS_JS: &str = r#"({ids:(()=>{const out=[];const here=/^\/g\/(g-p-[A-Za-z0-9-]+)/.exec(location.pathname);if(here)out.push(here[1]);for(const a of document.querySelectorAll('a[href*="/g/g-p-"]')){const m=/\/g\/(g-p-[A-Za-z0-9-]+)/.exec(a.getAttribute('href')||'');if(m)out.push(m[1]);if(out.length>=200)break}return out})()})"#;
/// The page's path, whether the message box is there and its title.
const POLL_JS: &str = r#"({p:location.pathname,e:!!document.querySelector('form .ProseMirror[contenteditable="true"]'),t:String(document.title||'').slice(0,300)})"#;
/// The characters the message box holds, spaces (`\s`) not counted, or -1 with no box; their FNV-1a hash `h`; and the page's path.
const BOX_JS: &str = r#"(()=>{const e=document.querySelector('form .ProseMirror[contenteditable="true"]');if(!e)return {n:-1,h:"0",g:"0",p:location.pathname};const t=e.innerText.replace(/\s/g,'');const fnv=(t,h)=>{for(let i=0;i<t.length;i++){h^=t.charCodeAt(i);h=Math.imul(h,0x01000193)>>>0}return h};return {n:t.length,h:String(fnv(t,0x811c9dc5)),g:String(fnv(t,0x9e3779b9)),p:location.pathname}})()"#;
/// Clears the box when it still holds the text with count `@N@` and hash `@H@` (replaced before it is sent): select all, delete.
const CLEAR_JS: &str = r#"(()=>{const e=document.querySelector('form .ProseMirror[contenteditable="true"]');if(!e)return {r:'changed'};const t=e.innerText.replace(/\s/g,'');const fnv=(t,h)=>{for(let i=0;i<t.length;i++){h^=t.charCodeAt(i);h=Math.imul(h,0x01000193)>>>0}return h};if(t.length!==@N@||fnv(t,0x811c9dc5)!==@H@||fnv(t,0x9e3779b9)!==@G@)return {r:'changed'};e.focus();const g=document.createRange();g.selectNodeContents(e);const s=window.getSelection();s.removeAllRanges();s.addRange(g);document.execCommand('delete');return {r:'cleared',n:e.innerText.replace(/\s/g,'').length}})()"#;
/// The sentence added when a run cleared the earlier run's leftover.
const CLEARED: &str = " The project's box held the text of an earlier refine already sent; it was cleared.";
/// Presses "Send" in the form when it is there and enabled.
const SEND_JS: &str = r#"({r:(()=>{const b=[...document.querySelectorAll('form button')].find(b=>b.getAttribute('aria-label')==='Send'&&!b.disabled);if(!b)return 'no send button';b.click();return 'sent'})()})"#;

/// What the last answer of the chat holds (observed 2026-12-10: a delivered file is two buttons in the last
/// `[data-response-body]`, `Open preview of <file name>` and `Download file`): how many answers, how many buttons whose
/// `aria-label` is exactly `Download file`, and the file name after `Open preview of ` (16 characters).
const CARD_JS: &str = r#"(()=>{const all=[...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()||e.querySelector('button'));const last=all[all.length-1];if(!last)return {bodies:0,downloads:0,name:''};const bs=[...last.querySelectorAll('button')];const dl=bs.filter(b=>b.getAttribute('aria-label')==='Download file').length;const pv=bs.map(b=>b.getAttribute('aria-label')||'').find(a=>a.startsWith('Open preview of '));return {bodies:all.length,downloads:dl,name:pv?pv.slice(16):''}})()"#;
/// Presses the last answer's `Download file` button when it is still the only one there (checked in the same expression).
const DOWNLOAD_JS: &str = r#"(()=>{const all=[...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()||e.querySelector('button'));const last=all[all.length-1];if(!last)return {r:'changed'};const dl=[...last.querySelectorAll('button')].filter(b=>b.getAttribute('aria-label')==='Download file');if(dl.length!==1)return {r:'changed'};dl[0].click();return {r:'clicked'}})()"#;

fn sidebar_ids(page: &Webview, name: &str) -> Vec<String> {
    for _ in 0..10 {
        let raw: Vec<String> = eval(page, IDS_JS)
            .ok()
            .and_then(|v| v["ids"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()))
            .unwrap_or_default();
        let ids = project_ids(&raw, name);
        if !ids.is_empty() {
            return ids;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Vec::new()
}

/// Goes to the new-chat page of project `id`; answers its title (`ChatGPT - <name>`) once the page, its box and a title the
/// page itself set after the move are there; None past [`READY`], when the page was not checked. The old title is blanked
/// before leaving, so a title left by the previous page is never read as this one's.
fn goto_project(page: &Webview, id: &str) -> Option<String> {
    let id_js = serde_json::to_string(id).ok()?;
    // The page leaves while the script runs, so its answer may never come: it is not read.
    let _ = eval(page, &format!("({{r:(()=>{{document.title='';location.assign('/g/'+{id_js}+'/project');return 'go'}})()}})"));
    std::thread::sleep(Duration::from_secs(2));
    let until = Instant::now() + READY;
    loop {
        if let Ok(v) = eval(page, POLL_JS) {
            let path = v["p"].as_str().unwrap_or_default();
            if v["e"] == Value::Bool(true) && path_is_project(path, id) {
                let title = clean_text(v["t"].as_str().unwrap_or_default(), 200);
                if title.starts_with(TITLE_PREFIX) {
                    return Some(title);
                }
            }
        }
        if Instant::now() > until {
            return None;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Opens the new-chat page of the project called `name`: each project of the sidebar's links, at most [`PROJECTS_MAX`], is
/// visited until a page's title is `ChatGPT - <name>`.
fn open_project(page: &Webview, name: &str) -> Result<(), Fail> {
    let ids = sidebar_ids(page, name);
    let same = same_name_count(&ids, name);
    if same > 1 {
        return Err(fail("project-ambiguous", ambiguous_sentence(same, name)));
    }
    // The sidebar's links carry no name (observed 2026-12-10: `/g/g-p-<hex>/c/<id>`), so the count above cannot see two
    // projects of one name. Every candidate is visited, and the page titles decide: exactly one may match.
    let (mut unchecked, mut matched, mut last) = (0usize, Vec::new(), None);
    for id in to_visit(&ids) {
        last = Some(id);
        match goto_project(page, id) {
            Some(title) if title_matches(&title, name) => matched.push(id),
            Some(_) => {}
            None => unchecked = unchecked.saturating_add(1),
        }
    }
    match matched.as_slice() {
        [] => {
            let (note, sentence) = no_match(name, unchecked);
            Err(fail(note, sentence))
        }
        [one] => {
            // The walk ended on another project's page: go back to the one that matched, and check it again.
            if last != Some(*one) && !goto_project(page, one).is_some_and(|title| title_matches(&title, name)) {
                let (note, sentence) = no_match(name, 1);
                return Err(fail(note, sentence));
            }
            Ok(())
        }
        many => Err(fail("project-ambiguous", ambiguous_sentence(many.len(), name))),
    }
}

/// What the message box holds now: the non-space count and the hash of those characters.
struct BoxRead {
    n: usize,
    h: u64,
    g: u64,
}

impl BoxRead {
    /// The box's mark, as [`mark_of`] writes a text's.
    fn mark(&self) -> String {
        format!("{}:{}:{}", self.n, self.h, self.g)
    }
}

fn read_box(page: &Webview) -> Result<BoxRead, Fail> {
    let v = eval(page, BOX_JS).map_err(|e| fail("box-read", format!("ChatGPT's page could not be read ({e}); nothing was sent.")))?;
    let n = usize::try_from(v["n"].as_i64().unwrap_or(-1))
        .map_err(|_| fail("box-read", "ChatGPT's page shows no message box; nothing was sent."))?;
    Ok(BoxRead { n, h: hash_of(&v["h"]), g: hash_of(&v["g"]) })
}

/// The page's 32-bit hash as it arrives: a whole number, or the same value as a float (the bridge gave `0` for
/// `as_u64` on 4022772959 on 2026-12-10, so a float is taken when it is whole and in range). Anything else is 0, which
/// matches no mark.
pub(crate) fn hash_of(value: &Value) -> u64 {
    if let Some(text) = value.as_str() {
        return text.parse::<u32>().map(u64::from).unwrap_or(0);
    }
    if let Some(whole) = value.as_u64() {
        return whole;
    }
    match value.as_f64() {
        Some(f) if f.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&f) => format!("{f:.0}").parse().unwrap_or(0),
        _ => 0,
    }
}

/// Clears the box when it still holds exactly the leftover `read` saw (count and hash re-read in the same expression).
fn clear_leftover(page: &Webview, read: &BoxRead) -> Result<(), Fail> {
    let held = fail("box-not-empty", box_held_sentence(read.n));
    let script = CLEAR_JS.replace("@N@", &read.n.to_string()).replace("@H@", &read.h.to_string()).replace("@G@", &read.g.to_string());
    let v = eval(page, &script).map_err(|_| fail("box-not-empty", box_held_sentence(read.n)))?;
    if v["r"] == "cleared" && v["n"].as_i64() == Some(0) {
        Ok(())
    } else {
        Err(held)
    }
}

/// Removes the phrase this command just typed and did not send; true when text is left in the box. Only a box that holds
/// exactly the phrase (its mark) is emptied, and the page re-checks that mark in the expression that clears: a text
/// someone put there meanwhile is left alone.
fn clear_typed(page: &Webview) -> bool {
    clear_own(page, DELIVER_TEXT) == BoxAfter::Left
}

/// What the box holds after [`clear_own`].
#[derive(Debug, PartialEq, Eq)]
enum BoxAfter {
    /// It was already empty.
    Empty,
    /// It held exactly the text, which was removed.
    Cleared,
    /// It holds something: another text, or the text could not be removed, or the box could not be read.
    Left,
}

/// Removes `text` from the box when the box holds exactly it (its mark, re-checked by the page in the expression that
/// clears). Shared by `deliver` (its phrase) and `run` (what it typed before failing:
/// B-refine-leaves-a-partial-insert-after-a-failed-run), so a run never leaves its own text behind and never touches a text
/// someone else put there.
fn clear_own(page: &Webview, text: &str) -> BoxAfter {
    match read_box(page) {
        Ok(read) if read.n == 0 => BoxAfter::Empty,
        Ok(read) if !text.is_empty() && read.mark() == mark_of(text) => {
            if clear_leftover(page, &read).is_ok() {
                BoxAfter::Cleared
            } else {
                BoxAfter::Left
            }
        }
        _ => BoxAfter::Left,
    }
}

/// The marks the runs left in the database, whatever their project ([`sent_marks`]); none when it cannot be read.
fn read_marks(app: &AppHandle) -> Vec<String> {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return Vec::new() };
    broker.shell_read(crate::app_state::DOMAIN, sent_marks).unwrap_or_default()
}

/// The sentence of a piece that failed: when earlier pieces are in the box (`put` non-space characters), it says so.
pub(crate) fn fill_failure_sentence(put: usize, own: &str) -> String {
    if put > 0 {
        partial_sentence(put)
    } else {
        own.to_owned()
    }
}

/// Appends one piece at the end of the box (never selecting what is there); answers the box's non-space count after it.
/// `put` is what this run has put so far, for the sentence of a failure.
fn put_piece(page: &Webview, piece: &str, put: usize) -> Result<usize, Fail> {
    let text_js = serde_json::to_string(piece).map_err(|e| fail("fill", e.to_string()))?;
    let script = format!("(()=>{{const ed=document.querySelector('form .ProseMirror[contenteditable=\"true\"]');if(!ed)return {{r:'no editor',n:-1}};ed.focus();const g=document.createRange();g.selectNodeContents(ed);g.collapse(false);const s=window.getSelection();s.removeAllRanges();s.addRange(g);const ok=document.execCommand('insertText',false,{text_js});return {{r:ok?'put':'refused',n:ed.innerText.replace(/\\s/g,'').length}}}})()");
    let v = eval(page, &script)
        .map_err(|e| fail("fill", fill_failure_sentence(put, &format!("ChatGPT's message box did not answer ({e}); nothing was sent."))))?;
    if v["r"] != "put" {
        let own = format!(
            "ChatGPT's message box did not take the text ({}); nothing was sent.",
            clean_text(v["r"].as_str().unwrap_or("no answer"), 40)
        );
        return Err(fail("fill", fill_failure_sentence(put, &own)));
    }
    // The piece went in and only its count is missing: it is in the box with the earlier ones.
    let own = "ChatGPT's message box could not be read; nothing was sent.";
    let with_this = put.saturating_add(nonspace_len(piece));
    usize::try_from(v["n"].as_i64().unwrap_or(-1)).map_err(|_| fail("fill", fill_failure_sentence(with_this, own)))
}

/// Presses "Send" at most once, waiting up to ten seconds for the button to be enabled. When the evaluation that may have
/// clicked fails or its answer is lost, it does not click again: the confirmation decides.
fn press_send(page: &Webview) -> Result<(), Fail> {
    std::thread::sleep(Duration::from_millis(800));
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match eval(page, SEND_JS) {
            Ok(v) if v["r"] == "sent" => return Ok(()),
            Ok(_) => {}
            Err(_) => return Ok(()),
        }
        if Instant::now() > until {
            return Err(fail("send", "ChatGPT's send button could not be pressed; the text was left in the box."));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Waits up to twenty seconds for the box to be empty and the page to be on a project chat; answers that chat's path.
fn confirm_sent(page: &Webview) -> Result<String, Fail> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(v) = eval(page, BOX_JS) {
            if v["n"].as_i64() == Some(0) {
                if let Some(path) = chat_path(v["p"].as_str().unwrap_or_default()) {
                    return Ok(path);
                }
            }
        }
        if Instant::now() > until {
            return Err(fail("send-unconfirmed", SEND_UNCONFIRMED));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Puts `message` in the box piece by piece, presses Send and waits for the confirmation; answers the chat's path. `typed`
/// is the length in bytes of the start of `message` that is known to be in the box, so a failure can take it out again.
fn fill_and_send(page: &Webview, message: &str, typed: &mut usize) -> Result<String, Fail> {
    // Every piece is appended at the end; before each one the box must hold exactly what this run has put (nothing before the
    // first), so a draft typed meanwhile is never overwritten and never sent along.
    let (mut put, mut in_box) = (0usize, 0usize);
    for piece in split_pieces(message, PIECE_MAX) {
        // A read that fails after a piece went in says that the piece is still in the box.
        let now = read_box(page).map_err(|f| if put > 0 { fail("fill", partial_sentence(put)) } else { f })?.n;
        if now != put {
            return Err(fail("box-changed", BOX_CHANGED));
        }
        in_box = put_piece(page, piece, put)?;
        put = put.saturating_add(nonspace_len(piece));
        *typed = typed.saturating_add(piece.len());
        std::thread::sleep(Duration::from_millis(300));
    }
    let expected = nonspace_len(message);
    if !fill_ok(expected, in_box) {
        return Err(fail("fill-mismatch", mismatch_sentence(in_box, expected)));
    }
    press_send(page)?;
    confirm_sent(page)
}

/// The most files one message carries.
const ATTACH_MAX: usize = 20;

/// How long the form is given to show a file's name after the file was handed to it.
const ATTACH_WAIT: Duration = Duration::from_secs(30);

/// The files the `attach=` words name, in order: a file is itself, a folder is its own files by name (not the folders in
/// it). Every path is absolute and every file readable; none, a folder with no file, or more than [`ATTACH_MAX`] is refused,
/// before anything is opened or sent.
pub(crate) fn attached(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for path in paths {
        if !path.is_absolute() {
            return Err(format!("attach= takes a whole path (C:\\...); {} is not one. Nothing was sent.", path.display()));
        }
        if path.is_dir() {
            let listed = std::fs::read_dir(path).map_err(|e| format!("{} cannot be read: {e}. Nothing was sent.", path.display()))?;
            let mut inside: Vec<PathBuf> = listed.filter_map(Result::ok).map(|entry| entry.path()).filter(|p| p.is_file()).collect();
            if inside.is_empty() {
                return Err(format!("{} holds no file. Nothing was sent.", path.display()));
            }
            inside.sort();
            files.extend(inside);
        } else {
            crate::page_file::size_of(path).map_err(|e| format!("{e} Nothing was sent."))?;
            files.push(path.clone());
        }
    }
    if files.len() > ATTACH_MAX {
        return Err(format!("{} files to attach; one message carries {ATTACH_MAX} at most. Nothing was sent.", files.len()));
    }
    Ok(files)
}

/// Hands each file to the form's file input and waits until the form shows its name, one after another (proven on the page
/// 2026-12-22: after `DOM.setFileInputFiles` the form's text gains the file's name). A failure says how many stay attached.
fn attach_files(page: &Webview, files: &[PathBuf]) -> Result<(), Fail> {
    for (done, path) in files.iter().enumerate() {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let stays = |why: String| {
            fail("attach", format!("{name} was not attached ({why}). No message was sent, but the form is not clean: {done} of {} files this run attached stay in it, and {name} may too. Take them out in the ChatGPT tab before another run, or they go with the next message.", files.len()))
        };
        crate::page_file::give(page, path).map_err(&stays)?;
        let shown = format!("(document.querySelector('form')?.innerText||'').includes({})", serde_json::Value::String(name.clone()));
        let start = std::time::Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if crate::site_map::run::eval(page, &shown).is_ok_and(|v| v.as_bool() == Some(true)) {
                break;
            }
            if start.elapsed() > ATTACH_WAIT {
                return Err(stays(format!("the form did not show it in {} s", ATTACH_WAIT.as_secs())));
            }
        }
    }
    Ok(())
}

/// Leaves the message box empty, or refuses: a draft is a person's and is never touched; only a text an earlier run sent (ChatGPT puts
/// it back as the composer's draft, in any project), recognised by its count and hashes, is cleared. Answers whether one was.
fn free_box(app: &AppHandle, page: &Webview) -> Result<bool, Fail> {
    let first = read_box(page)?;
    if first.n == 0 {
        return Ok(false);
    }
    let marks = read_marks(app);
    if !own_leftover(&first.mark(), &marks) {
        // Counts and checksums only: why a text was not taken as this command's own is read from the log.
        eprintln!("casement refine: the box holds {} and the sent marks are [{}]", first.mark(), marks.join(", "));
        return Err(fail("box-not-empty", box_held_sentence(first.n)));
    }
    clear_leftover(page, &first)?;
    Ok(true)
}

/// [`fill_and_send`]; what was typed and not sent is taken out again, and a text anyone else added is left
/// (B-refine-leaves-a-partial-insert-after-a-failed-run).
fn send_message(page: &Webview, message: &str) -> Result<String, Fail> {
    let mut typed = 0usize;
    fill_and_send(page, message, &mut typed).map_err(|mut f| {
        let own = message.get(..typed).unwrap_or_default();
        if !own.is_empty() && clear_own(page, own) == BoxAfter::Cleared {
            f.sentence.push_str(TYPED_CLEARED);
        }
        f
    })
}

fn run(app: &AppHandle, tag: &str, project: &str, message: &str, files: &[PathBuf]) -> Result<String, Fail> {
    let (page, _lease) = chatgpt_page(app, &format!("refine {tag}"))?;
    open_project(&page, project)?;
    // The page listed the account's projects and opened this one: the application is signed in
    // (BUGS `B-control-cannot-tell-whether-an-application-is-signed-in`).
    crate::app_state::note_signed_in(app, "chatgpt");
    let cleared = free_box(app, &page)?;
    let before = answers(&page).map_err(|e| fail("box-read", format!("ChatGPT's page could not be read ({e}); nothing was sent.")))?;
    attach_files(&page, files)?;
    let path = send_message(&page, message)?;
    let mark = mark_of(message);
    write_db(app, |conn| sent(conn, tag, &path, &mark)).map_err(|e| fail("row", format!("The run's row could not be updated ({e}).")))?;
    let text =
        answer(&page, before).map_err(|e| fail("no-answer", format!("No answer was kept ({e}); the chat is in the ChatGPT tab.")))?;
    let chars = text.chars().count();
    keep_answer(&root().join(tag), 1, &text)
        .map_err(|e| fail("keep", format!("The answer arrived but could not be kept ({e}); it is in the ChatGPT tab.")))?;
    write_db(app, |conn| answered(conn, tag, chars, now_secs()))
        .map_err(|e| fail("row", format!("The run's row could not be updated ({e}).")))?;
    let mut done = done_sentence(tag, project, message.chars().count(), chars);
    if cleared {
        done.push_str(CLEARED);
    }
    Ok(done)
}

// ---- deliver: the file of a run's chat ---------------------------------------------------------------------------------------

/// What the chat's last answer holds, as [`CARD_JS`] reads it.
struct Card {
    bodies: u64,
    downloads: u64,
    name: String,
}

impl Card {
    /// Whether the last answer offers a file ([`offers_file`]).
    fn offers(&self) -> bool {
        offers_file(self.downloads, &self.name)
    }
}

fn read_card(page: &Webview, after: &str) -> Result<Card, Fail> {
    let v = eval(page, CARD_JS).map_err(|e| fail("card-read", format!("ChatGPT's page could not be read ({e}){after}.")))?;
    let count = |key: &str| crate::page_download::number_of(&v[key]).unwrap_or(0);
    Ok(Card { bodies: count("bodies"), downloads: count("downloads"), name: clean_text(v["name"].as_str().unwrap_or_default(), 200) })
}

/// The tab's path now.
fn current_path(page: &Webview) -> Option<String> {
    eval(page, "({p:location.pathname})").ok().and_then(|v| v["p"].as_str().map(str::to_owned))
}

/// Fails unless the tab is on the run's chat now.
fn on_chat(page: &Webview, chat: &str) -> Result<(), Fail> {
    if current_path(page).as_deref() == Some(chat) {
        Ok(())
    } else {
        Err(fail("left-chat", left_chat_sentence()))
    }
}

/// Goes to the run's chat when the tab is not on it, and waits for the message box and the path (at most [`READY`]).
/// Observed 2026-12-10: `location.assign(<chat path>)` loads the chat and, after about 12 seconds, the box is there.
fn open_chat(page: &Webview, path: &str) -> Result<(), Fail> {
    let here = eval(page, "({p:location.pathname})").ok().and_then(|v| v["p"].as_str().map(str::to_owned));
    if here.as_deref() != Some(path) {
        let path_js = serde_json::to_string(path).map_err(|e| fail("goto", e.to_string()))?;
        // The page leaves while the script runs, so its answer may never come: it is not read.
        let _ = eval(page, &format!("({{r:(()=>{{location.assign({path_js});return 'go'}})()}})"));
        std::thread::sleep(Duration::from_secs(2));
    }
    let until = Instant::now() + READY;
    loop {
        if let Ok(v) = eval(page, POLL_JS) {
            if v["e"] == Value::Bool(true) && v["p"].as_str() == Some(path) {
                return Ok(());
            }
        }
        if Instant::now() > until {
            return Err(fail("not-on-chat", off_chat_sentence()));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The chat's card once it shows at least one answer, at most twenty seconds.
fn wait_card(page: &Webview) -> Result<Card, Fail> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let card = read_card(page, "; nothing was sent")?;
        if card.bodies > 0 {
            return Ok(card);
        }
        if Instant::now() > until {
            return Err(fail("empty-chat", empty_chat_sentence()));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Installs and arms the capture hook, presses the file's download button and waits for what the hook captured. The caller
/// disarms the hook afterwards.
fn capture(page: &Webview, chat: &str) -> Result<crate::page_download::Captured, Fail> {
    crate::page_download::install(page).map_err(|e| fail("hook", format!("{e}; nothing was downloaded.")))?;
    on_chat(page, chat)?;
    crate::page_download::arm(page).map_err(|e| fail("hook", format!("{e}; nothing was downloaded.")))?;
    let v = eval(page, DOWNLOAD_JS)
        .map_err(|e| fail("download", format!("The page could not be asked for the file ({e}); nothing was downloaded.")))?;
    if v["r"] != "clicked" {
        return Err(fail("download-changed", download_changed_sentence()));
    }
    crate::page_download::take(page, DOWNLOAD_WAIT).map_err(|e| fail("download", format!("{e}; nothing was kept.")))
}

/// Captures the file's download in the page with the capture hook armed, takes the text it captured and keeps it as
/// `<consults>\<tag>\file\<safe name>`.
fn keep_file(app: &AppHandle, page: &Webview, tag: &str, chat: &str) -> Result<String, Fail> {
    let captured = capture(page, chat);
    // Whatever the capture ended in, the hook stops watching: a download the person starts is never touched.
    if let Err(e) = crate::page_download::disarm(page) {
        eprintln!("refine: {e}");
    }
    match captured? {
        crate::page_download::Captured::Nothing => Err(fail("no-capture", nothing_captured_sentence())),
        crate::page_download::Captured::Skipped { name, mime, bytes, why } => {
            let shown = crate::page_download::safe_name(&name);
            Err(fail("file-skipped", skipped_sentence(tag, &shown, &mime, bytes, &why)))
        }
        crate::page_download::Captured::Text { name, bytes, text, .. } => {
            let len = u64::try_from(text.len()).unwrap_or(u64::MAX);
            if len != bytes {
                return Err(fail("size-mismatch", size_mismatch_sentence(tag, len, bytes)));
            }
            // Only reported: the text is kept as it came.
            let report = intake::check(&text, SEED_LANGUAGE);
            let safe = crate::page_download::safe_name(&name);
            let dir = root().join(tag).join("file");
            std::fs::create_dir_all(&dir).map_err(|e| fail("keep", format!("The file arrived but its folder could not be made ({e}).")))?;
            let file = dir.join(&safe);
            std::fs::write(&file, &text).map_err(|e| fail("keep", format!("The file arrived but could not be kept ({e}).")))?;
            let path = std::path::absolute(&file).unwrap_or(file);
            let shown = path.to_string_lossy().into_owned();
            write_db(app, |conn| delivered(conn, tag, &shown, bytes))
                .map_err(|e| fail("row", format!("The file was kept in {shown} but the run's row could not be updated ({e}).")))?;
            let mut done = file_sentence(tag, &safe, bytes, &path);
            done.push_str(&damage_note(report.replacement_chars, report.suspicious));
            Ok(done)
        }
    }
}

/// How many answers the chat shows, as `answers` counts them, and whether ChatGPT is still writing.
const SETTLED_JS: &str = r#"({n:[...document.querySelectorAll('[data-response-body]')].filter(e=>e.textContent.trim()).length,busy:[...document.querySelectorAll('button')].some(b=>b.getAttribute('aria-label')==='Stop')})"#;

/// How many answers the run's chat shows once two readings agree and nothing is being written, at most a minute: a chat that is
/// still loading shows them bit by bit, and an old answer that appears late would be taken as the new one.
fn settled(page: &Webview) -> Result<u64, Fail> {
    let until = Instant::now() + READY;
    let mut seen = 0;
    loop {
        let v =
            eval(page, SETTLED_JS).map_err(|e| fail("box-read", format!("ChatGPT's page could not be read ({e}); nothing was sent.")))?;
        let busy = v["busy"] != Value::Bool(false);
        let n = if busy { 0 } else { crate::page_download::number_of(&v["n"]).unwrap_or(0) };
        if n > 0 && n == seen {
            return Ok(n);
        }
        seen = n;
        if Instant::now() > until {
            return Err(if busy { fail("busy-chat", BUSY_CHAT) } else { fail("empty-chat", empty_chat_sentence()) });
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Sends message `turn` in run `tag`'s chat and keeps its answer.
fn say_more(app: &AppHandle, tag: &str, chat: &str, turn: i64, message: &str, files: &[PathBuf]) -> Result<String, Fail> {
    let row = |e: String| fail("row", format!("The message's row could not be updated ({e})."));
    let (page, _lease) = chatgpt_page(app, &format!("refine {tag}"))?;
    open_chat(&page, chat)?;
    let before = settled(&page)?;
    let cleared = free_box(app, &page)?;
    attach_files(&page, files)?;
    on_chat(&page, chat)?;
    let path = send_message(&page, message)?;
    let mark = mark_of(message);
    write_db(app, |conn| turn_sent(conn, tag, turn, &mark)).map_err(row)?;
    if path != chat {
        return Err(fail("other-chat", other_chat_sentence()));
    }
    let text =
        answer(&page, before).map_err(|e| fail("no-answer", format!("No answer was kept ({e}); the chat is in the ChatGPT tab.")))?;
    let (chars, folder) = (text.chars().count(), root().join(tag));
    keep_answer(&folder, turn, &text)
        .map_err(|e| fail("keep", format!("The answer arrived but could not be kept ({e}); it is in the ChatGPT tab.")))?;
    write_db(app, |conn| turn_answered(conn, tag, turn, chars, now_secs())).map_err(row)?;
    let kept = folder.join(answer_file(turn));
    Ok(format!(
        "Refine {tag}: message {turn} sent, answered ({chars} characters), kept in {}.{}",
        kept.display(),
        if cleared { CLEARED } else { "" }
    ))
}

/// Brings the file of run `tag`'s chat `chat`: when the last answer already holds exactly one file, it is downloaded; else
/// "ok, generar archivo" is sent once (the box must be empty) and the answer is waited for.
///
/// The phrase is sent at most once per run unless `again`: `asked_at` (empty when never) is the time it was last sent. An
/// earlier, unarmed capture script in the tab is refused before anything is sent or pressed.
fn deliver(app: &AppHandle, tag: &str, chat: &str, asked_at: &str, again: bool) -> Result<String, Fail> {
    let (page, _lease) = chatgpt_page(app, &format!("refine {tag}"))?;
    open_chat(&page, chat)?;
    if crate::page_download::stale(&page).map_err(|e| fail("hook", format!("{e}; nothing was sent.")))? {
        return Err(fail("stale-hook", stale_hook_sentence()));
    }
    let card = wait_card(&page)?;
    if !card.offers() {
        if !asked_at.is_empty() && !again {
            return Err(fail("already-asked", already_asked_sentence(tag, asked_at)));
        }
        on_chat(&page, chat)?;
        let held = read_box(&page)?;
        if held.n != 0 {
            return Err(fail("box-not-empty", box_held_sentence(held.n)));
        }
        let in_box = put_piece(&page, DELIVER_TEXT, 0)?;
        let expected = nonspace_len(DELIVER_TEXT);
        if !fill_ok(expected, in_box) {
            return Err(fail("fill-mismatch", mismatch_sentence(in_box, expected)));
        }
        // The ask is recorded BEFORE the send: when the record cannot be written nothing is sent, so no later command can
        // send the phrase a second time without knowing of the first. A send that then fails leaves the run marked as asked;
        // `again` asks once more.
        if let Err(e) = write_db(app, |conn| asked(conn, tag, now_secs())) {
            eprintln!("refine: {e}");
            let left = clear_typed(&page);
            return Err(fail("not-recorded", not_recorded_sentence(left)));
        }
        press_send(&page)?;
        let now_on = confirm_sent(&page)?;
        if now_on != chat {
            return Err(fail("other-chat", other_chat_sentence()));
        }
        let reply = answer(&page, card.bodies)
            .map_err(|e| fail("no-answer", format!("No answer was kept ({e}); the chat is in the ChatGPT tab.")))?;
        let after = read_card(&page, "")?;
        if !after.offers() {
            return Err(fail("no-file", no_file_sentence(reply.chars().count())));
        }
    }
    keep_file(app, &page, tag, chat)
}

/// Refuses unless the person let Casement read and act in the ChatGPT page.
fn granted(app: &AppHandle) -> Result<(), String> {
    let grants = app
        .try_state::<crate::theme::Store>()
        .and_then(|s| s.0.lock().ok().map(|p| (p.site_capability("chatgpt", "page_read"), p.site_capability("chatgpt", "page_actions"))));
    if grants == Some((true, true)) {
        Ok(())
    } else {
        Err(GRANTS.into())
    }
}

/// The text of a seed, read and checked.
fn seed_text(seed: Seed) -> Result<String, String> {
    match seed {
        Seed::Text(text) => check_seed(&text),
        Seed::File(path) => read_seed(&path),
    }
}

/// Starts one more message in run `tag`'s chat on a thread of its own. Answers the sentence for a message that started, or the refusal.
fn start_say(app: &AppHandle, tag: &str, seed: Seed, attach: &[PathBuf]) -> Result<String, String> {
    granted(app)?;
    let files = attached(attach)?;
    let message = seed_text(seed)?;
    crate::composer_screen(&message)?;
    let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| NO_DATABASE.to_owned())?;
    let found = broker
        .shell_read(crate::app_state::DOMAIN, |conn| run_for_delivery(conn, Some(tag)))
        .map_err(|_| "The refine runs could not be read; nothing was sent.".to_owned())?;
    let Some((_, project, stored)) = found else { return Err(no_run_sentence(Some(tag))) };
    let chat = chat_path(&stored).ok_or_else(|| no_chat_sentence(tag))?;
    let held = Held::take().ok_or_else(|| BUSY.to_owned())?;
    let turn = write_db(app, |conn| begin_turn(conn, tag, message.chars().count(), now_secs())).map_err(|_| NO_DATABASE.to_owned())?;
    let sentence =
        format!("Refine {tag}: message {turn} goes to its chat in project {project}; /refine status {tag} says when its answer is kept.");
    let (app, tag) = (app.clone(), tag.to_owned());
    std::thread::spawn(move || {
        let _held = held;
        let text = say_more(&app, &tag, &chat, turn, &message, &files).unwrap_or_else(|f| {
            if let Err(e) = write_db(&app, |conn| turn_failed(conn, &tag, turn, f.note, now_secs())) {
                eprintln!("refine: {e}");
            }
            f.sentence
        });
        say(&app, &text);
    });
    Ok(sentence)
}

/// Starts a delivery on a thread of its own: checks the grants, finds the run and takes the one slot.
fn start_deliver(app: &AppHandle, tag: Option<&str>, again: bool) -> Result<String, String> {
    granted(app)?;
    let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| NO_DATABASE.to_owned())?;
    let found = broker
        .shell_read(crate::app_state::DOMAIN, |conn| run_for_delivery(conn, tag))
        .map_err(|_| "The refine runs could not be read; nothing was sent.".to_owned())?;
    let Some((run_tag, _project, stored)) = found else { return Err(no_run_sentence(tag)) };
    let chat = chat_path(&stored).ok_or_else(|| no_chat_sentence(&run_tag))?;
    let asked_at = broker
        .shell_read(crate::app_state::DOMAIN, |conn| file_asked(conn, &run_tag))
        .map_err(|_| "The refine runs could not be read; nothing was sent.".to_owned())?;
    let held = Held::take().ok_or_else(|| BUSY.to_owned())?;
    let sentence = deliver_started_sentence(&run_tag);
    let app = app.clone();
    std::thread::spawn(move || {
        let _held = held;
        let text = match deliver(&app, &run_tag, &chat, &asked_at, again) {
            Ok(text) => text,
            Err(f) => f.sentence,
        };
        say(&app, &text);
    });
    Ok(sentence)
}

/// A note in Lumi's panel.
pub(crate) fn say(app: &AppHandle, text: &str) {
    let _ = app.emit_to("lumi", "refine", json!({ "text": text }));
}

/// Starts a run on a thread of its own: checks the grants, reads and screens the seed, takes the one slot and writes the row.
/// Answers the sentence for a run that started, or the refusal.
pub(crate) fn start_run(app: &AppHandle, project: &str, seed: Seed, attach: Vec<PathBuf>, reply: Option<String>) -> Result<String, String> {
    granted(app)?;
    let files = attached(&attach)?;
    let seed = seed_text(seed)?;
    let message = message(&seed);
    crate::composer_screen(&message)?;
    let held = Held::take().ok_or_else(|| BUSY.to_owned())?;
    let tag = ulid::Ulid::new().to_string();
    let (seed_chars, prompt_chars) = (seed.chars().count(), PROMPT.chars().count());
    write_db(app, |conn| begin(conn, &tag, project, seed_chars, prompt_chars, now_secs())).map_err(|_| NO_DATABASE.to_owned())?;
    let sentence = started_sentence(&tag, project);
    let (app, project) = (app.clone(), project.to_owned());
    std::thread::spawn(move || {
        let _held = held;
        let text = match run(&app, &tag, &project, &message, &files) {
            Ok(text) => text,
            Err(f) => {
                if let Err(e) = write_db(&app, |conn| failed(conn, &tag, f.note, now_secs())) {
                    eprintln!("refine: {e}");
                }
                f.sentence
            }
        };
        say(&app, &text);
        if let Some(name) = &reply {
            if let Err(e) = crate::agent_lumi::write_reply(name, &text) {
                eprintln!("refine: the reply could not be written: {e}");
            }
        }
    });
    Ok(sentence)
}

/// What `/refine status [<tag>]` answers for the run read (None when there is none).
pub(crate) fn status_answer(tag: Option<&str>, row: Option<&Row>) -> String {
    match (tag, row) {
        (Some(tag), None) => format!("No refine run is tagged {tag}."),
        _ => status_text(row),
    }
}

fn status(app: &AppHandle, tag: Option<&str>) -> String {
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return NO_DATABASE.replace("; nothing was sent", "") };
    let read = broker.shell_read(crate::app_state::DOMAIN, |conn| {
        let row = match tag {
            Some(tag) => row_of(conn, tag),
            None => last(conn),
        }?;
        let turn = row.as_ref().map_or(Ok(None), |r| last_turn(conn, &r.tag))?;
        Ok((row, turn))
    });
    match read {
        Ok((row, turn)) => {
            let later = row.as_ref().zip(turn).map(|(r, t)| turn_text(&t, &root().join(&r.tag)));
            status_answer(tag, row.as_ref()) + &later.unwrap_or_default()
        }
        Err(_) => "The refine runs could not be read.".into(),
    }
}

/// `/refine ...` from the panel.
pub(crate) fn start(app: &AppHandle, args: &str) -> String {
    match parse_args(args) {
        Err(e) => e,
        Ok(Parsed::Status { tag }) => status(app, tag.as_deref()),
        Ok(Parsed::Deliver { tag, again }) => start_deliver(app, tag.as_deref(), again).unwrap_or_else(|e| e),
        Ok(Parsed::Say { tag, seed, attach }) => start_say(app, &tag, seed, &attach).unwrap_or_else(|e| e),
        Ok(Parsed::Run { project, seed, attach }) => start_run(app, &project, seed, attach, None).unwrap_or_else(|e| e),
        Ok(Parsed::Story { project, key }) => crate::refine_story::start(app, &project, &key),
    }
}

#[tauri::command]
pub fn refine_run(args: String, app: AppHandle) -> String {
    start(&app, &args)
}

fn run_cli(app: &AppHandle, cli: &Cli, reply: Option<String>, cwd: &Path) -> Result<String, String> {
    if cli.reply.is_some() && reply.is_none() {
        return Err("the reply name takes a-z, 0-9 and -, 40 at most".into());
    }
    let project = cli.project.as_deref().map(clean_name).filter(|p| !p.is_empty()).unwrap_or_else(|| DEFAULT_PROJECT.to_owned());
    start_run(app, &project, seed_of(&cli.arg, cwd), Vec::new(), reply)
}

/// The reply name of a refine command line that `parse_cli` refused, when it names a valid one: `--lumi-reply <name>` or
/// `--lumi-reply=<name>`, anywhere after the word.
fn refusal_reply(args: &[String]) -> Option<String> {
    crate::shell::valued(args.iter().skip(1), crate::agent_lumi::REPLY_ARG).filter(|name| crate::agent_lumi::valid_name(name))
}

/// `casement refine ...` on a first or a second start: when the arguments are a refine, starts the run (or says why not, in the
/// panel and in the `--lumi-reply` file) and answers true; false for any other arguments.
pub(crate) fn command_line<I, S>(app: &AppHandle, args: I, cwd: &Path) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    match parse_cli(&args) {
        None => false,
        Some(Err(e)) => {
            say(app, &e);
            // A refused command line still answers the agent waiting on its reply file (B-refine-usage-refusal-not-in-reply-file:
            // `refine --help --lumi-reply t-help` sent nothing and wrote no t-help.txt).
            if let Some(name) = refusal_reply(&args) {
                let _ = crate::agent_lumi::write_reply(&name, &e);
            }
            true
        }
        Some(Ok(cli)) => {
            let reply = cli.reply.clone().filter(|name| crate::agent_lumi::valid_name(name));
            match run_cli(app, &cli, reply.clone(), cwd) {
                Ok(text) => say(app, &text),
                Err(e) => {
                    say(app, &e);
                    if let Some(name) = &reply {
                        let _ = crate::agent_lumi::write_reply(name, &e);
                    }
                }
            }
            true
        }
    }
}

#[cfg(test)]
mod attach_tests {
    use super::*;

    #[test]
    fn the_attached_files_are_whole_paths_a_folder_gives_its_own_files_and_too_many_are_refused() {
        let folder = std::env::temp_dir().join(format!("casement-attach-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        for name in ["b.md", "a.md"] {
            std::fs::write(folder.join(name), "x").unwrap();
        }
        std::fs::write(folder.join("inner").join("deep.md"), "x").unwrap();
        assert_eq!(attached(&[]).unwrap(), Vec::<PathBuf>::new());
        assert_eq!(
            attached(std::slice::from_ref(&folder)).unwrap(),
            vec![folder.join("a.md"), folder.join("b.md")],
            "by name, not the inner folder"
        );
        assert_eq!(attached(&[folder.join("b.md")]).unwrap(), vec![folder.join("b.md")]);
        assert!(attached(&[PathBuf::from("a.md")]).unwrap_err().contains("whole path"));
        assert!(attached(&[folder.join("missing.md")]).unwrap_err().contains("Nothing was sent"));
        let empty = folder.join("inner").join("none");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(attached(&[empty]).unwrap_err().contains("holds no file"));
        // Exactly the most is taken; one more is refused.
        let many = folder.join("many");
        std::fs::create_dir_all(&many).unwrap();
        for n in 0..ATTACH_MAX {
            std::fs::write(many.join(format!("{n:02}.md")), "x").unwrap();
        }
        assert_eq!(attached(std::slice::from_ref(&many)).unwrap().len(), ATTACH_MAX);
        std::fs::write(many.join("zz.md"), "x").unwrap();
        assert!(attached(&[many]).unwrap_err().contains("at most"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn migrated() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for batch in crate::app_state::MIGRATIONS {
            conn.execute_batch(batch).unwrap();
        }
        conn
    }

    fn joined(pieces: &[&str]) -> String {
        pieces.concat()
    }

    #[test]
    fn the_cutter_gives_nothing_for_nothing_and_one_piece_up_to_the_limit() {
        assert!(split_pieces("", 3).is_empty());
        assert_eq!(split_pieces("abc", 3), ["abc"]);
        assert_eq!(split_pieces("ab", 3), ["ab"]);
        let exact = "x".repeat(PIECE_MAX);
        assert_eq!(split_pieces(&exact, PIECE_MAX), [exact.as_str()]);
    }

    #[test]
    fn one_character_past_the_limit_makes_a_second_piece() {
        let text = "x".repeat(PIECE_MAX + 1);
        let pieces = split_pieces(&text, PIECE_MAX);
        assert_eq!(pieces.iter().map(|p| p.chars().count()).collect::<Vec<_>>(), [PIECE_MAX, 1]);
        assert_eq!(joined(&pieces), text);
    }

    #[test]
    fn a_text_with_no_break_is_cut_at_the_limit_and_a_break_is_preferred() {
        let text = "y".repeat(PIECE_MAX * 2 + 5);
        let pieces = split_pieces(&text, PIECE_MAX);
        assert_eq!(pieces.iter().map(|p| p.chars().count()).collect::<Vec<_>>(), [PIECE_MAX, PIECE_MAX, 5]);
        let paragraphs = format!("{}\n\n{}", "a".repeat(2_000), "b".repeat(2_000));
        let cut = split_pieces(&paragraphs, PIECE_MAX);
        assert_eq!(cut.len(), 2);
        assert!(cut[0].ends_with("\n\n") && cut[0].chars().count() == 2_002 && cut[1].chars().all(|c| c == 'b'));
        let lines = format!("{}\n{}", "a".repeat(2_000), "b".repeat(2_000));
        assert!(split_pieces(&lines, PIECE_MAX)[0].ends_with('\n'));
        assert_eq!(joined(&cut), paragraphs);
    }

    #[test]
    fn a_cut_never_falls_inside_a_multi_byte_character() {
        let text = "é€😀".repeat(2_000);
        let pieces = split_pieces(&text, PIECE_MAX);
        assert!(pieces.iter().all(|p| p.chars().count() <= PIECE_MAX));
        assert_eq!(joined(&pieces), text);
        assert_eq!(split_pieces("😀😀😀", 1), ["😀", "😀", "😀"]);
        assert_eq!(split_pieces("abc", 0), ["a", "b", "c"]);
    }

    #[test]
    fn the_arguments_choose_a_project_a_file_status_or_text() {
        let text = |t: &str| Seed::Text(t.to_owned());
        assert_eq!(parse_args("an idea").unwrap(), Parsed::Run { project: "Casement".into(), seed: text("an idea"), attach: vec![] });
        assert_eq!(
            parse_args("  project=Other  an idea ").unwrap(),
            Parsed::Run { project: "Other".into(), seed: text("an idea"), attach: vec![] }
        );
        assert_eq!(
            parse_args("PROJECT=Other file C:\\a b\\seed.md").unwrap(),
            Parsed::Run { project: "Other".into(), seed: Seed::File(PathBuf::from("C:\\a b\\seed.md")), attach: vec![] }
        );
        assert_eq!(
            parse_args("file \"seed.md\"").unwrap(),
            Parsed::Run { project: "Casement".into(), seed: Seed::File(PathBuf::from("seed.md")), attach: vec![] }
        );
        assert_eq!(parse_args("status").unwrap(), Parsed::Status { tag: None });
        assert_eq!(parse_args("project=X status").unwrap(), Parsed::Status { tag: None });
        assert_eq!(parse_args("status 01ABC").unwrap(), Parsed::Status { tag: Some("01ABC".into()) });
        assert_eq!(parse_args("STATUS  T1 ").unwrap(), Parsed::Status { tag: Some("T1".into()) });
        // attach= words come before the seed, in any order with project=, and may be repeated; one alone is no seed.
        assert_eq!(
            parse_args(r"attach=C:\docs project=Other attach=C:\a.md an idea").unwrap(),
            Parsed::Run {
                project: "Other".into(),
                seed: text("an idea"),
                attach: vec![PathBuf::from(r"C:\docs"), PathBuf::from(r"C:\a.md")]
            }
        );
        assert!(parse_args("attach= an idea").unwrap_err().contains("attach= needs a path"));
        assert!(parse_args(r"attach=C:\a.md").unwrap_err().starts_with("Use /refine"));
        assert!(matches!(parse_args("attachments are many").unwrap(), Parsed::Run { seed: Seed::Text(_), .. }));
        assert!(matches!(parse_args("status of it").unwrap(), Parsed::Run { .. }), "words that are not one tag are a seed");
        assert!(matches!(parse_args("status a-b").unwrap(), Parsed::Run { .. }));
        assert!(matches!(parse_args("status of the app").unwrap(), Parsed::Run { .. }));
        assert!(matches!(parse_args("files are many").unwrap(), Parsed::Run { seed: Seed::Text(_), .. }));
    }

    #[test]
    fn say_takes_the_tag_of_a_run_and_a_text_or_a_file_and_never_becomes_a_new_seed() {
        let tag = ulid::Ulid::new().to_string();
        assert_eq!(
            parse_args(&format!("say {tag}  ok, sigue con el punto 2 ")).unwrap(),
            Parsed::Say { tag: tag.clone(), seed: Seed::Text("ok, sigue con el punto 2".into()), attach: vec![] }
        );
        assert_eq!(
            parse_args(&format!("attach=C:\\a.md SAY {} file C:\\a b\\next.md", tag.to_lowercase())).unwrap(),
            Parsed::Say { tag: tag.clone(), seed: Seed::File(PathBuf::from("C:\\a b\\next.md")), attach: vec![PathBuf::from("C:\\a.md")] }
        );
        for bad in [
            "say".to_owned(),
            "say hello to them".into(),
            format!("say {} hola", &tag[1..]),
            format!("say {tag}"),
            format!("say {tag} file"),
        ] {
            assert!(parse_args(&bad).unwrap_err().to_lowercase().contains("nothing was sent"), "{bad}");
        }
        assert!(matches!(parse_args("saying it again").unwrap(), Parsed::Run { .. }));
        assert!(USAGE.contains("/refine say <tag> <text or file path>"));
    }

    #[test]
    fn each_later_message_has_its_own_number_state_mark_and_file() {
        let conn = migrated();
        begin(&conn, "T1", "Casement", 1, 1, 1).unwrap();
        sent(&conn, "T1", "/g/g-p-a/c/one", "1:1").unwrap();
        assert_eq!(last_turn(&conn, "T1").unwrap(), None);
        assert_eq!(begin_turn(&conn, "T1", 24, 1_765_400_000).unwrap(), 2);
        assert!(turn_answered(&conn, "T1", 2, 9, 3).is_err(), "nothing was sent yet");
        turn_sent(&conn, "T1", 2, "2:2").unwrap();
        turn_answered(&conn, "T1", 2, 900, 3).unwrap();
        let folder = Path::new("C:\\consults\\T1");
        assert_eq!(
            turn_text(&last_turn(&conn, "T1").unwrap().unwrap(), folder),
            " Message 2 (24 characters, 2025-12-10 20:53 UTC): answered (900 characters), kept in C:\\consults\\T1\\answer-02.md."
        );
        assert_eq!(begin_turn(&conn, "T1", 5, 1_765_400_001).unwrap(), 3);
        assert_eq!(begin_turn(&conn, "T2", 5, 4).unwrap(), 2, "another run counts its own");
        turn_failed(&conn, "T1", 3, "busy-chat", 5).unwrap();
        assert!(turn_failed(&conn, "T1", 2, "late", 6).is_err(), "an answered message stays answered");
        assert!(turn_text(&last_turn(&conn, "T1").unwrap().unwrap(), folder).ends_with("failed, note busy-chat."));
        assert_eq!(sent_marks(&conn).unwrap(), ["2:2", "1:1"], "ChatGPT may give any sent text back as a draft");
        assert_eq!(row_of(&conn, "T1").unwrap().unwrap().state, "sent", "the run's own row is not touched");
    }

    #[test]
    fn empty_and_oversize_arguments_are_refused() {
        for bad in ["", "   ", "project=X", "project= idea", "file", "file   "] {
            assert!(parse_args(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(parse_args(&"x".repeat(SEED_MAX)).is_ok());
        let over = parse_args(&"x".repeat(SEED_MAX + 1)).unwrap_err();
        assert!(over.contains("60001") && over.contains("nothing was sent"));
        assert!(check_seed("é".repeat(SEED_MAX).as_str()).is_ok(), "the cap counts characters, not bytes");
    }

    #[test]
    fn a_seed_file_is_read_whole_and_a_refusal_never_quotes_it() {
        let dir = std::env::temp_dir().join(format!("casement-refine-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("seed.md");
        std::fs::write(&ok, "  una idea  \n").unwrap();
        assert_eq!(read_seed(&ok).unwrap(), "una idea");
        let big = dir.join("big.md");
        std::fs::write(&big, "SECRETWORD".repeat(20_001)).unwrap();
        let e = read_seed(&big).unwrap_err();
        assert!(e.contains("200010 bytes") && !e.contains("SECRETWORD"));
        let bad = dir.join("bad.md");
        std::fs::write(&bad, [0xff, 0xfe, 0x41]).unwrap();
        // A UTF-16 mark followed by half a character: the lost character is counted, not sent.
        assert!(read_seed(&bad).unwrap_err().contains("1 broken characters"));
        // A console wrote "mensajería" in code page IBM437 (byte A1 for the accented letter): read as the word.
        let oem = dir.join("oem.md");
        std::fs::write(&oem, [0x6D, 0x65, 0x6E, 0x73, 0x61, 0x6A, 0x65, 0x72, 0xA1, 0x61]).unwrap();
        assert_eq!(read_seed(&oem).unwrap(), "mensajería");
        // A text that already lost its letters, or shows them as "?", is refused whichever way it arrives.
        assert!(check_seed("mensajer\u{FFFD}a").unwrap_err().contains("1 broken characters"));
        assert!(check_seed("todav?a no").unwrap_err().contains("looks damaged"));
        assert_eq!(check_seed("¿Qué hace? Así: día.").unwrap(), "¿Qué hace? Así: día.");
        // The reason goes with it, in the system's words; the panel puts it in the person's (`src/errors.ts`).
        assert!(read_seed(&dir.join("missing.md")).unwrap_err().contains("(os error 2)"));
        assert!(read_seed(&dir).unwrap_err().contains("is a folder"));
        assert_eq!(seed_of("seed.md", &dir), Seed::File(dir.join("seed.md")));
        assert_eq!(seed_of("not a file", &dir), Seed::Text("not a file".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_mismatch_sentence_names_both_counts_and_that_spaces_are_not_counted() {
        assert_eq!(
            mismatch_sentence(9, 10),
            "The message box holds 9 characters where 10 were expected (spaces not counted); the text was left in the box and nothing was sent."
        );
    }

    #[test]
    fn the_count_ignores_what_javascripts_s_matches_and_counts_astral_characters_as_two() {
        assert_eq!(nonspace_len("😀"), 2);
        assert_eq!(nonspace_len("ab c\n😀 d"), 6);
        assert_eq!(nonspace_len("\n\n\r\n"), 0, "a text of only line breaks");
        assert_eq!(nonspace_len(" \u{a0}\u{3000}\u{feff}\u{2028}\u{2029}\u{202f}\u{205f}\u{1680}\u{2003}\t\u{b}\u{c}"), 0);
        assert!(!is_js_space('\u{8}') && !is_js_space('\u{e}') && !is_js_space('\u{200b}') && !is_js_space('a'));
        let expected = nonspace_len("hola mundo");
        assert!(fill_ok(expected, 9));
        assert!(!fill_ok(expected, 8), "one short");
        assert!(!fill_ok(expected, 10), "one long");
        assert!(fill_ok(0, 0) && !fill_ok(0, 1));
    }

    #[test]
    fn a_texts_mark_is_its_count_and_the_fnv_hash_the_page_computes_and_spaces_do_not_change_it() {
        assert_eq!(fnv_nonspace(""), 2_166_136_261);
        assert_eq!(fnv_nonspace("d\u{ed}a uno \u{bf}qu\u{e9}? \u{1F600}"), 1_232_555_235, "measured in the live page");
        assert_eq!(mark_of("d\u{ed}a uno \u{bf}qu\u{e9}? \u{1F600}"), "13:1232555235:444217735", "both hashes measured in the live page");
        assert_eq!(mark_of("\u{ed}a\n\n  uno\u{bf}qu\u{e9}?\t\u{1F600}"), mark_of("\u{ed}auno\u{bf}qu\u{e9}?\u{1F600}"));
        assert_eq!(mark_of(""), "0:2166136261:2654435769");
        assert_ne!(mark_of("ab"), mark_of("ba"));
    }

    #[test]
    fn only_a_box_with_the_mark_of_an_earlier_sent_text_is_the_runs_own_leftover() {
        let marks = vec!["13:1232555235:444217735".to_owned(), "5:7:9".to_owned(), "5:7".to_owned(), "6:0:9".to_owned()];
        assert!(own_leftover("5:7:9", &marks));
        assert!(!own_leftover("5:8:9", &marks), "the first hash differs");
        assert!(!own_leftover("5:7:8", &marks), "the second hash differs");
        assert!(!own_leftover("13:1:444217735", &marks));
        assert!(!own_leftover("5:7:9", &[]));
        assert!(!own_leftover("5:7", &marks), "a mark of the two-part form matches nothing");
        assert!(!own_leftover("6:0:9", &marks), "a hash the page did not give is read as 0 and matches nothing");
        assert!(!own_leftover("0:7:9", &["0:7:9".to_owned()]), "an empty box is never a leftover");
    }

    #[test]
    fn the_sent_marks_are_every_projects_sent_or_answered_runs_newest_first_at_most_twenty() {
        let conn = migrated();
        let run = |tag: &str, project: &str, mark: Option<&str>, to: &str| {
            begin(&conn, tag, project, 1, 1, 1).unwrap();
            if let Some(m) = mark {
                sent(&conn, tag, "/g/g-p-a/c/b", m).unwrap();
                if to == "answered" {
                    answered(&conn, tag, 1, 2).unwrap();
                }
            } else if to == "failed" {
                failed(&conn, tag, "n", 2).unwrap();
            }
        };
        assert!(sent_marks(&conn).unwrap().is_empty());
        run("A", "Casement", Some("1:1"), "sent");
        run("B", "Casement", Some("2:2"), "answered");
        run("C", "Other", Some("3:3"), "sent");
        run("D", "Casement", None, "failed");
        run("E", "Casement", None, "started");
        // A text sent from another project is found too: ChatGPT keeps the composer's draft across projects.
        assert_eq!(sent_marks(&conn).unwrap(), ["3:3", "2:2", "1:1"]);
        for n in 0..25 {
            run(&format!("M{n}"), "Many", Some(&format!("{n}:0")), "sent");
        }
        let many = sent_marks(&conn).unwrap();
        assert_eq!((many.len(), many[0].as_str()), (20, "24:0"));
        assert!(CLEARED.starts_with(' ') && CLEARED.contains("already sent; it was cleared."));
    }

    #[test]
    fn a_failed_piece_says_how_much_of_the_message_was_left_in_the_box() {
        assert_eq!(fill_failure_sentence(0, "own."), "own.");
        assert_eq!(
            fill_failure_sentence(3_000, "own."),
            "3000 characters of the message were left in the project's message box; nothing was sent."
        );
        assert_eq!(BOX_CHANGED, "The message box changed while it was being filled; nothing was sent.");
    }

    #[test]
    fn a_search_with_no_match_is_unchecked_when_a_page_never_finished_loading() {
        assert_eq!(no_match("Casement", 0), ("project-not-found", "No project named Casement was found in ChatGPT's sidebar.".to_owned()));
        assert_eq!(
            no_match("Casement", 2),
            (
                "project-unchecked",
                "The project Casement could not be checked: ChatGPT did not finish loading 2 of its project pages.".to_owned()
            )
        );
    }

    #[test]
    fn two_projects_with_the_same_name_are_counted_before_any_is_visited() {
        let ids = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
        assert_eq!(same_name_count(&ids(&[]), "Casement"), 0);
        assert_eq!(same_name_count(&ids(&["g-p-a1-casement", "g-p-b2-other"]), "Casement"), 1);
        assert_eq!(same_name_count(&ids(&["g-p-a1-casement", "g-p-b2-casement", "g-p-c3"]), "Casement"), 2);
        assert_eq!(same_name_count(&ids(&["g-p-a1-casement"]), "!!"), 0, "a name with no slug matches nothing");
        assert_eq!(ambiguous_sentence(2, "Casement"), "2 projects in ChatGPT's sidebar are named Casement; nothing was sent.");
    }

    #[test]
    fn the_sidebar_ids_are_distinct_validated_and_the_named_project_comes_first() {
        let raw: Vec<String> = ["g-p-aaa111-other", "g-p-aaa111", "g-p-bbb222-casement", "g-p-ccc333", "not-a-project", "g-p-", "g-p-x'y"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(project_ids(&raw, "Casement"), ["g-p-bbb222-casement", "g-p-aaa111-other", "g-p-ccc333"]);
        let many: Vec<String> = (0..30).map(|n| format!("g-p-{n:04x}")).collect();
        let all = project_ids(&many, "x");
        assert_eq!((all.len(), to_visit(&all).len(), to_visit(&all[..3]).len()), (30, PROJECTS_MAX, 3));
        let near: Vec<String> = ["g-p-abc", "g-p-abc2-x"].iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(project_ids(&near, "y").len(), 2, "a key is the whole g-p-<hex>, not a prefix of it");
        assert_eq!(slug("My  Big_Project!"), "my-big-project");
    }

    #[test]
    fn a_title_names_the_project_without_regard_to_case_and_a_page_text_is_bounded() {
        assert!(title_matches("ChatGPT - Casement", "casement"));
        assert!(title_matches("ChatGPT -  Casement ", "Casement"));
        assert!(!title_matches("ChatGPT - Casement 2", "Casement"));
        assert!(!title_matches("Casement", "Casement"));
        assert!(!title_matches("ChatGPT", "Casement"));
        assert_eq!(clean_name("  Ca\u{7}se\u{0}ment \n"), "Casement");
        assert_eq!(clean_name(&"x".repeat(200)).chars().count(), NAME_MAX);
        assert_eq!(clean_text("a\u{1b}[31mb", 3), "a[3");
    }

    #[test]
    fn the_pages_paths_are_recognised_only_in_their_exact_shape() {
        assert!(path_is_project("/g/g-p-abc123-casement/project", "g-p-abc123"));
        assert!(path_is_project("/g/g-p-abc123/project", "g-p-abc123-casement"));
        assert!(!path_is_project("/g/g-p-abc123-casement/c/xyz", "g-p-abc123"));
        assert!(!path_is_project("/g/g-p-other/project", "g-p-abc123"));
        assert!(!path_is_project("/g/g-p-abc2/project", "g-p-abc"), "another project whose key starts with this one's");
        assert!(path_is_project("/g/g-p-abc/project", "g-p-abc"));
        assert!(path_is_project("/g/g-p-abc-casement/project", "g-p-abc"));
        assert_eq!(chat_path("/g/g-p-abc123-casement/c/6789-ab_c"), Some("/g/g-p-abc123-casement/c/6789-ab_c".to_owned()));
        for bad in [
            "",
            "/",
            "/c/abc",
            "/g/g-p-abc/project",
            "/g/g-p-abc/c/",
            "/g/g-p-abc/c/x/y",
            "/g/other/c/abc",
            "/g/g-p-abc/c/a b",
            "/g/g-p-a<b>/c/x",
        ] {
            assert_eq!(chat_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_sentences_are_the_ones_the_owner_reads() {
        assert_eq!(
            done_sentence("T1", "Casement", 4_500, 23_774),
            "Refine T1: sent to project Casement (4500 characters), answered (23774 characters), kept in T1. Continue in the ChatGPT tab; when the design is ready, /refine deliver T1 sends \"ok, generar archivo\" there and brings the file in."
        );
        assert_eq!(not_found_sentence("Nope"), "No project named Nope was found in ChatGPT's sidebar.");
        assert_eq!(box_held_sentence(42), "The project's message box already holds an unsent text of 42 characters; nothing was sent.");
        assert!(mismatch_sentence(10, 100).contains("left in the box"));
        assert!(started_sentence("T1", "Casement").starts_with("Refine T1 started for project Casement"));
        assert!(message("semilla").starts_with("Eres un grupo de expertos") && message("semilla").ends_with("# Semilla\n\nsemilla"));
    }

    #[test]
    fn a_run_goes_from_started_to_sent_to_answered_and_each_step_only_from_its_own_state() {
        let conn = migrated();
        begin(&conn, "T1", "Casement", 100, 400, 1_000).unwrap();
        assert!(begin(&conn, "T1", "Casement", 1, 1, 1).is_err(), "a tag is unique");
        assert!(answered(&conn, "T1", 5, 1_001).is_err(), "not before it was sent");
        sent(&conn, "T1", "/g/g-p-abc/c/xyz", "10:1").unwrap();
        assert!(sent(&conn, "T1", "/again", "10:1").is_err());
        answered(&conn, "T1", 23_774, 1_300).unwrap();
        let row = last(&conn).unwrap().unwrap();
        assert_eq!(
            (row.state.as_str(), row.chat_path.as_str(), row.answer_chars, row.seed_chars, row.prompt_chars, row.started_at, row.ended_at),
            ("answered", "/g/g-p-abc/c/xyz", 23_774, 100, 400, 1_000, 1_300)
        );
        assert!(failed(&conn, "T1", "late", 1_400).is_err(), "an answered run does not fail afterwards");
        let text = status_text(Some(&row));
        assert!(
            text.starts_with("Refine T1: answered, project Casement") && text.contains("answer 23774 characters, kept in T1"),
            "{text}"
        );
    }

    #[test]
    fn a_run_that_stops_is_failed_with_its_note_before_or_after_the_send() {
        let conn = migrated();
        assert_eq!(last(&conn).unwrap(), None);
        assert!(status_text(None).contains("No refine has run yet"));
        begin(&conn, "T1", "Casement", 1, 1, 10).unwrap();
        failed(&conn, "T1", "project-not-found", 11).unwrap();
        assert!(failed(&conn, "T1", "again", 12).is_err());
        begin(&conn, "T2", "Casement", 1, 1, 20).unwrap();
        sent(&conn, "T2", "/g/g-p-a/c/b", "20:2").unwrap();
        failed(&conn, "T2", "no-answer", 21).unwrap();
        let row = last(&conn).unwrap().unwrap();
        assert_eq!((row.tag.as_str(), row.state.as_str(), row.note.as_str(), row.ended_at), ("T2", "failed", "no-answer", 21));
        assert!(status_text(Some(&row)).contains("note no-answer"));
        assert!(sent(&conn, "missing", "/p", "1:1").is_err());
    }

    #[test]
    fn the_answer_is_kept_whole_in_its_runs_folder() {
        let dir = std::env::temp_dir().join(format!("casement-refine-keep-{}", ulid::Ulid::new())).join("TAG");
        keep_answer(&dir, 1, "la respuesta").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("answer.md")).unwrap(), "la respuesta");
        assert!(!dir.join("answer.part").exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn the_pages_hash_is_read_as_a_whole_number_a_float_or_text() {
        assert_eq!(hash_of(&serde_json::json!(4_022_772_959_u64)), 4_022_772_959);
        assert_eq!(hash_of(&serde_json::json!(4_022_772_959.0_f64)), 4_022_772_959);
        assert_eq!(hash_of(&serde_json::json!("4022772959")), 4_022_772_959);
        assert_eq!(hash_of(&serde_json::json!(4_294_967_295.0_f64)), 4_294_967_295);
        // One past the 32-bit range, a fraction, a negative and nothing: no mark.
        assert_eq!(hash_of(&serde_json::json!(4_294_967_296.0_f64)), 0);
        assert_eq!(hash_of(&serde_json::json!(1.5)), 0);
        assert_eq!(hash_of(&serde_json::json!(-1.0)), 0);
        assert_eq!(hash_of(&Value::Null), 0);
    }

    #[test]
    fn deliver_takes_an_optional_tag_of_letters_and_digits_and_file_keeps_its_meaning() {
        let deliver = |t: Option<&str>, again: bool| Parsed::Deliver { tag: t.map(str::to_owned), again };
        assert_eq!(parse_args("deliver").unwrap(), deliver(None, false));
        assert_eq!(parse_args("  ENTREGAR ").unwrap(), deliver(None, false));
        assert_eq!(parse_args("archivo 01ABCxyz9").unwrap(), deliver(Some("01ABCxyz9"), false));
        assert_eq!(parse_args("project=X deliver T1").unwrap(), deliver(Some("T1"), false));
        assert_eq!(parse_args("deliver again").unwrap(), deliver(None, true));
        assert_eq!(parse_args("deliver OTRA").unwrap(), deliver(None, true));
        assert_eq!(parse_args("deliver T1 again").unwrap(), deliver(Some("T1"), true));
        assert_eq!(parse_args("entregar T1 otra").unwrap(), deliver(Some("T1"), true));
        assert!(parse_args(&format!("deliver {}", "A".repeat(TAG_MAX))).is_ok());
        for bad in [
            format!("deliver {}", "A".repeat(TAG_MAX + 1)),
            "deliver a b".into(),
            "deliver T1 again now".into(),
            "deliver again T1".into(),
            "deliver a-b again".into(),
            "deliver a-b".into(),
            "deliver ../x".into(),
            "deliver é".into(),
        ] {
            assert!(parse_args(&bad).unwrap_err().contains("letters and digits"), "{bad:?}");
        }
        assert!(matches!(parse_args("file deliver.md").unwrap(), Parsed::Run { seed: Seed::File(_), .. }));
        assert!(matches!(parse_args("delivery of it").unwrap(), Parsed::Run { seed: Seed::Text(_), .. }));
        assert!(USAGE.contains("/refine deliver [<tag>] [again]") && USAGE.contains("/refine status [<tag>]"));
    }

    #[test]
    fn the_file_is_asked_for_once_and_the_time_is_recorded_and_shown() {
        let conn = migrated();
        begin(&conn, "T1", "Casement", 1, 1, 1).unwrap();
        assert_eq!(file_asked(&conn, "T1").unwrap(), "");
        assert_eq!(file_asked(&conn, "missing").unwrap(), "");
        assert!(asked(&conn, "missing", 5).is_err());
        asked(&conn, "T1", 1_765_400_000).unwrap();
        let at = file_asked(&conn, "T1").unwrap();
        assert_eq!(at, "2025-12-10 20:53 UTC");
        let row = row_of(&conn, "T1").unwrap().unwrap();
        assert_eq!(row.file_asked_at, at);
        assert!(status_text(Some(&row)).contains("file asked 2025-12-10 20:53 UTC"));
        assert_eq!(row_of(&conn, "nope").unwrap(), None);
        assert_eq!(last(&conn).unwrap().unwrap().tag, "T1");
        assert_eq!(status_answer(Some("nope"), None), "No refine run is tagged nope.");
        assert_eq!(status_answer(None, None), status_text(None));
        assert!(status_answer(Some("T1"), Some(&row)).starts_with("Refine T1:"));
    }

    #[test]
    fn a_card_offers_a_file_only_with_exactly_one_button_and_a_name() {
        assert!(offers_file(1, "casement.md"));
        assert!(!offers_file(1, ""));
        assert!(!offers_file(1, "  "));
        assert!(!offers_file(0, "casement.md"));
        assert!(!offers_file(2, "casement.md"));
    }

    #[test]
    fn the_refusals_of_a_second_ask_a_stale_tab_and_a_wrong_chat_say_what_happened() {
        assert_eq!(
            already_asked_sentence("T1", "2026-12-10 21:33 UTC"),
            "Refine T1: the file was already asked for in this run's chat at 2026-12-10 21:33 UTC and the last answer offers none; nothing was sent. `/refine deliver T1 again` asks once more."
        );
        assert!(stale_hook_sentence().contains("reload the tab") && stale_hook_sentence().ends_with("nothing was sent."));
        assert!(other_chat_sentence().starts_with("The message was sent") && other_chat_sentence().contains("another chat"));
        assert_eq!(
            not_recorded_sentence(false),
            "The request for the file could not be recorded in the database, so nothing was sent; the chat's box was emptied."
        );
        assert!(not_recorded_sentence(true).ends_with("the phrase typed is still in the chat's box."));
        assert!(left_chat_sentence().contains("left the run's chat"));
        assert_eq!(
            skipped_sentence("T1", &crate::page_download::safe_name("../x\\y.bin"), "application/zip", 9, "not text"),
            "Refine T1: ChatGPT delivered _x_y.bin (application/zip, 9 bytes); it was not brought back (not text); nothing was kept."
        );
    }

    #[test]
    fn a_run_for_delivery_is_the_tagged_one_or_the_newest_and_the_file_is_recorded_and_shown() {
        let conn = migrated();
        assert_eq!(run_for_delivery(&conn, None).unwrap(), None);
        begin(&conn, "T1", "Casement", 1, 1, 1).unwrap();
        sent(&conn, "T1", "/g/g-p-a/c/one", "1:1:1").unwrap();
        begin(&conn, "T2", "Other", 1, 1, 2).unwrap();
        assert_eq!(run_for_delivery(&conn, None).unwrap(), Some(("T2".into(), "Other".into(), String::new())));
        assert_eq!(run_for_delivery(&conn, Some("T1")).unwrap(), Some(("T1".into(), "Casement".into(), "/g/g-p-a/c/one".into())));
        assert_eq!(run_for_delivery(&conn, Some("nope")).unwrap(), None);
        assert!(delivered(&conn, "missing", "p", 1).is_err());
        delivered(&conn, "T1", "C:\\data\\T1\\file\\a.md", 432).unwrap();
        let row = last(&conn).unwrap().unwrap();
        assert_eq!((row.file_path.as_str(), row.file_bytes), ("", 0), "the newest run has no file");
        assert!(!status_text(Some(&row)).contains("file "));
        conn.execute("UPDATE refine_run SET file_path = 'p.md', file_bytes = 7 WHERE tag = 'T2'", []).unwrap();
        let row = last(&conn).unwrap().unwrap();
        assert!(status_text(Some(&row)).contains("file p.md (7 bytes)"));
        let stored: (String, i64) =
            conn.query_row("SELECT file_path, file_bytes FROM refine_run WHERE tag = 'T1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(stored, ("C:\\data\\T1\\file\\a.md".to_owned(), 432));
    }

    #[test]
    fn the_deliver_sentences_say_whether_anything_was_sent_and_what_was_kept() {
        assert_eq!(no_run_sentence(Some("T9")), "No refine run is tagged T9; nothing was sent.");
        assert!(no_run_sentence(None).contains("nothing was sent"));
        assert!(no_chat_sentence("T1").contains("nothing was sent"));
        assert!(off_chat_sentence().contains("nothing was sent") && empty_chat_sentence().contains("nothing was sent"));
        assert_eq!(no_file_sentence(120), "ChatGPT answered (120 characters) but delivered no file; nothing was downloaded.");
        assert!(nothing_captured_sentence().contains("no file was captured in 60 seconds"));
        assert!(download_changed_sentence().contains("nothing was downloaded"));
        assert_eq!(
            skipped_sentence("T1", "a.zip", "application/zip", 9, "not text"),
            "Refine T1: ChatGPT delivered a.zip (application/zip, 9 bytes); it was not brought back (not text); nothing was kept."
        );
        assert_eq!(
            size_mismatch_sentence("T1", 420, 432),
            "Refine T1: the captured text holds 420 bytes where the file is 432 bytes; nothing was kept."
        );
        assert_eq!(file_sentence("T1", "a.md", 432, Path::new("D:\\x\\a.md")), "Refine T1: file a.md (432 bytes) kept in D:\\x\\a.md.");
        assert_eq!(damage_note(0, false), "");
        assert!(damage_note(2, false).contains("2 broken characters") && damage_note(0, true).contains("looks damaged"));
        assert!(deliver_started_sentence("T1").starts_with("Refine T1:"));
        assert_eq!(nonspace_len(DELIVER_TEXT), 17, "observed 2026-12-10 in the live box");
        assert!(CARD_JS.contains("Open preview of ") && CARD_JS.contains("slice(16)") && "Open preview of ".len() == 16);
        assert!(DOWNLOAD_JS.contains("dl.length!==1") && DOWNLOAD_JS.contains("'Download file'"));
    }

    #[test]
    fn the_command_line_is_a_refine_with_an_optional_project_and_reply_and_a_missing_argument_is_refused() {
        assert_eq!(parse_cli(["casement-not-skipped"]), None);
        assert_eq!(parse_cli(Vec::<String>::new()), None);
        assert_eq!(parse_cli(["--lumi", "/x"]), None);
        assert_eq!(parse_cli(["refine", "x"]), Some(Ok(Cli { project: None, arg: "x".into(), reply: None })));
        assert_eq!(
            parse_cli(["refine", "--project", "P Q", "una", "idea"]),
            Some(Ok(Cli { project: Some("P Q".into()), arg: "una idea".into(), reply: None }))
        );
        assert_eq!(
            parse_cli(["refine", "--project=P", "--lumi-reply", "r1", "C:\\a\\seed.md"]),
            Some(Ok(Cli { project: Some("P".into()), arg: "C:\\a\\seed.md".into(), reply: Some("r1".into()) }))
        );
        // One dash that is not `-h`, and a dash inside a word, stay part of the seed.
        assert_eq!(parse_cli(["refine", "-x", "a-b"]), Some(Ok(Cli { project: None, arg: "-x a-b".into(), reply: None })));
        for bad in [
            vec!["refine"],
            vec!["refine", "--project"],
            vec!["refine", "--project", "P"],
            vec!["refine", "--project=", "x"],
            vec!["refine", "  "],
            vec!["refine", "--help"],
            vec!["refine", "-h"],
            vec!["refine", "--project", "Unravel", "--help"],
            vec!["refine", "--verbose", "seed.md"],
            vec!["refine", "seed.md", "--"],
        ] {
            assert_eq!(parse_cli(bad.clone()), Some(Err(CLI_USAGE.to_owned())), "{bad:?}");
        }
    }

    #[test]
    fn a_refused_refine_line_finds_its_reply_name() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(refusal_reply(&args(&["refine", "--help", "--lumi-reply", "t-help"])), Some("t-help".into()));
        assert_eq!(refusal_reply(&args(&["refine", "--lumi-reply=t2", "-h"])), Some("t2".into()));
        // No name, an empty name, a name with a character the reply folder refuses, and the flag as the last word: no file.
        assert_eq!(refusal_reply(&args(&["refine", "--help"])), None);
        assert_eq!(refusal_reply(&args(&["refine", "--help", "--lumi-reply="])), None);
        assert_eq!(refusal_reply(&args(&["refine", "--help", "--lumi-reply", "../x"])), None);
        assert_eq!(refusal_reply(&args(&["refine", "--help", "--lumi-reply"])), None);
    }
}
