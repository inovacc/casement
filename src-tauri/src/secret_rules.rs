//! The secret filter of this application: the library's (`lumi::host::secret_filter`), with the rule it does not bring.
//!
//! The library finds a private key and a payment card number; a host adds the rest (R-10.60). One rule is added here,
//! `credential`: the shared engine (`shared/sieve`, whose package is still named `detect`) with its catalogue of provider tokens,
//! keys and labelled passwords. Every filter of the application is made by [`filter`], and a test below refuses another
//! constructor: until 2026-12-23 each caller built the library's bare filter, and a token left this computer unseen.
//!
//! A detector misses (R-10.63): a finding holds or redacts, and no finding never means that a text holds no secret.

use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use lumi::host::secret_filter::{Filter, Kind, RuleFailed, Span};
use sieve::Detector;
use std::sync::OnceLock;

/// The stack of a scan's thread. The engine compiles a rule's pattern the first time a text reaches it, and doing that has
/// overflowed a 1 MiB stack in a debug build of another application.
const SCAN_STACK: usize = 64 * 1024 * 1024;

/// A secret shorter than this is not looked for by itself: removing it everywhere would cut words ([`value`]).
const MIN_SECRET_CHARS: usize = 4;

/// How many layers of encoding are undone, one inside another.
const MAX_LAYERS: usize = 4;

/// The shortest run of letters and digits tried as base64 or hexadecimal.
const MIN_ENCODED: usize = 16;

/// The filter every text goes through before it leaves this computer or is kept.
pub(crate) fn filter() -> Filter {
    let mut filter = Filter::new();
    // The name is code-shaped, so the other kind is never taken; written this way the rule is added whatever the name does.
    let kind = Kind::new("credential").unwrap_or_else(Kind::private_key);
    filter.add_rule(kind, Box::new(credentials));
    filter
}

/// The shared engine, built once on first use; `None` when its catalogue does not load. It leaves out a line that carries an allow
/// comment, which is for a developer's own source code. Here the text is a message, a page or a tool's result, and nothing in
/// it may turn the filter off (R-10.60), so those comments are not honoured.
fn engine() -> Option<&'static Detector> {
    static ENGINE: OnceLock<Option<Detector>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut detector = Detector::with_default_config().ok()?;
            detector.ignore_gitleaks_allow = true;
            Some(detector)
        })
        .as_ref()
}

/// A text with what was encoded in it undone, and where each of its bytes came from.
struct Reading {
    text: String,
    /// For each byte of `text`, where the piece it was read from begins in the text that leaves; then the length of that text.
    starts: Vec<usize>,
}

impl Reading {
    fn of(text: &str) -> Self {
        Self { text: text.to_owned(), starts: (0..=text.len()).collect() }
    }

    /// This reading with one layer of encoding undone: JSON escapes, percent, base64 and hexadecimal. `None` when it has none.
    fn undone(&self) -> Option<Self> {
        let mut next = Self { text: String::with_capacity(self.text.len()), starts: Vec::with_capacity(self.starts.len()) };
        let mut at = 0;
        while let Some(first) = self.text[at..].chars().next() {
            let rest = &self.text[at..];
            let run = rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || b"+/-_".contains(b)).count();
            let undone = if run == 0 { escaped(rest) } else { decoded(&rest[..run]) };
            let length = if let Some((piece, length)) = undone {
                next.text.push_str(&piece);
                next.starts.extend(std::iter::repeat_n(self.starts[at], piece.len()));
                length
            } else {
                let length = run.max(first.len_utf8());
                next.text.push_str(&rest[..length]);
                next.starts.extend_from_slice(&self.starts[at..at + length]);
                length
            };
            at += length;
        }
        next.starts.push(self.starts[self.text.len()]);
        (next.text != self.text).then_some(next)
    }

    /// Where `span` of this reading is in the text that leaves: whole encoded pieces, never a part of one.
    fn original(&self, span: &Span) -> Span {
        let last = self.starts[span.end - 1];
        let end = self.starts[span.end..].iter().copied().find(|start| *start > last);
        Span { start: self.starts[span.start], end: end.unwrap_or(self.starts[self.text.len()]) }
    }
}

/// The character an escape at the start of `rest` stands for (`\n`, `\"`, `\u005f`, `%5F`), and how long the escape is. Only what a
/// credential is made of or ends at: a character outside ASCII stays as it is written.
fn escaped(rest: &str) -> Option<(String, usize)> {
    let ascii = |digits: Option<&str>| digits.and_then(|d| u8::from_str_radix(d, 16).ok()).filter(u8::is_ascii).map(char::from);
    let (c, length) = match rest.as_bytes() {
        [b'%', ..] => (ascii(rest.get(1..3))?, 3),
        [b'\\', b'u', b'0', b'0', ..] => (ascii(rest.get(4..6))?, 6),
        [b'\\', b'n', ..] => ('\n', 2),
        [b'\\', b'r', ..] => ('\r', 2),
        [b'\\', b't', ..] => ('\t', 2),
        [b'\\', c @ (b'"' | b'\\' | b'/'), ..] => (char::from(*c), 2),
        _ => return None,
    };
    Some((c.to_string(), length))
}

/// The text `run` holds in base64 or hexadecimal, when it is text at all, and the length of `run`. Its padding is left where it is.
fn decoded(run: &str) -> Option<(String, usize)> {
    const BASE64: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(DecodePaddingMode::RequireNone),
    );
    if run.len() < MIN_ENCODED {
        return None;
    }
    let bytes = if run.len().is_multiple_of(2) && run.bytes().all(|b| b.is_ascii_hexdigit()) {
        (0..run.len()).step_by(2).map(|i| u8::from_str_radix(&run[i..i + 2], 16).ok()).collect::<Option<Vec<u8>>>()?
    } else {
        BASE64.decode(run.replace('-', "+").replace('_', "/")).ok()?
    };
    let text = String::from_utf8(bytes).ok()?;
    text.chars().all(|c| !c.is_control() || c.is_whitespace()).then_some((text, run.len()))
}

/// The rule: where the credentials of `text` are. It is read as it is and then with each layer of encoding undone. What leaves in a
/// turn is often JSON, where a line break is the two characters `\n`: the `n` touches a token at the start of a line, and a rule
/// that asks for a word's edge does not see it. And a token in base64 is still the token for who receives it.
fn credentials(text: &str) -> Result<Vec<Span>, RuleFailed> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut spans = Vec::new();
    let mut reading = Reading::of(text);
    for _ in 0..=MAX_LAYERS {
        let found = places(&reading.text, &secrets(&reading.text)?)?;
        spans.extend(found.iter().map(|span| reading.original(span)));
        let Some(next) = reading.undone() else { break };
        reading = next;
    }
    Ok(spans)
}

/// What is removed for a finding: its secret, or the whole match when the secret is empty or so short that removing it everywhere
/// would cut words.
fn value(secret: &str, whole: &str) -> String {
    let secret = secret.trim();
    if secret.chars().count() < MIN_SECRET_CHARS { whole.trim() } else { secret }.to_owned()
}

/// The values the engine reports in `text`. The parts of a composite finding are secrets too: an AWS finding names the key id
/// and carries the secret key only as a part.
fn secrets(text: &str) -> Result<Vec<String>, RuleFailed> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("secret-filter".to_owned())
            .stack_size(SCAN_STACK)
            .spawn_scoped(scope, || {
                let mut found = Vec::new();
                for f in engine()?.detect_string(text) {
                    found.extend(f.component_sets.iter().flat_map(|s| &s.components).map(|c| value(&c.secret, &c.r#match)));
                    found.push(value(&f.secret, &f.r#match));
                }
                Some(found)
            })
            .map_err(|_| RuleFailed)?
            .join()
            .map_err(|_| RuleFailed)?
            .ok_or(RuleFailed)
    })
}

/// Every place each value occurs in `text`, so a repeated one is removed everywhere, with the rest of the token when the rule
/// stopped short of its end. Only forward: backward it would take the `n` of an escaped line break and leave broken JSON. A value
/// that is not in `text` was reported and cannot be removed, so it is a failure.
fn places(text: &str, values: &[String]) -> Result<Vec<Span>, RuleFailed> {
    let mut spans = Vec::new();
    for value in values {
        let before = spans.len();
        for (start, _) in text.match_indices(value.as_str()).filter(|_| !value.is_empty()) {
            let end = start + value.len();
            let tail = text[end..].bytes().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')).count();
            spans.push(Span { start, end: end + tail });
        }
        if spans.len() == before {
            return Err(RuleFailed);
        }
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body with the entropy a token has. The tokens are joined at run time: no credential-shaped literal in the source.
    fn body(n: usize) -> String {
        "aB3xK9mQ2zLp7WvR4tYn8Cd5Hf6GjS1eU0oI".chars().cycle().take(n).collect()
    }

    fn github() -> String {
        format!("gh{}{}", "p_", body(36))
    }

    fn npm() -> String {
        format!("np{}{}", "m_", body(36).to_lowercase())
    }

    fn redacted(text: &str) -> String {
        filter().redact_outbound(text).expect("the filter runs").text
    }

    #[test]
    fn a_token_is_removed_everywhere_it_occurs() {
        let token = github();
        let left = redacted(&format!("use {token} here, and again {token}."));
        assert!(!left.contains(&token));
        assert_eq!(left.matches("[secret removed]").count(), 2, "{left}");
    }

    #[test]
    fn an_allow_comment_on_the_line_does_not_turn_the_filter_off() {
        for engine in ["gitleaks", "betterleaks"] {
            let left = redacted(&format!("use {} # {engine}:allow", github()));
            assert!(!left.contains(&github()), "{engine}");
        }
    }

    /// What a tool's result looks like when it leaves: JSON, with the token first on its line.
    #[test]
    fn a_token_after_an_escaped_line_break_is_removed_and_the_json_stays_whole() {
        for token in [npm(), github()] {
            let sent = serde_json::json!({"result": format!("the keys:\n{token}\nend")}).to_string();
            let left = redacted(&sent);
            assert!(!left.contains(&token));
            let read: serde_json::Value = serde_json::from_str(&left).expect("still JSON");
            assert_eq!(read["result"], "the keys:\n[secret removed]\nend");
        }
    }

    /// The library's own rule reads the key by its lines, and JSON has none (reported by the specs session, 2026-12-23).
    #[test]
    fn a_private_key_inside_json_is_removed_and_the_json_stays_whole() {
        let mark = |edge: &str| format!("-----{edge} {} KEY-----", "PRIVATE");
        let lines = [body(64), body(60), body(64)];
        let key = format!("{}\n{}\n{}", mark("BEGIN"), lines.join("\n"), mark("END"));
        let left = redacted(&serde_json::json!({"result": format!("the file:\n{key}\nend")}).to_string());
        assert!(lines.iter().all(|line| !left.contains(line.as_str())));
        let read: serde_json::Value = serde_json::from_str(&left).expect("still JSON");
        assert_eq!(read["result"], "the file:\n[secret removed]\nend");
    }

    /// Found by the review of 2026-12-23: only the plain token was removed.
    #[test]
    fn an_encoded_token_is_removed_whole() {
        let base64 = |text: &str| base64::engine::general_purpose::STANDARD_NO_PAD.encode(text);
        let token = github();
        let once = base64(&format!("la contraseña es {token}"));
        let hex: String = token.bytes().map(|b| format!("{b:02x}")).collect();
        for sent in [
            base64(&format!("again: {once}")),
            once,
            hex,
            token.replace('_', "%5F"),
            token.replace('_', "%255F"),
            token.replace('_', "\\u005f"),
        ] {
            assert_eq!(redacted(&format!("before {sent} after")), "before [secret removed] after", "{sent}");
        }
    }

    /// Only the token goes: the encoded text around it stays, and so does the JSON.
    #[test]
    fn the_encoded_text_around_a_token_stays() {
        let token = github().replace('_', "%5F");
        assert_eq!(redacted(&format!("a%20b%20c {token} d%20e")), "a%20b%20c [secret removed] d%20e");
        let sent = serde_json::json!({"url": "https://a.example/x%20y", "note": format!("\"{token}\""), "end": "z%20z"}).to_string();
        let read: serde_json::Value = serde_json::from_str(&redacted(&sent)).expect("still JSON");
        assert_eq!(read["note"], "\"[secret removed]\"");
        assert_eq!(read["end"], "z%20z");
    }

    #[test]
    fn a_short_secret_takes_its_whole_match_and_one_not_in_the_text_is_a_failure() {
        assert_eq!(value("abc", " key=abc\n"), "key=abc");
        assert_eq!(value("abcd", "key=abcd"), "abcd");
        assert!(places("some text", &["absent".to_owned()]).is_err());
        assert!(places("some text", &[String::new()]).is_err());
    }

    #[test]
    fn ordinary_text_with_identifiers_passes_unchanged() {
        for text in [
            "",
            "what is on this page?",
            "the job casement-kb-job-24fe2a1b54682bff ended; see commit 66ddb0828f6e1a4f5b7c9d0e1f2a3b4c5d6e7f80",
            "open https://docs.google.com/spreadsheets/d/1AbCdEfGhIjKlMnOp/edit and C:\\new\\table.xlsx",
        ] {
            assert_eq!(redacted(text), text);
        }
    }

    /// The defect of 2026-12-23 was the library's bare filter built in six places. Another one would bring it back.
    #[test]
    fn no_other_file_builds_the_librarys_bare_filter() {
        fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).expect("the source folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("secret_rules.rs") {
                    let source = std::fs::read_to_string(&path).expect("a source file");
                    if ["Filter::new()", "Filter::default()"].iter().any(|c| source.contains(c)) {
                        found.push(path.display().to_string());
                    }
                }
            }
        }
        let mut found = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert_eq!(found, Vec::<String>::new());
    }
}
