//! The guard (`docs/designs/packs-and-page-scripts.md`, R-5): a text scan of a script file, done when its pack is
//! loaded. It is a lint that keeps the authors of shipped packs inside page level `read`; it is not containment.
//! It scans names wherever they occur, comments and strings included, and over-refuses on purpose.

/// How a rule is matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The name as a whole identifier, anywhere.
    Word,
    /// The whole identifier followed, after optional white space, by `.`, `?.` or `[`.
    Member,
    /// The whole identifier followed, after optional white space, by `[`.
    Computed,
    /// The whole identifier named as a member and called: after `.` or `?.` (`el.click`, `el?.click`), or as a quoted
    /// key inside brackets (`el["click"]`, `el['click']`), and followed by `(` or by `?.(`.
    Method,
    /// The whole identifier not preceded by `.` and followed, after optional white space, by `(`.
    Call,
    /// The whole identifier preceded by `.` and followed by `++`, `--` or an assignment operator; or with `++` or
    /// `--` before its member chain.
    Assign,
    /// The literal text, ASCII case-insensitive.
    Text,
}

/// One row of the table: a kind and the constructs it refuses.
pub struct Rule {
    pub kind: Kind,
    pub names: &'static [&'static str],
}

/// The rule table of R-5. A change here is a change to that document.
pub const RULES: &[Rule] = &[
    // Network and cross-site: nothing a script does may leave the page.
    Rule {
        kind: Kind::Word,
        names: &["fetch", "XMLHttpRequest", "WebSocket", "EventSource", "sendBeacon", "Worker", "SharedWorker", "postMessage"],
    },
    Rule { kind: Kind::Method, names: &["open"] },
    Rule {
        kind: Kind::Word,
        names: &["Image", "navigator", "RTCPeerConnection", "WebTransport", "BroadcastChannel", "createElement", "createElementNS"],
    },
    Rule { kind: Kind::Call, names: &["open", "alert", "confirm", "prompt", "print"] },
    // Dynamic code: the text the guard read is the text that runs.
    Rule { kind: Kind::Word, names: &["eval", "Function", "import", "importScripts", "constructor", "__proto__", "Reflect"] },
    Rule { kind: Kind::Text, names: &["\\u", "\\x"] },
    // Time: a script is one synchronous expression.
    Rule {
        kind: Kind::Word,
        names: &[
            "setTimeout",
            "setInterval",
            "requestAnimationFrame",
            "requestIdleCallback",
            "queueMicrotask",
            "Promise",
            "async",
            "await",
            "MutationObserver",
            "IntersectionObserver",
            "ResizeObserver",
            "addEventListener",
        ],
    },
    // Markup injection.
    Rule { kind: Kind::Text, names: &["<script"] },
    Rule { kind: Kind::Method, names: &["write", "writeln"] },
    Rule { kind: Kind::Word, names: &["insertAdjacentHTML"] },
    Rule { kind: Kind::Assign, names: &["innerHTML", "outerHTML"] },
    // The browser's own APIs.
    Rule { kind: Kind::Member, names: &["chrome", "browser"] },
    // Hiding a name: computed access on the global object.
    Rule { kind: Kind::Computed, names: &["window", "globalThis", "self", "top", "parent", "this"] },
    Rule { kind: Kind::Word, names: &["defaultView", "frames"] },
    // The person's data and state.
    Rule {
        kind: Kind::Word,
        names: &["cookie", "localStorage", "sessionStorage", "indexedDB", "caches", "value", "password", "FormData", "clipboard", "forms"],
    },
    // Writes to the page: a script reads.
    Rule {
        kind: Kind::Method,
        names: &[
            "click",
            "submit",
            "requestSubmit",
            "dispatchEvent",
            "setAttribute",
            "removeAttribute",
            "appendChild",
            "insertBefore",
            "removeChild",
            "replaceChild",
            "remove",
            "append",
            "prepend",
            "replaceWith",
            "before",
            "after",
            "replaceChildren",
            "toggleAttribute",
            "insertAdjacentElement",
            "insertAdjacentText",
            "setAttributeNS",
            "attachShadow",
            "focus",
            "blur",
            "select",
        ],
    },
    Rule {
        kind: Kind::Assign,
        names: &[
            "textContent",
            "href",
            "src",
            "innerText",
            "className",
            "checked",
            "selected",
            "disabled",
            "hidden",
            "nodeValue",
            "data",
            "title",
            "name",
        ],
    },
    Rule { kind: Kind::Member, names: &["style", "classList"] },
    Rule { kind: Kind::Word, names: &["execCommand"] },
    // Navigation and the address.
    Rule { kind: Kind::Word, names: &["location", "history"] },
    Rule { kind: Kind::Method, names: &["assign", "reload", "pushState", "replaceState"] },
    // Scrolling: page level `adjust`.
    Rule { kind: Kind::Method, names: &["scroll", "scrollTo", "scrollBy", "scrollIntoView"] },
    Rule { kind: Kind::Assign, names: &["scrollTop", "scrollLeft"] },
];

/// What the guard found: the construct as the table writes it, and the 1-based line of its first occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub construct: String,
    pub line: usize,
}

fn ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// The position after any white space from `at`.
fn after_space(text: &[u8], mut at: usize) -> usize {
    while at < text.len() && text[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

/// The byte before `at`, white space skipped; `None` at the start.
fn before_space(text: &[u8], at: usize) -> Option<(usize, u8)> {
    let mut i = at;
    while i > 0 {
        i -= 1;
        if !text[i].is_ascii_whitespace() {
            return Some((i, text[i]));
        }
    }
    None
}

const ASSIGNMENTS: &[&str] =
    &[">>>=", "**=", "<<=", ">>=", "&&=", "||=", "??=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "++", "--"];

/// Whether the text from `at` begins with `++`, `--` or an assignment operator.
fn assigns(text: &[u8], at: usize) -> bool {
    let rest = &text[at..];
    if ASSIGNMENTS.iter().any(|op| rest.starts_with(op.as_bytes())) {
        return true;
    }
    rest.first() == Some(&b'=') && !matches!(rest.get(1), Some(b'=' | b'>'))
}

/// Whether `++` or `--` stands before the member chain that ends at `start` (`++el.scrollTop`).
fn stepped_before(text: &[u8], start: usize) -> bool {
    let mut i = start;
    while i > 0 && (ident(text[i - 1]) || matches!(text[i - 1], b'.' | b'?') || text[i - 1].is_ascii_whitespace()) {
        i -= 1;
    }
    i >= 2 && (&text[i - 2..i] == b"++" || &text[i - 2..i] == b"--")
}

/// Whether the text from `at`, white space skipped, begins a call: `(`, or `?.` and then `(`.
fn called(text: &[u8], at: usize) -> bool {
    let next = after_space(text, at);
    if text[next..].starts_with(b"(") {
        return true;
    }
    text[next..].starts_with(b"?.") && text[after_space(text, next + 2)..].starts_with(b"(")
}

/// Where the brackets of a quoted key end, when the identifier at `start..end` is one: `["name"]`, `['name']` or
/// `` [`name`] ``, white space allowed inside the brackets.
fn keyed(text: &[u8], start: usize, end: usize) -> Option<usize> {
    let quote = *text.get(start.checked_sub(1)?)?;
    if !matches!(quote, b'"' | b'\'' | b'`') || text.get(end) != Some(&quote) {
        return None;
    }
    let opened = before_space(text, start - 1).is_some_and(|(_, b)| b == b'[');
    let close = after_space(text, end + 1);
    (opened && text.get(close) == Some(&b']')).then_some(close + 1)
}

/// Whether the whole identifier at `start..end` is used the way `kind` refuses.
fn used(kind: Kind, text: &[u8], start: usize, end: usize) -> bool {
    let next = after_space(text, end);
    let follows = |what: &[u8]| text[next..].starts_with(what);
    let dotted = before_space(text, start).is_some_and(|(_, b)| b == b'.');
    match kind {
        Kind::Word => true,
        Kind::Member => follows(b".") || follows(b"?.") || follows(b"["),
        Kind::Computed => follows(b"["),
        Kind::Method => (dotted && called(text, end)) || keyed(text, start, end).is_some_and(|after| called(text, after)),
        Kind::Call => !dotted && follows(b"("),
        Kind::Assign => (dotted && assigns(text, next)) || (dotted && stepped_before(text, start)),
        Kind::Text => false,
    }
}

/// The construct as the table writes it.
fn written(kind: Kind, name: &str) -> String {
    match kind {
        Kind::Word | Kind::Text | Kind::Member => name.to_owned(),
        Kind::Computed => format!("{name}["),
        Kind::Method => format!(".{name}("),
        Kind::Call => format!("{name}("),
        Kind::Assign => format!(".{name} ="),
    }
}

fn line_of(text: &[u8], at: usize) -> usize {
    text[..at].iter().filter(|b| **b == b'\n').count() + 1
}

/// Every place `rule` refuses in `text`, as byte offsets.
fn places(kind: Kind, name: &str, text: &[u8]) -> Option<usize> {
    let needle = name.as_bytes();
    if needle.is_empty() || needle.len() > text.len() {
        return None;
    }
    for start in 0..=text.len() - needle.len() {
        let end = start + needle.len();
        if kind == Kind::Text {
            if text[start..end].eq_ignore_ascii_case(needle) {
                return Some(start);
            }
            continue;
        }
        if &text[start..end] != needle {
            continue;
        }
        let whole = (start == 0 || !ident(text[start - 1])) && (end == text.len() || !ident(text[end]));
        if whole && used(kind, text, start, end) {
            return Some(start);
        }
    }
    None
}

/// Scans one script file against `rules`. The violation returned is the one that occurs first in the text.
#[must_use]
pub fn scan_with(rules: &[Rule], text: &str) -> Option<Violation> {
    let bytes = text.as_bytes();
    let mut first: Option<(usize, String)> = None;
    for rule in rules {
        for name in rule.names {
            if let Some(at) = places(rule.kind, name, bytes) {
                if first.as_ref().is_none_or(|(best, _)| at < *best) {
                    first = Some((at, written(rule.kind, name)));
                }
            }
        }
    }
    first.map(|(at, construct)| Violation { construct, line: line_of(bytes, at) })
}

/// Scans one script file against the table of R-5.
#[must_use]
pub fn scan(text: &str) -> Option<Violation> {
    scan_with(RULES, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line that uses `name` the way `kind` refuses.
    fn sample(kind: Kind, name: &str) -> Vec<String> {
        match kind {
            Kind::Word => vec![format!("const a = b.{name};"), format!("// a note on {name} here")],
            Kind::Member => vec![format!("{name}.x"), format!("{name}?.x"), format!("{name} [0]")],
            Kind::Computed => vec![format!("{name}[k]"), format!("{name} [k]")],
            Kind::Method => vec![
                format!("el.{name}(1)"),
                format!("el . {name} (1)"),
                format!("el?.{name}(1)"),
                format!("el.{name}?.(1)"),
                format!("el.{name} ?. (1)"),
                format!("el[\"{name}\"](1)"),
                format!("el['{name}'](1)"),
                format!("el[`{name}`](1)"),
                format!("el [ \"{name}\" ] ?.(1)"),
                format!("el?.[\"{name}\"](1)"),
            ],
            Kind::Call => vec![format!("{name}(1)"), format!("{name} (1)")],
            Kind::Assign => vec![
                format!("el.{name} = 1"),
                format!("el.{name} += 1"),
                format!("el.{name} ||= 1"),
                format!("el.{name}++"),
                format!("++el.{name}"),
            ],
            Kind::Text => vec![format!("const a = \"{name}41\";"), format!("const a = \"{}41\";", name.to_ascii_uppercase())],
        }
    }

    /// A-2: for every construct of the table, a file holding it is refused, with the construct and its line.
    #[test]
    fn every_construct_of_the_table_is_refused_with_its_name_and_line() {
        let mut tried = 0;
        for rule in RULES {
            for name in rule.names {
                for line in sample(rule.kind, name) {
                    let text = format!("const quiet = 1;\n{line}\n");
                    let found = places(rule.kind, name, text.as_bytes())
                        .map(|at| Violation { construct: written(rule.kind, name), line: line_of(text.as_bytes(), at) });
                    assert_eq!(
                        found,
                        Some(Violation { construct: written(rule.kind, name), line: 2 }),
                        "{:?} `{name}` in `{line}`",
                        rule.kind
                    );
                    assert!(scan(&text).is_some_and(|v| v.line == 2), "the whole table refuses `{line}`");
                    tried += 1;
                }
            }
        }
        assert!(tried > 250, "the table was walked: {tried}");
    }

    #[test]
    fn a_name_is_matched_whole_and_case_sensitively_and_only_as_its_kind_says() {
        // `function` is not `Function`; a longer identifier is another identifier.
        for quiet in [
            "const f = function () { return 1; };",
            "const n = node.nodeValue.trim();",
            "const t = el.tagName === \"STYLE\";",
            "const d = getComputedStyle(el).display;",
            "const same = a.href === b;",
            "const arrow = list.map((x) => x.title);",
            "const o = { \"title\": t, \"hidden\": 3 };",
            "const reopened = reopen(1);",
            "const up = el.parentElement;",
            "const kid = kids[i];",
            "out.unseen += 1;",
            "const w = a.selfish[0];",
            // A method's name that is read, or is a key of another thing, is not a call of it.
            "const o = { \"click\": 1 };",
            "const k = el[\"click\"];",
            "const s = list[\"clicked\"](1);",
            "const q = attr === \"submit\" ? (1) : 0;",
            "const m = el.remove ? 1 : 0;",
        ] {
            assert_eq!(scan(quiet), None, "{quiet}");
        }
        for (loud, construct) in [
            ("el.href = \"x\"", ".href ="),
            ("el.scrollTop -= 4", ".scrollTop ="),
            ("el.title ??= \"x\"", ".title ="),
            ("--el.scrollLeft", ".scrollLeft ="),
            ("w . open ( u )", ".open("),
            ("el[\"click\"]()", ".click("),
            ("el.click?.()", ".click("),
            ("el?.click()", ".click("),
            ("form['submit'] ?. ()", ".submit("),
            ("open(u)", "open("),
            ("const s = \"\\u0066etch\";", "\\u"),
            ("x = \"<SCRIPT>\"", "<script"),
            ("this [k]", "this["),
            ("a.style.display", "style"),
        ] {
            assert_eq!(scan(loud).map(|v| v.construct), Some(construct.to_owned()), "{loud}");
        }
    }

    #[test]
    fn the_first_occurrence_in_the_text_is_the_one_named() {
        let found = scan("const a = 1;\nconst b = 2;\nel.click();\nfetch(u);\n").unwrap();
        assert_eq!((found.construct.as_str(), found.line), (".click(", 3));
    }
}
