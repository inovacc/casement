//! The page host (`docs/designs/platform-architecture.md`: "The part of the shell that owns site tabs and runs a
//! script in one on request"; ST-12, "kept as P5a: a runtime asks the shell for a page"; slice P5a).
//!
//! A runtime holds no webview. What it needs of a page it asks the shell for with `page` (`ipc::runtime::PAGE`), and
//! this module is the only code that answers: of the page open in a tab of one of the asking domain's own
//! applications, its address and its title. Nothing of the page's content, no script of the runtime's and no pack:
//! those are P5b.
//!
//! The rules of one question, in the order they are checked ([`asked`], [`answer`]):
//!
//! 1. the domain is the one of the pipe the frame came on (the supervisor passes it); nothing in the frame names it;
//! 2. the domain's registry entry lists what it may ask the shell for; anything else is `unauthorized`;
//! 3. the frame carries a correlation id the shell issued for a request to that domain and has not taken back
//!    (`Broker::caused`), else `unrecorded`: a page is read only for a recorded step;
//! 4. the body is `{}` or `{application}`; an application that is not one of the domain's own is `unauthorized`;
//! 5. no such tab shows a page: `not_found`. The webview does not answer within [`READ_WAIT`]: `deadline`.
//!
//! The shell's own `page_read` tool (`engine.rs`) reads the active tab for Lumi and does not pass here: it is the
//! shell's, and no runtime is in its path.

use std::sync::mpsc;
use std::time::Duration;

use broker::Broker;
use ipc::runtime::{PAGE, SCRIPT, STORE};
use ipc::{Code, Envelope, ErrorBody};
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::apps;
use crate::pack_host::PackHost;
use crate::registry::Domains;

/// How long the page's webview may take to say its title.
pub(crate) const READ_WAIT: Duration = Duration::from_secs(3);

/// The one member a `page` question may have.
const APPLICATION: &str = "application";

/// What reading the page of some applications gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Read {
    /// No tab of those applications shows a page.
    None,
    Page {
        url: String,
        title: String,
    },
    /// The webview did not answer in time.
    Late,
    /// The webview refused to be read.
    Unreadable,
}

/// The pages, as the page host asks for one. The application's tabs answer in the application.
pub(crate) trait Pages: Send + Sync {
    /// The page open in a tab of one of `applications` (`apps.rs` ids).
    fn read(&self, applications: &[&'static str]) -> Read;

    /// The tabs of `applications` that show a page, most recently active first, each with its application and its
    /// live address (the webview's own, never the one the tab strip remembers). A tab whose address cannot be read is
    /// left out. Asked by the pack host (`pack_host.rs`).
    fn shown(&self, _applications: &[&'static str]) -> Vec<(u32, &'static str, url::Url)> {
        Vec::new()
    }

    /// Evaluates `text` in that tab; `done` gets the callback's text whenever it arrives.
    ///
    /// # Errors
    /// [`Read::Unreadable`] when the webview refuses or is gone.
    fn evaluate(&self, _tab: u32, _text: &str, _done: Box<dyn Fn(String) + Send + 'static>) -> Result<(), Read> {
        Err(Read::Unreadable)
    }

    /// The tab's live address now; `None` when the tab is closed or its address cannot be read.
    fn address(&self, _tab: u32) -> Option<url::Url> {
        None
    }
}

/// The application's tabs.
pub(crate) struct OfTabs(pub AppHandle);

impl Pages for OfTabs {
    fn read(&self, applications: &[&'static str]) -> Read {
        let Some(page) = crate::tabs::page_of(&self.0, applications) else {
            return Read::None;
        };
        let Ok(url) = page.url() else {
            return Read::Unreadable;
        };
        // The title is the answer of a script that runs in the page; Tauri has no direct getter.
        let (tx, rx) = mpsc::channel::<String>();
        let asked = page.eval_with_callback("document.title", move |json| {
            let _ = tx.send(json);
        });
        if asked.is_err() {
            return Read::Unreadable;
        }
        match rx.recv_timeout(READ_WAIT) {
            // Asked again: the person may have typed a value there since (`page_value.rs`).
            Ok(_) if crate::page_value::may_read(page.label()).is_err() => Read::Unreadable,
            Ok(raw) => Read::Page { url: url.as_str().to_owned(), title: serde_json::from_str(&raw).unwrap_or_default() },
            Err(_) => Read::Late,
        }
    }

    fn shown(&self, applications: &[&'static str]) -> Vec<(u32, &'static str, url::Url)> {
        crate::tabs::pages_of(&self.0, applications)
            .into_iter()
            .filter_map(|(tab, application, page)| Some((tab, application, page.url().ok()?)))
            .collect()
    }

    fn evaluate(&self, tab: u32, text: &str, done: Box<dyn Fn(String) + Send + 'static>) -> Result<(), Read> {
        let page = crate::tabs::page_in(&self.0, tab).ok_or(Read::Unreadable)?;
        let label = page.label().to_owned();
        // An answer that comes after the person typed a value in the page is not given (`page_value.rs`).
        let done = move |json: String| done(if crate::page_value::may_read(&label).is_ok() { json } else { "null".to_owned() });
        page.eval_with_callback(text, done).map_err(|_| Read::Unreadable)
    }

    fn address(&self, tab: u32) -> Option<url::Url> {
        crate::tabs::page_in(&self.0, tab)?.url().ok()
    }
}

fn refusal(code: Code, retryable: bool, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable, detail: detail.into() }
}

/// The answer to whatever the runtime of `domain` asked the shell with `frame`: the registry decides whether that
/// domain may ask for it at all, then the stores (`stores.rs`) or the page host answer.
///
/// # Errors
/// `invalid` for a frame with no name; `unauthorized` for what the domain's entry does not list; `unsupported` for a
/// listed name nothing here answers; or the refusal of the one that answers.
pub(crate) fn asked(
    domains: &Domains,
    broker: &Broker,
    pages: &dyn Pages,
    packs: &PackHost,
    domain: &str,
    frame: &Envelope,
) -> Result<Value, ErrorBody> {
    let answered = answered(domains, broker, pages, packs, domain, frame);
    // A refusal made here is the shell's own text. It is kept under the question's cause, so `tools::route` can tell
    // it from a detail a runtime wrote, which is never forwarded (docs/designs/packs-and-page-scripts.md, R-27b).
    if let (Err(refused), Some(corr)) = (&answered, frame.corr.as_deref()) {
        packs.said(corr, refused);
    }
    answered
}

fn answered(
    domains: &Domains,
    broker: &Broker,
    pages: &dyn Pages,
    packs: &PackHost,
    domain: &str,
    frame: &Envelope,
) -> Result<Value, ErrorBody> {
    let name = frame.name.as_deref().ok_or_else(|| refusal(Code::Invalid, false, "a request needs a name"))?;
    if !domains.may_ask(domain, name) {
        return Err(refusal(Code::Unauthorized, false, format!("the domain `{domain}` is not granted `{name}`")));
    }
    match name {
        STORE => crate::stores::answer(broker, domain, frame),
        PAGE => answer(broker, pages, domain, frame),
        SCRIPT => crate::pack_host::answer(packs, broker, pages, domain, frame),
        other => Err(refusal(Code::Unsupported, false, format!("the shell answers no `{other}` yet"))),
    }
}

/// The address and the title of the page open in a tab of one of `domain`'s applications.
///
/// # Errors
/// `unrecorded` with no cause the shell issued to that domain; `invalid` for a body that is not `{}` or
/// `{application}`; `unauthorized` for a domain with no application or an application that is not its own;
/// `not_found` when no such tab shows a page; `deadline` when the webview is late; `internal` when it cannot be read.
pub(crate) fn answer(broker: &Broker, pages: &dyn Pages, domain: &str, frame: &Envelope) -> Result<Value, ErrorBody> {
    broker.caused(domain, frame.corr.as_deref())?;
    let named = match &frame.body {
        Value::Null => None,
        Value::Object(members) => {
            if let Some(extra) = members.keys().find(|k| *k != APPLICATION) {
                return Err(refusal(
                    Code::Invalid,
                    false,
                    format!("`{PAGE}` takes an application's id and nothing else; `{extra}` is not one"),
                ));
            }
            match members.get(APPLICATION) {
                None => None,
                Some(Value::String(id)) => Some(id.as_str()),
                Some(_) => return Err(refusal(Code::Invalid, false, format!("`{APPLICATION}` is an application's id"))),
            }
        }
        _ => return Err(refusal(Code::Invalid, false, format!("the body of `{PAGE}` is `{{}}` or `{{{APPLICATION}}}`"))),
    };
    let mut own: Vec<&'static str> = apps::APPS.iter().filter(|a| a.domain == Some(domain)).map(|a| a.id).collect();
    if own.is_empty() {
        return Err(refusal(Code::Unauthorized, false, format!("the domain `{domain}` has no application")));
    }
    if let Some(id) = named {
        own.retain(|a| *a == id);
        if own.is_empty() {
            return Err(refusal(Code::Unauthorized, false, format!("`{id}` is not an application of the domain `{domain}`")));
        }
    }
    match pages.read(&own) {
        Read::Page { url, title } => Ok(json!({ "url": url, "title": title })),
        Read::None => Err(refusal(Code::NotFound, false, format!("no page is open in a tab of {}", own.join(", ")))),
        Read::Late => Err(refusal(Code::Deadline, true, "the page did not answer in time")),
        Read::Unreadable => Err(refusal(Code::Internal, true, "the open page could not be read")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;
    use crate::stores::{broker_in, TestFolder};
    use crate::tools::{call_by_hand, route, Runtimes};
    use ipc::Kind;
    use jobs_contract::{DOMAIN, PAGE_OPEN, PAGE_OPEN_TOOL};
    use std::sync::Mutex;

    const URL: &str = "https://example.test/jobs/view/4242/";
    const TITLE: &str = "Staff Engineer at Acme";

    /// The pages, played: what was asked is kept and the answer is what the test set.
    struct Shown(Read, Mutex<Vec<Vec<&'static str>>>);

    impl Shown {
        fn new(read: Read) -> Self {
            Self(read, Mutex::new(Vec::new()))
        }
        fn open() -> Self {
            Self::new(Read::Page { url: URL.into(), title: TITLE.into() })
        }
        fn asked(&self) -> Vec<Vec<&'static str>> {
            self.1.lock().unwrap().clone()
        }
    }

    impl Pages for Shown {
        fn read(&self, applications: &[&'static str]) -> Read {
            self.1.lock().unwrap().push(applications.to_vec());
            self.0.clone()
        }
    }

    /// The door as these tests ask it: with a pack host of its own, which the `page` and `store` questions never use.
    fn asked(domains: &Domains, broker: &Broker, pages: &dyn Pages, domain: &str, frame: &Envelope) -> Result<Value, ErrorBody> {
        super::asked(domains, broker, pages, &PackHost::of_app(), domain, frame)
    }

    fn frame(name: &str, corr: Option<&str>, body: Value) -> Envelope {
        Envelope { name: Some(name.to_owned()), corr: corr.map(str::to_owned), body, ..Envelope::new(Kind::Request, 1) }
    }

    fn code(outcome: Result<Value, ErrorBody>) -> Code {
        outcome.expect_err("a refusal").code
    }

    /// The runtime of `jobs`, played as its crate serves `page.open.read` (the shell never links that crate): one
    /// `page` question with the request's own cause, and the page wrapped as the contract's answer.
    struct Played<'a> {
        broker: &'a Broker,
        pages: &'a Shown,
        /// The pack host of the call: the one `route` expects the id in, so the page host's refusal is kept under it.
        packs: &'a PackHost,
        seen: Mutex<Vec<String>>,
    }

    impl Runtimes for Played<'_> {
        fn call_begins(&self, domain: &str) -> Option<u64> {
            self.seen.lock().unwrap().push(format!("begins {domain}"));
            (domain == DOMAIN).then_some(3)
        }
        fn call_ends(&self, domain: &str, id: u64) {
            self.seen.lock().unwrap().push(format!("ends {domain} {id}"));
        }
        fn request(&self, domain: &str, name: &str, _body: Value, corr: &str, _deadline: Duration) -> Result<Value, ErrorBody> {
            self.seen.lock().unwrap().push(format!("request {domain} {name} {corr}"));
            let page = super::asked(&Domains::of_app(), self.broker, self.pages, self.packs, domain, &frame(PAGE, Some(corr), json!({})))?;
            Ok(json!({ "pages": [page], "total": 1 }))
        }
    }

    #[test]
    fn a_runtime_reads_the_page_of_its_own_applications_with_a_cause_the_shell_issued() {
        let folder = TestFolder::new("page-host");
        let (broker, pages, domains) = (broker_in(folder.0.clone()), Shown::open(), Domains::of_app());
        broker.admit("st-1", DOMAIN).unwrap();
        for body in [json!({}), Value::Null, json!({ "application": "jobs" })] {
            assert_eq!(
                asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, Some("st-1"), body)).unwrap(),
                json!({ "url": URL, "title": TITLE })
            );
        }
        assert_eq!(
            pages.asked(),
            vec![vec!["linkedin", "jobs"], vec!["linkedin", "jobs"], vec!["jobs"]],
            "only the applications of the asking domain"
        );
        assert!(!folder.0.exists(), "a page read opens no store");
    }

    #[test]
    fn a_page_question_with_no_cause_or_a_cause_nobody_issued_is_unrecorded_and_touches_no_page() {
        let folder = TestFolder::new("page-host");
        let (broker, pages, domains) = (broker_in(folder.0.clone()), Shown::open(), Domains::of_app());
        assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, None, json!({})))), Code::Unrecorded);
        assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, Some(""), json!({})))), Code::Unrecorded);
        assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, Some("st-made-up"), json!({})))), Code::Unrecorded);
        broker.admit("st-1", DOMAIN).unwrap();
        broker.release("st-1");
        assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, Some("st-1"), json!({})))), Code::Unrecorded);
        assert!(pages.asked().is_empty(), "no webview was touched for a refused question");
    }

    #[test]
    fn a_domain_reaches_no_page_of_another_domain_s_application_and_nothing_its_entry_does_not_list() {
        let folder = TestFolder::new("page-host");
        let (broker, pages, domains) = (broker_in(folder.0.clone()), Shown::open(), Domains::of_app());
        broker.admit("st-1", DOMAIN).unwrap();
        // The browser is another domain's, Instagram is no domain's, and `nowhere` is no application. LinkedIn is this domain's own.
        for application in ["browser", "instagram", "nowhere"] {
            assert_eq!(
                code(asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, Some("st-1"), json!({ "application": application })))),
                Code::Unauthorized,
                "{application}"
            );
        }
        // The pipe is another domain's: the same frame, cause included, is refused; its entry lists nothing.
        assert_eq!(code(asked(&domains, &broker, &pages, "alpha", &frame(PAGE, Some("st-1"), json!({})))), Code::Unauthorized);
        // The page host itself, asked past the registry, still refuses a cause issued to another domain.
        assert_eq!(code(answer(&broker, &pages, "alpha", &frame(PAGE, Some("st-1"), json!({})))), Code::Unauthorized);
        for name in ["secret", "net", "schedule", "blob", "sql"] {
            assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &frame(name, Some("st-1"), json!({})))), Code::Unauthorized, "{name}");
        }
        assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &Envelope::new(Kind::Request, 1))), Code::Invalid);
        assert!(pages.asked().is_empty());
    }

    #[test]
    fn a_page_question_takes_an_application_s_id_and_nothing_else() {
        let folder = TestFolder::new("page-host");
        let (broker, pages, domains) = (broker_in(folder.0.clone()), Shown::open(), Domains::of_app());
        broker.admit("st-1", DOMAIN).unwrap();
        for body in [
            json!({ "application": 7 }),
            json!({ "script": "document.body.innerText" }),
            json!({ "application": "jobs", "url": "https://example.test/" }),
            json!("jobs"),
            json!(["jobs"]),
        ] {
            assert_eq!(code(asked(&domains, &broker, &pages, DOMAIN, &frame(PAGE, Some("st-1"), body.clone()))), Code::Invalid, "{body}");
        }
        assert!(pages.asked().is_empty());
    }

    #[test]
    fn no_page_open_is_not_found_a_late_webview_is_a_deadline_and_an_unreadable_one_is_internal() {
        let folder = TestFolder::new("page-host");
        let (broker, domains) = (broker_in(folder.0.clone()), Domains::of_app());
        broker.admit("st-1", DOMAIN).unwrap();
        for (read, expected, retryable) in
            [(Read::None, Code::NotFound, false), (Read::Late, Code::Deadline, true), (Read::Unreadable, Code::Internal, true)]
        {
            let refused = asked(&domains, &broker, &Shown::new(read), DOMAIN, &frame(PAGE, Some("st-1"), json!({}))).unwrap_err();
            assert_eq!((refused.code, refused.retryable), (expected, retryable));
            assert!(!refused.detail.contains(URL) && !refused.detail.contains(TITLE));
        }
    }

    #[test]
    fn the_page_tool_is_routed_to_its_domain_which_asks_the_page_host_and_the_holder_and_the_id_are_given_back() {
        let folder = TestFolder::new("page-host");
        let (broker, pages, packs) = (broker_in(folder.0.clone()), Shown::open(), PackHost::of_app());
        let route = |runtimes: &Played<'_>, corr: &str| {
            route(&Domains::of_app(), &broker, runtimes, &packs, PAGE_OPEN_TOOL, &Value::Null, corr).result
        };
        let played = Played { broker: &broker, pages: &pages, packs: &packs, seen: Mutex::new(Vec::new()) };
        let got = route(&played, "st-1").unwrap();
        assert_eq!(got, json!({ "pages": [{ "url": URL, "title": TITLE }], "total": 1 }));
        assert_eq!(
            *played.seen.lock().unwrap(),
            ["begins jobs".to_owned(), format!("request jobs {PAGE_OPEN} st-1"), "ends jobs 3".to_owned()]
        );
        assert_eq!(code(answer(&broker, &pages, DOMAIN, &frame(PAGE, Some("st-1"), json!({})))), Code::Unrecorded, "the id was given back");
        // With no step nothing is asked of the runtime or of a page.
        assert_eq!(route(&played, "").unwrap_err().code, Code::Unrecorded);
        assert_eq!(played.seen.lock().unwrap().len(), 3);
        // Each refusal of the page host ends the call the same way: nothing held, nothing admitted. Its detail is the
        // shell's own, kept under the call's id, so it is the one the call answers with.
        for (read, expected, detail) in [
            (Read::None, Code::NotFound, "no page is open in a tab of linkedin, jobs"),
            (Read::Late, Code::Deadline, "the page did not answer in time"),
        ] {
            let closed = Shown::new(read);
            let played = Played { broker: &broker, pages: &closed, packs: &packs, seen: Mutex::new(Vec::new()) };
            let refused = route(&played, "st-2").unwrap_err();
            assert_eq!((refused.code, refused.detail.as_str()), (expected, detail));
            assert_eq!(played.seen.lock().unwrap().last().map(String::as_str), Some("ends jobs 3"));
            assert_eq!(code(answer(&broker, &closed, DOMAIN, &frame(PAGE, Some("st-2"), json!({})))), Code::Unrecorded);
        }
    }

    #[test]
    fn a_page_read_by_hand_is_one_step_that_keeps_counts_and_nothing_of_the_page() {
        let folder = TestFolder::new("page-host");
        std::fs::create_dir_all(&folder.0).unwrap();
        let file = folder.0.join("history.sqlite");
        let history = History::open(&file).expect("a history");
        let (broker, pages, packs) = (broker_in(folder.0.join("data")), Shown::open(), PackHost::of_app());
        let played = Played { broker: &broker, pages: &pages, packs: &packs, seen: Mutex::new(Vec::new()) };
        let answered = call_by_hand(&history, &Domains::of_app(), &broker, &played, &packs, PAGE_OPEN_TOOL, &Value::Null).unwrap();
        assert_eq!(
            (answered["tool"].as_str(), answered["domain"].as_str(), answered["found"].as_u64(), answered["read"].as_u64()),
            (Some(PAGE_OPEN_TOOL), Some(DOMAIN), Some(1), Some(1))
        );
        assert_eq!(answered["result"]["pages"][0], json!({ "url": URL, "title": TITLE }), "the person who asked sees it");
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let kept = history.list(&day).unwrap();
        let step = &kept["episodes"][0]["steps"][0];
        assert_eq!((step["status"].as_str(), step["label_key"].as_str()), (Some("ok"), Some(PAGE_OPEN_TOOL)));
        let text = kept.to_string();
        assert!(text.contains("\"found\":1"), "the counts are kept: {text}");
        assert!(!text.contains(URL) && !text.contains(TITLE) && !text.contains("example.test"), "nothing of the page is kept: {text}");
        // The file itself holds neither.
        drop(history);
        let bytes = std::fs::read(&file).unwrap();
        let holds = |needle: &str| bytes.windows(needle.len()).any(|w| w == needle.as_bytes());
        assert!(!holds(URL) && !holds(TITLE));
    }

    #[test]
    fn a_page_read_by_hand_with_no_page_open_fails_its_step_with_the_specification_s_code() {
        let folder = TestFolder::new("page-host");
        std::fs::create_dir_all(&folder.0).unwrap();
        let history = History::open(&folder.0.join("history.sqlite")).expect("a history");
        let (broker, pages, packs) = (broker_in(folder.0.join("data")), Shown::new(Read::None), PackHost::of_app());
        let played = Played { broker: &broker, pages: &pages, packs: &packs, seen: Mutex::new(Vec::new()) };
        let said = call_by_hand(&history, &Domains::of_app(), &broker, &played, &packs, PAGE_OPEN_TOOL, &Value::Null).unwrap_err();
        assert!(said.contains("(not_found)") && said.contains("no page is open"), "{said}");
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let kept = history.list(&day).unwrap();
        let step = &kept["episodes"][0]["steps"][0];
        let episode = &kept["episodes"][0];
        assert_eq!((episode["outcome"].as_str(), episode["code"].as_str()), (Some("failed"), Some("not_found")));
        assert_eq!((step["status"].as_str(), step["code"].as_str(), step["counts"].is_null()), (Some("failed"), Some("not_found"), true));
    }
}
