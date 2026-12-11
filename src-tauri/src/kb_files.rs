//! `/kb add file <path>`: the pure part of keeping a file of meeting minutes (`.txt`, `.md`, `.docx`) or a meeting transcript
//! (`.vtt`, `.srt`) as one knowledge item (`knowledge.rs` stores it). Reading the file, turning its content into the item's text, the
//! title, the date the file's name carries, the `file:` address and the reply sentences are here; the database and the Tauri command
//! are not.
//!
//! The text of a file is untrusted: it is decoded through the shared crate `intake` (legacy encodings, BOM, mojibake report), stripped
//! of control characters and cut. Nothing here logs or prints a file's content; counts and sizes only. A Word file (`.docx`, a ZIP) is
//! not decoded: only its entry `word/document.xml` is read, with bounded sizes, and its paragraphs become lines (`docx_text`).
//!
//! NOT built yet: `.pdf` and the older `.doc`, a folder at once, local video and audio. A cue that holds several voices keeps the
//! first voice for the whole cue; a `Name: ` prefix is read as a speaker when it is 1 to 4 words that start with a capital letter.

use chrono::NaiveDate;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

/// The largest file that is read, in bytes (8 MiB).
pub(crate) const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// How many bytes are read at most: one past the limit, so a file that grew after its size was checked is still refused.
const READ_LIMIT: u64 = MAX_FILE_BYTES + 1;
/// The largest `.docx` file that is read, in bytes (32 MiB): a Word file holds its pictures, which are never read.
pub(crate) const MAX_DOCX_BYTES: u64 = 32 * 1024 * 1024;
/// How many bytes of a `.docx` file are read at most: one past the limit.
const DOCX_READ_LIMIT: u64 = MAX_DOCX_BYTES + 1;
/// The most bytes of `word/document.xml` that are unpacked (16 MiB), whatever the archive declares.
const MAX_DOCX_XML: u64 = 16 * 1024 * 1024;
/// The longest entity name between `&` and `;` that is looked at.
const MAX_ENTITY: usize = 10;
/// Unlabelled cues closer than this (milliseconds) belong to the same paragraph.
const PAUSE_MS: u64 = 3_000;
/// The most characters of a speaker's name taken from a voice tag.
const MAX_SPEAKER: usize = 80;
/// The most characters of a `Name: ` prefix read as a speaker.
const MAX_PREFIX: usize = 40;
/// The most characters of a file name shown in a reply.
const MAX_NAME_SHOWN: usize = 200;
/// The most characters of a title shown in a reply.
const MAX_TITLE_SHOWN: usize = 300;

const UNSUPPORTED: &str = "Only .txt, .md, .docx, .vtt and .srt files can be kept for now; video and other documents come later.";

/// The kind of file, from its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Markdown,
    /// A Word document: a ZIP whose text is in `word/document.xml`.
    Docx,
    Vtt,
    Srt,
}

impl Format {
    /// The item's kind: minutes for text and Word files, transcript for captions.
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Self::Text | Self::Markdown | Self::Docx => "minutes",
            Self::Vtt | Self::Srt => "transcript",
        }
    }

    fn is_captions(self) -> bool {
        matches!(self, Self::Vtt | Self::Srt)
    }
}

/// The format of `path` by its extension (ASCII case-insensitive); anything else is refused in one sentence.
pub(crate) fn format_of(path: &Path) -> Result<Format, String> {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("txt") => Ok(Format::Text),
        Some("md") => Ok(Format::Markdown),
        Some("docx") => Ok(Format::Docx),
        Some("vtt") => Ok(Format::Vtt),
        Some("srt") => Ok(Format::Srt),
        _ => Err(UNSUPPORTED.to_owned()),
    }
}

/// `Some(<what follows>)` when the arguments of `/kb add` start with the word `file` (or `archivo`), else `None`.
pub(crate) fn file_arguments(rest: &str) -> Option<&str> {
    let rest = rest.trim_start();
    let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if word.eq_ignore_ascii_case("file") || word.eq_ignore_ascii_case("archivo") {
        Some(tail.trim())
    } else {
        None
    }
}

/// The path and the tags text of `/kb add file <path> [#tag ...]`: the path is everything up to the first ` #` token, trimmed, with
/// one pair of surrounding double quotes removed (inside quotes a `#` belongs to the path). `None` when there is no path or a quote
/// is not closed.
pub(crate) fn split_path(rest: &str) -> Option<(String, &str)> {
    let rest = rest.trim();
    if let Some(inner) = rest.strip_prefix('"') {
        let close = inner.find('"')?;
        let (path, tail) = inner.split_at(close);
        let tail = tail.strip_prefix('"').unwrap_or(tail).trim();
        let path = path.trim();
        return if path.is_empty() { None } else { Some((path.to_owned(), tail)) };
    }
    let mut after_space = true;
    for (i, c) in rest.char_indices() {
        if c == '#' && after_space {
            let (path, tail) = rest.split_at(i);
            let path = path.trim();
            return if path.is_empty() { None } else { Some((path.to_owned(), tail.trim())) };
        }
        after_space = c.is_whitespace();
    }
    if rest.is_empty() {
        None
    } else {
        Some((rest.to_owned(), ""))
    }
}

/// A file of `len` bytes is acceptable: not empty, at most [`MAX_FILE_BYTES`].
pub(crate) fn check_size(len: u64) -> Result<(), String> {
    if len == 0 {
        return Err("The file is empty; nothing was kept.".to_owned());
    }
    if len > MAX_FILE_BYTES {
        return Err(format!("The file holds {len} bytes; the most is {MAX_FILE_BYTES}; nothing was kept."));
    }
    Ok(())
}

/// A Word file of `len` bytes is acceptable: not empty, at most [`MAX_DOCX_BYTES`].
pub(crate) fn check_docx_size(len: u64) -> Result<(), String> {
    if len == 0 {
        return Err("The file is empty; nothing was kept.".to_owned());
    }
    if len > MAX_DOCX_BYTES {
        return Err(format!("The Word file holds {len} bytes; the most is {MAX_DOCX_BYTES}; nothing was kept."));
    }
    Ok(())
}

/// What reading a file gave.
#[derive(Debug)]
pub(crate) struct FileRead {
    pub format: Format,
    /// The decoded text.
    pub text: String,
    /// U+FFFD characters left in the text: information lost before Casement saw the file.
    pub replacement_chars: usize,
    /// The file's modified time, unix seconds.
    pub modified: Option<i64>,
}

/// Whether `path` starts at a drive of this computer (`C:\…`). A network share (`\\server\share\…`), a device path
/// (`\\.\…`) and a verbatim path (`\\?\…`) do not: they are refused before the file system is asked anything.
#[cfg(windows)]
pub(crate) fn on_local_drive(path: &Path) -> bool {
    matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
}

/// Outside Windows a path has no drive: every absolute path is local.
#[cfg(not(windows))]
pub(crate) fn on_local_drive(path: &Path) -> bool {
    path.is_absolute()
}

/// Reads `path`: an absolute path of an existing regular file with an accepted extension, 1 byte to 8 MiB (32 MiB for a `.docx`; the
/// size is checked from the metadata before reading), decoded through `intake`, or for a `.docx` its text taken by [`docx_text`].
/// A refusal never quotes the path.
pub(crate) fn read_file(path: &Path) -> Result<FileRead, String> {
    if !path.is_absolute() {
        return Err("The path must be an absolute path to a file; nothing was kept.".to_owned());
    }
    if !on_local_drive(path) {
        return Err("Only a file on a drive of this computer can be kept, not a network or device path; nothing was kept.".to_owned());
    }
    let format = format_of(path)?;
    let unreadable = || "The file does not exist or could not be read; nothing was kept.".to_owned();
    // A link is not followed: it could point at a network share or a device.
    if std::fs::symlink_metadata(path).map_err(|_| unreadable())?.file_type().is_symlink() {
        return Err("The path is a link, not a regular file; nothing was kept.".to_owned());
    }
    let meta = std::fs::metadata(path).map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err("The path is not a regular file; nothing was kept.".to_owned());
    }
    let docx = format == Format::Docx;
    let size_ok = |len: u64| if docx { check_docx_size(len) } else { check_size(len) };
    size_ok(meta.len())?;
    let limit = if docx { DOCX_READ_LIMIT } else { READ_LIMIT };
    let mut bytes: Vec<u8> = Vec::new();
    std::fs::File::open(path).map_err(|_| unreadable())?.take(limit).read_to_end(&mut bytes).map_err(|_| unreadable())?;
    size_ok(u64::try_from(bytes.len()).unwrap_or(u64::MAX))?;
    let (text, replacement_chars) = if docx {
        (normalise_newlines(&docx_text(&bytes)?), 0)
    } else {
        let decoded = intake::from_bytes(&bytes, crate::refine::SEED_LANGUAGE);
        (normalise_newlines(&decoded.text), decoded.report.replacement_chars)
    };
    let modified =
        meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).and_then(|d| i64::try_from(d.as_secs()).ok());
    Ok(FileRead { format, text, replacement_chars, modified })
}

/// The text of a Word file's bytes: only the ZIP entry `word/document.xml` is opened (never the pictures under `word/media/`). It is
/// refused when it is not a ZIP, when the entry is missing, when the entry declares more than [`MAX_DOCX_XML`] bytes, or when more than
/// that comes out of it (the header is not trusted). The XML becomes lines through [`word_xml_text`].
pub(crate) fn docx_text(bytes: &[u8]) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| "The file is not a readable Word document; nothing was kept.".to_owned())?;
    let member = match zip.by_name("word/document.xml") {
        Ok(member) => member,
        Err(zip::result::ZipError::FileNotFound) => return Err("The Word file holds no document text; nothing was kept.".to_owned()),
        Err(_) => return Err("The file is not a readable Word document; nothing was kept.".to_owned()),
    };
    let too_big = || format!("The Word file's text is over {MAX_DOCX_XML} bytes; nothing was kept.");
    if member.size() > MAX_DOCX_XML {
        return Err(too_big());
    }
    let mut xml: Vec<u8> = Vec::new();
    member
        .take(MAX_DOCX_XML + 1)
        .read_to_end(&mut xml)
        .map_err(|_| "The Word file's text could not be unpacked; nothing was kept.".to_owned())?;
    if u64::try_from(xml.len()).unwrap_or(u64::MAX) > MAX_DOCX_XML {
        return Err(too_big());
    }
    Ok(word_xml_text(&String::from_utf8_lossy(&xml)))
}

/// The entity `&<name>;` as a character: the five named by XML, or a decimal (`#233`) or hexadecimal (`#xE9`) number of a character.
fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let digits_of = |s: &str, radix: u32| !s.is_empty() && s.chars().all(|c| c.is_digit(radix));
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) if digits_of(hex, 16) => u32::from_str_radix(hex, 16).ok()?,
                Some(_) => return None,
                None if digits_of(number, 10) => number.parse::<u32>().ok()?,
                None => return None,
            };
            char::from_u32(code)
        }
    }
}

/// Appends `text` to `out` with its entities decoded; an entity that is unknown or has no closing `;` stays as written.
fn push_decoded(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        let (head, tail) = rest.split_at(amp);
        out.push_str(head);
        let after = tail.get(1..).unwrap_or("");
        // The `;` is looked for in the next MAX_ENTITY + 1 bytes only, so a long run of `&` with no `;` stays linear (Codex review of
        // pull request 25).
        let window = after.get(..after.len().min(MAX_ENTITY.saturating_add(1))).unwrap_or(after);
        let decoded = window.find(';').filter(|end| *end <= MAX_ENTITY).and_then(|end| {
            let name = after.get(..end)?;
            entity(name).map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = after.get(end.saturating_add(1)..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
}

/// The text of a `word/document.xml`: what is inside `<w:t>` elements, entities decoded; `<w:tab/>` (a tab character, not a tab stop
/// definition, which has attributes) as a tab; `<w:br/>` and `</w:p>` as a new line; every other tag, and every text outside `<w:t>`,
/// dropped. Spaces at the end of a line are trimmed and a run of blank lines becomes one blank line.
pub(crate) fn word_xml_text(xml: &str) -> String {
    let mut out = String::new();
    let mut in_text = false;
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        let (head, tail) = rest.split_at(open);
        if in_text {
            push_decoded(&mut out, head);
        }
        let Some(close) = tail.find('>') else {
            rest = "";
            break;
        };
        let tag = tail.get(1..close).unwrap_or("");
        rest = tail.get(close.saturating_add(1)..).unwrap_or("");
        let closing = tag.starts_with('/');
        let self_closing = tag.ends_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        match (name, closing) {
            ("w:t", true) => in_text = false,
            ("w:t", false) => in_text = !self_closing,
            ("w:tab", false) if tag.trim_end_matches('/').trim() == "w:tab" => out.push('\t'),
            ("w:br", false) => out.push('\n'),
            ("w:p", true) => out.push('\n'),
            _ => {}
        }
    }
    if in_text {
        push_decoded(&mut out, rest);
    }
    let mut lines: Vec<&str> = Vec::new();
    let mut blank = 0usize;
    for line in out.split('\n') {
        let line = line.trim_end_matches([' ', '\t']);
        if line.is_empty() {
            blank = blank.saturating_add(1);
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// `text` with every line ending (`\r\n`, a lone `\r`) as `\n` and a leading byte order mark removed.
pub(crate) fn normalise_newlines(text: &str) -> String {
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n")
}

/// `text` without control characters other than a new line and a tab.
fn strip_controls(text: &str) -> String {
    text.chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect()
}

/// `text` with control characters as spaces and runs of white space as one space, trimmed.
fn collapse(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `max` characters of `text` (on a character boundary) and the number of characters it had.
pub(crate) fn cut_chars(text: &str, max: usize) -> (String, usize) {
    let total = text.chars().count();
    if total <= max {
        (text.to_owned(), total)
    } else {
        (text.chars().take(max).collect(), total)
    }
}

/// How many cues, turns and speakers a transcript held.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Cues with a readable timing line (a repeated cue counts).
    pub cues: usize,
    /// Paragraphs: one per speaker turn.
    pub turns: usize,
    /// Distinct speakers named.
    pub speakers: usize,
    /// Blocks that held no readable timing line, left out.
    pub skipped: usize,
    /// The latest end time of any cue, in whole seconds: the meeting's length.
    pub seconds: Option<u64>,
}

/// A transcript read from WebVTT or SubRip text.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Transcript {
    /// The paragraphs, one per speaker turn, separated by a blank line.
    pub text: String,
    pub stats: Stats,
}

struct Para {
    speaker: Option<String>,
    text: String,
    end: u64,
}

#[derive(Default)]
struct Builder {
    paras: Vec<Para>,
    /// The last cue kept: its speaker and its text (a rolling caption repeats it).
    prev: Option<(Option<String>, String)>,
    names: BTreeSet<String>,
    cues: usize,
    skipped: usize,
    last_end: Option<u64>,
}

fn bump(n: &mut usize) {
    *n = n.checked_add(1).unwrap_or(usize::MAX);
}

/// A block that is not a cue: the `WEBVTT` header, a `NOTE`, a `STYLE` or a `REGION`.
fn is_non_cue_block(first: &str) -> bool {
    let word = |w: &str| first == w || first.starts_with(&format!("{w} ")) || first.starts_with(&format!("{w}\t"));
    word("WEBVTT") || word("NOTE") || first == "STYLE" || first == "REGION"
}

impl Builder {
    fn block(&mut self, lines: &[&str]) {
        let Some(first) = lines.first().map(|l| l.trim()) else {
            return;
        };
        if is_non_cue_block(first) {
            return;
        }
        let Some((at, (start, end))) = lines.iter().enumerate().find_map(|(i, l)| parse_timing(l).map(|t| (i, t))) else {
            bump(&mut self.skipped);
            return;
        };
        bump(&mut self.cues);
        self.last_end = Some(self.last_end.map_or(end, |m| m.max(end)));
        let mut speaker: Option<String> = None;
        let mut parts: Vec<String> = Vec::new();
        for line in lines.get(at.saturating_add(1)..).unwrap_or(&[]) {
            let (voice, text) = clean_line(line);
            if speaker.is_none() {
                speaker = voice;
            }
            if !text.is_empty() {
                parts.push(text);
            }
        }
        let mut body = parts.join(" ");
        if speaker.is_none() {
            if let Some((name, rest)) = speaker_prefix(&body) {
                speaker = Some(name);
                body = rest;
            }
        }
        if body.is_empty() {
            return;
        }
        let key = (speaker.clone(), body.clone());
        if self.prev.as_ref() == Some(&key) {
            return;
        }
        let merge =
            self.paras.last().is_some_and(|p| p.speaker == speaker && (speaker.is_some() || start.saturating_sub(p.end) <= PAUSE_MS));
        if merge {
            if let Some(p) = self.paras.last_mut() {
                p.text.push(' ');
                p.text.push_str(&body);
                p.end = p.end.max(end);
            }
        } else {
            self.paras.push(Para { speaker: speaker.clone(), text: body, end });
        }
        if let Some(name) = speaker {
            self.names.insert(name);
        }
        self.prev = Some(key);
    }

    fn finish(self) -> Transcript {
        let text = self
            .paras
            .iter()
            .map(|p| match &p.speaker {
                Some(name) => format!("{name}: {}", p.text),
                None => p.text.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        Transcript {
            text,
            stats: Stats {
                cues: self.cues,
                turns: self.paras.len(),
                speakers: self.names.len(),
                skipped: self.skipped,
                seconds: self.last_end.map(|ms| ms / 1000),
            },
        }
    }
}

/// The transcript of WebVTT or SubRip text: the header, `NOTE`, `STYLE` and `REGION` blocks, cue numbers, cue identifiers and timing
/// lines are dropped; inline tags are stripped (a voice tag becomes a `Name: ` prefix); the lines of a cue are joined with a space;
/// consecutive cues of one speaker, and unlabelled cues less than three seconds apart, make one paragraph; a cue that repeats the
/// previous one is dropped. A block without a readable timing line is skipped and counted. A line that holds `-->` after the timing
/// line is cue text.
pub(crate) fn parse_captions(input: &str) -> Transcript {
    let text = normalise_newlines(input);
    let mut builder = Builder::default();
    let mut block: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            builder.block(&block);
            block.clear();
        } else {
            block.push(line);
        }
    }
    builder.block(&block);
    builder.finish()
}

/// `(start, end)` in milliseconds of a timing line (`00:00:01.000 --> 00:00:04.000 align:start`, `,` or `.`, hours optional).
pub(crate) fn parse_timing(line: &str) -> Option<(u64, u64)> {
    let (left, right) = line.split_once("-->")?;
    let start = parse_stamp(left.trim())?;
    let end = parse_stamp(right.split_whitespace().next()?)?;
    Some((start, end))
}

/// One time stamp (`HH:MM:SS.mmm`, `MM:SS,mmm`, the fraction optional) in milliseconds; `None` when it is not one or overflows.
fn parse_stamp(text: &str) -> Option<u64> {
    let text = text.replace(',', ".");
    let (clock, frac) = text.split_once('.').unwrap_or((text.as_str(), ""));
    if frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let millis: u64 = if frac.is_empty() {
        0
    } else {
        let mut digits: String = frac.chars().take(3).collect();
        while digits.len() < 3 {
            digits.push('0');
        }
        digits.parse().ok()?
    };
    let numbers: Vec<u64> = clock
        .split(':')
        .map(|p| if !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None })
        .collect::<Option<Vec<_>>>()?;
    let (hours, minutes, seconds) = match numbers.as_slice() {
        [m, s] => (0, *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    hours.checked_mul(3600)?.checked_add(minutes.checked_mul(60)?)?.checked_add(seconds)?.checked_mul(1000)?.checked_add(millis)
}

fn is_markup(tag: &str) -> bool {
    tag.chars().next().is_some_and(|c| c == '/' || c.is_alphanumeric())
}

/// One line of a cue: the speaker of its first voice tag (`<v Name>`), and the text with every tag stripped, entities decoded, white
/// space collapsed. A `<` that does not open a tag stays.
fn clean_line(line: &str) -> (Option<String>, String) {
    let mut speaker: Option<String> = None;
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        let (head, tail) = rest.split_at(open);
        out.push_str(head);
        let after = tail.strip_prefix('<').unwrap_or(tail);
        match after.find('>') {
            Some(close) => {
                let (tag, tail2) = after.split_at(close);
                if !tag.contains('<') && is_markup(tag) {
                    let name = tag.split_whitespace().next().unwrap_or("");
                    let base = name.split('.').next().unwrap_or("");
                    if base == "v" && speaker.is_none() {
                        let who = collapse(tag.get(name.len()..).unwrap_or(""));
                        if !who.is_empty() {
                            speaker = Some(who.chars().take(MAX_SPEAKER).collect());
                        }
                    }
                    rest = tail2.strip_prefix('>').unwrap_or(tail2);
                } else {
                    out.push('<');
                    rest = after;
                }
            }
            None => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lrm;", "")
        .replace("&rlm;", "")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    (speaker, collapse(&decoded))
}

/// `Name: text` read as a speaker and what they said: 1 to 40 characters, at most 4 words, the first letter a capital.
fn speaker_prefix(text: &str) -> Option<(String, String)> {
    let (name, rest) = text.split_once(": ")?;
    let (name, rest) = (name.trim(), rest.trim());
    if name.is_empty() || rest.is_empty() || name.chars().count() > MAX_PREFIX || name.split_whitespace().count() > 4 {
        return None;
    }
    if !name.chars().next().is_some_and(char::is_uppercase) {
        return None;
    }
    if !name.chars().all(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '.' | '\'' | '-' | '_')) {
        return None;
    }
    Some((name.to_owned(), rest.to_owned()))
}

/// The title of a file: for `.md` the first `# ` heading; otherwise the file stem with `_` and `-` as spaces; at most `max` characters.
pub(crate) fn title_of(path: &Path, text: &str, max: usize) -> String {
    let is_markdown = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if is_markdown {
        if let Some(heading) = text.lines().find_map(|l| l.trim_start().strip_prefix("# ")) {
            let heading = collapse(heading);
            if !heading.is_empty() {
                return heading.chars().take(max).collect();
            }
        }
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    collapse(&meet_name(&stem).replace(['_', '-'], " ")).chars().take(max).collect()
}

/// The meeting's name in the name of a Google Meet recording or of its notes, `<name> - YYYY_MM_DD HH_MM GMT±HH_MM - <what>` (seen
/// 2026-12-10: `… - 2026_09_17 16_16 GMT-03_00 - Recording`): the part before the time. Any other stem is returned whole.
fn meet_name(stem: &str) -> &str {
    let bytes = stem.as_bytes();
    let mut from = 0;
    while let Some(at) = stem.get(from..).and_then(|s| s.find(" - ")) {
        let start = from + at;
        let rest = &bytes[start + 3..];
        let time = rest.len() >= 20
            && digits(&rest[..4])
            && rest[4] == b'_'
            && digits(&rest[5..7])
            && rest[7] == b'_'
            && digits(&rest[8..10])
            && rest[10] == b' '
            && digits(&rest[11..13])
            && rest[13] == b'_'
            && digits(&rest[14..16])
            && &rest[16..20] == b" GMT";
        if time && start > 0 {
            return &stem[..start];
        }
        from = start + 3;
    }
    stem
}

fn digits(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_digit)
}

fn number(bytes: &[u8]) -> Option<u32> {
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

/// The date when `y`, `m`, `d` name a real day in 2000 to 2100.
fn real_day(y: &[u8], m: &[u8], d: &[u8]) -> Option<NaiveDate> {
    let year = i32::try_from(number(y)?).ok()?;
    if !(2000..=2100).contains(&year) {
        return None;
    }
    NaiveDate::from_ymd_opt(year, number(m)?, number(d)?)
}

fn ends_here(rest: &[u8], len: usize) -> bool {
    rest.get(len).is_none_or(|c| !c.is_ascii_digit())
}

/// A date in a file name (without its extension): `YYYY-MM-DD`, `YYYY_MM_DD` (the form of a Google Meet recording's name, seen
/// 2026-12-10), `YYYYMMDD` or `DD-MM-YYYY`, not part of a longer run of digits, a real day of 2000 to 2100. The earliest one found
/// wins; `None` when there is none.
pub(crate) fn date_of(stem: &str) -> Option<NaiveDate> {
    let bytes = stem.as_bytes();
    for i in 0..bytes.len() {
        if i > 0 && bytes[i - 1].is_ascii_digit() {
            continue;
        }
        let rest = &bytes[i..];
        let dashed_year_first = (rest.len() >= 10
            && matches!(rest[4], b'-' | b'_')
            && rest[7] == rest[4]
            && digits(&rest[..4])
            && digits(&rest[5..7])
            && digits(&rest[8..10])
            && ends_here(rest, 10))
        .then(|| real_day(&rest[..4], &rest[5..7], &rest[8..10]))
        .flatten();
        let dashed_year_last = (rest.len() >= 10
            && rest[2] == b'-'
            && rest[5] == b'-'
            && digits(&rest[..2])
            && digits(&rest[3..5])
            && digits(&rest[6..10])
            && ends_here(rest, 10))
        .then(|| real_day(&rest[6..10], &rest[3..5], &rest[..2]))
        .flatten();
        let compact =
            (rest.len() >= 8 && digits(&rest[..8]) && ends_here(rest, 8)).then(|| real_day(&rest[..4], &rest[4..6], &rest[6..8])).flatten();
        if let Some(day) = dashed_year_first.or(dashed_year_last).or(compact) {
            return Some(day);
        }
    }
    None
}

/// The item's time: the date of the file's name at 12:00 UTC when it has one, else the file's modified time, else `now`.
pub(crate) fn item_time(date: Option<NaiveDate>, modified: Option<i64>, now: i64) -> i64 {
    date.and_then(|d| d.and_hms_opt(12, 0, 0)).map(|t| t.and_utc().timestamp()).or(modified).unwrap_or(now)
}

/// The `file:` address of an absolute path.
pub(crate) fn file_url(path: &Path) -> Result<String, String> {
    url::Url::from_file_path(path)
        .map(|u| u.to_string())
        .map_err(|()| "The path cannot be written as a file address; nothing was kept.".to_owned())
}

/// The file name a `file:` address points at; `None` when it is not a `file:` address of a path.
pub(crate) fn file_name_of_url(address: &str) -> Option<String> {
    let parsed = url::Url::parse(address).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    let path = parsed.to_file_path().ok()?;
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// What a file becomes: the item's fields, before the database.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub kind: &'static str,
    pub title: String,
    /// The text kept, at most `max_text` characters.
    pub body: String,
    pub url: String,
    pub at: i64,
    /// The characters the text had before the cut.
    pub total_chars: usize,
    pub kept_chars: usize,
    /// Present for a transcript.
    pub stats: Option<Stats>,
}

/// The item of the file `path` whose decoded content is `decoded`.
pub(crate) fn prepare(
    path: &Path,
    format: Format,
    decoded: &str,
    modified: Option<i64>,
    now: i64,
    max_text: usize,
    max_title: usize,
) -> Result<Prepared, String> {
    let (text, stats) = if format.is_captions() {
        let transcript = parse_captions(decoded);
        (transcript.text, Some(transcript.stats))
    } else {
        (strip_controls(&normalise_newlines(decoded)).trim().to_owned(), None)
    };
    if text.trim().is_empty() {
        return Err(if format.is_captions() {
            "The file holds no cue that could be read; nothing was kept.".to_owned()
        } else {
            "The file holds no text; nothing was kept.".to_owned()
        });
    }
    let (body, total_chars) = cut_chars(&text, max_text);
    let kept_chars = body.chars().count();
    let title = title_of(path, &text, max_title);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Prepared {
        kind: format.kind(),
        title,
        body,
        url: file_url(path)?,
        at: item_time(date_of(&stem), modified, now),
        total_chars,
        kept_chars,
        stats,
    })
}

/// What keeping the item did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Added,
    Updated,
    Unchanged,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn details(p: &Prepared) -> String {
    let mut parts = vec![format!("{} characters", p.kept_chars)];
    if let Some(s) = &p.stats {
        parts.push(plural(s.cues, "cue", "cues"));
        parts.push(if s.speakers > 0 {
            format!("{} of {}", plural(s.turns, "turn", "turns"), plural(s.speakers, "speaker", "speakers"))
        } else {
            plural(s.turns, "turn", "turns")
        });
        if let Some(seconds) = s.seconds.filter(|n| *n > 0) {
            parts.push(format!("{} min", seconds.div_ceil(60)));
        }
    }
    parts.join(", ")
}

/// The reply of `/kb add file`.
pub(crate) fn kept_text(outcome: Outcome, p: &Prepared, file_name: &str, tags: &[String], replacement_chars: usize) -> String {
    let title = crate::knowledge::display(&p.title, MAX_TITLE_SHOWN);
    let title = if title.is_empty() { "(untitled)".to_owned() } else { title };
    let file = crate::knowledge::display(file_name, MAX_NAME_SHOWN);
    let tags = if tags.is_empty() { "none".to_owned() } else { tags.join(", ") };
    let detail = details(p);
    let kind = p.kind;
    let mut text = match outcome {
        Outcome::Added => format!("Kept the {kind} \"{title}\" ({detail}) from {file}; tags: {tags}."),
        Outcome::Updated => format!("Updated the {kind} \"{title}\" ({detail}) from {file}; tags: {tags}."),
        Outcome::Unchanged => {
            format!("The {kind} \"{title}\" from {file} is already kept with the same content ({detail}); nothing changed; tags: {tags}.")
        }
    };
    if p.total_chars > p.kept_chars {
        text.push_str(&format!(" The file had {} characters and the first {} were kept.", p.total_chars, p.kept_chars));
    }
    if replacement_chars > 0 {
        text.push_str(&format!(" {replacement_chars} characters could not be decoded and were kept as U+FFFD."));
    }
    if let Some(s) = &p.stats {
        if s.skipped > 0 {
            text.push_str(&format!(" {} left out (no readable timing line).", plural(s.skipped, "block was", "blocks were")));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[cfg(windows)]
    #[test]
    fn only_a_path_on_a_local_drive_is_read() {
        assert!(on_local_drive(Path::new(r"C:\actas\reunion.txt")));
        assert!(on_local_drive(Path::new("d:/actas/reunion.md")));
        for refused in [
            r"\\server\share\reunion.txt",
            r"\\.\PhysicalDrive0",
            r"\\?\C:\actas\reunion.txt",
            r"\\?\UNC\server\share\a.txt",
            r"\actas\reunion.txt",
            "reunion.txt",
            "",
        ] {
            assert!(!on_local_drive(Path::new(refused)), "{refused:?}");
        }
        let said = read_file(Path::new(r"\\server\share\reunion.txt")).unwrap_err();
        assert!(said.starts_with("Only a file on a drive of this computer"), "{said}");
    }

    fn temp_path(name: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!("casement-kbfiles-{}-{}-{name}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
    }

    fn abs(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    fn prepared(kind: &'static str, title: &str, chars: usize, stats: Option<Stats>) -> Prepared {
        Prepared {
            kind,
            title: title.to_owned(),
            body: "x".repeat(chars),
            url: "file:///x".to_owned(),
            at: 0,
            total_chars: chars,
            kept_chars: chars,
            stats,
        }
    }

    #[test]
    fn a_webvtt_file_becomes_paragraphs_per_speaker_turn() {
        let input = "WEBVTT - Weekly\n\nNOTE this is a note\nspanning lines\n\nSTYLE\n::cue { color: red }\n\n\
            1\n00:00:01.000 --> 00:00:04.000 align:start\n<v Speaker A>Hello team,</v>\n<v Speaker A>welcome.</v>\n\n\
            2\n00:00:04.500 --> 00:00:06.000\n<v Speaker A>Let's start.\n\n\
            3\n00:00:06.000 --> 00:00:08.000\n<v Speaker B>Hi <c.yellow>all</c></v>\n\n\
            4\n00:00:08.000 --> 00:00:09.000\n<v Speaker B>Hi <c.yellow>all</c></v>\n\n\
            5\n00:00:09.xyz --> 00:00:10.000\nbroken\n\n\
            6\n00:00:10.000 --> 00:00:12.000\nSpeaker B: Second point.\n";
        let t = parse_captions(input);
        assert_eq!(t.text, "Speaker A: Hello team, welcome. Let's start.\n\nSpeaker B: Hi all Second point.");
        assert_eq!(t.stats, Stats { cues: 5, turns: 2, speakers: 2, skipped: 1, seconds: Some(12) });
    }

    #[test]
    fn a_subrip_file_with_commas_cue_numbers_hours_and_crlf() {
        let input = "1\r\n00:01,000 --> 00:03,500\r\nSpeaker A: Good morning.\r\n\r\n2\r\n00:03,500 --> 00:05,000\r\nSpeaker A: Agenda first.\r\n\r\n\
            3\r\n01:00:00,000 --> 01:00:02,000\r\n- Yes.\r\n- Agreed.\r\n";
        let t = parse_captions(input);
        assert_eq!(t.text, "Speaker A: Good morning. Agenda first.\n\n- Yes. - Agreed.");
        assert_eq!(t.stats, Stats { cues: 3, turns: 2, speakers: 1, skipped: 0, seconds: Some(3602) });
    }

    #[test]
    fn nothing_readable_gives_nothing() {
        for input in ["", "   \n\n  ", "WEBVTT\n", "\u{feff}WEBVTT\n\nNOTE only a note\n"] {
            let t = parse_captions(input);
            assert_eq!(t, Transcript::default(), "{input:?}");
        }
        let junk = parse_captions("just some words\n\nand more\n");
        assert_eq!(junk.text, "");
        assert_eq!((junk.stats.cues, junk.stats.skipped, junk.stats.seconds), (0, 2, None));
    }

    #[test]
    fn an_arrow_inside_a_cue_is_text() {
        let t = parse_captions("1\n00:00:01.000 --> 00:00:02.000\nUse a --> b for arrows\n");
        assert_eq!(t.text, "Use a --> b for arrows");
        assert_eq!(t.stats.cues, 1);
        assert_eq!(t.stats.skipped, 0);
    }

    #[test]
    fn unlabelled_cues_join_until_a_pause_and_repeats_are_dropped() {
        let input = "1\n00:00:01.000 --> 00:00:02.000\nHello\n\n2\n00:00:02.500 --> 00:00:03.000\nworld\n\n3\n00:00:09.000 --> 00:00:10.000\nLater\n";
        let t = parse_captions(input);
        assert_eq!(t.text, "Hello world\n\nLater");
        assert_eq!((t.stats.turns, t.stats.speakers, t.stats.seconds), (2, 0, Some(10)));
        let rolling = "1\n00:00:01.000 --> 00:00:02.000\nsame line\n\n2\n00:00:02.000 --> 00:00:03.000\nsame line\n\n3\n00:00:03.000 --> 00:00:04.000\nnext line\n";
        let t = parse_captions(rolling);
        assert_eq!(t.text, "same line next line");
        assert_eq!(t.stats.cues, 3);
    }

    #[test]
    fn a_pause_of_exactly_three_seconds_joins_and_one_millisecond_more_does_not() {
        let joined = parse_captions("1\n00:00:01.000 --> 00:00:02.000\na\n\n2\n00:00:05.000 --> 00:00:06.000\nb\n");
        assert_eq!(joined.stats.turns, 1);
        let split = parse_captions("1\n00:00:01.000 --> 00:00:02.000\na\n\n2\n00:00:05.001 --> 00:00:06.000\nb\n");
        assert_eq!(split.stats.turns, 2);
    }

    #[test]
    fn inline_markup_entities_and_stray_angle_brackets() {
        assert_eq!(clean_line("a &lt; b &amp; c"), (None, "a < b & c".to_owned()));
        assert_eq!(clean_line("1 < 2 > 0"), (None, "1 < 2 > 0".to_owned()));
        assert_eq!(clean_line("I <3 you <b>so</b> much"), (None, "I <3 you so much".to_owned()));
        assert_eq!(clean_line("<00:00:01.500>now<i>!</i>"), (None, "now!".to_owned()));
        assert_eq!(clean_line("<v.loud Speaker C>Loud"), (Some("Speaker C".to_owned()), "Loud".to_owned()));
        assert_eq!(clean_line("<v>nobody"), (None, "nobody".to_owned()));
        assert_eq!(clean_line("tab\there\u{1b}x"), (None, "tab here x".to_owned()));
        assert_eq!(clean_line("&amp;lt;"), (None, "&lt;".to_owned()));
        assert_eq!(clean_line("<"), (None, "<".to_owned()));
    }

    #[test]
    fn a_speaker_prefix_needs_a_name_shape() {
        assert_eq!(speaker_prefix("Speaker A: hi"), Some(("Speaker A".to_owned(), "hi".to_owned())));
        assert_eq!(speaker_prefix("lower case: hi"), None);
        assert_eq!(speaker_prefix("One Two Three Four Five: hi"), None);
        assert_eq!(speaker_prefix("Name:"), None);
        assert_eq!(speaker_prefix("Name: "), None);
        assert_eq!(speaker_prefix("See http://x: y"), None);
        assert_eq!(speaker_prefix(&format!("{}: hi", "A".repeat(MAX_PREFIX))).map(|p| p.0.len()), Some(MAX_PREFIX));
        assert_eq!(speaker_prefix(&format!("{}: hi", "A".repeat(MAX_PREFIX + 1))), None);
    }

    #[test]
    fn timing_lines_with_and_without_hours() {
        assert_eq!(parse_timing("00:00:01.000 --> 00:00:04.000"), Some((1_000, 4_000)));
        assert_eq!(parse_timing("00:00:01.000 --> 00:00:04.000 align:start line:0%"), Some((1_000, 4_000)));
        assert_eq!(parse_timing("1:02,500 --> 1:05,000"), Some((62_500, 65_000)));
        assert_eq!(parse_timing("01:00:00.000 --> 02:00:00.500 line:0"), Some((3_600_000, 7_200_500)));
        assert_eq!(parse_timing("100:00:00.000 --> 100:00:01.000"), Some((360_000_000, 360_001_000)));
        assert_eq!(parse_timing("00:00:01 --> 00:00:02"), Some((1_000, 2_000)));
        assert_eq!(parse_timing("00:00:01.5 --> 00:00:02.25"), Some((1_500, 2_250)));
        for bad in [
            "00:00:61.000 --> 00:00:62.000",
            "00:61:00.000 --> 00:62:00.000",
            "abc --> def",
            "00:00:01.000 -> 00:00:02.000",
            "",
            "--> 00:00:01.000",
            "00:00:01.000 -->",
            "00:00:01.0x0 --> 00:00:02.000",
            "99999999999:00:00.000 --> 00:00:02.000",
            "1:2:3:4 --> 00:00:02.000",
            "5 --> 6",
        ] {
            assert_eq!(parse_timing(bad), None, "{bad}");
        }
    }

    #[test]
    fn titles_come_from_the_heading_or_the_file_name() {
        assert_eq!(title_of(Path::new("notes_2026-12-10.md"), "intro\n# Weekly  sync\n\ntext", 300), "Weekly sync");
        assert_eq!(title_of(Path::new("notes_2026-12-10.md"), "no heading here", 300), "notes 2026 12 10");
        assert_eq!(title_of(Path::new("notes_2026-12-10.md"), "#NoSpace\n#  \n", 300), "notes 2026 12 10");
        assert_eq!(title_of(Path::new("notes.txt"), "# Heading in a txt", 300), "notes");
        assert_eq!(title_of(Path::new("A.MD"), "# Upper", 300), "Upper");
        assert_eq!(title_of(Path::new(&format!("{}.vtt", "a".repeat(400))), "", 300).chars().count(), 300);
        assert_eq!(title_of(Path::new("x.md"), &format!("# {}", "b".repeat(400)), 300).chars().count(), 300);
        assert_eq!(title_of(Path::new(".txt"), "", 300), ".txt".chars().take(300).collect::<String>());
        let meet = "Weekly sync - Validação do fluxo - 2026_09_17 16_16 GMT-03_00 - Recording";
        assert_eq!(title_of(Path::new(&format!("{meet}.mp4")), "# Knowledge Base", 300), "Weekly sync Validação do fluxo");
        assert_eq!(meet_name(meet), "Weekly sync - Validação do fluxo");
        assert_eq!(meet_name("Daily - 2026_09_01 10_58 GMT-03_00 - Anotações do Gemini"), "Daily");
        for whole in
            ["", " - 2026_09_17 16_16 GMT-03_00 - Recording", "Daily - 2026_09_01 10_58", "Daily - 2026-09-01 10_58 GMT-03_00", "a - b"]
        {
            assert_eq!(meet_name(whole), whole, "{whole}");
        }
    }

    #[test]
    fn a_date_in_a_file_name_is_found_and_checked() {
        let ymd = |y, m, d| NaiveDate::from_ymd_opt(y, m, d);
        assert_eq!(date_of("acta_2026-12-10"), ymd(2026, 12, 10));
        assert_eq!(date_of("20261210_reunion"), ymd(2026, 12, 10));
        assert_eq!(date_of("reunion 10-12-2026 final"), ymd(2026, 12, 10));
        assert_eq!(date_of("2026-02-29"), None);
        assert_eq!(date_of("2024-02-29"), ymd(2024, 2, 29));
        assert_eq!(date_of("Weekly sync - 2026_09_17 16_16 GMT-03_00 - Recording"), ymd(2026, 9, 17));
        assert_eq!(date_of("2026_09-17"), None);
        assert_eq!(date_of("2026_02_30"), None);
        for none in
            ["2026-13-40", "31-02-2026", "no date", "", "v12345678", "120261210", "2026121", "1999-01-01", "2101-01-01", "2026-12-100"]
        {
            assert_eq!(date_of(none), None, "{none}");
        }
        assert_eq!(date_of("2026-13-40 then 2026-01-02"), ymd(2026, 1, 2));
    }

    #[test]
    fn the_time_of_an_item() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 10);
        let noon = day.and_then(|d| d.and_hms_opt(12, 0, 0)).map(|t| t.and_utc().timestamp()).unwrap();
        assert_eq!(item_time(day, Some(5), 9), noon);
        assert_eq!(item_time(None, Some(5), 9), 5);
        assert_eq!(item_time(None, None, 9), 9);
    }

    #[test]
    fn the_extension_decides_the_format() {
        for (name, format) in [
            ("a.txt", Format::Text),
            ("a.MD", Format::Markdown),
            ("a.Vtt", Format::Vtt),
            ("dir/a.b.srt", Format::Srt),
            ("a.docx", Format::Docx),
            ("a.DOCX", Format::Docx),
            ("dir/a - Anotações do Gemini.DocX", Format::Docx),
        ] {
            assert_eq!(format_of(Path::new(name)).unwrap(), format, "{name}");
        }
        assert_eq!(Format::Markdown.kind(), "minutes");
        assert_eq!(Format::Docx.kind(), "minutes");
        assert_eq!(Format::Srt.kind(), "transcript");
        for bad in ["a.pdf", "a.doc", "a.docx.exe", "a.mp4", "a", "a.", ".txt", "a.txt.exe", "a.vtt "] {
            let e = format_of(Path::new(bad)).unwrap_err();
            assert!(e.contains(".txt, .md, .docx, .vtt and .srt") && e.contains("video and other documents come later"), "{bad}: {e}");
        }
    }

    /// A ZIP built in memory from `(name, content)` entries.
    fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        use std::io::Write;
        let mut bytes = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
            let options = zip::write::SimpleFileOptions::default();
            for (name, data) in entries {
                zip.start_file(*name, options).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        bytes
    }

    #[test]
    fn word_paragraphs_become_lines_and_runs_are_joined() {
        let two = "<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p><w:p><w:r><w:t>World</w:t></w:r></w:p></w:body></w:document>";
        assert_eq!(word_xml_text(two), "Hello\nWorld\n");
        let runs = r#"<w:p><w:r><w:t xml:space="preserve">Hello </w:t></w:r><w:r><w:t>big</w:t></w:r><w:r><w:t xml:space="preserve"> world</w:t></w:r></w:p>"#;
        assert_eq!(word_xml_text(runs), "Hello big world\n");
        assert_eq!(word_xml_text("<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>"), "a\tb\nc\n");
        assert_eq!(
            word_xml_text(r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#),
            "x\n"
        );
        assert_eq!(word_xml_text(r#"<w:p><w:r><w:br w:type="page"/><w:t>y</w:t></w:r></w:p>"#), "\ny\n");
    }

    #[test]
    fn word_text_outside_w_t_is_dropped_and_blank_runs_are_collapsed() {
        assert_eq!(word_xml_text("<w:p>outside<w:r><w:t>in</w:t></w:r>tail</w:p>"), "in\n");
        assert_eq!(word_xml_text("<w:p><w:instrText>FIELD</w:instrText><w:delText>gone</w:delText><w:t/>x</w:p>"), "");
        assert_eq!(word_xml_text("<w:p><w:t>x   </w:t></w:p>"), "x\n");
        let gaps = "<w:p><w:t>a</w:t></w:p><w:p></w:p><w:p></w:p><w:p></w:p><w:p><w:t>b</w:t></w:p>";
        assert_eq!(word_xml_text(gaps), "a\n\nb\n");
        assert_eq!(word_xml_text(""), "");
        assert_eq!(word_xml_text("no tags at all"), "");
        assert_eq!(word_xml_text("<w:p><w:t>cut"), "cut");
        assert_eq!(word_xml_text("<w:p><w:t>kept</w:t><w:t"), "kept");
    }

    #[test]
    fn word_entities_are_decoded_and_unknown_ones_stay() {
        let xml = "<w:t>a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos; &#233; &#x2014; &#XE9; &nbsp; &#xZZ; &#; &</w:t>";
        assert_eq!(word_xml_text(xml), "a & b <c> \"d\" 'e' \u{e9} \u{2014} \u{e9} &nbsp; &#xZZ; &#; &");
        // A long run of `&` with no `;` stays as written (and is scanned in linear time); an entity just past the window is kept.
        let run = "&".repeat(200_000);
        let mut out = String::new();
        push_decoded(&mut out, &run);
        assert_eq!(out, run);
        let mut out = String::new();
        push_decoded(&mut out, &format!("&{};", "a".repeat(MAX_ENTITY + 1)));
        assert_eq!(out, format!("&{};", "a".repeat(MAX_ENTITY + 1)));
        assert_eq!(word_xml_text("<w:t>&amp;lt;</w:t>"), "&lt;");
        assert_eq!(word_xml_text("<w:t>&#1114112; &#99999999999;</w:t>"), "&#1114112; &#99999999999;");
        assert_eq!(word_xml_text("<w:t>caf\u{e9} &averyverylongname;</w:t>"), "caf\u{e9} &averyverylongname;");
    }

    #[test]
    fn a_word_file_is_unpacked_from_its_document_entry_only() {
        let xml = "<w:p><w:r><w:t>Resumo</w:t></w:r></w:p><w:p><w:r><w:t>Pr\u{f3}ximas etapas</w:t></w:r></w:p>";
        let good = zip_of(&[
            ("word/media/image1.png", b"\x89PNG".to_vec()),
            ("word/document.xml", xml.as_bytes().to_vec()),
            ("word/other.xml", b"<w:t>x</w:t>".to_vec()),
        ]);
        assert_eq!(docx_text(&good).unwrap(), "Resumo\nPr\u{f3}ximas etapas\n");
        let none = zip_of(&[("word/styles.xml", b"<w:t>x</w:t>".to_vec()), ("word/media/a.png", b"x".to_vec())]);
        assert_eq!(docx_text(&none).unwrap_err(), "The Word file holds no document text; nothing was kept.");
        assert!(docx_text(b"this is not a zip file at all").unwrap_err().contains("not a readable Word document"));
        assert!(docx_text(b"").unwrap_err().contains("not a readable Word document"));
        let empty = zip_of(&[("word/document.xml", Vec::new())]);
        assert_eq!(docx_text(&empty).unwrap(), "");
    }

    #[test]
    fn a_word_document_entry_over_the_limit_is_refused_by_its_real_size() {
        let at_limit = vec![b' '; usize::try_from(MAX_DOCX_XML).unwrap()];
        assert_eq!(docx_text(&zip_of(&[("word/document.xml", at_limit)])).unwrap(), "");
        let past = vec![b' '; usize::try_from(MAX_DOCX_XML).unwrap() + 1];
        let refused = docx_text(&zip_of(&[("word/document.xml", past)])).unwrap_err();
        assert!(refused.contains("16777216"), "{refused}");
    }

    #[test]
    fn the_word_file_size_limit_at_the_edge() {
        assert!(check_docx_size(0).unwrap_err().contains("empty"));
        assert!(check_docx_size(1).is_ok());
        assert!(check_docx_size(MAX_DOCX_BYTES).is_ok());
        assert_eq!(MAX_DOCX_BYTES, 33_554_432);
        let e = check_docx_size(MAX_DOCX_BYTES + 1).unwrap_err();
        assert!(e.contains("33554433") && e.contains("33554432") && e.contains("Word file"), "{e}");
        assert_eq!(DOCX_READ_LIMIT, MAX_DOCX_BYTES + 1);
    }

    #[test]
    fn a_word_file_is_read_as_minutes_and_gets_the_meet_title() {
        let xml = "<w:p><w:r><w:t>Notes</w:t></w:r></w:p><w:p><w:r><w:t>Decision: ship</w:t></w:r></w:p>";
        let path = temp_path("Weekly - 2026_09_17 16_16 GMT-03_00 - Anota\u{e7}\u{f5}es do Gemini.docx");
        std::fs::write(&path, zip_of(&[("word/document.xml", xml.as_bytes().to_vec())])).unwrap();
        let read = read_file(&path);
        std::fs::remove_file(&path).unwrap();
        let read = read.unwrap();
        assert_eq!((read.format, read.replacement_chars, read.text.as_str()), (Format::Docx, 0, "Notes\nDecision: ship\n"));
        assert!(read.modified.is_some());
        let named = abs("Weekly - 2026_09_17 16_16 GMT-03_00 - Anota\u{e7}\u{f5}es do Gemini.docx");
        let p = prepare(&named, Format::Docx, &read.text, read.modified, 9, 400_000, 300).unwrap();
        assert_eq!((p.kind, p.title.as_str(), p.body.as_str(), p.stats), ("minutes", "Weekly", "Notes\nDecision: ship", None));
        assert_eq!(p.at, item_time(NaiveDate::from_ymd_opt(2026, 9, 17), None, 0));
        let bad = temp_path("broken.docx");
        std::fs::write(&bad, b"not a zip").unwrap();
        let refused = read_file(&bad);
        std::fs::remove_file(&bad).unwrap();
        assert!(refused.unwrap_err().contains("not a readable Word document"));
    }

    #[test]
    fn the_size_limit_at_the_edge() {
        assert!(check_size(0).unwrap_err().contains("empty"));
        assert!(check_size(1).is_ok());
        assert!(check_size(MAX_FILE_BYTES).is_ok());
        assert_eq!(MAX_FILE_BYTES, 8_388_608);
        let e = check_size(MAX_FILE_BYTES + 1).unwrap_err();
        assert!(e.contains("8388609") && e.contains("8388608"), "{e}");
        assert_eq!(READ_LIMIT, MAX_FILE_BYTES + 1);
    }

    #[test]
    fn the_arguments_of_add_file_are_split() {
        assert_eq!(file_arguments("file C:\\x y.txt #a"), Some("C:\\x y.txt #a"));
        assert_eq!(file_arguments("  ARCHIVO   C:\\x.txt"), Some("C:\\x.txt"));
        assert_eq!(file_arguments("File"), Some(""));
        assert_eq!(file_arguments("filex a.txt"), None);
        assert_eq!(file_arguments("@app #t"), None);
        assert_eq!(file_arguments("#t"), None);
        assert_eq!(file_arguments(""), None);

        assert_eq!(split_path(r"C:\a b\c.txt"), Some((r"C:\a b\c.txt".to_owned(), "")));
        assert_eq!(split_path(r"C:\a b\c.txt #one #two"), Some((r"C:\a b\c.txt".to_owned(), "#one #two")));
        assert_eq!(split_path(r#""C:\a b\c.txt" #one"#), Some((r"C:\a b\c.txt".to_owned(), "#one")));
        assert_eq!(split_path(r#""C:\a b\c #1.txt""#), Some((r"C:\a b\c #1.txt".to_owned(), "")));
        assert_eq!(split_path(r"C:\a#b.txt"), Some((r"C:\a#b.txt".to_owned(), "")));
        assert_eq!(split_path(r#""C:\a.txt"junk"#), Some((r"C:\a.txt".to_owned(), "junk")));
        for none in ["", "   ", "#tag", r#""C:\a.txt"#, r#""""#, r#""  " #t"#] {
            assert_eq!(split_path(none), None, "{none}");
        }
    }

    #[test]
    fn the_file_address_is_built_and_read_back() {
        let path = abs("a b.txt");
        let url = file_url(&path).unwrap();
        assert!(url.starts_with("file:///") && url.ends_with("a%20b.txt"), "{url}");
        assert_eq!(file_name_of_url(&url).as_deref(), Some("a b.txt"));
        assert_eq!(file_name_of_url("https://a.example/x.txt"), None);
        assert_eq!(file_name_of_url("not a url"), None);
        assert!(file_url(Path::new("relative.txt")).is_err());
    }

    #[test]
    fn reading_refuses_what_is_not_an_absolute_existing_regular_file_of_the_right_size() {
        assert!(read_file(Path::new("relative.txt")).unwrap_err().contains("absolute"));
        assert!(read_file(&abs("casement-kbfiles-none.pdf")).unwrap_err().contains("video and other documents"));
        assert!(read_file(&abs("casement-kbfiles-missing.txt")).unwrap_err().contains("does not exist"));
        let dir = temp_path("dir.txt");
        std::fs::create_dir(&dir).unwrap();
        let refused = read_file(&dir).unwrap_err();
        std::fs::remove_dir(&dir).unwrap();
        assert!(refused.contains("not a regular file"), "{refused}");
        let empty = temp_path("empty.txt");
        std::fs::write(&empty, b"").unwrap();
        let refused = read_file(&empty).unwrap_err();
        std::fs::remove_file(&empty).unwrap();
        assert!(refused.contains("empty"), "{refused}");
    }

    #[test]
    fn reading_decodes_legacy_bytes_and_normalises_line_ends() {
        let path = temp_path("legacy.txt");
        std::fs::write(&path, b"Reuni\xf3n\r\nsegunda l\xednea\r\n").unwrap();
        let read = read_file(&path);
        std::fs::remove_file(&path).unwrap();
        let read = read.unwrap();
        assert_eq!(read.format, Format::Text);
        assert!(read.text.starts_with("Reuni"), "{:?}", read.text.len());
        assert!(!read.text.contains('\r'));
        assert!(read.modified.is_some());
        let utf8 = temp_path("utf8.md");
        std::fs::write(&utf8, "\u{feff}# T\r\nline".as_bytes()).unwrap();
        let read = read_file(&utf8);
        std::fs::remove_file(&utf8).unwrap();
        assert_eq!(read.unwrap().text, "# T\nline");
    }

    #[test]
    fn text_files_keep_their_text_and_captions_become_a_transcript() {
        let txt = abs("2026-12-10_sync.txt");
        let p = prepare(&txt, Format::Text, "  line one\r\nline two\r\n\u{1b}", Some(7), 9, 400_000, 300).unwrap();
        assert_eq!((p.kind, p.body.as_str(), p.kept_chars, p.total_chars), ("minutes", "line one\nline two", 17, 17));
        assert_eq!(p.title, "2026 12 10 sync");
        assert_eq!(p.at, item_time(NaiveDate::from_ymd_opt(2026, 12, 10), None, 0));
        assert_eq!(p.stats, None);
        assert!(p.url.starts_with("file:///"));

        let vtt = abs("sync.vtt");
        let p = prepare(&vtt, Format::Vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello\n", Some(7), 9, 400_000, 300).unwrap();
        assert_eq!((p.kind, p.body.as_str(), p.at), ("transcript", "Hello", 7));
        assert_eq!(p.stats.map(|s| s.cues), Some(1));
        let p = prepare(&vtt, Format::Vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello\n", None, 9, 400_000, 300).unwrap();
        assert_eq!(p.at, 9);
    }

    #[test]
    fn nothing_to_keep_is_refused_and_the_text_is_cut_at_the_limit() {
        let path = abs("a.txt");
        assert!(prepare(&path, Format::Text, " \r\n\t ", None, 0, 10, 300).unwrap_err().contains("no text"));
        assert!(prepare(&abs("a.srt"), Format::Srt, "no cues here", None, 0, 10, 300).unwrap_err().contains("no cue"));
        let at_limit = prepare(&path, Format::Text, &"x".repeat(10), None, 0, 10, 300).unwrap();
        assert_eq!((at_limit.kept_chars, at_limit.total_chars), (10, 10));
        let past = prepare(&path, Format::Text, &"x".repeat(11), None, 0, 10, 300).unwrap();
        assert_eq!((past.kept_chars, past.total_chars, past.body.len()), (10, 11, 10));
        let multibyte = prepare(&path, Format::Text, &"é".repeat(11), None, 0, 10, 300).unwrap();
        assert_eq!((multibyte.kept_chars, multibyte.body.chars().count()), (10, 10));
        assert_eq!(cut_chars("", 0), (String::new(), 0));
    }

    #[test]
    fn the_sentences() {
        let stats = Stats { cues: 3, turns: 2, speakers: 2, skipped: 0, seconds: Some(90) };
        let t = prepared("transcript", "Weekly", 120, Some(stats));
        assert_eq!(
            kept_text(Outcome::Added, &t, "weekly.vtt", &tags(&["a", "b"]), 0),
            "Kept the transcript \"Weekly\" (120 characters, 3 cues, 2 turns of 2 speakers, 2 min) from weekly.vtt; tags: a, b."
        );
        assert!(kept_text(Outcome::Updated, &t, "weekly.vtt", &[], 0).starts_with("Updated the transcript \"Weekly\" ("));
        let m = prepared("minutes", "Acta", 50, None);
        assert_eq!(kept_text(Outcome::Added, &m, "acta.md", &[], 0), "Kept the minutes \"Acta\" (50 characters) from acta.md; tags: none.");
        assert_eq!(
            kept_text(Outcome::Unchanged, &m, "acta.md", &[], 0),
            "The minutes \"Acta\" from acta.md is already kept with the same content (50 characters); nothing changed; tags: none."
        );
        let one = prepared("transcript", "", 5, Some(Stats { cues: 1, turns: 1, speakers: 1, skipped: 0, seconds: Some(60) }));
        let text = kept_text(Outcome::Added, &one, "a\u{0}.srt", &[], 0);
        assert_eq!(text, "Kept the transcript \"(untitled)\" (5 characters, 1 cue, 1 turn of 1 speaker, 1 min) from a .srt; tags: none.");
        let none = prepared("transcript", "T", 5, Some(Stats { cues: 2, turns: 1, speakers: 0, skipped: 0, seconds: None }));
        assert!(kept_text(Outcome::Added, &none, "a.srt", &[], 0).contains("(5 characters, 2 cues, 1 turn)"));
        let zero = prepared("transcript", "T", 5, Some(Stats { cues: 2, turns: 1, speakers: 0, skipped: 0, seconds: Some(0) }));
        assert!(!kept_text(Outcome::Added, &zero, "a.srt", &[], 0).contains("min"));
        let mut cut = prepared("minutes", "Acta", 400, None);
        cut.total_chars = 900;
        let text = kept_text(Outcome::Added, &cut, "acta.md", &[], 3);
        assert!(text.contains(" The file had 900 characters and the first 400 were kept."), "{text}");
        assert!(text.ends_with(" 3 characters could not be decoded and were kept as U+FFFD."), "{text}");
        let skipped = prepared("transcript", "T", 5, Some(Stats { cues: 1, turns: 1, speakers: 0, skipped: 2, seconds: None }));
        assert!(kept_text(Outcome::Added, &skipped, "a.srt", &[], 0).ends_with(" 2 blocks were left out (no readable timing line)."));
    }
}
