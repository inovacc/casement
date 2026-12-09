//! The navigations of a `/diagnose` recording: what the developer protocol says a tab did and why (docs/BUGS.md
//! `B-diagnose-act-records-the-wrong-tab`: a page that ends on `chrome-search://local-ntp/local-ntp.html` instead of the address it was
//! opened at). Only pure parts live here: reading an event into a [`Step`], keeping a step as a row ([`Step::to_entry`],
//! [`Step::from_entry`]) and telling the ordered chain of one tab ([`chain`]).
//!
//! What is kept of a navigation: the document request (`Network.requestWillBeSent` of type `Document`) with its initiator's type and
//! the status of the redirect that led to it; the committed navigation (`Page.frameNavigated`, with `unreachableUrl` when the page
//! failed to load); the request to navigate (`Page.frameRequestedNavigation`: reason and disposition); a same-document navigation;
//! and the type of a JavaScript dialog. Never a header, a body or a cookie. Addresses lose their query and fragment, except those of
//! `chrome-extension://` and `chrome-search://`, whose query is kept because `?rovoNtp=true` is the fact under study and holds no
//! secret ([`nav_url`]).

use std::collections::HashSet;

use serde_json::Value;

use super::{strip_query, Entry};

/// Separates the fields of a step kept as the text of a row; no address or protocol word holds it ([`clip`], [`word`]).
const SEP: char = '\u{1f}';
/// Characters of an address kept.
const URL_MAX: usize = 300;
/// Characters of a protocol word (a reason, a disposition, an initiator type, a frame id) kept.
const WORD_MAX: usize = 48;
/// The kind of the rows the steps are kept as.
pub(crate) const KIND: &str = "nav";

/// An address as the chain tells it: no fragment, no user or password, and no query, except for `chrome-extension://` and
/// `chrome-search://` addresses, which keep it. Cut at [`URL_MAX`] characters.
pub(crate) fn nav_url(url: &str) -> String {
    let url = url.trim();
    let no_fragment = &url[..url.find('#').unwrap_or(url.len())];
    let keeps_query = ["chrome-extension://", "chrome-search://"]
        .iter()
        .any(|scheme| no_fragment.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)));
    let shown = match no_fragment.split_once('?') {
        Some((base, query)) if keeps_query => format!("{}?{query}", strip_query(base)),
        _ => strip_query(no_fragment),
    };
    clip(&shown)
}

/// `text` without control characters (the field separator among them), cut at [`URL_MAX`] characters with the cut said.
fn clip(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    let count = clean.chars().count();
    if count <= URL_MAX {
        return clean;
    }
    let kept: String = clean.chars().take(URL_MAX).collect();
    format!("{kept}[+{} characters]", count - URL_MAX)
}

/// A protocol word (`other`, `parser`, `currentTab`, a frame id) reduced to letters, digits, `-`, `_` and `.`.
fn word(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(WORD_MAX).collect()
}

/// One thing a tab did that moved it, or opened over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// A document request; `redirect` is the status of the response that redirected to it.
    Document { frame: String, url: String, initiator: String, redirect: Option<u16> },
    /// A navigation that committed; `unreachable` is the address that could not be loaded when `url` is the engine's error page.
    Navigated { frame: String, url: String, sub: bool, unreachable: Option<String> },
    /// A request to navigate, before it commits.
    Requested { frame: String, url: String, reason: String, disposition: String },
    /// A navigation inside the same document (a fragment, the history API).
    Within { frame: String, url: String },
    /// A JavaScript dialog opened (its type only: `alert`, `confirm`, `prompt`, `beforeunload`).
    Dialog { kind: String },
}

impl Step {
    /// The frame the step belongs to; empty when it has none.
    fn frame(&self) -> &str {
        match self {
            Step::Document { frame, .. } | Step::Navigated { frame, .. } | Step::Requested { frame, .. } | Step::Within { frame, .. } => {
                frame
            }
            Step::Dialog { .. } => "",
        }
    }

    /// The step as a row of the recording: kind [`KIND`], the step's name as the level, its fields in the text.
    pub(crate) fn to_entry(&self, ms: u64, tab: &str) -> Entry {
        let (level, fields): (&str, Vec<String>) = match self {
            Step::Document { frame, url, initiator, redirect } => {
                ("document", vec![frame.clone(), url.clone(), initiator.clone(), redirect.map(|r| r.to_string()).unwrap_or_default()])
            }
            Step::Navigated { frame, url, sub, unreachable } => (
                "navigated",
                vec![frame.clone(), url.clone(), if *sub { "sub" } else { "main" }.to_owned(), unreachable.clone().unwrap_or_default()],
            ),
            Step::Requested { frame, url, reason, disposition } => {
                ("requested", vec![frame.clone(), url.clone(), reason.clone(), disposition.clone()])
            }
            Step::Within { frame, url } => ("within", vec![frame.clone(), url.clone()]),
            Step::Dialog { kind } => ("dialog", vec![kind.clone()]),
        };
        Entry { ms, kind: KIND.to_owned(), level: level.to_owned(), text: fields.join(&SEP.to_string()), tab: tab.to_owned() }
    }

    /// The step a row holds; `None` for a row that is not one, or one whose fields do not fit its name. A `navigation` row of the
    /// records kept before steps existed (level `main` or `subframe`, the address as the text) is read as a committed navigation.
    pub(crate) fn from_entry(entry: &Entry) -> Option<Step> {
        if entry.kind == "navigation" {
            return Some(Step::Navigated {
                frame: String::new(),
                url: entry.text.clone(),
                sub: entry.level == "subframe",
                unreachable: None,
            });
        }
        if entry.kind != KIND {
            return None;
        }
        let fields: Vec<&str> = entry.text.split(SEP).collect();
        let owned = |s: &&str| (*s).to_owned();
        match (entry.level.as_str(), fields.as_slice()) {
            ("document", [frame, url, initiator, redirect]) => Some(Step::Document {
                frame: owned(frame),
                url: owned(url),
                initiator: owned(initiator),
                redirect: if redirect.is_empty() { None } else { Some(redirect.parse().ok()?) },
            }),
            ("navigated", [frame, url, sub, unreachable]) => Some(Step::Navigated {
                frame: owned(frame),
                url: owned(url),
                sub: *sub == "sub",
                unreachable: if unreachable.is_empty() { None } else { Some(owned(unreachable)) },
            }),
            ("requested", [frame, url, reason, disposition]) => {
                Some(Step::Requested { frame: owned(frame), url: owned(url), reason: owned(reason), disposition: owned(disposition) })
            }
            ("within", [frame, url]) => Some(Step::Within { frame: owned(frame), url: owned(url) }),
            ("dialog", [kind]) => Some(Step::Dialog { kind: owned(kind) }),
            _ => None,
        }
    }
}

/// What one protocol event says about a navigation; `None` for an event that is not about one (a request that is not a document, an
/// event this record does not keep) and for one that cannot be read.
pub(crate) fn step_of(event: &str, params: &Value) -> Option<Step> {
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    match event {
        "Network.requestWillBeSent" => {
            if params.get("type").and_then(Value::as_str) != Some("Document") {
                return None;
            }
            let url = params.pointer("/request/url")?.as_str()?;
            let redirect = params.pointer("/redirectResponse/status").and_then(Value::as_u64).and_then(|s| u16::try_from(s).ok());
            Some(Step::Document {
                frame: word(&text(params, "frameId").unwrap_or_default()),
                url: nav_url(url),
                initiator: word(params.pointer("/initiator/type").and_then(Value::as_str).unwrap_or("unknown")),
                redirect,
            })
        }
        "Page.frameNavigated" => {
            let frame = params.get("frame")?;
            let url = frame.get("url")?.as_str()?;
            Some(Step::Navigated {
                frame: word(&text(frame, "id").unwrap_or_default()),
                url: nav_url(url),
                sub: frame.get("parentId").is_some(),
                unreachable: text(frame, "unreachableUrl").filter(|u| !u.is_empty()).map(|u| nav_url(&u)),
            })
        }
        "Page.frameRequestedNavigation" => Some(Step::Requested {
            frame: word(&text(params, "frameId").unwrap_or_default()),
            url: nav_url(params.get("url")?.as_str()?),
            reason: word(&text(params, "reason").unwrap_or_else(|| "unknown".to_owned())),
            disposition: word(&text(params, "disposition").unwrap_or_else(|| "unknown".to_owned())),
        }),
        "Page.navigatedWithinDocument" => {
            Some(Step::Within { frame: word(&text(params, "frameId").unwrap_or_default()), url: nav_url(params.get("url")?.as_str()?) })
        }
        "Page.javascriptDialogOpening" => Some(Step::Dialog { kind: word(params.get("type")?.as_str()?) }),
        _ => None,
    }
}

/// The ordered chain of one tab, as numbered lines, and how many steps of subframes were left out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chain {
    pub(crate) lines: Vec<String>,
    /// Steps of frames known to be subframes (a frame that committed with a parent), not told.
    pub(crate) hidden: usize,
}

/// The chain of the rows of one tab, in the order they were recorded. A step of a frame that is not known to be a subframe is kept:
/// the document request of the main frame arrives before the frame has committed anything. At most `cap` lines are told, the rest
/// counted.
pub(crate) fn chain(entries: &[&Entry], cap: usize) -> Chain {
    let steps: Vec<Step> = entries.iter().filter_map(|e| Step::from_entry(e)).collect();
    let subframes: HashSet<&str> =
        steps.iter().filter_map(|s| if let Step::Navigated { frame, sub: true, .. } = s { Some(frame.as_str()) } else { None }).collect();
    let kept: Vec<&Step> = steps.iter().filter(|s| s.frame().is_empty() || !subframes.contains(s.frame())).collect();
    let hidden = steps.len() - kept.len();
    let mut lines: Vec<String> = kept
        .iter()
        .take(cap)
        .enumerate()
        .map(|(i, step)| {
            let arrow = if i == 0 { "" } else { "→ " };
            format!("{}. {arrow}{}", i + 1, describe(step))
        })
        .collect();
    if kept.len() > cap {
        lines.push(format!("... and {} more steps", kept.len() - cap));
    }
    Chain { lines, hidden }
}

fn describe(step: &Step) -> String {
    match step {
        Step::Document { url, initiator, redirect, .. } => {
            let after = redirect.map(|status| format!(", redirected by a {status}")).unwrap_or_default();
            format!("{url} (document, initiator {initiator}{after})")
        }
        Step::Navigated { url, sub: _, unreachable, .. } => match unreachable {
            Some(wanted) => format!("{url} (committed; could not load {wanted})"),
            None => format!("{url} (committed)"),
        },
        Step::Requested { url, reason, disposition, .. } => format!("{url} (requested, reason {reason}, {disposition})"),
        Step::Within { url, .. } => format!("{url} (same document)"),
        Step::Dialog { kind } => format!("a {kind} dialog opened"),
    }
}

/// What a tab is called in an answer: its application, or `extension page` when it was opened at an extension's address, or both.
pub(crate) fn tab_label(application: Option<&str>, first_url: &str) -> String {
    let extension = first_url.trim().get(..19).is_some_and(|s| s.eq_ignore_ascii_case("chrome-extension://"));
    match (application.filter(|a| !a.is_empty()), extension) {
        (Some(app), true) => format!("{app} (extension page)"),
        (None, true) => "extension page".to_owned(),
        (Some(app), false) => app.to_owned(),
        (None, false) => "tab".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(level: &str, text: &str) -> Entry {
        Entry { ms: 0, kind: KIND.to_owned(), level: level.to_owned(), text: text.to_owned(), tab: "t".to_owned() }
    }

    fn lines_of(steps: &[Step]) -> Chain {
        let entries: Vec<Entry> = steps.iter().map(|s| s.to_entry(1, "t")).collect();
        let refs: Vec<&Entry> = entries.iter().collect();
        chain(&refs, 40)
    }

    #[test]
    fn an_address_keeps_its_query_only_for_an_extension_or_the_search_page_and_never_a_fragment() {
        assert_eq!(
            nav_url("chrome-extension://npbjhobkibekbklkghlhfhieggcggpdb/new_tab_page.html?rovoNtp=true#x"),
            "chrome-extension://npbjhobkibekbklkghlhfhieggcggpdb/new_tab_page.html?rovoNtp=true"
        );
        assert_eq!(nav_url("chrome-search://local-ntp/local-ntp.html?a=1"), "chrome-search://local-ntp/local-ntp.html?a=1");
        assert_eq!(nav_url("CHROME-EXTENSION://e/p.html?x=1"), "CHROME-EXTENSION://e/p.html?x=1");
        assert_eq!(nav_url("https://a.example/p?token=abc#f"), "https://a.example/p");
        assert_eq!(nav_url("https://u:pw@a.example/p?token=abc"), "https://a.example/p");
        assert_eq!(nav_url("chrome-extension://e/p.html#frag?x=1"), "chrome-extension://e/p.html");
        assert_eq!(nav_url("data:text/html,secret?x"), "data:");
        assert_eq!(nav_url("about:blank"), "about:blank");
        assert_eq!(nav_url(""), "");
        assert!(nav_url(&format!("https://a.example/{}", "p".repeat(400))).contains("[+"), "a long address is cut and says so");
        assert!(!nav_url("https://a.example/a\u{1f}b").contains('\u{1f}'));
    }

    #[test]
    fn each_navigation_event_becomes_its_step_and_the_rest_are_nothing() {
        let document = json!({"type": "Document", "frameId": "F1", "request": {"url": "https://a.example/x?s=1", "headers": {"Cookie": "c"}},
            "initiator": {"type": "other"}, "redirectResponse": {"status": 302, "url": "https://a.example/old"}});
        assert_eq!(
            step_of("Network.requestWillBeSent", &document),
            Some(Step::Document { frame: "F1".into(), url: "https://a.example/x".into(), initiator: "other".into(), redirect: Some(302) })
        );
        let script = json!({"type": "Script", "request": {"url": "https://a.example/a.js"}});
        assert_eq!(step_of("Network.requestWillBeSent", &script), None, "only the document request is a navigation");
        let committed = json!({"frame": {"id": "F1", "url": "chrome-error://chromewebdata/", "unreachableUrl": "https://b.example/p?q=1"}});
        assert_eq!(
            step_of("Page.frameNavigated", &committed),
            Some(Step::Navigated {
                frame: "F1".into(),
                url: "chrome-error://chromewebdata/".into(),
                sub: false,
                unreachable: Some("https://b.example/p".into())
            })
        );
        let sub = json!({"frame": {"id": "F2", "parentId": "F1", "url": "https://c.example/"}});
        assert!(matches!(step_of("Page.frameNavigated", &sub), Some(Step::Navigated { sub: true, unreachable: None, .. })));
        let requested =
            json!({"frameId": "F1", "url": "chrome-search://local-ntp/local-ntp.html?z=1", "reason": "other", "disposition": "currentTab"});
        assert_eq!(
            step_of("Page.frameRequestedNavigation", &requested),
            Some(Step::Requested {
                frame: "F1".into(),
                url: "chrome-search://local-ntp/local-ntp.html?z=1".into(),
                reason: "other".into(),
                disposition: "currentTab".into()
            })
        );
        let within = json!({"frameId": "F1", "url": "https://a.example/p#frag"});
        assert_eq!(
            step_of("Page.navigatedWithinDocument", &within),
            Some(Step::Within { frame: "F1".into(), url: "https://a.example/p".into() })
        );
        assert_eq!(
            step_of("Page.javascriptDialogOpening", &json!({"type": "alert", "message": "a secret"})),
            Some(Step::Dialog { kind: "alert".into() })
        );
        assert_eq!(step_of("Runtime.consoleAPICalled", &json!({})), None);
    }

    #[test]
    fn a_malformed_event_is_no_step() {
        for event in [
            "Network.requestWillBeSent",
            "Page.frameNavigated",
            "Page.frameRequestedNavigation",
            "Page.navigatedWithinDocument",
            "Page.javascriptDialogOpening",
        ] {
            assert_eq!(step_of(event, &json!({})), None, "{event}");
            assert_eq!(step_of(event, &json!("text")), None, "{event}");
            assert_eq!(step_of(event, &json!([1, 2])), None, "{event}");
        }
        assert_eq!(step_of("Network.requestWillBeSent", &json!({"type": "Document", "request": {}})), None, "a document with no address");
        let odd = json!({"type": "Document", "request": {"url": "https://a/"}, "redirectResponse": {"status": 99999999}});
        assert!(
            matches!(step_of("Network.requestWillBeSent", &odd), Some(Step::Document { redirect: None, .. })),
            "a status that is no u16"
        );
    }

    #[test]
    fn a_step_survives_being_kept_as_a_row_and_a_wrong_row_is_no_step() {
        let steps = [
            Step::Document { frame: "F".into(), url: "https://a/".into(), initiator: "parser".into(), redirect: None },
            Step::Document { frame: "F".into(), url: "https://a/b".into(), initiator: "parser".into(), redirect: Some(301) },
            Step::Navigated { frame: "F".into(), url: "https://a/b".into(), sub: true, unreachable: Some("https://x/".into()) },
            Step::Requested { frame: "F".into(), url: "https://a/c".into(), reason: "other".into(), disposition: "currentTab".into() },
            Step::Within { frame: "F".into(), url: "https://a/c".into() },
            Step::Dialog { kind: "confirm".into() },
        ];
        for step in steps {
            let entry = step.to_entry(7, "page-1");
            assert_eq!((entry.kind.as_str(), entry.tab.as_str(), entry.ms), (KIND, "page-1", 7));
            assert_eq!(Step::from_entry(&entry), Some(step));
        }
        assert_eq!(Step::from_entry(&row("document", "only\u{1f}three\u{1f}fields")), None);
        assert_eq!(Step::from_entry(&row("document", "F\u{1f}u\u{1f}i\u{1f}notanumber")), None);
        assert_eq!(Step::from_entry(&row("mystery", "x")), None);
        let other = Entry { ms: 0, kind: "console".into(), level: "log".into(), text: "x".into(), tab: String::new() };
        assert_eq!(Step::from_entry(&other), None);
        let legacy = Entry { ms: 0, kind: "navigation".into(), level: "subframe".into(), text: "https://old/".into(), tab: String::new() };
        assert!(matches!(Step::from_entry(&legacy), Some(Step::Navigated { sub: true, .. })), "a record kept before steps existed");
    }

    #[test]
    fn no_navigation_is_an_empty_chain() {
        assert_eq!(lines_of(&[]), Chain { lines: vec![], hidden: 0 });
    }

    #[test]
    fn one_navigation_is_one_numbered_line() {
        let chain = lines_of(&[Step::Navigated { frame: "F".into(), url: "https://a/".into(), sub: false, unreachable: None }]);
        assert_eq!(chain.lines, ["1. https://a/ (committed)"]);
    }

    #[test]
    fn the_rovo_chain_reads_as_the_document_then_what_replaced_it() {
        let chain = lines_of(&[
            Step::Document {
                frame: "F".into(),
                url: "chrome-extension://npbjhobkibekbklkghlhfhieggcggpdb/new_tab_page.html?rovoNtp=true".into(),
                initiator: "other".into(),
                redirect: None,
            },
            Step::Requested {
                frame: "F".into(),
                url: "chrome-search://local-ntp/local-ntp.html".into(),
                reason: "other".into(),
                disposition: "currentTab".into(),
            },
            Step::Navigated { frame: "F".into(), url: "chrome-search://local-ntp/local-ntp.html".into(), sub: false, unreachable: None },
        ]);
        assert_eq!(
            chain.lines,
            [
                "1. chrome-extension://npbjhobkibekbklkghlhfhieggcggpdb/new_tab_page.html?rovoNtp=true (document, initiator other)",
                "2. → chrome-search://local-ntp/local-ntp.html (requested, reason other, currentTab)",
                "3. → chrome-search://local-ntp/local-ntp.html (committed)",
            ]
        );
    }

    #[test]
    fn a_redirect_chain_keeps_each_hop_and_the_status_that_caused_it() {
        let hop = |url: &str, redirect| Step::Document { frame: "F".into(), url: url.into(), initiator: "parser".into(), redirect };
        let chain = lines_of(&[hop("https://a/", None), hop("https://b/", Some(301)), hop("https://c/", Some(302))]);
        assert_eq!(chain.lines[1], "2. → https://b/ (document, initiator parser, redirected by a 301)");
        assert_eq!(chain.lines[2], "3. → https://c/ (document, initiator parser, redirected by a 302)");
    }

    #[test]
    fn a_page_that_could_not_load_says_which_address() {
        let chain = lines_of(&[Step::Navigated {
            frame: "F".into(),
            url: "chrome-error://chromewebdata/".into(),
            sub: false,
            unreachable: Some("https://down.example/".into()),
        }]);
        assert_eq!(chain.lines, ["1. chrome-error://chromewebdata/ (committed; could not load https://down.example/)"]);
    }

    #[test]
    fn a_subframe_is_left_out_and_counted_but_a_frame_never_seen_is_kept() {
        let chain = lines_of(&[
            Step::Document { frame: "MAIN".into(), url: "https://a/".into(), initiator: "other".into(), redirect: None },
            Step::Document { frame: "KID".into(), url: "https://ads/".into(), initiator: "parser".into(), redirect: None },
            Step::Navigated { frame: "KID".into(), url: "https://ads/".into(), sub: true, unreachable: None },
            Step::Within { frame: "NEVER-SEEN".into(), url: "https://a/#x".into() },
            Step::Dialog { kind: "alert".into() },
        ]);
        assert_eq!(chain.hidden, 2, "the subframe's request and commit");
        assert_eq!(chain.lines.len(), 3);
        assert!(chain.lines[1].contains("same document") && chain.lines[2].contains("alert dialog"), "{:?}", chain.lines);
    }

    #[test]
    fn a_long_chain_is_cut_at_the_cap_and_says_how_many_more() {
        let steps: Vec<Step> = (0..5).map(|n| Step::Within { frame: "F".into(), url: format!("https://a/{n}") }).collect();
        let entries: Vec<Entry> = steps.iter().map(|s| s.to_entry(0, "t")).collect();
        let refs: Vec<&Entry> = entries.iter().collect();
        let chain = chain(&refs, 3);
        assert_eq!(chain.lines.len(), 4);
        assert_eq!(chain.lines[3], "... and 2 more steps");
    }

    #[test]
    fn a_tab_is_called_by_its_application_or_as_an_extension_page_or_both() {
        assert_eq!(tab_label(Some("jira"), "chrome-extension://e/new_tab_page.html"), "jira (extension page)");
        assert_eq!(tab_label(None, "CHROME-EXTENSION://e/x"), "extension page");
        assert_eq!(tab_label(Some("whatsapp"), "https://web.whatsapp.com/"), "whatsapp");
        assert_eq!(tab_label(None, "https://a/"), "tab");
        assert_eq!(tab_label(Some(""), ""), "tab");
        assert_eq!(tab_label(Some("jira"), "chrome-ext"), "jira", "a short address cannot panic");
    }
}
