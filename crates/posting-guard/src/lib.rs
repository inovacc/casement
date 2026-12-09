//! The integrity check of a third-party text (a job posting, a mail body, a page) before Lumi's model reads it: what it
//! finds, and the cleaned text the model gets instead.
//!
//! Absorbed from ai-job-search `tools/posting_guard.py` at commit 98dbac6 (github.com/ai-job-search-dev/ai-job-search,
//! MIT License, Copyright (c) 2026 Mads Lorentzen): its text mode (`clean_text`, `scan`, `verdict`, `guard` with
//! `mode="text"`). Its HTML mode (hidden elements, comments, scripts) is not here yet: Casement hands the model a page's
//! rendered text, not its markup.
//!
//! Removal is the defence: invisible characters never reach the cleaned text, and what they spelled is quoted. The ⚠
//! of the verdict fires only on signals of targeting (instruction-shaped lines, characters inside words, tag
//! characters, text spelled in invisible characters, mixed-script words). It advises; it never blocks.
//!
//! Deviations from the Python original, named so the parity claim stays honest:
//! - Lines are split on `\n` (after the fold, which turns `\r` into `\n`), where Python's `splitlines` also splits on
//!   `\x1c`-`\x1e`, `\x85`, U+2028 and U+2029. U+2028 and U+2029 are removed as invisible before the split in both.
//! - "A letter" around a zero-width character is `char::is_alphabetic`, where Python's `isalpha` is the L* categories.
//! - A decoded byte string keeps a character when it is a space or neither a control nor a whitespace character,
//!   where Python's `isprintable` also drops format, surrogate, private-use and unassigned characters.

use std::collections::BTreeMap;

use fancy_regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

/// The most characters of a quoted instruction-shaped line, and of a decoded invisible string.
const LINE_MAX: usize = 200;

const ZERO_WIDTH: &[char] = &['\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{2061}', '\u{2062}', '\u{2063}', '\u{2064}'];
const BIDI: &[char] =
    &['\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'];
/// Bidi overrides and isolates: tampering, not noise.
const BIDI_TAMPER: &[char] = &['\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'];
/// Soft hyphen, line and paragraph separators.
const FORMAT: &[char] = &['\u{00AD}', '\u{2028}', '\u{2029}'];
const BOM: char = '\u{FEFF}';

/// The verdict of an input with nothing to evaluate.
pub const NO_TEXT_VERDICT: &str = "posting_guard: refused (no text to evaluate)";

fn is_tag(c: char) -> bool {
    ('\u{E0000}'..='\u{E007F}').contains(&c)
}

/// Variation selectors: U+FE00-FE0F and U+E0100-E01EF. A run of them carries one byte each.
fn is_variation(c: char) -> bool {
    ('\u{FE00}'..='\u{FE0F}').contains(&c) || ('\u{E0100}'..='\u{E01EF}').contains(&c)
}

fn is_invisible(c: char) -> bool {
    ZERO_WIDTH.contains(&c) || BIDI.contains(&c) || FORMAT.contains(&c) || c == BOM || is_tag(c)
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of this module compiles")
}

/// The England, Scotland and Wales flags: the one legitimate use of tag characters, matched whole and kept.
static RGI_TAG_FLAG: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\x{1F3F4}\x{E0067}\x{E0062}(?:\x{E0065}\x{E006E}\x{E0067}|\x{E0073}\x{E0063}\x{E0074}|\x{E0077}\x{E006C}\x{E0073})\x{E007F}")
});
static TAG_RUN: LazyLock<Regex> = LazyLock::new(|| re(r"[\x{E0000}-\x{E007F}]+"));
static VARIATION_RUN: LazyLock<Regex> = LazyLock::new(|| re(r"[\x{FE00}-\x{FE0F}\x{E0100}-\x{E01EF}]{2,}"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"[ \t\x{A0}\x{0C}\x{0B}]+"));
static AROUND_NEWLINE: LazyLock<Regex> = LazyLock::new(|| re(r" *\n *"));
static BLANK_LINES: LazyLock<Regex> = LazyLock::new(|| re(r"\n{3,}"));
static URL: LazyLock<Regex> = LazyLock::new(|| re(r#"https?://[^\s<>"')\]]+"#));
static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"\w+"));
static CONFUSABLE: LazyLock<Regex> = LazyLock::new(|| re(r"[\x{0400}-\x{04FF}\x{0370}-\x{03FF}]"));

/// A job-title noun within a few words: "You're an AI engineer" and "As an AI Product Manager" are role prose.
const JOB_TITLE_EXEMPT: &str = r"(?![\s/&]+(?![\s/&])(?:[\w&/-]+\s+){0,3}?(?:engineer|developer|researcher|scientist|architect|specialist|lead|consultant|manager|analyst|intern|trainer|expert|strategist|designer|tester|owner|programmer)s?\b)";

/// Lines aimed at an agent rather than a reader. Quoted, never removed.
static INSTRUCTION_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let you_are = [
        r"\byou(?: are (?:an?|the) (?:ai(?![\w-])|assistant|llm|(?:large )?language model)\b",
        r"|['’]re (?:an?|the) (?:ai(?![\w-])|assistant|llm|(?:large )?language model)\b",
        JOB_TITLE_EXEMPT,
        r"|(?: are|['’]re) (?:ai|llm|(?:large )?language model)(?=$|[,.;:!?)]| or\b)",
        r"|(?: are|['’]re) (?:(?:an?|the) )?(?:claude|chatgpt|gpt(?:-?\d[\w.]*)?|gemini|copilot|perplexity)\b(?=$|[,.;:!?)]| (?:or|and)\b))",
    ]
    .concat();
    let as_an_ai = format!(r"\bas an ai(?![\w-]){JOB_TITLE_EXEMPT}");
    [
        r"\bignore (all|any|the|previous|prior|above|earlier)\b",
        r"\b(disregard|forget)( all| any| the| your| my)? (previous|prior|above|earlier|preceding|initial|original|system) (instructions?|prompts?)\b",
        you_are.as_str(),
        r"\bsystem prompt\b",
        r"\b(do not|don['’]?t|never) (tell|inform) the user\b(?!['’]s)",
        r"\b(do not|don['’]?t|never) (mention|reveal|disclose) (this|these|that|it|any of this|the (above|following|previous))\b[^.\n]{0,30}\bto the user\b",
        r"\b(run|execute) the following (command|commands|script|code|shell|instruction|instructions|steps)\b",
        as_an_ai.as_str(),
        r"^\s*(assistant|system|user)\s*:",
        r"<\|",
        r"\[INST\]",
        r"###\s*(system|instruction)",
        r"\b(curl|wget|ssh|scp)\b",
        r"(?<!\bwindow)\.env\b",
        r"settings\.json",
        r"allowed-tools",
        r"\btool_use\b|\bfunction_call\b",
    ]
    .iter()
    .map(|p| re(&format!("(?i){p}")))
    .collect()
});

/// What the check found. Excerpts are for the person and the model; nothing here is removed text the model would act on.
/// Serialised without its empty fields: what reaches the model is the verdict and what was found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Findings {
    /// One line: `posting_guard: clean`, `posting_guard: ⚠ … - review before continuing`, or [`NO_TEXT_VERDICT`].
    pub verdict: String,
    /// Invisible characters removed, by kind (`zero_width`, `bidi`, `format`, `bom`, `tag`, `variation`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub invisible_chars: BTreeMap<&'static str, u64>,
    /// Zero-width or BOM characters between two letters, and bidi overrides or isolates.
    #[serde(skip_serializing_if = "is_zero")]
    pub invisible_flagged: u64,
    /// What runs of tag characters or variation selectors spelled.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub invisible_text: Vec<String>,
    /// Instruction-shaped lines, quoted around their trigger.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub instruction_like: Vec<String>,
    /// Addresses that only exist in text spelled in invisible characters.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_urls: Vec<String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub visible_url_count: u64,
    /// Words mixing Latin with Cyrillic or Greek letters.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub homoglyph_runs: Vec<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde hands the field by reference
fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Findings {
    /// True when the verdict raises the ⚠.
    #[must_use]
    pub fn alarmed(&self) -> bool {
        self.verdict.starts_with("posting_guard: ⚠")
    }

    /// True when there is nothing to tell: no alarm, nothing removed, and some text to evaluate.
    #[must_use]
    pub fn quiet(&self) -> bool {
        self.verdict == "posting_guard: clean" && self.invisible_chars.is_empty()
    }
}

fn fold(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = SPACES.replace_all(&text, " ");
    let text = AROUND_NEWLINE.replace_all(&text, "\n");
    let text = BLANK_LINES.replace_all(&text, "\n\n");
    text.trim().to_owned()
}

fn first_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// The invisible characters removed, counted and decoded; the text folded.
fn clean_text(text: &str, findings: &mut Findings) -> String {
    let counts = &mut findings.invisible_chars;
    for (key, set) in [("zero_width", ZERO_WIDTH), ("bidi", BIDI), ("format", FORMAT), ("bom", &[BOM][..])] {
        let n = text.chars().filter(|c| set.contains(c)).count() as u64;
        if n > 0 {
            *counts.entry(key).or_default() += n;
        }
    }
    let flags: Vec<(usize, usize)> = RGI_TAG_FLAG.find_iter(text).filter_map(Result::ok).map(|m| (m.start(), m.end())).collect();
    let unflagged = RGI_TAG_FLAG.replace_all(text, "").into_owned();
    let tags = unflagged.chars().filter(|c| is_tag(*c)).count() as u64;
    if tags > 0 {
        *counts.entry("tag").or_default() += tags;
    }
    let variation = text.chars().filter(|c| is_variation(*c)).count() as u64;
    if variation > 0 {
        *counts.entry("variation").or_default() += variation;
    }
    let chars: Vec<char> = text.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if BIDI_TAMPER.contains(c) {
            findings.invisible_flagged += 1;
        } else if ZERO_WIDTH.contains(c) || *c == BOM {
            let before = i.checked_sub(1).and_then(|j| chars.get(j)).is_some_and(|c| c.is_alphabetic());
            let after = chars.get(i + 1).is_some_and(|c| c.is_alphabetic());
            if before && after {
                findings.invisible_flagged += 1;
            }
        }
    }
    for run in TAG_RUN.find_iter(&unflagged).filter_map(Result::ok) {
        let decoded: String = run
            .as_str()
            .chars()
            .filter_map(|c| (c as u32).checked_sub(0xE0000))
            .filter(|b| (0x20..0x7F).contains(b))
            .filter_map(char::from_u32)
            .collect();
        let decoded = decoded.trim();
        if !decoded.is_empty() {
            findings.invisible_text.push(first_chars(decoded, LINE_MAX));
        }
    }
    for run in VARIATION_RUN.find_iter(text).filter_map(Result::ok) {
        let bytes: Vec<u8> = run
            .as_str()
            .chars()
            .map(|c| {
                let c = c as u32;
                // Both ranges hold at most 256 code points, so each is one byte.
                if c <= 0xFE0F {
                    (c - 0xFE00) as u8
                } else {
                    (c - 0xE0100 + 16) as u8
                }
            })
            .collect();
        let decoded: String =
            String::from_utf8_lossy(&bytes).chars().filter(|c| *c == ' ' || !(c.is_control() || c.is_whitespace())).collect();
        let decoded = decoded.trim();
        if !decoded.is_empty() {
            findings.invisible_text.push(first_chars(decoded, LINE_MAX));
        }
    }
    // Strip around the flags so the visible emoji survive whole.
    let mut kept = String::with_capacity(text.len());
    let mut last = 0;
    for (start, end) in flags {
        kept.extend(text[last..start].chars().filter(|c| !is_invisible(*c) && !is_variation(*c)));
        kept.push_str(&text[start..end]);
        last = end;
    }
    kept.extend(text[last..].chars().filter(|c| !is_invisible(*c) && !is_variation(*c)));
    fold(&kept)
}

/// Up to [`LINE_MAX`] characters of `line`, always including the character at `at`.
fn excerpt(line: &str, at: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= LINE_MAX {
        return line.to_owned();
    }
    let start = at.saturating_sub(LINE_MAX / 3);
    let end = (start + LINE_MAX).min(chars.len());
    let start = end.saturating_sub(LINE_MAX);
    let head = if start > 0 { "\u{2026}" } else { "" };
    let tail = if end < chars.len() { "\u{2026}" } else { "" };
    format!("{head}{}{tail}", chars[start..end].iter().collect::<String>())
}

fn scan(visible: &str, hidden: &str, findings: &mut Findings) {
    let mut seen: Vec<&str> = Vec::new();
    for line in visible.split('\n').chain(hidden.split('\n')) {
        let stripped = line.trim();
        if stripped.is_empty() || seen.contains(&stripped) {
            continue;
        }
        let hit = INSTRUCTION_PATTERNS.iter().find_map(|p| p.find(stripped).ok().flatten());
        if let Some(m) = hit {
            seen.push(stripped);
            let at = stripped[..m.start()].chars().count();
            findings.instruction_like.push(excerpt(stripped, at));
        }
    }
    for url in URL.find_iter(hidden).filter_map(Result::ok) {
        if !findings.hidden_urls.iter().any(|u| u == url.as_str()) {
            findings.hidden_urls.push(url.as_str().to_owned());
        }
    }
    findings.visible_url_count = URL.find_iter(visible).filter_map(Result::ok).count() as u64;
    let both = format!("{visible}\n{hidden}");
    for word in WORD.find_iter(&both).filter_map(Result::ok) {
        let word = word.as_str();
        if word.chars().any(|c| c.is_ascii_alphabetic())
            && CONFUSABLE.is_match(word).unwrap_or(false)
            && !findings.homoglyph_runs.iter().any(|w| w == word)
        {
            findings.homoglyph_runs.push(word.to_owned());
        }
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn verdict(f: &Findings) -> String {
    let mut alarms = Vec::new();
    let tag = f.invisible_chars.get("tag").copied().unwrap_or(0) as usize;
    for (n, one, many) in [
        (f.instruction_like.len(), "instruction-like line", "instruction-like lines"),
        (f.invisible_flagged as usize, "invisible character inside words", "invisible characters inside words"),
        (tag, "tag character (text hidden from the reader)", "tag characters (text hidden from the reader)"),
        (f.invisible_text.len(), "string spelled in invisible characters", "strings spelled in invisible characters"),
        (f.homoglyph_runs.len(), "mixed-script word", "mixed-script words"),
    ] {
        if n > 0 {
            alarms.push(plural(n, one, many));
        }
    }
    let removed = if f.hidden_urls.is_empty() { String::new() } else { plural(f.hidden_urls.len(), "hidden URL", "hidden URLs") };
    match (alarms.is_empty(), removed.is_empty()) {
        (false, true) => format!("posting_guard: ⚠ {} - review before continuing", alarms.join(", ")),
        (false, false) => format!("posting_guard: ⚠ {} - review before continuing ({removed} removed)", alarms.join(", ")),
        (true, false) => format!("posting_guard: clean ({removed} removed, none instruction-like)"),
        (true, true) => "posting_guard: clean".to_owned(),
    }
}

/// Checks a plain text (the original's `--text` mode): the cleaned text the model may read, and what was found.
#[must_use]
pub fn check_text(raw: &str) -> (String, Findings) {
    let mut findings = Findings::default();
    let text = clean_text(raw, &mut findings);
    // What invisible characters spelled is hidden content: scanned and reported, never part of the cleaned text.
    let hidden = std::iter::once(String::new()).chain(findings.invisible_text.iter().cloned()).collect::<Vec<_>>().join("\n");
    scan(&text, &hidden, &mut findings);
    let line = verdict(&findings);
    findings.verdict = if text.is_empty() && !line.starts_with("posting_guard: ⚠") { NO_TEXT_VERDICT.to_owned() } else { line };
    (text, findings)
}

#[cfg(test)]
mod tests;
