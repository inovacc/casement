//! The contract of the `jobs` domain (`docs/designs/platform-architecture.md`, "Persistence", "Registry"): what the
//! shell may ask its runtime, the stored operations the runtime may ask the broker for, and the types of both.
//!
//! Types only. The statement behind a stored operation is in the store crate (`stores/jobs`), which only the shell
//! links; the rule that decides what is asked is in the domain crate (`domains/jobs`), which only the worker links.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// The domain's id: the worker's `--domain` and the name of its store.
pub const DOMAIN: &str = "jobs";

/// The contract's version. The shell and the worker ship together, so the rule is equality.
pub const VERSION: u32 = 1;

/// A request of the shell to the runtime: one page of the saved postings. Body [`PageRequest`], answer [`SavedPage`].
pub const SAVED_LIST: &str = "postings.saved.list";

/// A stored operation, a read: one page of the saved postings, newest first. Parameters [`PageRequest`], result
/// [`SavedPage`].
pub const SAVED_PAGE: &str = "saved_postings.page";

/// A stored operation, a write: records the postings a listing showed, each under its canonical key (the domain's
/// `posting_key`, absorbed from ai-job-search's `seen_jobs.json`). A key not kept yet is added with its first and last
/// sighting; a key already kept has its last sighting and its count moved. Parameters [`SeenPut`], result [`SeenCounts`].
pub const SEEN_PUT: &str = "seen_postings.put";

/// A stored operation, a read: the seen postings no ranking has taken yet, oldest sighting first (ai-job-search
/// `tools/rank_state.py candidates`). Parameters [`RankRequest`], result [`RankCandidates`].
pub const SEEN_CANDIDATES: &str = "seen_postings.candidates";

/// A request of the shell to the runtime: postings the shell read on the listings of the job sources (its own order
/// "búscame trabajo para …", `job_sources::find`), to be recorded as seen under their canonical keys. Body
/// [`SeenRecord`], answer [`Recorded`]. The runtime computes each key and asks the store for [`SEEN_PUT`].
pub const SEEN_RECORD: &str = "postings.seen.record";

/// The most postings one [`SEEN_RECORD`] takes.
pub const RECORD_MAX: usize = 200;

/// A request of the shell to the runtime: the seen postings waiting to be ranked. Body [`RankRequest`], answer
/// [`RankCandidates`].
pub const RANK_CANDIDATES: &str = "postings.rank.candidates";

/// A request of the shell to the runtime: the page open in a tab of one of this domain's applications (slice P5a).
/// Body empty, answer [`OpenPages`]. The runtime holds no webview: it asks the shell's page host.
pub const PAGE_OPEN: &str = "page.open.read";

/// What this domain's runtime may ask the shell for (`docs/designs/platform-architecture.md`, "IPC", Authorization):
/// a stored operation of its own store, and a page of its own applications. The names are the protocol's
/// (`ipc::runtime::STORE`, `ipc::runtime::PAGE`); the shell's registry holds this list and refuses anything else.
pub const SHELL_ASKS: &[&str] = &["store", "page", "script"];

/// A request of the shell to the runtime: the postings listed on the jobs page open in Job Search (slice P5b-1).
/// Body empty, answer [`ListedPostings`]. The runtime holds no webview and no script: it asks the shell's pack host
/// to run [`LISTING_SCRIPT`] of [`LISTING_PACK`].
pub const PAGE_LISTED: &str = "page.postings.listed";

/// The pack and the script the listing is read with, and the one `output` name this contract accepts from it.
pub const LISTING_PACK: &str = "linkedin-jobs";
pub const LISTING_SCRIPT: &str = "listing";
pub const LISTING_OUTPUT: &str = "jobs.listing";

/// The most postings one listing holds, and the bounds of a posting's texts in UTF-8 bytes.
pub const LISTED_MAX: usize = 20;
pub const LISTED_TITLE_BYTES: usize = 160;
pub const LISTED_TEXT_BYTES: usize = 100;

/// The two refusals of [`PAGE_LISTED`] that the runtime words itself. They are fixed texts, so the shell may hand
/// them to the model; any other detail a runtime writes is not forwarded.
pub const LISTED_NO_LINK: &str = "no posting link was found on the open page: it may be signed out, still loading, or show no result";
pub const LISTED_NOTHING_READ: &str = "script.nothing_read";

/// One stored operation of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredOperation {
    pub name: &'static str,
    /// Whether it changes the store.
    pub write: bool,
}

/// Every stored operation of this contract.
pub const STORED_OPERATIONS: &[StoredOperation] = &[
    StoredOperation { name: SAVED_PAGE, write: false },
    StoredOperation { name: SEEN_PUT, write: true },
    StoredOperation { name: SEEN_CANDIDATES, write: false },
];

/// One tool this domain offers Lumi (`docs/designs/platform-architecture.md`, "Registry": the Lumi block of a
/// domain's entry). It names a request of this contract; the shell builds its catalogue from these and routes a call
/// to the domain's runtime. Whether it reads or writes is asked here; the class it finally has is the shell's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolDeclaration {
    /// The tool's name, as the model calls it.
    pub name: &'static str,
    /// What the model is told the tool does.
    pub description: &'static str,
    /// The request of this contract the tool is: its arguments are that request's body, its result that request's answer.
    pub request: &'static str,
    /// Whether it changes anything.
    pub write: bool,
    /// The kinds of record it reads.
    pub kinds: &'static [&'static str],
    /// The label of its step, English and Brazilian Portuguese.
    pub label: (&'static str, &'static str),
    /// The fields of one item of its result that name the item to the person, never its text.
    pub item_fields: &'static [&'static str],
    /// The member of its result that holds the items.
    pub items: &'static str,
    /// The member of its result that holds how many items exist.
    pub total: &'static str,
    /// For a paged tool: the member of its result that says where the next page begins, and the argument of its
    /// request that takes it. The shell hands the first to the model as the opaque `continuation_token` of the result
    /// envelope and puts a token it gets back into the second (the Lumi specification, R-02.95 and R-02.96).
    pub cursor: Option<(&'static str, &'static str)>,
    /// What the listing is, as one fixed sentence for the person's reading list, English and Brazilian Portuguese.
    /// `{returned}` and `{found}` are filled from the result, an argument's name from the call.
    pub listing: (&'static str, &'static str),
    /// Whether it reads this domain's store. The store is a copy brought once from the older product, so the shell
    /// says when it was copied beside what such a tool read; a tool that reads the source itself (a page) says `false`.
    pub reads_store: bool,
    /// For a tool with a cap of its own and no next page: the most items one read takes. The shell says a result was
    /// cut, in the result envelope (`truncated`, `omitted`; the Lumi specification, R-02.95) and to the person
    /// (R-02.98), by its own count of the script's run against this number; no member of the answer says it.
    pub cap: Option<u64>,
}

/// The argument every paged tool also takes: the `continuation_token` of the page before.
pub const CONTINUATION_TOKEN: &str = "continuation_token";

/// The tool over [`SAVED_LIST`].
pub const SAVED_LIST_TOOL: &str = "saved_postings_list";

/// The tool over [`PAGE_OPEN`].
pub const PAGE_OPEN_TOOL: &str = "job_search_page_read";

/// The record kind of a saved posting.
pub const KIND_SAVED_POSTING: &str = "saved-posting";

/// The record kind of an open page.
pub const KIND_PAGE: &str = "page";

/// The tool over [`PAGE_LISTED`].
pub const PAGE_LISTED_TOOL: &str = "job_search_listed_postings";

/// The record kind of a posting listed on a page.
pub const LISTED_POSTING_KIND: &str = "listed-posting";

/// The tool over [`RANK_CANDIDATES`].
pub const RANK_CANDIDATES_TOOL: &str = "seen_postings_to_rank";

/// The record kind of a posting Casement has seen.
pub const SEEN_POSTING_KIND: &str = "seen-posting";

/// Every tool of this contract.
pub const TOOLS: &[ToolDeclaration] = &[
    ToolDeclaration {
        name: SAVED_LIST_TOOL,
        description: "Lists the job postings the person saved in Job Search, newest first, one page at a time: title, company, place, the time it was saved (Unix seconds) and its link, with the count of all of them. Reads only.",
        request: SAVED_LIST,
        write: false,
        kinds: &[KIND_SAVED_POSTING],
        label: ("Reading the saved postings", "Lendo as vagas salvas"),
        item_fields: &["title", "company"],
        items: "postings",
        total: "total",
        cursor: Some(("next", "after")),
        listing: (
            "The postings saved in Job Search, newest first: {returned} of {found}.",
            "As vagas salvas na Busca de Vagas, das mais recentes às mais antigas: {returned} de {found}.",
        ),
        reads_store: true,
        cap: None,
    },
    ToolDeclaration {
        name: PAGE_OPEN_TOOL,
        description: "Reads which page the Job Search application has open in its tab: its address and its title, and nothing of its content. Answers `not_found` when Job Search has no page open. Reads only.",
        request: PAGE_OPEN,
        write: false,
        kinds: &[KIND_PAGE],
        label: ("Reading the page open in Job Search", "Lendo a página aberta na Busca de Vagas"),
        item_fields: &["title"],
        items: "pages",
        total: "total",
        cursor: None,
        listing: ("The page open in Job Search: {returned} of {found}.", "A página aberta na Busca de Vagas: {returned} de {found}."),
        reads_store: false,
        cap: None,
    },
    ToolDeclaration {
        name: PAGE_LISTED_TOOL,
        description: "Lists the job postings shown on the page that is open in Job Search: title, company, place and link of each, at most 20. Takes no argument. It reads the open page as it is; it does not search, scroll or open anything. It is refused when no jobs page is open. Each listed posting is kept in Casement's own list of seen postings under its canonical key; `new` says how many of them Casement had never seen before.",
        request: PAGE_LISTED,
        write: false,
        kinds: &[LISTED_POSTING_KIND],
        label: ("Reading the postings listed in Job Search", "Lendo as vagas listadas na Busca de Vagas"),
        item_fields: &["title", "company", "place", "url"],
        items: "postings",
        total: "total",
        cursor: None,
        listing: (
            "Postings listed on the page open in Job Search: {returned} of {found}",
            "Vagas listadas na página aberta na Busca de Vagas: {returned} de {found}",
        ),
        reads_store: false,
        cap: Some(LISTED_MAX as u64),
    },
    ToolDeclaration {
        name: RANK_CANDIDATES_TOOL,
        description: "Lists the job postings Casement has seen in Job Search listings that no ranking has taken yet, the oldest sighting first: canonical key, title, company, place, link and when it was first seen (Unix seconds). `eligible` counts all of them, `deferred` those beyond this answer, `total_entries` every posting Casement has seen. Reads only; it ranks nothing.",
        request: RANK_CANDIDATES,
        write: false,
        kinds: &[SEEN_POSTING_KIND],
        label: ("Reading the postings waiting to be ranked", "Lendo as vagas que aguardam classificação"),
        item_fields: &["title", "company"],
        items: "candidates",
        total: "eligible",
        cursor: None,
        listing: ("Seen postings waiting to be ranked: {returned} of {found}.", "Vagas vistas que aguardam classificação: {returned} de {found}."),
        reads_store: false,
        cap: None,
    },
];

/// The pack and script a tool reads a page with; `None` for a tool that runs no script.
#[must_use]
pub fn tool_script(name: &str) -> Option<(&'static str, &'static str)> {
    (name == PAGE_LISTED_TOOL).then_some((LISTING_PACK, LISTING_SCRIPT))
}

/// The fixed details a tool's runtime may word itself.
#[must_use]
pub fn tool_fixed_details(name: &str) -> &'static [&'static str] {
    if name == PAGE_LISTED_TOOL {
        &[LISTED_NO_LINK, LISTED_NOTHING_READ]
    } else {
        &[]
    }
}

/// The arguments a tool declares to the model, in the Lumi specification's neutral form (`spec/02` section 5.5):
/// a map from each parameter's name to `{"type", "required", ...}`, NOT a JSON Schema object. A JSON Schema here is
/// read by the library's binding as parameters named `type` and `properties`, and the model's provider refuses the
/// whole turn (seen 2026-11-22: two turns failed `platform.upstream_error` until the tool was left out).
/// Only flat parameters are declared: the request's own `after` cursor is still accepted by the route, and the model
/// pages with the [`CONTINUATION_TOKEN`] the shell turns into it. `None` for a name that is no tool here.
#[must_use]
pub fn tool_parameters(name: &str) -> Option<serde_json::Value> {
    match name {
        SAVED_LIST_TOOL => Some(serde_json::json!({
            "limit": { "type": "integer", "required": false, "description": format!("How many postings, from 1 to {MAX_PAGE}; {DEFAULT_PAGE} when absent.") },
            CONTINUATION_TOKEN: { "type": "string", "required": false, "description": "The `continuation_token` of the page before, exactly as it was returned; absent for the first page." }
        })),
        // No argument: the page is the one Job Search has open, and the model names no application.
        PAGE_OPEN_TOOL => Some(serde_json::json!({})),
        // No argument: the page, the pack and the script are the shell's and the domain's to name.
        PAGE_LISTED_TOOL => Some(serde_json::json!({})),
        RANK_CANDIDATES_TOOL => Some(serde_json::json!({
            "limit": { "type": "integer", "required": false, "description": format!("How many postings, from 1 to {MAX_PAGE}; {DEFAULT_RANK_LIMIT} when absent.") }
        })),
        _ => None,
    }
}

/// One open page: where it is and what it calls itself. The title is written by the page, so it is outside text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenPage {
    pub url: String,
    pub title: String,
}

/// The answer to [`PAGE_OPEN`]: the page that is open, as a list so the result has the members every tool's has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenPages {
    pub pages: Vec<OpenPage>,
    pub total: u64,
}

/// One posting listed on a page: what its card shows and the posting's canonical address. Every text is the page's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListedPosting {
    pub title: String,
    pub company: String,
    /// An empty string when the card gives none.
    pub place: String,
    /// `https://www.linkedin.com/jobs/view/<1 to 20 digits>/`.
    pub url: String,
}

/// The answer to [`PAGE_LISTED`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListedPostings {
    /// At most [`LISTED_MAX`].
    pub postings: Vec<ListedPosting>,
    /// The distinct posting links the script saw on the page.
    pub total: u64,
    /// The rows the script returned that were not kept.
    pub dropped: u64,
    /// Of `postings`, how many Casement had never seen before this read ([`SEEN_PUT`]).
    pub new: u64,
}

/// One posting to record as seen: its canonical key and what its card showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenPosting {
    pub key: String,
    pub title: String,
    pub company: String,
    pub place: String,
    pub url: String,
}

/// One posting read on a job source's listing: what the listing showed and the posting's address. Every text is the
/// page's. `company` and `place` are empty when the listing gave none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadPosting {
    pub title: String,
    pub company: String,
    pub place: String,
    /// An `https://` address.
    pub url: String,
}

/// The body of [`SEEN_RECORD`]: at most [`RECORD_MAX`] postings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenRecord {
    pub postings: Vec<ReadPosting>,
}

/// The answer to [`SEEN_RECORD`]: how many keys were added, how many were kept already, and how many postings were
/// not recorded because they did not fit (no title, an address that is not `https://`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recorded {
    pub new: u64,
    pub known: u64,
    pub dropped: u64,
}

/// The parameters of [`SEEN_PUT`]: at most [`LISTED_MAX`] postings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenPut {
    pub postings: Vec<SeenPosting>,
}

/// The result of [`SEEN_PUT`]: how many keys were added and how many were kept already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenCounts {
    pub new: u64,
    pub known: u64,
}

/// The candidates of one ranking when no limit is asked for (ai-job-search `rank_state.py`, `DEFAULT_LIMIT`).
pub const DEFAULT_RANK_LIMIT: u32 = 10;

/// The parameters of [`RANK_CANDIDATES`] and [`SEEN_CANDIDATES`]: between 1 and [`MAX_PAGE`];
/// [`DEFAULT_RANK_LIMIT`] when absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One seen posting waiting to be ranked: what its card showed, nothing of the posting's own text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankCandidate {
    pub key: String,
    pub title: String,
    pub company: String,
    pub place: String,
    pub url: String,
    /// Unix seconds.
    pub first_seen: i64,
}

/// The answer to [`RANK_CANDIDATES`]: the candidates of this ranking and the counts the original's `candidates` gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankCandidates {
    pub candidates: Vec<RankCandidate>,
    /// Every seen posting waiting to be ranked.
    pub eligible: u64,
    /// Of `eligible`, those beyond this answer.
    pub deferred: u64,
    /// Every posting Casement has seen, whatever its state.
    pub total_entries: u64,
}

/// The rows of a page when none is asked for.
pub const DEFAULT_PAGE: u32 = 20;

/// The most rows one page holds: the row limit of [`SAVED_PAGE`].
pub const MAX_PAGE: u32 = 100;

/// Which page: how many rows, and after which row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageRequest {
    /// Between 1 and [`MAX_PAGE`]; [`DEFAULT_PAGE`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// The `next` of the page before; absent for the first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Cursor>,
}

/// Where a page ended: the saving time and the row of its last posting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub saved_at: i64,
    pub row: i64,
}

/// One saved posting, as the list shows it. Nothing of the posting's own text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPosting {
    pub title: Option<String>,
    pub company: Option<String>,
    pub place: Option<String>,
    /// Unix seconds.
    pub saved_at: i64,
    pub link: Option<String>,
}

/// One page of the saved postings, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPage {
    pub postings: Vec<SavedPosting>,
    /// Present while a later page exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Cursor>,
    /// Every saved posting, whatever the page.
    pub total: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn posting() -> SavedPosting {
        SavedPosting {
            title: Some("Engineer".into()),
            company: Some("Acme".into()),
            place: None,
            saved_at: 1_700_000_000,
            link: Some("https://example.test/1".into()),
        }
    }

    #[test]
    fn a_page_request_round_trips_and_leaves_out_what_is_absent() {
        let first = PageRequest::default();
        assert_eq!(serde_json::to_value(&first).unwrap(), json!({}));
        assert_eq!(serde_json::from_value::<PageRequest>(json!({})).unwrap(), first);
        let later = PageRequest { limit: Some(5), after: Some(Cursor { saved_at: 9, row: 3 }) };
        let wire = serde_json::to_value(&later).unwrap();
        assert_eq!(wire, json!({ "limit": 5, "after": { "saved_at": 9, "row": 3 } }));
        assert_eq!(serde_json::from_value::<PageRequest>(wire).unwrap(), later);
    }

    #[test]
    fn a_saved_page_round_trips_with_and_without_a_next_page() {
        let last = SavedPage { postings: vec![posting()], next: None, total: 1 };
        let wire = serde_json::to_value(&last).unwrap();
        assert!(wire.get("next").is_none());
        assert_eq!(
            wire["postings"][0],
            json!({ "title": "Engineer", "company": "Acme", "place": null, "saved_at": 1_700_000_000, "link": "https://example.test/1" })
        );
        assert_eq!(serde_json::from_value::<SavedPage>(wire).unwrap(), last);
        let more = SavedPage { next: Some(Cursor { saved_at: 1_700_000_000, row: 7 }), total: 30, ..last };
        assert_eq!(serde_json::from_value::<SavedPage>(serde_json::to_value(&more).unwrap()).unwrap(), more);
    }

    #[test]
    fn a_member_nobody_declared_is_refused() {
        assert!(serde_json::from_value::<PageRequest>(json!({ "limit": 5, "sql": "SELECT 1" })).is_err());
        assert!(serde_json::from_value::<PageRequest>(json!({ "after": { "saved_at": 1, "row": 1, "table": "x" } })).is_err());
        assert!(serde_json::from_value::<SavedPosting>(
            json!({ "title": null, "company": null, "place": null, "saved_at": 1, "link": null, "text": "x" })
        )
        .is_err());
    }

    #[test]
    fn an_open_page_round_trips_and_a_member_nobody_declared_is_refused() {
        let open = OpenPages { pages: vec![OpenPage { url: "https://example.test/jobs/".into(), title: "Jobs".into() }], total: 1 };
        let wire = serde_json::to_value(&open).unwrap();
        assert_eq!(wire, json!({ "pages": [{ "url": "https://example.test/jobs/", "title": "Jobs" }], "total": 1 }));
        assert_eq!(serde_json::from_value::<OpenPages>(wire).unwrap(), open);
        assert!(
            serde_json::from_value::<OpenPage>(json!({ "url": "u", "title": "t", "html": "<p>" })).is_err(),
            "nothing of the page's content"
        );
        assert!(serde_json::from_value::<OpenPage>(json!({ "url": "u" })).is_err());
    }

    #[test]
    fn every_tool_declares_flat_parameters_in_the_neutral_form_and_names_members_of_its_answer() {
        let mut names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        names.dedup();
        assert_eq!(names, [SAVED_LIST_TOOL, PAGE_OPEN_TOOL, PAGE_LISTED_TOOL, RANK_CANDIDATES_TOOL]);
        for tool in TOOLS {
            assert!(!tool.write, "{}", tool.name);
            let parameters = tool_parameters(tool.name).expect("a parameter map");
            for (name, spec) in parameters.as_object().expect("a map of parameters") {
                assert!(
                    !["type", "properties", "required", "additionalProperties"].contains(&name.as_str()),
                    "`{name}` is a schema keyword, not a parameter"
                );
                assert!(matches!(spec["type"].as_str(), Some("string" | "integer" | "number" | "boolean")), "`{name}` is flat");
                assert!(spec["required"].is_boolean(), "`{name}` says whether it is required");
            }
            assert!(tool.listing.0.contains("{returned}") && tool.listing.1.contains("{returned}"), "{}", tool.name);
        }
        let page = TOOLS[1];
        assert_eq!((page.request, page.cursor, page.reads_store), (PAGE_OPEN, None, false));
        assert_eq!(tool_parameters(PAGE_OPEN_TOOL), Some(json!({})), "the model names no application");
        let answer = serde_json::to_value(OpenPages { pages: vec![OpenPage { url: "u".into(), title: "t".into() }], total: 1 }).unwrap();
        assert!(answer.get(page.items).is_some() && answer.get(page.total).is_some());
        assert!(page.item_fields.iter().all(|f| answer[page.items][0].get(f).is_some()));
        assert_eq!(SHELL_ASKS, &["store", "page", "script"]);
        assert_ne!(PAGE_OPEN, SAVED_LIST);
    }

    #[test]
    fn the_listing_is_a_read_with_no_argument_over_one_script_and_names_members_of_its_answer() {
        let tool = TOOLS[2];
        assert_eq!(
            (tool.name, tool.request, tool.write, tool.cursor, tool.reads_store),
            (PAGE_LISTED_TOOL, PAGE_LISTED, false, None, false)
        );
        assert_eq!(tool.kinds, [LISTED_POSTING_KIND]);
        assert_eq!(tool_parameters(PAGE_LISTED_TOOL), Some(json!({})));
        assert_eq!(tool_script(PAGE_LISTED_TOOL), Some((LISTING_PACK, LISTING_SCRIPT)));
        assert_eq!((tool_script(SAVED_LIST_TOOL), tool_script(PAGE_OPEN_TOOL)), (None, None));
        assert_eq!(tool_fixed_details(PAGE_LISTED_TOOL), [LISTED_NO_LINK, LISTED_NOTHING_READ]);
        assert!(tool_fixed_details(SAVED_LIST_TOOL).is_empty());
        let listed = ListedPostings {
            postings: vec![ListedPosting {
                title: "T".into(),
                company: "C".into(),
                place: String::new(),
                url: "https://www.linkedin.com/jobs/view/1/".into(),
            }],
            total: 3,
            dropped: 2,
            new: 1,
        };
        let wire = serde_json::to_value(&listed).unwrap();
        assert_eq!(
            wire,
            json!({ "postings": [{ "title": "T", "company": "C", "place": "", "url": "https://www.linkedin.com/jobs/view/1/" }], "total": 3, "dropped": 2, "new": 1 })
        );
        // The answer says nothing of a cut: a member that did is refused, and the shell counts the cut itself.
        assert!(
            serde_json::from_value::<ListedPostings>(json!({ "postings": [], "total": 3, "dropped": 2, "new": 0, "beyond": 5 })).is_err()
        );
        assert_eq!(tool.cap, Some(20));
        assert!(TOOLS.iter().filter(|t| t.name != PAGE_LISTED_TOOL).all(|t| t.cap.is_none()));
        assert_eq!(serde_json::from_value::<ListedPostings>(wire.clone()).unwrap(), listed);
        assert!(wire.get(tool.items).is_some() && wire.get(tool.total).is_some());
        assert!(tool.item_fields.iter().all(|f| wire[tool.items][0].get(f).is_some()));
        assert!(
            serde_json::from_value::<ListedPosting>(json!({ "title": "T", "company": "C", "place": "", "url": "u", "page": "p" })).is_err(),
            "no member of the page beyond the four"
        );
    }

    #[test]
    fn the_saved_list_is_a_read_over_a_request_of_this_contract_and_its_schema_is_the_request_s_body() {
        let tool = TOOLS[0];
        assert!(tool.reads_store);
        assert_eq!((tool.name, tool.request, tool.write), (SAVED_LIST_TOOL, SAVED_LIST, false));
        let schema = tool_parameters(tool.name).expect("a schema");
        let declared: Vec<&str> = schema.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(declared, [CONTINUATION_TOKEN, "limit"], "the page size and the token of a paged tool, no other");
        // The neutral form of the specification, not a JSON Schema: every member is one flat parameter with a type and
        // a `required` flag. A member named `type` or `properties` is a schema handed where a parameter map is read.
        for (name, spec) in schema.as_object().unwrap() {
            assert!(
                !["type", "properties", "required", "additionalProperties"].contains(&name.as_str()),
                "`{name}` is a schema keyword, not a parameter"
            );
            assert!(matches!(spec["type"].as_str(), Some("string" | "integer" | "number" | "boolean")), "`{name}` is flat");
            assert!(spec["required"].is_boolean(), "`{name}` says whether it is required");
        }
        // The cursor is a member of the answer and an argument of the request; the sentence has a text in both languages.
        let (next, after) = tool.cursor.expect("a paged tool");
        assert!(serde_json::to_value(PageRequest { limit: None, after: Some(Cursor { saved_at: 1, row: 1 }) })
            .unwrap()
            .get(after)
            .is_some());
        let further = serde_json::to_value(SavedPage { postings: vec![], next: Some(Cursor { saved_at: 1, row: 1 }), total: 0 }).unwrap();
        assert!(further.get(next).is_some());
        assert!(tool.listing.0.contains("{returned}") && tool.listing.1.contains("{returned}"));
        assert_eq!(tool_parameters("postings.saved.list"), None, "a request's name is not a tool's");
        // The fields that name an item to the person, and the members the counts come from, are those of the answer.
        let posting = serde_json::to_value(posting()).unwrap();
        assert!(tool.item_fields.iter().all(|f| posting.get(f).is_some()));
        let page = serde_json::to_value(SavedPage { postings: vec![], next: None, total: 0 }).unwrap();
        assert!(page.get(tool.items).is_some() && page.get(tool.total).is_some());
    }

    #[test]
    fn the_ranking_candidates_are_a_read_of_casement_s_own_list_and_name_members_of_their_answer() {
        let tool = TOOLS[3];
        assert_eq!(
            (tool.name, tool.request, tool.write, tool.cursor, tool.reads_store, tool.cap),
            (RANK_CANDIDATES_TOOL, RANK_CANDIDATES, false, None, false, None)
        );
        assert_eq!(tool.kinds, [SEEN_POSTING_KIND]);
        let declared = tool_parameters(RANK_CANDIDATES_TOOL).unwrap();
        assert_eq!(declared.as_object().unwrap().keys().collect::<Vec<_>>(), ["limit"]);
        let answer = RankCandidates {
            candidates: vec![RankCandidate {
                key: "acme_t".into(),
                title: "T".into(),
                company: "Acme".into(),
                place: String::new(),
                url: "u".into(),
                first_seen: 7,
            }],
            eligible: 3,
            deferred: 2,
            total_entries: 9,
        };
        let wire = serde_json::to_value(&answer).unwrap();
        assert_eq!(
            wire,
            json!({ "candidates": [{ "key": "acme_t", "title": "T", "company": "Acme", "place": "", "url": "u", "first_seen": 7 }], "eligible": 3, "deferred": 2, "total_entries": 9 })
        );
        assert_eq!(serde_json::from_value::<RankCandidates>(wire.clone()).unwrap(), answer);
        assert!(wire.get(tool.items).is_some() && wire.get(tool.total).is_some());
        assert!(tool.item_fields.iter().all(|f| wire[tool.items][0].get(f).is_some()));
        assert_eq!(serde_json::to_value(RankRequest::default()).unwrap(), json!({}));
        assert!(serde_json::from_value::<RankRequest>(json!({ "limit": 5, "focus": "x" })).is_err(), "no argument beyond the limit");
    }

    #[test]
    fn the_stored_operations_are_two_reads_and_one_write() {
        assert_eq!(
            STORED_OPERATIONS,
            &[
                StoredOperation { name: SAVED_PAGE, write: false },
                StoredOperation { name: SEEN_PUT, write: true },
                StoredOperation { name: SEEN_CANDIDATES, write: false }
            ]
        );
        assert!(![SAVED_LIST, PAGE_OPEN, PAGE_LISTED, RANK_CANDIDATES].contains(&SEEN_CANDIDATES));
        assert!(
            ![SAVED_LIST, PAGE_OPEN, PAGE_LISTED, SEEN_RECORD].contains(&SEEN_PUT),
            "a request of the shell and a stored operation never share a name"
        );
        assert_ne!(SAVED_PAGE, SAVED_LIST, "a request of the shell and a stored operation never share a name");
    }
}
