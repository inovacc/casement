//! The secret filter of this application: the library's (`lumi::host::secret_filter`), with the rule it does not bring.
//!
//! The library finds a private key and a payment card number; a host adds the rest (R-10.60). One rule is added here,
//! `credential`: the shared engine (`shared/sieve`, whose package is still named `detect`) with its catalogue of provider tokens,
//! keys and labelled passwords. Every filter of the application is made by [`filter`], and a test below refuses another
//! constructor: until 2026-12-23 each caller built the library's bare filter, and a token left this computer unseen.
//!
//! A detector misses (R-10.63): a finding holds or redacts, and no finding never means that a text holds no secret.

use lumi::host::secret_filter::{Filter, Kind, RuleFailed, Span};
use sieve::Detector;
use std::sync::OnceLock;

/// The stack of a scan's thread. The engine compiles a rule's pattern the first time a text reaches it, and doing that has
/// overflowed a 1 MiB stack in a debug build of another application.
const SCAN_STACK: usize = 64 * 1024 * 1024;

/// A value shorter than this is not looked for in the text: it is no credential, and removing it everywhere would cut words.
const MIN_SECRET_CHARS: usize = 4;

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

/// The rule: where the credentials of `text` are. The text that leaves in a turn is often JSON, where a line break is the two
/// characters `\n`: the `n` then touches a token at the start of a line, and a rule that asks for a word's edge does not see it.
/// So a copy with those escapes blanked is read too. It has the same length, and a place found in it is the same place in `text`.
fn credentials(text: &str) -> Result<Vec<Span>, RuleFailed> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut spans = places(text, &secrets(text)?);
    let blanked = blank_escapes(text);
    if blanked != text {
        spans.extend(places(&blanked, &secrets(&blanked)?));
    }
    Ok(spans)
}

/// `text` with each escaped line break, tab and quote replaced by as many bytes; a quote stays a quote, which some rules look for.
fn blank_escapes(text: &str) -> String {
    text.replace("\\n", "  ").replace("\\r", "  ").replace("\\t", "  ").replace("\\\"", " \"")
}

/// The values the engine reports in `text`. The parts of a composite finding are secrets too: an AWS finding names the key id
/// and carries the secret key only as a part.
fn secrets(text: &str) -> Result<Vec<String>, RuleFailed> {
    let value = |secret: &str, whole: &str| if secret.is_empty() { whole.to_owned() } else { secret.to_owned() };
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
/// stopped short of its end. Only forward: backward it would take the `n` of an escaped line break and leave broken JSON.
fn places(text: &str, secrets: &[String]) -> Vec<Span> {
    let mut spans = Vec::new();
    for secret in secrets.iter().map(|s| s.trim()).filter(|s| s.chars().count() >= MIN_SECRET_CHARS) {
        for (start, _) in text.match_indices(secret) {
            let end = start + secret.len();
            let tail = text[end..].bytes().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')).count();
            spans.push(Span { start, end: end + tail });
        }
    }
    spans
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
