//! The fusion: one `lumi::turn::Engine` assembled over the journaled store of `conversations.rs` (the library's `MemoryStore` behind a file), with one host read tool, `page_read`,
//! that reads the page webview. It is built the way the library's own turn tests build theirs (`core/rust/turn/tests/cases.rs`,
//! `Rig`). The engine and its catalogue are not `Send`, so they live on one thread of their own and `lumi_send` talks to it
//! through a channel. The model is the model platform: each turn is posted over HTTPS (`https.rs`) with the operator's platform
//! credential (`credential.rs`, adopted from a donor product at first start) to the route `platform.json` names
//! (`platform_config.rs`), after the seam (`seam.rs`) has screened every part. With no credential, an unreadable one or no route the
//! turn fails closed with the library's own code and nothing is built or sent; there is no local fallback. The turn, the records, the
//! tool dispatch, the untrusted label and the progress event are the library's.

use crate::credential::{PlatformCredential, State, UNREADABLE};
use crate::history::{self, History, Recorder};
use crate::https::HttpsPost;
use crate::platform_config;
use crate::registry::Domains;
use crate::seam::FilterSeam;
use crate::voice::Speech;
use lumi::host::presence::Waiting;
use lumi::host::progress::Progress;
use lumi::host::registry::{Impact, Labels, Operation, Registry, Scope, Tool, ToolKind};
use lumi::platform::{Binding, InovaCc, Operation as WireOperation};
use lumi::records::{Id, Store, Time};
use lumi::tools::{Catalogue, Entry, HostData, ReadOutput, ToolError};
use lumi::transport::{Cancel, Clock, CredentialSource, CredentialState, OpIds, Wire};
use lumi::turn::instruction::CatalogueOrder;
use lumi::turn::{
    Config, ContextFacts, Deps, Dictated, Engine, Fact, HostFacts, Marked, ModelRoute, Recording, Screen, SendInput, Sent, Words,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, Webview};

/// The name of the one tool this host declares.
pub(crate) const PAGE_READ: &str = "page_read";

/// The one context of this host: the open browser.
const CONTEXT: u64 = 1;

/// What the engine's thread is asked: a turn with the person's text and the image and the quote (`quote.rs`) that go with it, the decision
/// of a card (`approvals.rs`), or the words of a recording (`voice.rs`).
pub(crate) enum Work {
    Turn(String, Option<lumi::turn::Attachment>, Option<crate::quote::Quote>),
    Decide(crate::approvals::Ask),
    Voice(Speech),
}

/// One job and where its answer goes.
pub struct Job {
    pub(crate) work: Work,
    pub reply: Sender<Value>,
}

pub(crate) fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

/// The characters of a page's visible text `page_read` gives the model.
pub(crate) const PAGE_TEXT: usize = 8_000;

/// The script that answers a page's title and visible text (whitespace folded, cut at [`PAGE_TEXT`]).
fn text_script() -> String {
    format!("[document.title, ((document.body && document.body.innerText) || '').replace(/[ \\t]+/g, ' ').replace(/\\n\\s*\\n+/g, '\\n').trim().slice(0, {PAGE_TEXT})]")
}

/// The address, the title and the visible text of the page webview. The title and the text come from a script that runs in
/// the page, so they are outside text. Read by the `page_read` tool below. Until 2026-11-25 only the title was read, and
/// Lumi answered "No additional page content was captured" about lemonde.fr (desktop-hand run, `/outbound` 16:14 UTC).
fn page_url_title(page: &Webview) -> Result<(String, String, String), ToolError> {
    let unreadable = || ToolError::reason("page.unreadable", "the open page could not be read");
    let url = page.url().map_err(|_| unreadable())?;
    // `Webview::eval_with_callback` hands the script's result back as a JSON string; Tauri has no direct title getter.
    let (tx, rx) = mpsc::channel::<String>();
    page.eval_with_callback(text_script(), move |json| {
        let _ = tx.send(json);
    })
    .map_err(|_| unreadable())?;
    let raw = rx.recv_timeout(Duration::from_secs(3)).map_err(|_| unreadable())?;
    let read: Value = serde_json::from_str(&raw).unwrap_or_default();
    let field = |i: usize| read[i].as_str().unwrap_or_default().to_owned();
    Ok((url.as_str().to_owned(), field(0), field(1)))
}

/// What the page webview says it is showing.
fn read_page(page: &Webview, tab: u32, seen: impl FnOnce(&str) -> Option<Value>) -> Result<ReadOutput, ToolError> {
    let (url, title, text) = page_url_title(page)?;
    if crate::page_value::holds(tab) {
        return Err(ToolError::reason("page.withheld", crate::page_value::WITHHELD));
    }
    // What the shell read itself of the page when it loaded (`page_context.rs`), for the address just read: the page's
    // own text, like the title.
    let seen = seen(&url);
    // Without its query while that may hold a value the person typed (`page_value.rs`).
    let url = if crate::page_value::bare(tab) { crate::page_value::without_query(&url).to_owned() } else { url };
    let mut value = json!({"url": url, "title": title, "text": text});
    // The page's title and text are the site's: cleaned and checked before the model reads them (`guard.rs`).
    crate::guard::field(&mut value, "title");
    crate::guard::field(&mut value, "text");
    if let Some(seen) = seen {
        value["seen"] = seen;
    }
    if let Ok(address) = tauri::Url::parse(&url) {
        let title = value["title"].as_str().unwrap_or_default().to_owned();
        let origin = address.host_str().unwrap_or_default().to_owned();
        crate::sources::note(&mut value, crate::sources::Source { kind: "page", title, origin, page: Some((tab, address)) });
    }
    Ok(ReadOutput::new(value, &["page"]))
}

/// The page tool's answer when the active tab shows no page (the start page, or an application not yet open).
pub(crate) fn no_page() -> ToolError {
    ToolError::reason("page.none", "no page is open in this tab")
}

/// The shell's own page tool, then the tools of the domains, which come from the registry (`registry.rs`) and from
/// nowhere else: a tool a domain's contract declares is here with no line of this file naming it (slice P4).
/// The page tool reads whichever page is in the active tab at the moment of the call, not the one open when the engine started.
fn catalogue(app: AppHandle, domains: &Domains, call: &crate::tools::Call, scripted: &history::Scripted) -> Catalogue {
    let mut c = Catalogue::new();
    // When a tool's store was copied from its source, for the reading list (R-22.53).
    let copied = crate::tools::copied_of(app.clone());
    let mail_app = app.clone();
    let peers_app = app.clone();
    let web_app = app.clone();
    #[cfg(windows)]
    let learn_app = app.clone();
    let site_app = app.clone();
    // The brake of the agents (`team.rs`): a tool of an archived one is refused, in the middle of a turn too.
    let team_app = app.clone();
    let own = move |entry: Entry| crate::team::guarded(&team_app, entry);
    c.add(
        Entry::read(
            PAGE_READ,
            &("Reads the page open in the browser: its address, its title, its visible text (the first 8000 characters) and, when a pack of Casement reads that page, what was read of it as it loaded (for a LinkedIn jobs page, the postings listed with title, company, place and link). Reads only.".to_owned() + crate::sources::CITE),
            json!({}),
            Box::new(move |_scope, _args| {
                // One tab, read once: its page, its address and the context kept for that address belong together.
                let tab = crate::tabs::active_id(&app).ok_or_else(no_page)?;
                let page = crate::tabs::page_in(&app, tab).ok_or_else(no_page)?;
                read_page(&page, tab, |url| crate::page_context::for_tab(&app, tab, url))
            }),
        )
        // The title is written by whoever owns the web page.
        .untrusted(true),
    )
    .expect("a valid catalogue entry");
    // The kept mail, searched by words and by meaning (`mail_lumi.rs`).
    c.add(own(crate::sources::cites(crate::mail_lumi::entry(mail_app.clone())))).expect("a valid catalogue entry");
    c.add(own(crate::mail_lumi::read_entry(mail_app))).expect("a valid catalogue entry");
    for entry in crate::hunter::entries() {
        c.add(own(entry)).expect("a valid catalogue entry");
    }
    // The kept Instagram posts, searched by meaning and by account (`instagram_lumi.rs`).
    c.add(own(crate::sources::cites(crate::instagram_lumi::entry()))).expect("a valid catalogue entry");
    // The applications' page scripts, read only to a turn routed to the web-pages specialist (`web_pages_lumi.rs`).
    c.add(own(crate::web_pages_lumi::entry(web_app.clone()))).expect("a valid catalogue entry");
    c.add(own(crate::web_pages_lumi::open_url_entry(web_app.clone()))).expect("a valid catalogue entry");
    #[cfg(windows)]
    c.add(own(crate::hand_lumi::search_entry(web_app.clone()))).expect("a valid catalogue entry");
    #[cfg(windows)]
    c.add(own(crate::hand_lumi::entry(learn_app))).expect("a valid catalogue entry");
    // The dossiers kept on D: (`dossier.rs`).
    c.add(crate::sources::cites(crate::dossier::entry())).expect("a valid catalogue entry");
    // The ChatGPT export and the person's projects (`chatgpt_lumi.rs`).
    for e in crate::chatgpt_lumi::entries() {
        c.add(crate::sources::cites(e)).expect("a valid catalogue entry");
    }
    // The site maps: the pages of an application and opening one of them (`site_map/lumi.rs`).
    for entry in crate::site_map::lumi::entries(site_app) {
        c.add(crate::sources::cites(entry)).expect("a valid catalogue entry");
    }
    // A change of the schedule, proposed as a card the person approves (`approvals.rs`).
    c.add(crate::approvals::entry(web_app.clone())).expect("a valid catalogue entry");
    // Another Lumi on this computer, asked under the grants the person gave (`peers_lumi.rs`, B-77).
    for entry in crate::peers_lumi::entries(peers_app) {
        c.add(own(entry)).expect("a valid catalogue entry");
    }
    for entry in crate::tools::entries(domains, call, &copied, scripted) {
        // A domain's tool the library refuses (a name taken, a bad declaration) is left out; the page tool still works.
        let _ = c.add(entry);
    }
    c
}

fn registry(domains: &Domains) -> Registry {
    // The id is the example's still: it is an identifier, and the identifiers change together in slice P3b (ST-04).
    let mut r = Registry::new("browser-host", "Casement", "0.1.0", &["en", "pt-BR"]);
    r.thinking_label = labels("Thinking", "Pensando");
    r.scopes.push(Scope { key: "page".into(), route: "/".into(), prompt: "The browser shows one page.".into() });
    r.tools.push(Tool {
        name: PAGE_READ.into(),
        kind: ToolKind::Read,
        effect: None,
        pin_required: false,
        kinds: vec!["page".into()],
        scope: "page".into(),
        labels: labels("Reading the open page", "Lendo a página aberta"),
        card_title: None,
        self_check: false,
    });
    r.operations.push(Operation {
        name: PAGE_READ.into(),
        mutates: false,
        outward: false,
        impact: Impact::Low,
        title: labels("Read the open page", "Ler a página aberta"),
        sets_only_profile_keys: false,
    });
    crate::mail_lumi::declare(&mut r);
    crate::hunter::declare(&mut r);
    crate::instagram_lumi::declare(&mut r);
    crate::peers_lumi::declare(&mut r);
    crate::web_pages_lumi::declare(&mut r);
    #[cfg(windows)]
    crate::hand_lumi::declare(&mut r);
    crate::site_map::lumi::declare(&mut r);
    crate::dossier::declare(&mut r);
    crate::chatgpt_lumi::declare(&mut r);
    crate::approvals::declare(&mut r);
    // The domains' tools, declared from the registry as the catalogue's entries are.
    crate::tools::declare(domains, &mut r);
    r
}

/// The facts of the context block, all but `quote` produced by this host.
struct BrowserFacts {
    app: tauri::AppHandle,
    /// What the person marked in a page and sent beside this message: the page's own text (`quote.rs`).
    quote: Option<Fact>,
}

impl HostFacts for BrowserFacts {
    fn facts(&self, _context_id: u64, screen: &Screen) -> ContextFacts {
        let mut facts = vec![
            Fact { label: "Open context".into(), value: Marked::app("browser") },
            Fact { label: "Screen".into(), value: Marked::app(&screen.route) },
        ];
        // The application whose tab is open (`apps.rs`): its name, its category and what it is. An application is a defined
        // context, not a page (operator, 2026-12-02).
        if let Some(open) = crate::tabs::active_app(&self.app).as_deref().and_then(crate::apps::find) {
            if crate::tabs::active_locked(&self.app) {
                // An application behind the person's PIN tells Lumi only that it is locked: not its name, its category or what it
                // holds (`lock.rs`, B-111 S3).
                facts.push(Fact { label: "Open application".into(), value: Marked::app("locked: the person has not entered the PIN") });
            } else {
                facts.push(Fact { label: "Open application".into(), value: Marked::app(open.name) });
                facts.push(Fact { label: "Application category".into(), value: Marked::app(open.category) });
                facts.push(Fact { label: "About this application".into(), value: Marked::app(open.context) });
            }
        }
        facts.extend(self.quote.clone());
        ContextFacts { facts, vocabulary: None, vocabulary_tool: None }
    }
}

struct SystemClock;

impl Clock for SystemClock {
    fn now(&mut self) -> Time {
        Time(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0))
    }
    fn wait(&mut self, secs: u64, cancel: &Cancel) -> bool {
        std::thread::sleep(Duration::from_secs(secs));
        !cancel.is_cancelled()
    }
}

#[derive(Default)]
struct Ids(u64);

impl OpIds for Ids {
    /// Sent to the platform as `X-Operation-Id`, so unguessable (R-04.18): 128 random bits, where the stand-in's time-and-counter id was
    /// enough for a local model (the earlier application `seams.rs` `RandomIds`, which reads the operating system's source; `rand` is already a dependency here).
    fn mint(&mut self) -> String {
        self.0 += 1;
        let bits: [u8; 16] = rand::random();
        let mut id = String::from("op-");
        for b in bits {
            id.push_str(&format!("{b:02x}"));
        }
        id
    }
}

/// The kind of object each tool acts on, for the history's host record: the first kind the registry declares for the tool.
fn object_kinds(registry: &Registry) -> BTreeMap<String, String> {
    registry.tools.iter().filter_map(|t| Some((t.name.clone(), t.kinds.first()?.clone()))).collect()
}

/// The instruction's words. The library's example says "Answer in English." (`turn/src/instruction.rs`); the operator writes
/// in Spanish and Portuguese, and Lumi answered a Spanish question in English (desktop-hand run, 2026-11-25), so the answer follows
/// the person's language.
pub(crate) fn words() -> Words {
    let mut w = Words::example("Casement");
    w.answer_language = "Answer in the language the person writes in.".into();
    w
}

/// The panel's answer shape (`TurnAnswer` in `core/web/panel/src/host.ts`).
/// Points `r`, the engine's `infer`, at `route`: the earlier application `engine.rs:1155-1169`: the route's name is the model, the wire
/// is the binding's path for the route, the credential goes in the binding's header, the operation id in its own.
fn point_route(r: &mut ModelRoute, cfg: &lumi::platform::Config, route: Option<&str>) {
    r.credential_state = CredentialState::Configured;
    r.model = route.unwrap_or("none").to_owned();
    r.route = route.map(str::to_owned);
    let base = cfg.base_address.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| InovaCc.default_base().to_owned());
    let mut wire = Wire::new(&base, &InovaCc.path(WireOperation::Infer, route).unwrap_or_default());
    wire.headers.push(("content-type".into(), "application/json".into()));
    wire.operation_id_header = InovaCc.operation_id_header().map(str::to_owned);
    let (name, prefix) = InovaCc.credential_header();
    wire.credential_header = Some((name.to_owned(), prefix.to_owned()));
    r.wire = wire;
}

fn failure(code: &str) -> Value {
    json!({"kind": "failure", "code": code})
}

/// Whether a turn may run, as the failure code the panel's `TurnAnswer` carries when it may not. The first two are the library's own codes
/// (`transport.no_credential`, `transport.no_route`, `transport/src/flow.rs`), answered here before anything is built, as the earlier application does
/// (`crates/lumi/src/setup.rs` `readiness`, `engine.rs` `send_from`); the unreadable one is the earlier application's `credential::UNREADABLE`. The panel
/// shows its "credential is missing" / "route is missing" card from `lumi_platform_status` (`src/lumi.tsx`, `host.status`). the earlier application's
/// `rejected` state (a status file written after the platform refused the key) is not ported in this slice.
fn readiness(credentials: &PlatformCredential, route: bool) -> Result<(), &'static str> {
    match credentials.state() {
        State::Unreadable => Err(UNREADABLE),
        State::Absent => Err("transport.no_credential"),
        State::Present if !route => Err("transport.no_route"),
        State::Present => Ok(()),
    }
}

/// A route Casement chose that the platform refused is not chosen again, and `r` is pointed at the next listed one.
/// `false` when no other is left.
fn next_route(app: &AppHandle, cfg: &lumi::platform::Config, infer: &mut Option<String>, r: &mut ModelRoute) -> bool {
    let Some(refused) = infer.take() else { return false };
    crate::platform_setup::refuse(&refused);
    *infer = crate::platform_setup::route(app);
    match infer.as_deref() {
        Some(next) if next != refused => {
            point_route(r, cfg, Some(next));
            true
        }
        _ => false,
    }
}

/// Sends one recording for its words (`spec/03` section 5): the library's own request and upload row, under the route,
/// credential, seam, post, clock and ids of a turn. No session is opened, no episode, no agent. Stopped before its turn came,
/// nothing is sent. `next` points the route at another one after a refusal a turn passes over, or says there is none.
fn hear<S: Store>(
    deps: &mut lumi::transport::Deps<'_, S>,
    route: &mut ModelRoute,
    credentials: &dyn CredentialSource,
    session: Option<Id>,
    speech: &Speech,
    mut next: impl FnMut(&mut ModelRoute) -> bool,
) -> Dictated {
    loop {
        if speech.cancel.is_cancelled() {
            return Dictated::Cancelled;
        }
        let recording =
            Recording { context_id: CONTEXT, session_id: session, audio: &speech.audio, mime: crate::voice::MIME, locale: &speech.locale };
        let said = lumi::turn::transcribe(deps, route, credentials, &recording, &speech.cancel);
        let passed_over = matches!(&said, Dictated::Failed(code) if crate::platform_setup::passes_over(code));
        if !(passed_over && next(route)) {
            return said;
        }
    }
}

/// [`hear`] under the route a turn would take now: read from `platform.json`, else from the platform's list (`run`).
fn voiced<S: Store>(
    app: &AppHandle,
    platform_file: Option<&Path>,
    credentials: &PlatformCredential,
    deps: &mut lumi::transport::Deps<'_, S>,
    mut route: ModelRoute,
    session: Option<Id>,
    speech: &Speech,
) -> Dictated {
    let cfg = platform_file.map(platform_config::read).unwrap_or_default();
    let mut infer = cfg.routes.infer.clone().filter(|r| !r.is_empty()).or_else(|| crate::platform_setup::route(app));
    if let Err(code) = readiness(credentials, infer.is_some()) {
        return Dictated::Failed(code.to_owned());
    }
    point_route(&mut route, &cfg, infer.as_deref());
    let chosen = cfg.routes.infer.as_deref().is_none_or(str::is_empty);
    hear(deps, &mut route, credentials, session, speech, |r| chosen && next_route(app, &cfg, &mut infer, r))
}

/// The engine thread: assembles the engine once, then runs one `send` per job. The route and the credential's state are read at each turn,
/// so a credential or a `platform.json` that appears after the start is used at once (the earlier application `engine.rs` `send_from`).
pub fn run(app: AppHandle, jobs: Receiver<Job>) {
    // The route the engine starts with is a placeholder no request uses: every turn replaces it below, or is refused before that.
    // Provider `platform`, model `none`, the binding's documented base: the earlier application `engine.rs:991-997`.
    let route = ModelRoute {
        provider: "platform".into(),
        model: "none".into(),
        route: None,
        wire: Wire::new(InovaCc.default_base(), ""),
        credential_state: CredentialState::Absent,
    };
    // The domains' registry, and where the step a tool runs under shows its id: a tool routed to a domain's runtime
    // sends that id as the request's cause (`tools.rs`).
    let domains = Domains::of_app();
    let running = history::Running::default();
    let call = crate::tools::call_of(app.clone(), domains.clone(), running.clone());
    // Where a tool that ran a pack's script leaves the `script` member of its step's counts, for the recorder that
    // ends that step (docs/designs/packs-and-page-scripts.md, R-29).
    let scripted = history::Scripted::default();
    let mut config = Config::new(catalogue(app.clone(), &domains, &call, &scripted), words(), route);
    config.routes = vec!["/".into()];
    // The instruction about the mail and how it is brought in, for a turn that speaks of it (`mail_lumi.rs`).
    config.specialists = vec![
        crate::mail_lumi::specialist(),
        crate::hunter::specialist(),
        crate::instagram_lumi::specialist(),
        crate::peers_lumi::specialist(),
        crate::web_pages_lumi::specialist(),
    ];
    // The app_* tools reach only a turn routed to web-pages (`web_pages_lumi.rs`): the selector routes as the engine will.
    let app_tools = crate::web_pages_lumi::AppToolsSelector::new_with_app(
        config.specialists.clone(),
        config.catalogue.names().iter().map(|n| (*n).to_owned()).collect(),
        config.limits.specialists_per_turn,
        app.clone(),
    );
    // The conversations survive a restart: the store is the journal `conversations.rs` opened at start, shared with `/conversations`.
    let (records, current) = match app.try_state::<crate::conversations::Conversations>() {
        Some(c) => (c.store.clone(), c.current.clone()),
        None => (crate::conversations::Journaled::in_memory(), crate::conversations::Current::default()),
    };
    let started = Engine::start(records, HostData::new(), config, SystemClock.now());
    let Ok((mut engine, _report)) = started else {
        for job in jobs {
            let _ = job.reply.send(failure("host.start_failed"));
        }
        return;
    };
    engine.open_context(CONTEXT);

    let registry = registry(&domains);
    // The audit history (`history.rs`), opened at start. Without it no step can be recorded, so no turn runs (R-22.58).
    let store: Option<Arc<History>> = app.try_state::<history::Shared>().and_then(|s| s.0.as_ref().ok().cloned());
    let Some(store) = store else {
        for job in jobs {
            let _ = job.reply.send(failure(history::STEP_UNRECORDED));
        }
        return;
    };
    let objects = object_kinds(&registry);
    let platform_file = platform_config::path(&app).ok();
    let credentials = PlatformCredential::new();
    let (mut seam, mut model, mut clock, mut ids) = (FilterSeam::default(), HttpsPost, SystemClock, Ids::default());
    // The same rules the seam reads with: the turn reads the person's message with them before anything is stored (R-10.60).
    let filter = crate::secret_rules::filter();
    let (mut selector, mut tie) = (app_tools, CatalogueOrder);
    let everyone = engine.config().specialists.clone();

    for job in jobs {
        // A decision needs no model and no credential of the platform.
        let (text, image, quote) = match &job.work {
            Work::Turn(text, image, quote) => (text, image, quote),
            Work::Decide(ask) => {
                let _ = job.reply.send(crate::approvals::decide(&app, &mut engine, &registry, ask));
                continue;
            }
            Work::Voice(speech) => {
                let route = engine.config().route.clone();
                let mut deps = lumi::transport::Deps {
                    records: engine.records_mut(),
                    filter: &filter,
                    seam: &mut seam,
                    post: &mut model,
                    clock: &mut clock,
                    ids: &mut ids,
                };
                let said = voiced(&app, platform_file.as_deref(), &credentials, &mut deps, route, current.get(), speech);
                let _ = job.reply.send(crate::voice::spoken(&said));
                continue;
            }
        };
        let cfg = platform_file.as_deref().map(platform_config::read).unwrap_or_default();
        // The route the person wrote, else the first one `/v1/models` lists for the stored key (`platform_setup.rs`).
        let infer = cfg.routes.infer.clone().filter(|r| !r.is_empty()).or_else(|| crate::platform_setup::route(&app));
        if let Err(code) = readiness(&credentials, infer.is_some()) {
            let _ = job.reply.send(failure(code));
            continue;
        }
        let mut infer = infer;
        point_route(&mut engine.config_mut().route, &cfg, infer.as_deref());
        // An archived agent is not in the turn: neither its instruction nor its tools. The person's own agents join it, read
        // at each turn, so one just made takes the next question.
        let (awake, withheld) = crate::team::in_turn(&app, &everyone);
        engine.config_mut().specialists.clone_from(&awake);
        selector.point(awake, withheld);
        // One episode per turn, stored before anything is sent; its steps are recorded under it. Not stored, the turn does not start.
        let Ok(episode) = store.open_episode("turn", "person", "turn", chrono::Utc::now()) else {
            let _ = job.reply.send(failure(history::STEP_UNRECORDED));
            continue;
        };
        // Who the question goes to, marked as working until it is answered (`team_live.rs`): the engine picks the same ones.
        let answering = crate::team::Answering::begin(&selector.chosen("/", text));
        let mut steps = Recorder::new(store.clone(), episode.clone(), objects.clone()).showing(running.clone()).scripted(scripted.clone());
        let mut progress = |p: Progress| {
            let _ = app.emit_to("lumi", "lumi-progress", p.to_value());
        };
        let mut waiting = |_: Waiting| {};
        let mut deps = Deps {
            registry: &registry,
            manifest_version: crate::approvals::MANIFEST,
            gate_state: crate::lock::gate_state(&app),
            filter: &filter,
            // Casement does not yet take a value from a held message into its vault, so only redact and hold are offered
            // (R-10.61); BUGS `B-lumi-held-secret-cannot-go-to-the-vault`.
            vault: lumi::host::secret_filter::VaultState::Unavailable,
            seam: &mut seam,
            post: &mut model,
            clock: &mut clock,
            ids: &mut ids,
            credentials: &credentials,
            facts: &BrowserFacts { app: app.clone(), quote: quote.as_ref().map(crate::quote::Quote::fact) },
            selector: &mut selector,
            tie_break: &mut tie,
            progress: &mut progress,
            steps: &mut steps,
            waiting: &mut waiting,
        };
        let mut session = current.get();
        // A route Casement chose (none written in `platform.json`) that the platform refuses for this key is not chosen again
        // (spec/20 section 4.1.1 step 9), and the same question goes at once to the next listed route that is not refused, so
        // the person does not pay one failed question per refused route. Seen on 2026-12-11 on another machine: chat-5 was
        // refused on infer's native path while the same key listed ten routes. The walk ends at an answer, at any other code,
        // or when no route is left; each try is one request the person's question already asked for.
        // Codex review, PR 35: a try that ran a tool is never repeated (the tool would run twice), and every try goes to the
        // session the first one opened. That session keeps each try as it happened: the question, the refused answer with its
        // code, then the question again under the next route.
        let chosen = cfg.routes.infer.as_deref().is_none_or(str::is_empty);
        let (answer, failed) = loop {
            let mut input = SendInput::panel(session, text, Screen::new("/", None, None));
            input.attachment.clone_from(image);
            let mut tools_ran = false;
            let (answer, failed) = match engine.send(&mut deps, input) {
                Sent::Refused { code } => (failure(&code), Some(code)),
                // The filter found a secret in the person's message (R-10.61): nothing was stored or sent. Casement offers no outcome yet,
                // so the turn ends as held, with the kinds found and never a value (BUGS `B-lumi-held-message-has-no-choice`).
                Sent::Held(held) => {
                    let kinds: Vec<String> = held.kinds().iter().map(ToString::to_string).collect();
                    let code = lumi::host::error::SECRET_HELD.to_owned();
                    (json!({"kind": "failure", "code": code.clone(), "kinds": kinds}), Some(code))
                }
                Sent::Done(result) => {
                    current.set(Some(result.session.id));
                    session = Some(result.session.id);
                    tools_ran = result.path.contains(&lumi::turn::TurnState::Dispatching);
                    match &result.error_code {
                        Some(code) => (failure(code), Some(code.clone())),
                        // The answer's stored traces, each failed one with its code, so the panel can say why a step failed (R-13.16).
                        None => {
                            let traces: Vec<Value> = result
                                .answer
                                .as_ref()
                                .map(|m| m.tool_traces.iter().map(crate::conversations::trace).collect())
                                .unwrap_or_default();
                            let (text, references) = crate::sources::cited(&result.text);
                            let mut answer = json!({"kind": "text", "text": text, "traces": traces});
                            // None is left out: an empty list would say that nothing could be verified (REF-003).
                            if !references.is_empty() {
                                answer["references"] = references.into();
                            }
                            (answer, None)
                        }
                    }
                }
            };
            if tools_ran || !(chosen && failed.as_deref().is_some_and(crate::platform_setup::passes_over)) {
                break (answer, failed);
            }
            if !next_route(&app, &cfg, &mut infer, &mut engine.config_mut().route) {
                break (answer, failed);
            }
        };
        answering.end(&app, failed.as_deref());
        // The episode's end: `done`, or `failed` with the code the turn answered. A write that fails leaves it with no end.
        let outcome = if failed.is_some() { "failed" } else { "done" };
        let _ = store.close_episode(&episode, outcome, failed.as_deref(), current.get(), chrono::Utc::now());
        let _ = job.reply.send(answer);
        // The turn may have proposed a change, or refused an older one.
        let _ = app.emit_to("lumi", crate::approvals::CHANGED, ());
    }
}

#[cfg(test)]
mod voice_tests {
    use super::*;
    use lumi::records::{MemoryStore, Records};
    use lumi::transport::fake::{FakeClock, FakeSeam, FixedCredential, SeqIds};
    use lumi::transport::HttpReply;
    use lumi::turn::fake::{text_reply, ModelDouble};

    /// One recording through [`hear`] against the library's doubles; answers what was said, the model double and the rows.
    fn heard(
        script: ModelDouble,
        cancelled: bool,
        next: impl FnMut(&mut ModelRoute) -> bool,
    ) -> (Dictated, ModelDouble, Vec<lumi::records::UploadRow>) {
        let mut model = script;
        let mut records = Records::start(MemoryStore::new(), Time(0)).expect("an empty store");
        records.open_context(CONTEXT);
        let (filter, mut seam) = (crate::secret_rules::filter(), FakeSeam::pass());
        let (mut clock, mut ids) = (FakeClock::at(Time(0)), SeqIds(0));
        let mut deps = lumi::transport::Deps {
            records: &mut records,
            filter: &filter,
            seam: &mut seam,
            post: &mut model,
            clock: &mut clock,
            ids: &mut ids,
        };
        let mut route = ModelRoute {
            provider: "platform".into(),
            model: "route-a1".into(),
            route: Some("route-a1".into()),
            wire: Wire::new("https://api.example.test/ai", "/v1/rounds"),
            credential_state: CredentialState::Configured,
        };
        let speech = Speech { audio: vec![9; 64], locale: "es".into(), cancel: Cancel::new() };
        if cancelled {
            speech.cancel.cancel();
        }
        let credentials = FixedCredential::new("made-up");
        let said = hear(&mut deps, &mut route, &credentials, None, &speech, next);
        let rows = records.store().uploads();
        (said, model, rows)
    }

    #[test]
    fn a_recording_answers_its_words_and_leaves_only_its_row() {
        let (said, model, rows) = heard(ModelDouble::answering(vec![text_reply("open items")]), false, |_| false);
        assert!(said == Dictated::Words("open items".into()), "{said:?}");
        assert_eq!((model.calls(), rows.len()), (1, 1));
        assert_eq!((rows[0].session_id, rows[0].question_message_id), (None, None));
    }

    #[test]
    fn a_recording_stopped_before_its_turn_came_is_never_sent() {
        let (said, model, rows) = heard(ModelDouble::answering(Vec::new()), true, |_| false);
        assert_eq!((said, model.calls(), rows.len()), (Dictated::Cancelled, 0, 0));
    }

    #[test]
    fn a_refused_route_is_passed_over_and_any_other_failure_is_not() {
        let refusal = |code: &str| Ok(HttpReply::new(403, &format!("{{\"error\":{{\"code\":\"{code}\"}}}}")));
        let script = ModelDouble::answering(vec![refusal("route_forbidden"), text_reply("yes")]);
        let (said, model, _) = heard(script, false, |_| true);
        assert!(said == Dictated::Words("yes".into()), "{said:?}");
        assert_eq!(model.calls(), 2);
        let script = ModelDouble::answering(vec![refusal("capability_not_enabled")]);
        let (said, model, _) = heard(script, false, |_| true);
        assert_eq!((said, model.calls()), (Dictated::Failed("platform.capability_not_enabled".into()), 1));
    }
}

#[cfg(test)]
mod words_tests {
    use super::*;

    #[test]
    fn lumi_answers_in_the_persons_language_and_reads_the_pages_text() {
        assert_eq!(words().answer_language, "Answer in the language the person writes in.");
        let s = text_script();
        assert!(s.contains("document.body.innerText") && s.contains(&format!("slice(0, {PAGE_TEXT})")));
    }
}
