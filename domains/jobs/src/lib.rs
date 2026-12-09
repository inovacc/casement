//! The `jobs` domain as its runtime runs it (`docs/designs/platform-architecture.md`, "Persistence": "A rule that
//! needs a decision runs in the runtime").
//!
//! This crate holds no data and opens nothing. What it needs of the store it asks the shell for, by the name of a
//! stored operation of its contract, and the shell's broker decides whether it runs.
#![forbid(unsafe_code)]

pub mod posting_key;

use ipc::runtime::{Shell, PAGE, SCRIPT, STORE};
use ipc::serde_json::{self, json, Value};
use ipc::{Code, ErrorBody};
use jobs_contract::{
    ListedPosting, ListedPostings, OpenPage, OpenPages, PageRequest, RankCandidates, RankRequest, ReadPosting, Recorded, SavedPage,
    SeenCounts, SeenPosting, SeenPut, SeenRecord, DEFAULT_PAGE, DEFAULT_RANK_LIMIT, LISTED_MAX, LISTED_NOTHING_READ, LISTED_NO_LINK,
    LISTED_TEXT_BYTES, LISTED_TITLE_BYTES, LISTING_OUTPUT, LISTING_PACK, LISTING_SCRIPT, MAX_PAGE, PAGE_LISTED, PAGE_OPEN, RANK_CANDIDATES,
    RECORD_MAX, SAVED_LIST, SAVED_PAGE, SEEN_CANDIDATES, SEEN_PUT, SEEN_RECORD,
};

/// The domain's id, as the worker's `--domain` names it.
pub use jobs_contract::DOMAIN;

fn refused(code: Code, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable: false, detail: detail.into() }
}

/// One request of the shell to this domain. A name the contract does not have is `unsupported`.
///
/// # Errors
/// The domain's own refusal, or the shell's.
pub fn request(name: &str, body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
    match name {
        SAVED_LIST => saved_list(body, shell),
        PAGE_OPEN => page_open(body, shell),
        PAGE_LISTED => page_listed(body, shell),
        RANK_CANDIDATES => rank_candidates(body, shell),
        SEEN_RECORD => seen_record(body, shell),
        _ => Err(refused(Code::Unsupported, format!("the jobs domain has no request named `{name}`"))),
    }
}

/// The page that is asked of the store for a request: the default size when none is given, and never more than the
/// contract's row limit, whatever was asked.
fn page_of(body: &Value) -> Result<PageRequest, ErrorBody> {
    let asked: PageRequest = match body {
        Value::Null => PageRequest::default(),
        // An object only: serde would also read the members from a list, in order.
        other if !other.is_object() => return Err(refused(Code::Invalid, format!("the body of `{SAVED_LIST}` is not a page request"))),
        other => serde_json::from_value(other.clone())
            .map_err(|_| refused(Code::Invalid, format!("the body of `{SAVED_LIST}` is not a page request")))?,
    };
    match asked.limit {
        Some(0) => Err(refused(Code::Invalid, "`limit` must be at least 1")),
        limit => Ok(PageRequest { limit: Some(limit.unwrap_or(DEFAULT_PAGE).min(MAX_PAGE)), after: asked.after }),
    }
}

fn saved_list(body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
    let page = page_of(body)?;
    let params = serde_json::to_value(&page).map_err(|_| refused(Code::Internal, "the page request could not be written"))?;
    let answer = shell.ask(STORE, json!({ "operation": SAVED_PAGE, "params": params }))?;
    // What goes back to the shell is the contract's page and nothing else the store may have said.
    let page: SavedPage = serde_json::from_value(answer)
        .map_err(|_| refused(Code::Internal, format!("the store's answer to `{SAVED_PAGE}` is not a page of saved postings")))?;
    serde_json::to_value(page).map_err(|_| refused(Code::Internal, "the page could not be written"))
}

/// The seen postings waiting to be ranked (ai-job-search `rank_state.py candidates`, BACKLOG AJS-4): the default
/// number when none is asked, never more than the contract's row limit, and a limit of 0 refused.
fn rank_candidates(body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
    let invalid = || refused(Code::Invalid, format!("the body of `{RANK_CANDIDATES}` is not a ranking request"));
    let asked: RankRequest = match body {
        Value::Null => RankRequest::default(),
        other if !other.is_object() => return Err(invalid()),
        other => serde_json::from_value(other.clone()).map_err(|_| invalid())?,
    };
    let limit = match asked.limit {
        Some(0) => return Err(refused(Code::Invalid, "`limit` must be at least 1")),
        limit => limit.unwrap_or(DEFAULT_RANK_LIMIT).min(MAX_PAGE),
    };
    let params = serde_json::to_value(RankRequest { limit: Some(limit) })
        .map_err(|_| refused(Code::Internal, "the ranking request could not be written"))?;
    let answer = shell.ask(STORE, json!({ "operation": SEEN_CANDIDATES, "params": params }))?;
    let candidates: RankCandidates = serde_json::from_value(answer)
        .map_err(|_| refused(Code::Internal, format!("the store's answer to `{SEEN_CANDIDATES}` is not a list of candidates")))?;
    serde_json::to_value(candidates).map_err(|_| refused(Code::Internal, "the candidates could not be written"))
}

/// The page a Job Search tab has open (slice P5a): this runtime holds no webview, so it asks the shell's page host,
/// naming no application: the shell answers for this domain's own. What goes back is the address and the title and
/// nothing else the shell may have said; the shell's refusal (no page open, the webview late) is passed as it is.
fn page_open(body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
    if !(body.is_null() || body.as_object().is_some_and(serde_json::Map::is_empty)) {
        return Err(refused(Code::Invalid, format!("`{PAGE_OPEN}` takes no argument")));
    }
    let answer = shell.ask(PAGE, json!({}))?;
    let page: OpenPage = serde_json::from_value(answer)
        .map_err(|_| refused(Code::Internal, format!("the shell's answer to `{PAGE}` is not a page's address and title")))?;
    serde_json::to_value(OpenPages { pages: vec![page], total: 1 }).map_err(|_| refused(Code::Internal, "the page could not be written"))
}

/// Whether `url` is exactly a posting's canonical address: `https://www.linkedin.com/jobs/view/<1 to 20 digits>/`.
/// The script builds that address from the id alone, whichever of the two forms the page's link had.
fn posting_address(url: &str) -> bool {
    url.strip_prefix("https://www.linkedin.com/jobs/view/")
        .and_then(|rest| rest.strip_suffix('/'))
        .is_some_and(|id| (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
}

/// The text cut to `most` bytes of UTF-8, at a character boundary.
fn cut(text: &str, most: usize) -> String {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// One row of a script's value as a posting, or `None` when it does not fit: a member that is not a string, an empty
/// title or company, an address outside the exact form.
fn listed(row: &Value) -> Option<ListedPosting> {
    let text = |name: &str| row.get(name).and_then(Value::as_str);
    let (title, company, url) = (text("title")?.trim(), text("company")?.trim(), text("url")?);
    if title.is_empty() || company.is_empty() || !posting_address(url) {
        return None;
    }
    let place = text("place").unwrap_or_default().trim();
    Some(ListedPosting {
        title: cut(title, LISTED_TITLE_BYTES),
        company: cut(company, LISTED_TEXT_BYTES),
        place: cut(place, LISTED_TEXT_BYTES),
        url: url.to_owned(),
    })
}

/// The postings listed on the jobs page open in Job Search (slice P5b-1). This runtime holds no webview and no
/// script: it asks the shell's pack host by the pack's and the script's names. What the shell hands back is checked
/// only for its generic shape, so what a posting is gets decided here: a row that does not fit is dropped and
/// counted, and a page with no posting link, or with links and no row that fits, is a refusal and never an empty list.
fn page_listed(body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
    if !(body.is_null() || body.as_object().is_some_and(serde_json::Map::is_empty)) {
        return Err(refused(Code::Invalid, format!("`{PAGE_LISTED}` takes no argument")));
    }
    let answer = shell.ask(SCRIPT, json!({ "pack": LISTING_PACK, "script": LISTING_SCRIPT }))?;
    if answer.get("output").and_then(Value::as_str) != Some(LISTING_OUTPUT) {
        return Err(refused(Code::Invalid, format!("the script's output is not `{LISTING_OUTPUT}`")));
    }
    let value = answer.get("value").ok_or_else(|| refused(Code::Internal, "the shell's answer to `script` has no value"))?;
    let (Some(seen), Some(rows)) = (value.get("seen").and_then(Value::as_u64), value.get("rows").and_then(Value::as_array)) else {
        return Err(refused(Code::Internal, "the script's value is not a listing"));
    };
    if seen == 0 {
        return Err(refused(Code::NotFound, LISTED_NO_LINK));
    }
    let postings: Vec<ListedPosting> = rows.iter().filter_map(listed).take(LISTED_MAX).collect();
    if postings.is_empty() {
        return Err(refused(Code::Internal, LISTED_NOTHING_READ));
    }
    let dropped = (rows.len() - postings.len()) as u64;
    let new = record_seen(&postings, shell)?;
    // Whether the read was cut is not said here: the shell counts it from the run it admitted (`cap` of the tool's
    // declaration), so a runtime cannot word a cut.
    serde_json::to_value(ListedPostings { postings, total: seen, dropped, new })
        .map_err(|_| refused(Code::Internal, "the listing could not be written"))
}

/// Records the listed postings under their canonical keys (ai-job-search's `seen_jobs.json`, kept by Casement's store)
/// and returns how many were never seen before. A store that refuses fails the listing: a read that could not be
/// recorded is not reported as recorded.
fn record_seen(postings: &[ListedPosting], shell: &mut dyn Shell) -> Result<u64, ErrorBody> {
    let put = SeenPut {
        postings: postings
            .iter()
            .map(|p| SeenPosting {
                key: posting_key::make_key(&p.company, &p.title, &p.url),
                title: p.title.clone(),
                company: p.company.clone(),
                place: p.place.clone(),
                url: p.url.clone(),
            })
            .collect(),
    };
    let params = serde_json::to_value(&put).map_err(|_| refused(Code::Internal, "the postings to record could not be written"))?;
    let answer = shell.ask(STORE, json!({ "operation": SEEN_PUT, "params": params }))?;
    let counts: SeenCounts = serde_json::from_value(answer)
        .map_err(|_| refused(Code::Internal, format!("the store's answer to `{SEEN_PUT}` is not counts of postings")))?;
    Ok(counts.new)
}

/// One posting the shell read as a posting to record, or `None` when it does not fit: no title, or an address that is
/// not `https://` with a host. The company may be absent: the key then says `unknown-company`.
fn read(p: &ReadPosting) -> Option<SeenPosting> {
    let (title, company, url) = (p.title.trim(), p.company.trim(), p.url.trim());
    let host = url.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    if title.is_empty() || host.is_empty() || url.chars().any(char::is_whitespace) {
        return None;
    }
    Some(SeenPosting {
        key: posting_key::make_key(company, title, url),
        title: cut(title, LISTED_TITLE_BYTES),
        company: cut(company, LISTED_TEXT_BYTES),
        place: cut(p.place.trim(), LISTED_TEXT_BYTES),
        url: url.to_owned(),
    })
}

/// Records postings the shell read on the job sources' listings as seen, under their canonical keys, and says how many
/// were never seen before. The store takes [`LISTED_MAX`] at a time, so it is asked once per that many. A store that
/// refuses fails the whole request: what an earlier part recorded stays recorded and is counted as known next time.
fn seen_record(body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
    let not_postings = || refused(Code::Invalid, format!("the body of `{SEEN_RECORD}` is not postings to record"));
    if !body.is_object() {
        return Err(not_postings());
    }
    let asked: SeenRecord = serde_json::from_value(body.clone()).map_err(|_| not_postings())?;
    if asked.postings.len() > RECORD_MAX {
        return Err(refused(Code::Invalid, format!("`postings` holds more than {RECORD_MAX}")));
    }
    let fit: Vec<SeenPosting> = asked.postings.iter().filter_map(read).collect();
    let mut done = Recorded { new: 0, known: 0, dropped: (asked.postings.len() - fit.len()) as u64 };
    let sum = |a: u64, b: u64| a.checked_add(b).ok_or_else(|| refused(Code::Internal, "the store's counts do not add up"));
    for part in fit.chunks(LISTED_MAX) {
        let params = serde_json::to_value(SeenPut { postings: part.to_vec() })
            .map_err(|_| refused(Code::Internal, "the postings to record could not be written"))?;
        let answer = shell.ask(STORE, json!({ "operation": SEEN_PUT, "params": params }))?;
        let counts: SeenCounts = serde_json::from_value(answer)
            .map_err(|_| refused(Code::Internal, format!("the store's answer to `{SEEN_PUT}` is not counts of postings")))?;
        done.new = sum(done.new, counts.new)?;
        done.known = sum(done.known, counts.known)?;
    }
    serde_json::to_value(done).map_err(|_| refused(Code::Internal, "the counts could not be written"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postings_the_shell_read_are_recorded_by_twenty_under_their_keys_and_the_unfit_are_counted() {
        let posting = |n: usize| json!({ "title": format!("Desenvolvedor {n}"), "company": "", "place": "", "url": format!("https://www.vagas.com.br/vagas/v{n}/dev") });
        let mut rows: Vec<Value> = (1..=21).map(posting).collect();
        rows.push(json!({ "title": " ", "company": "Acme", "place": "", "url": "https://example.test/job/1" }));
        rows.push(json!({ "title": "T", "company": "Acme", "place": "", "url": "http://example.test/job/2" }));
        rows.push(json!({ "title": "T", "company": "Acme", "place": "", "url": "https:///job/3" }));
        let mut shell = Fake { asked: Vec::new(), answer: Ok(Value::Null), store: Some(Ok(json!({ "new": 1, "known": 2 }))) };
        let got: Recorded = serde_json::from_value(request(SEEN_RECORD, &json!({ "postings": rows }), &mut shell).unwrap()).unwrap();
        assert_eq!(got, Recorded { new: 2, known: 4, dropped: 3 }, "two questions to the store, each answering 1 new and 2 known");
        let sizes: Vec<usize> = shell
            .asked
            .iter()
            .map(|(n, b)| b["params"]["postings"].as_array().map_or(0, Vec::len) * usize::from(n == STORE && b["operation"] == SEEN_PUT))
            .collect();
        assert_eq!(sizes, [20, 1]);
        assert_eq!(shell.asked[0].1["params"]["postings"][0]["key"], "unknown-company_desenvolvedor-1");
    }

    #[test]
    fn a_record_of_nothing_asks_no_store_and_a_body_outside_the_form_or_past_the_limit_is_refused() {
        let mut shell = Fake { asked: Vec::new(), answer: Ok(Value::Null), store: Some(Ok(json!({ "new": 9, "known": 9 }))) };
        let got: Recorded = serde_json::from_value(request(SEEN_RECORD, &json!({ "postings": [] }), &mut shell).unwrap()).unwrap();
        assert_eq!(got, Recorded { new: 0, known: 0, dropped: 0 });
        assert!(shell.asked.is_empty());
        let one = json!({ "title": "T", "company": "C", "place": "", "url": "https://example.test/j" });
        assert!(request(SEEN_RECORD, &json!({ "postings": vec![one.clone(); RECORD_MAX] }), &mut shell).is_ok());
        let asked_before = shell.asked.len();
        assert_eq!(asked_before, RECORD_MAX / LISTED_MAX);
        assert_eq!(
            request(SEEN_RECORD, &json!({ "postings": vec![one.clone(); RECORD_MAX + 1] }), &mut shell).unwrap_err().code,
            Code::Invalid
        );
        assert_eq!(request(SEEN_RECORD, &Value::Null, &mut shell).unwrap_err().code, Code::Invalid);
        assert_eq!(
            request(SEEN_RECORD, &json!({ "postings": [{ "title": "T", "href": "x" }] }), &mut shell).unwrap_err().code,
            Code::Invalid
        );
        assert_eq!(shell.asked.len(), asked_before, "a refused body asks the store nothing");
        let no = ErrorBody { code: Code::Unrecorded, retryable: false, detail: "the store is closed".into() };
        let mut closed = Fake { asked: Vec::new(), answer: Ok(Value::Null), store: Some(Err(no.clone())) };
        assert_eq!(request(SEEN_RECORD, &json!({ "postings": [one] }), &mut closed).unwrap_err(), no);
    }

    fn row(n: u64) -> Value {
        json!({ "title": format!("Title {n}"), "company": "Acme", "place": "Lisbon, Portugal", "url": format!("https://www.linkedin.com/jobs/view/{n}/") })
    }

    fn script_answer(value: Value) -> Result<Value, ErrorBody> {
        Ok(json!({ "pack": LISTING_PACK, "version": "0.1.0", "script": LISTING_SCRIPT, "output": LISTING_OUTPUT, "value": value }))
    }

    #[test]
    fn the_listing_asks_the_pack_host_by_name_and_answers_the_contract_s_type() {
        let mut shell = listing(script_answer(json!({ "rows": [row(1), row(2)], "seen": 5, "hidden": 1 })), 2);
        let got = request(PAGE_LISTED, &json!({}), &mut shell).unwrap();
        assert_eq!(
            shell.asked[0],
            (SCRIPT.to_owned(), json!({ "pack": "linkedin-jobs", "script": "listing" })),
            "one question to the pack host: no text of a script, no application, no address"
        );
        assert_eq!(shell.asked.iter().filter(|(n, _)| n == SCRIPT).count(), 1);
        let listed: ListedPostings = serde_json::from_value(got.clone()).unwrap();
        assert_eq!((listed.postings.len(), listed.total, listed.dropped), (2, 5, 0));
        assert_eq!(got["postings"][0], row(1));
        assert!(got.get("page").is_none() && got.get("hidden").is_none());
        let mut argued = fake(script_answer(json!({ "rows": [row(1)], "seen": 1, "hidden": 0 })));
        assert_eq!(request(PAGE_LISTED, &json!({ "url": "https://example.test/" }), &mut argued).unwrap_err().code, Code::Invalid);
        assert!(argued.asked.is_empty());
    }

    /// A-11.
    #[test]
    fn a_page_with_no_link_or_with_no_fitting_row_is_a_refusal_and_never_an_empty_list() {
        let mut none = fake(script_answer(json!({ "rows": [], "seen": 0, "hidden": 0 })));
        let e = request(PAGE_LISTED, &json!({}), &mut none).unwrap_err();
        assert_eq!((e.code, e.detail.as_str(), e.retryable), (Code::NotFound, LISTED_NO_LINK, false));
        let unfit = json!([{ "title": "", "company": "Acme", "place": "", "url": "https://www.linkedin.com/jobs/view/1/" }, { "title": "T", "company": "C", "place": "", "url": "https://example.test/jobs/view/2/" }, { "title": "T", "company": 5, "url": "https://www.linkedin.com/jobs/view/3/" }]);
        let mut nothing = fake(script_answer(json!({ "rows": unfit, "seen": 3, "hidden": 0 })));
        let e = request(PAGE_LISTED, &json!({}), &mut nothing).unwrap_err();
        assert_eq!((e.code, e.detail.as_str(), e.retryable), (Code::Internal, LISTED_NOTHING_READ, false));
    }

    /// A-11.
    #[test]
    fn a_row_outside_the_exact_form_is_dropped_and_counted_and_a_21st_row_is_not_kept() {
        let mut rows: Vec<Value> = (1..=21).map(row).collect();
        let mut many = listing(script_answer(json!({ "rows": rows.clone(), "seen": 30, "hidden": 0 })), 0);
        let got: ListedPostings = serde_json::from_value(request(PAGE_LISTED, &json!({}), &mut many).unwrap()).unwrap();
        assert_eq!((got.postings.len(), got.total, got.dropped), (20, 30, 1));
        assert_eq!(got.postings[19].url, "https://www.linkedin.com/jobs/view/20/");
        // The answer holds no member that says a read was cut (the shell counts it): 25 on the page, 20 rows.
        let mut capped = listing(script_answer(json!({ "rows": (1..=20).map(row).collect::<Vec<Value>>(), "seen": 25, "hidden": 0 })), 0);
        let wire = request(PAGE_LISTED, &json!({}), &mut capped).unwrap();
        assert_eq!(wire.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(), ["dropped", "new", "postings", "total"]);
        let got: ListedPostings = serde_json::from_value(wire).unwrap();
        assert_eq!((got.postings.len(), got.total, got.dropped), (20, 25, 0));
        for bad in [
            "https://www.linkedin.com/jobs/view/7",
            "https://www.linkedin.com/jobs/view/7/?refId=x",
            "https://www.linkedin.com/jobs/view//",
            "https://www.linkedin.com/jobs/view/123456789012345678901/",
            "https://www.linkedin.com/jobs/search-results/?currentJobId=7",
            "https://www.linkedin.com/jobs/view/7a/",
            "http://www.linkedin.com/jobs/view/7/",
            "https://www.linkedin.com.evil.test/jobs/view/7/",
            "javascript:alert(1)",
        ] {
            assert!(!posting_address(bad), "{bad}");
        }
        assert!(posting_address("https://www.linkedin.com/jobs/view/123456789012345/"));
        assert!(posting_address("https://www.linkedin.com/jobs/view/12345678901234567890/"));
        rows.truncate(2);
        rows[1]["url"] = json!("https://www.linkedin.com/jobs/view/7/?refId=x");
        let mut one = listing(script_answer(json!({ "rows": rows, "seen": 2, "hidden": 0 })), 1);
        let got: ListedPostings = serde_json::from_value(request(PAGE_LISTED, &json!({}), &mut one).unwrap()).unwrap();
        assert_eq!((got.postings.len(), got.dropped), (1, 1));
    }

    #[test]
    fn a_text_is_cut_to_its_bound_at_a_character_boundary_and_another_output_is_refused() {
        let long = json!({ "title": "é".repeat(100), "company": "ç".repeat(80), "place": "x".repeat(300), "url": "https://www.linkedin.com/jobs/view/1/" });
        let mut shell = listing(script_answer(json!({ "rows": [long], "seen": 1, "hidden": 0 })), 1);
        let got: ListedPostings = serde_json::from_value(request(PAGE_LISTED, &json!({}), &mut shell).unwrap()).unwrap();
        let posting = &got.postings[0];
        assert_eq!((posting.title.len(), posting.company.len(), posting.place.len()), (160, 100, 100));
        assert_eq!(cut("aé", 2), "a");
        let mut other = fake(Ok(
            json!({ "pack": LISTING_PACK, "version": "0.1.0", "script": LISTING_SCRIPT, "output": "jobs.detail", "value": { "rows": [row(1)], "seen": 1, "hidden": 0 } }),
        ));
        assert_eq!(request(PAGE_LISTED, &json!({}), &mut other).unwrap_err().code, Code::Invalid);
        let no = ErrorBody { code: Code::Busy, retryable: true, detail: "another script is still running in that tab".into() };
        let mut refusing = fake(Err(no.clone()));
        assert_eq!(request(PAGE_LISTED, &json!({}), &mut refusing).unwrap_err(), no, "the shell's refusal goes back unchanged");
        let mut shapeless = fake(script_answer(json!({ "rows": "a sentence of the page" })));
        let e = request(PAGE_LISTED, &json!({}), &mut shapeless).unwrap_err();
        assert!(e.code == Code::Internal && !e.detail.contains("sentence"));
    }

    #[test]
    fn the_open_page_is_asked_of_the_shell_s_page_host_and_only_its_address_and_title_go_back() {
        let mut shell = fake(Ok(json!({ "url": "https://example.test/jobs/", "title": "Jobs" })));
        let got = request(PAGE_OPEN, &json!({}), &mut shell).unwrap();
        assert_eq!(shell.asked, vec![(PAGE.to_owned(), json!({}))], "one question, naming no application");
        assert_eq!(got, json!({ "pages": [{ "url": "https://example.test/jobs/", "title": "Jobs" }], "total": 1 }));
        let mut null = fake(Ok(json!({ "url": "u", "title": "t" })));
        assert!(request(PAGE_OPEN, &Value::Null, &mut null).is_ok());
    }

    #[test]
    fn the_open_page_takes_no_argument_passes_the_shell_s_refusal_and_refuses_an_answer_with_more_than_a_page() {
        let mut shell = fake(Ok(json!({ "url": "u", "title": "t" })));
        assert_eq!(request(PAGE_OPEN, &json!({ "application": "linkedin" }), &mut shell).unwrap_err().code, Code::Invalid);
        assert!(shell.asked.is_empty(), "nothing was asked");
        for code in [Code::NotFound, Code::Deadline, Code::Unauthorized, Code::Unrecorded] {
            let mut refusing = fake(Err(refused(code, "the shell said no")));
            assert_eq!(request(PAGE_OPEN, &json!({}), &mut refusing).unwrap_err().code, code);
        }
        let mut wordy = fake(Ok(json!({ "url": "u", "title": "t", "html": "<p>the page</p>" })));
        assert_eq!(request(PAGE_OPEN, &json!({}), &mut wordy).unwrap_err().code, Code::Internal);
    }

    /// A shell that keeps what it was asked and answers what it was told to; the store's answer apart when given.
    struct Fake {
        asked: Vec<(String, Value)>,
        answer: Result<Value, ErrorBody>,
        store: Option<Result<Value, ErrorBody>>,
    }

    impl Shell for Fake {
        fn ask(&mut self, name: &str, body: Value) -> Result<Value, ErrorBody> {
            self.asked.push((name.to_owned(), body));
            match (&self.store, name) {
                (Some(store), STORE) => store.clone(),
                _ => self.answer.clone(),
            }
        }
    }

    fn fake(answer: Result<Value, ErrorBody>) -> Fake {
        Fake { asked: Vec::new(), answer, store: None }
    }

    /// A shell whose pack host answers `script` and whose store records the listing with `new` postings never seen.
    fn listing(script: Result<Value, ErrorBody>, new: u64) -> Fake {
        Fake { asked: Vec::new(), answer: script, store: Some(Ok(json!({ "new": new, "known": 0 }))) }
    }

    fn candidates() -> Value {
        json!({ "candidates": [{ "key": "acme_t", "title": "T", "company": "Acme", "place": "", "url": "u", "first_seen": 7 }], "eligible": 4, "deferred": 3, "total_entries": 9 })
    }

    #[test]
    fn the_ranking_candidates_are_asked_of_the_store_with_a_limit_kept_inside_the_row_limit() {
        for (body, limit) in [
            (Value::Null, DEFAULT_RANK_LIMIT),
            (json!({}), DEFAULT_RANK_LIMIT),
            (json!({ "limit": 1 }), 1),
            (json!({ "limit": MAX_PAGE }), MAX_PAGE),
            (json!({ "limit": MAX_PAGE + 1 }), MAX_PAGE),
        ] {
            let mut shell =
                Fake { asked: Vec::new(), answer: Err(refused(Code::Internal, "only the store is asked")), store: Some(Ok(candidates())) };
            let got = request(RANK_CANDIDATES, &body, &mut shell).unwrap();
            assert_eq!(got, candidates(), "{body}");
            assert_eq!(shell.asked, [(STORE.to_owned(), json!({ "operation": SEEN_CANDIDATES, "params": { "limit": limit } }))], "{body}");
        }
        for body in [json!({ "limit": 0 }), json!({ "focus": "x" }), json!([1]), json!("ten")] {
            let mut shell = fake(Ok(candidates()));
            assert_eq!(request(RANK_CANDIDATES, &body, &mut shell).unwrap_err().code, Code::Invalid, "{body}");
            assert!(shell.asked.is_empty(), "{body}");
        }
    }

    #[test]
    fn a_store_answer_that_is_not_candidates_or_a_store_refusal_is_not_a_list() {
        let mut extra = candidates();
        extra["status"] = json!("x");
        let mut odd = Fake { asked: Vec::new(), answer: Ok(Value::Null), store: Some(Ok(extra)) };
        assert_eq!(request(RANK_CANDIDATES, &Value::Null, &mut odd).unwrap_err().code, Code::Internal);
        let busy = refused(Code::Busy, "the store is busy");
        let mut refusing = Fake { asked: Vec::new(), answer: Ok(Value::Null), store: Some(Err(busy.clone())) };
        assert_eq!(request(RANK_CANDIDATES, &Value::Null, &mut refusing).unwrap_err(), busy);
    }

    #[test]
    fn a_listing_is_recorded_under_each_posting_s_canonical_key_and_says_how_many_are_new() {
        let mut shell = listing(script_answer(json!({ "rows": [row(1), row(2)], "seen": 2, "hidden": 0 })), 1);
        let got: ListedPostings = serde_json::from_value(request(PAGE_LISTED, &json!({}), &mut shell).unwrap()).unwrap();
        assert_eq!(got.new, 1);
        assert_eq!(shell.asked.len(), 2);
        let (name, body) = &shell.asked[1];
        assert_eq!((name.as_str(), body["operation"].as_str()), (STORE, Some(SEEN_PUT)));
        let put: SeenPut = serde_json::from_value(body["params"].clone()).unwrap();
        assert_eq!(put.postings.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["acme_title-1", "acme_title-2"]);
        assert_eq!(put.postings[0].url, "https://www.linkedin.com/jobs/view/1/");
    }

    #[test]
    fn a_listing_the_store_could_not_record_is_a_refusal_not_a_listing() {
        let no = ErrorBody { code: Code::Unrecorded, retryable: false, detail: "the store is closed".into() };
        let mut shell = Fake {
            asked: Vec::new(),
            answer: script_answer(json!({ "rows": [row(1)], "seen": 1, "hidden": 0 })),
            store: Some(Err(no.clone())),
        };
        assert_eq!(request(PAGE_LISTED, &json!({}), &mut shell).unwrap_err(), no);
        let mut odd = Fake {
            asked: Vec::new(),
            answer: script_answer(json!({ "rows": [row(1)], "seen": 1, "hidden": 0 })),
            store: Some(Ok(json!({ "rows": 1 }))),
        };
        assert_eq!(request(PAGE_LISTED, &json!({}), &mut odd).unwrap_err().code, Code::Internal);
    }

    fn empty_page() -> Value {
        json!({ "postings": [], "total": 0 })
    }

    #[test]
    fn the_list_asks_the_store_for_one_page_by_the_operation_s_name() {
        let mut shell =
            fake(Ok(json!({ "postings": [{ "title": "T", "company": null, "place": null, "saved_at": 5, "link": null }], "total": 1 })));
        let got = request(SAVED_LIST, &json!({ "limit": 7 }), &mut shell).unwrap();
        assert_eq!(shell.asked, vec![(STORE.to_owned(), json!({ "operation": SAVED_PAGE, "params": { "limit": 7 } }))]);
        assert_eq!(got["total"], 1);
        assert_eq!(got["postings"][0]["title"], "T");
    }

    #[test]
    fn the_page_is_the_default_size_when_none_is_asked_and_never_over_the_row_limit() {
        for (body, limit) in
            [(Value::Null, DEFAULT_PAGE), (json!({}), DEFAULT_PAGE), (json!({ "limit": 5000 }), MAX_PAGE), (json!({ "limit": 1 }), 1)]
        {
            let mut shell = fake(Ok(empty_page()));
            request(SAVED_LIST, &body, &mut shell).unwrap();
            assert_eq!(shell.asked[0].1["params"]["limit"], limit, "{body}");
        }
        let mut shell = fake(Ok(empty_page()));
        request(SAVED_LIST, &json!({ "after": { "saved_at": 9, "row": 3 } }), &mut shell).unwrap();
        assert_eq!(shell.asked[0].1["params"]["after"], json!({ "saved_at": 9, "row": 3 }));
    }

    #[test]
    fn a_body_that_is_not_a_page_request_is_refused_before_the_store_is_asked() {
        for body in [json!({ "limit": 0 }), json!({ "limit": "ten" }), json!({ "sql": "SELECT 1" }), json!([1])] {
            let mut shell = fake(Ok(empty_page()));
            assert_eq!(request(SAVED_LIST, &body, &mut shell).unwrap_err().code, Code::Invalid, "{body}");
            assert!(shell.asked.is_empty(), "{body}");
        }
    }

    #[test]
    fn the_shell_s_refusal_goes_back_as_it_is() {
        let no = ErrorBody { code: Code::Unrecorded, retryable: false, detail: "no cause".into() };
        let mut shell = fake(Err(no.clone()));
        assert_eq!(request(SAVED_LIST, &Value::Null, &mut shell).unwrap_err(), no);
    }

    #[test]
    fn an_answer_that_is_not_a_page_is_an_internal_error_and_carries_none_of_it() {
        let mut shell = fake(Ok(json!({ "rows": [["secret text"]] })));
        let e = request(SAVED_LIST, &Value::Null, &mut shell).unwrap_err();
        assert_eq!(e.code, Code::Internal);
        assert!(!e.detail.contains("secret"));
    }

    #[test]
    fn a_name_the_contract_does_not_have_is_unsupported_and_asks_nothing() {
        let mut shell = fake(Ok(empty_page()));
        assert_eq!(request("postings.delete", &Value::Null, &mut shell).unwrap_err().code, Code::Unsupported);
        assert!(shell.asked.is_empty());
    }
}
