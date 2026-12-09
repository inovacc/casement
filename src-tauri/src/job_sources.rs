//! The job sources of Brazil (operator, 2026-12-03: "quiero mapear todos los sitios de trabajo de Brasil … los portales de los bancos, la
//! bolsa de valores … mapear todo y darle un puntaje de confianza … algún mecanismo que detecte cuando la página se cargue, ya comienza a
//! leerla, de modo determinístico").
//!
//! Three things, all of them this application's and none a model's:
//! - the catalogue (`job_sources.json`): each source's id, name, group, address and hiring platform, with where the address was seen;
//! - the reading ([`PROBE`]): one read-only expression that counts what a page of vacancies is made of, and never returns a text of it;
//! - the score ([`score`]): a number from 0 to 100 computed from the reading by a fixed rule, with the reasons that made it.
//!
//! A reading happens two ways. By itself: a page that finishes loading in an application of the category `jobs` is read and scored
//! with no order from anybody ([`loaded`]). On order: `/sources map` opens every source of the catalogue in one tab, one after another,
//! reads and scores each and keeps the run on disk ([`run`]). Both write `apps\jobs\sources\` under the data root (`paths.rs`; `D:\casement` on the operator's machine): `readings.jsonl` (every
//! reading, one line each), `latest.json` (the last result per source) and, for a map, the run's folder with a screenshot per source.
//!
//! The counts the probe takes were first taken by hand in the live pages through `/learn script` on 2026-12-03 (the twelve boards of
//! `apps.rs`: links whose address names a vacancy, headings, captcha-shaped elements, password fields).

use crate::site_map::domain::registrable_domain;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager as _, Url, Webview};

/// One source of the catalogue.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Source {
    pub id: String,
    pub name: String,
    /// `board`, `tech`, `bank`, `exchange` or `public`.
    pub group: String,
    pub url: String,
    /// The hiring platform that hosts it, when known (`gupy`, `greenhouse`, …), else `own` or `unknown`.
    #[serde(default)]
    pub ats: String,
    /// Where the address was seen.
    #[serde(default)]
    pub evidence: String,
    /// A source the map of all or of a group leaves out: its platform bars automated reading (the reference shell's policy registry names
    /// LinkedIn and Indeed). It is read only when the person names it.
    #[serde(default)]
    pub manual: bool,
    /// The Casement application whose session opens this source (operator, 2026-12-03: "verifiqué que está logado, pero en las
    /// pruebas que tú hiciste aparecía que no estaba logado LinkedIn": the map had opened it in the Browser's session, which is
    /// another). None: the Browser.
    #[serde(default)]
    pub app: Option<String>,
    /// The source's own search address, with `{q}` for the words encoded or `{slug}` for them as a slug (the `search` routes of
    /// the earlier application's packs, each opened in the live page on 2026-12-03).
    #[serde(default)]
    pub search: Option<String>,
    /// The language the source's vacancies are written in (`pt`, `en`, `es`): the words of an order are put in it before they are
    /// asked ([`words_for`]). None: the words go as typed.
    #[serde(default)]
    pub lang: Option<String>,
    /// What the address of one vacancy looks like on this source: a JavaScript regular expression over the link's host and path
    /// (the posting rule of the earlier application's pack for the site, `sites/<id>/extract/search.js`). A source without one is not searched.
    #[serde(default)]
    pub posting: Option<String>,
    /// Where the page keeps its list as data, for a source whose listing is not made of links (Gupy's portal: the page's own data
    /// block, read by the earlier application's `gupyDataRows`).
    #[serde(default)]
    pub data: Option<DataRule>,
    /// The source's search matches more than the title (Greenhouse's `?keyword=` also reads the description: on C6's board,
    /// 2026-12-03, "dados" listed "Analista de Negócios Sênior | Consignado"), so a row is about the words only when its title names
    /// every one of them, as on a board read whole.
    #[serde(default)]
    pub every_word: bool,
    /// The employer of every vacancy a company's own board lists by links (C6's and XP's Greenhouse, Santander's Workday, B3's
    /// SuccessFactors): the link's text is the title only, so without this the row has no company and its seen key starts with
    /// `unknown-company` (`B-seen-company-is-not-the-employer`).
    #[serde(default)]
    pub employer: Option<String>,
}

/// A list of vacancies kept as JSON in a script element of the page: the element, the path to the list, and the names of the
/// fields of one row.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct DataRule {
    pub selector: String,
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub company: Option<String>,
    /// The vacancy's address made from the row's fields, `{field}` for each, when the row has no address of its own: a bank's Gupy
    /// board keeps `id` and `title` only, and links each vacancy at `/jobs/<id>` (Itaú's, read in the live page on 2026-12-03).
    #[serde(default)]
    pub link: Option<String>,
    /// The employer of every row, when the rows do not name one: a company's own board.
    #[serde(default)]
    pub employer: Option<String>,
}

/// The expression that tells the shape of a JSON script element at a path: whether it is there, the kind of what the path holds,
/// its length, and the names of the first row's fields. Names and counts; never a value.
pub(crate) fn shape_script(selector: &str, path: &str) -> String {
    let (selector, path) = (serde_json::to_string(selector).unwrap_or_default(), serde_json::to_string(path).unwrap_or_default());
    format!(
        r#"(() => {{ try {{
const e = document.querySelector({selector}); if (!e) return JSON.stringify({{ found: false }});
let v = JSON.parse(e.textContent || 'null'); const walked = [];
for (const k of {path}.split('.').filter(Boolean)) {{ if (v === null || typeof v !== 'object' || !(k in v)) return JSON.stringify({{ found: true, missing: k, walked, keys: v && typeof v === 'object' ? Object.keys(v).slice(0, 40) : [] }}); v = v[k]; walked.push(k); }}
const kind = Array.isArray(v) ? 'list' : v === null ? 'null' : typeof v;
const first = Array.isArray(v) ? v[0] : v;
return JSON.stringify({{ found: true, kind, length: Array.isArray(v) ? v.length : null, keys: first && typeof first === 'object' ? Object.keys(first).slice(0, 60) : [] }});
}} catch {{ return JSON.stringify({{ found: true, unreadable: true }}); }} }})()"#
    )
}

const CATALOGUE: &str = include_str!("job_sources.json");

/// The catalogue, in the file's order. A file that does not parse is an empty catalogue, which the tests refuse.
pub(crate) fn catalogue() -> Vec<Source> {
    serde_json::from_str(CATALOGUE).unwrap_or_default()
}

/// The read-only reading of a page. It answers counts and the page's own host; never a text, a value or a cookie.
/// - `postings`: links whose address names a vacancy (a path or query word of a job, in Portuguese, Spanish or English);
/// - `structured`: `JobPosting` records in the page's JSON-LD;
/// - `ats_links`: links to a hiring platform's host;
/// - `search`: fields a person searches vacancies with;
/// - `captcha`, `password`: what stands between the reader and the page;
/// - `text`: how many characters the page shows; `links`: how many links it has.
pub(crate) const PROBE: &str = r#"(() => { try {
const all = Array.from(document.querySelectorAll('a[href]'));
const job = /(^|[\/=_-])(vagas?|jobs?|job-search|empregos?|empleos?|oportunidades?|careers?|carreiras?|positions?|openings?|viewjob|trabalhe-conosco)([\/?#=_.-]|$)/i;
const ats = /(^|\.)(gupy\.io|greenhouse\.io|lever\.co|myworkdayjobs\.com|kenoby\.com|solides\.jobs|pandape\.infojobs\.com\.br|inhire\.app|smartrecruiters\.com|successfactors\.com|recruitee\.com|workable\.com|99jobs\.com)$/i;
let postings = 0, atsLinks = 0;
for (const a of all) { let u; try { u = new URL(a.href, location.href); } catch { continue; } if (job.test(u.pathname + u.search)) postings++; if (ats.test(u.hostname)) atsLinks++; }
let structured = 0;
for (const s of document.querySelectorAll('script[type="application/ld+json"]')) { if (/"@type"\s*:\s*"JobPosting"/.test(s.textContent || '')) structured++; }
const shown = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
const search = Array.from(document.querySelectorAll('input')).filter((e) => shown(e) && (e.type === 'search' || /^(q|search|busca|keyword|keywords|term|cargo|palavra|query|what|k)$/i.test(e.name || '') || /busca|search|cargo|vaga|keyword|pesquis/i.test((e.placeholder || '') + (e.getAttribute('aria-label') || '')))).length;
const captcha = document.querySelectorAll('iframe[src*="captcha" i],iframe[src*="challenge" i],[id*="captcha" i],[class*="captcha" i],#challenge-form,#challenge-running').length;
const password = Array.from(document.querySelectorAll('input[type=password]')).filter(shown).length;
return JSON.stringify({ host: location.hostname, https: location.protocol === 'https:', postings, structured, ats_links: atsLinks, ats_host: ats.test(location.hostname), search, captcha, password, text: (document.body ? document.body.innerText.length : 0), links: all.length, ready: document.readyState });
} catch { return JSON.stringify({ failed: true }); } })()"#;

/// What the probe answered, as numbers.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Reading {
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub https: bool,
    #[serde(default)]
    pub postings: u32,
    #[serde(default)]
    pub structured: u32,
    #[serde(default)]
    pub ats_links: u32,
    #[serde(default)]
    pub ats_host: bool,
    #[serde(default)]
    pub search: u32,
    #[serde(default)]
    pub captcha: u32,
    #[serde(default)]
    pub password: u32,
    #[serde(default)]
    pub text: u32,
    #[serde(default)]
    pub links: u32,
    #[serde(default)]
    pub failed: bool,
}

/// The confidence that an address is a working source of vacancies, 0 to 100, and the reasons, in the rule's order. The rule:
///
/// | What the reading shows | Points |
/// |---|---|
/// | the page answered, over https | 20 |
/// | it is on the source's own site, or on a hiring platform's host | 10 |
/// | links that name a vacancy: 10 or more / 3 to 9 / 1 or 2 | 30 / 20 / 10 |
/// | a `JobPosting` record in the page | 10 |
/// | a field to search vacancies | 10 |
/// | a hiring platform: the host, or links to one | 10 |
/// | the page drew (500 characters or more) | 10 |
/// | something captcha-shaped | minus 25 |
/// | a password field shown | minus 15 |
///
/// A page that did not answer scores 0. `None` for `expected` (a page read by itself, with no catalogue row) gives the site points.
pub(crate) fn score(r: &Reading, expected: Option<&str>) -> (u8, Vec<&'static str>) {
    if r.failed || r.host.is_empty() {
        return (0, vec!["the page did not answer"]);
    }
    let mut points: i32 = 0;
    let mut why = Vec::new();
    if r.https {
        points += 20;
        why.push("answered over https");
    } else {
        why.push("not https");
    }
    let here = registrable_domain(&r.host);
    let wanted = expected.and_then(|u| Url::parse(u).ok()).and_then(|u| u.host_str().and_then(registrable_domain));
    if expected.is_none() || r.ats_host || (here.is_some() && here == wanted) {
        points += 10;
        why.push("on its own site or a hiring platform");
    } else {
        why.push("landed on another site");
    }
    match r.postings {
        10.. => {
            points += 30;
            why.push("10 or more vacancy links");
        }
        3..=9 => {
            points += 20;
            why.push("3 to 9 vacancy links");
        }
        1..=2 => {
            points += 10;
            why.push("1 or 2 vacancy links");
        }
        0 => why.push("no vacancy link"),
    }
    if r.structured > 0 {
        points += 10;
        why.push("JobPosting records");
    }
    if r.search > 0 {
        points += 10;
        why.push("a search field");
    }
    if r.ats_host || r.ats_links > 0 {
        points += 10;
        why.push("a hiring platform");
    }
    if r.text >= 500 {
        points += 10;
        why.push("the page drew");
    } else {
        why.push("little text");
    }
    if r.captcha > 0 {
        points -= 25;
        why.push("captcha-shaped element");
    }
    if r.password > 0 {
        points -= 15;
        why.push("asks a password");
    }
    (u8::try_from(points.clamp(0, 100)).unwrap_or(0), why)
}

/// `high` from 70, `medium` from 40, else `low`.
pub(crate) fn band(points: u8) -> &'static str {
    match points {
        70.. => "high",
        40..=69 => "medium",
        _ => "low",
    }
}

fn folder(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::app_store::root(app)?.join("jobs").join("sources");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Reads the page with [`PROBE`].
fn read(page: &Webview) -> Reading {
    crate::site_map::run::eval(page, PROBE)
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(Reading { failed: true, ..Reading::default() })
}

/// One result: who, when, how, the reading, the score and its reasons. No text of the page.
fn record(id: &str, name: &str, group: &str, asked: &str, how: &str, r: &Reading) -> Value {
    let (points, why) = score(r, (!asked.is_empty()).then_some(asked));
    json!({ "id": id, "name": name, "group": group, "asked": asked, "how": how, "at": now(), "score": points, "band": band(points), "why": why, "reading": r })
}

fn keep(app: &AppHandle, row: &Value) {
    let Ok(dir) = folder(app) else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("readings.jsonl")) {
        let _ = writeln!(f, "{row}");
    }
    let file = dir.join("latest.json");
    let mut latest: serde_json::Map<String, Value> =
        std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if let Some(id) = row["id"].as_str() {
        latest.insert(id.to_owned(), row.clone());
    }
    let tmp = dir.join("latest.json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&latest).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &file);
    }
}

/// The catalogue's source whose vacancies live at this page's host: the host of its search address, or of its own address when the
/// page keeps the board as data. Not its home's: Santander's careers source names `www.santander.com.br`, which is also the bank's
/// site, while its vacancies are on Workday. A manual source, or one with no posting rule, is never one.
pub(crate) fn source_at(url: &Url) -> Option<Source> {
    let bare = |u: &Url| u.host_str().map(|h| h.trim_start_matches("www.").to_owned());
    let here = bare(url)?;
    catalogue().into_iter().filter(|s| !s.manual && s.posting.is_some()).find(|s| {
        let searched = s.search.as_deref().and_then(|t| Url::parse(&t.replace("{q}", "x").replace("{slug}", "x")).ok());
        let board = s.data.as_ref().and_then(|_| Url::parse(&s.url).ok());
        searched.into_iter().chain(board).any(|u| bare(&u).as_deref() == Some(here.as_str()))
    })
}

/// A tab's page finished loading. In an application of the category `jobs`, or in the Browser on a source's vacancy host
/// ([`source_at`]), the page is read and scored by itself, off the interface thread, until it has drawn. Nobody asked: this is the
/// application reading what it shows (operator, 2026-12-03: "un mecanismo que detecte cuando la página se cargue, ya comienza a leerla").
pub(crate) fn loaded(app: &AppHandle, tab: u32, page_label: &str, url: &Url) {
    if url.scheme() != "https" || RUNNING.load(Ordering::SeqCst) {
        return;
    }
    let (id, name, group, asked) = match crate::tabs::app_for_page_label(app, page_label).as_deref().and_then(crate::apps::find) {
        Some(def) if def.category == "jobs" => (
            def.id.to_owned(),
            def.name.to_owned(),
            "app".to_owned(),
            catalogue().into_iter().find(|s| s.id == def.id).map(|s| s.url).unwrap_or_default(),
        ),
        Some(def) if def.id == "browser" => match source_at(url) {
            Some(s) => (s.id, s.name, s.group, s.url),
            None => return,
        },
        _ => return,
    };
    let (app, at) = (app.clone(), url.clone());
    std::thread::spawn(move || {
        // asked like a map's page (`visit`): until two readings agree on a drawn page, or the time is over. Read once at 3.5 s,
        // Catho's search page (2026-12-03) did not answer its first seconds and was kept as score 0 while it held 19 postings.
        let (mut last, mut r) = (None::<Reading>, Reading { failed: true, ..Reading::default() });
        let until = std::time::Instant::now() + DRAW;
        while std::time::Instant::now() < until {
            std::thread::sleep(ASK);
            let Some(page) = crate::tabs::page_in(&app, tab) else { return };
            // the tab moved on while this waited: the next load reads it
            if page.url().ok().as_ref() != Some(&at) {
                return;
            }
            r = read(&page);
            if settled(last.as_ref(), &r) {
                break;
            }
            if !r.failed {
                last = Some(r.clone());
            }
        }
        let row = record(&id, &name, &group, &asked, "load", &r);
        eprintln!(
            "sources: read {id} by itself: score {} ({}), {} vacancy links",
            row["score"],
            row["band"].as_str().unwrap_or_default(),
            r.postings
        );
        keep(&app, &row);
    });
}

/// Whether a page has settled: it answered, has links, drew its text, and agrees with the reading before it.
pub(crate) fn settled(last: Option<&Reading>, r: &Reading) -> bool {
    !r.failed && r.links > 0 && r.text >= 500 && last.is_some_and(|l| l.postings == r.postings && l.links == r.links && l.host == r.host)
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// How long a source's page is given to draw before it is read, and how often it is asked meanwhile.
const DRAW: Duration = Duration::from_secs(14);
const ASK: Duration = Duration::from_millis(1500);

pub(crate) const USAGE: &str = "Use /sources (the list with the last score), /sources map [all | <group> | <id>] (open, read and score them), /sources record <find id> [<source id> …] (record a kept find's postings as seen in Job Search), /sources try <rule> or @<source id> (what a posting rule finds in the open page), /sources stop.";

/// Whether a rule typed in `/sources try` can be a regular expression in the page: balanced brackets and parentheses, no
/// trailing lone backslash. The page's `RegExp` is the judge; this only refuses what would throw before anything is read.
pub(crate) fn regex_syntax_ok(rule: &str) -> Result<(), ()> {
    let (mut depth, mut class, mut escaped) = (0i32, false, false);
    for c in rule.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' if !class => class = true,
            ']' if class => class = false,
            '(' if !class => depth += 1,
            ')' if !class => {
                depth -= 1;
                if depth < 0 {
                    return Err(());
                }
            }
            _ => {}
        }
    }
    if depth == 0 && !class && !escaped {
        Ok(())
    } else {
        Err(())
    }
}

fn listed(app: &AppHandle) -> String {
    let latest: serde_json::Map<String, Value> = folder(app)
        .ok()
        .and_then(|d| std::fs::read(d.join("latest.json")).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let all = catalogue();
    let mut lines = vec![format!("{} job sources in the catalogue (score 0 to 100 from the last reading; - is never read):", all.len())];
    for s in &all {
        let last =
            latest.get(&s.id).map_or_else(|| "-".to_owned(), |r| format!("{} {}", r["score"], r["band"].as_str().unwrap_or_default()));
        lines.push(format!("{} · {} · {} · {last}", s.id, s.name, s.group));
    }
    lines.push(USAGE.to_owned());
    lines.join("\n")
}

/// The sources an order names: all, a group or one id.
pub(crate) fn chosen(all: &[Source], word: &str) -> Vec<Source> {
    let w = word.trim().to_ascii_lowercase();
    if w.is_empty() || w == "all" {
        return all.to_vec();
    }
    all.iter().filter(|s| s.id == w || s.group == w).cloned().collect()
}

/// Opens an address and reads it once it settled: in the application named, with its session, or in the Browser's tab `page` holds.
/// Answers the page it is on and the reading.
fn visit(app: &AppHandle, page: &mut Option<Webview>, url: &str, app_id: Option<&str>) -> Result<(Webview, Reading), String> {
    let to = Url::parse(url).map_err(|e| e.to_string())?;
    // where the tab is before this source is asked for: a reading counts only once the tab has left it
    let mut before = page.as_ref().and_then(|p| p.url().ok());
    // a source with an application opens in it, with its session; one the application refuses falls back to the Browser
    let in_app = app_id.is_some_and(|id| {
        tauri::async_runtime::block_on(crate::tabs::app_open(id.to_owned(), Some(url.to_owned()), None, app.clone())).is_ok()
    });
    let fresh = in_app || page.is_none() || app_id.is_some();
    if in_app {
        *page = crate::tabs::active_page(app);
    } else if fresh {
        crate::tabs::open_new_browser_url(app, to.clone())?;
        *page = crate::tabs::active_page(app);
    } else if let Some(p) = page.as_ref() {
        // the webview itself is sent there: an address set from inside the page did not leave LinkedIn's sign-in wall
        // (2026-12-03, two maps: Indeed, asked after LinkedIn, was read on www.linkedin.com)
        let _ = p.navigate(to);
    }
    let Some(page) = page.clone() else { return Err("The map's tab did not open.".to_owned()) };
    if fresh {
        before = None;
    }
    // asked until two readings in a row agree on what the page holds, or the time is over
    let mut last: Option<Reading> = None;
    let mut r = Reading { failed: true, ..Reading::default() };
    let until = std::time::Instant::now() + DRAW;
    let mut asks = 0u32;
    std::thread::sleep(ASK);
    while std::time::Instant::now() < until {
        std::thread::sleep(ASK);
        r = read(&page);
        // observed 2026-12-03 on the first map of fifty: a page read while it was still blank (Vagas.com, ProgramaThor,
        // Sicredi on Gupy: 0 links, 0 characters) and one read while the tab was still on the source before it (Indeed read
        // LinkedIn's host). A reading counts once the tab left the address it was on, and a page with no link is not settled.
        // Third map: LinkedIn's sign-in wall kept redirecting inside its own site and the tab never left it, while Indeed
        // asked alone scored 80. Arriving is leaving the host the tab was on; until then the webview is sent again.
        let host = |u: &Option<Url>| u.as_ref().and_then(|u| u.host_str().map(str::to_owned));
        let wanted = Url::parse(url).ok();
        let arrived = !r.failed && (before.is_none() || host(&page.url().ok()) != host(&before) || host(&wanted) == host(&before));
        if !arrived {
            r = Reading { failed: true, ..Reading::default() };
            asks += 1;
            if asks.is_multiple_of(2) {
                if let Some(to) = wanted {
                    let _ = page.navigate(to);
                }
            }
            continue;
        }
        if settled(last.as_ref(), &r) {
            break;
        }
        last = Some(r.clone());
    }
    Ok((page, r))
}

/// How long a source's last map reading keeps it out of the next map.
const REST_HOURS: i64 = 12;

/// Whether a source read at `at` (RFC 3339) is due again at `now`: never read, unreadable, or [`REST_HOURS`] or more ago.
pub(crate) fn due(at: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> bool {
    at.and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).is_none_or(|t| now.signed_duration_since(t).num_hours() >= REST_HOURS)
}

/// The pause before the next source, 6 to 14 seconds, from a number that changes each time (operator, 2026-12-03: "la forma en que
/// hace las pruebas es muy agresiva y vas a ser banido … parece muy evidente que es un robot"). Four maps of fifty ran in one hour
/// with no pause between sites.
pub(crate) fn pause(seed: u32) -> Duration {
    Duration::from_millis(6000 + u64::from(seed % 8001))
}

fn map(app: &AppHandle, word: &str) -> Result<String, String> {
    let named = word.trim().to_ascii_lowercase();
    let all = chosen(&catalogue(), word);
    if all.is_empty() {
        return Err(format!("No source or group is named {word}. {USAGE}"));
    }
    let latest: serde_json::Map<String, Value> = folder(app)
        .ok()
        .and_then(|d| std::fs::read(d.join("latest.json")).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let now_at = chrono::Utc::now();
    // one source named by its id is the person's own order: read now. A group or all leaves out the manual ones and the rested ones.
    let sources: Vec<Source> = all
        .iter()
        .filter(|s| {
            s.id == named || (!s.manual && due(latest.get(&s.id).filter(|r| r["how"] == "map").and_then(|r| r["at"].as_str()), now_at))
        })
        .cloned()
        .collect();
    if sources.is_empty() {
        return Ok(format!("Nothing to map: the {} sources asked for were read less than {REST_HOURS} hours ago or are read only by name. /sources lists the scores.", all.len()));
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("A map of the sources is already running; /sources stop ends it.".to_owned());
    }
    STOP.store(false, Ordering::SeqCst);
    let out = (|| {
        let dir = folder(app)?;
        let run = dir.join(format!("run-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&run).map_err(|e| e.to_string())?;
        // the Browser's sources first, in one tab; then each source that has an application, in that application's own tab
        let mut sources = sources;
        sources.sort_by_key(|s| s.app.is_some());
        let mut page: Option<Webview> = None;
        let began = std::time::Instant::now();
        let mut rows = Vec::new();
        for (n, s) in sources.iter().enumerate() {
            if STOP.load(Ordering::SeqCst) {
                break;
            }
            eprintln!("sources: map {} of {}: {}", n + 1, sources.len(), s.id);
            if n > 0 {
                std::thread::sleep(pause(
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()),
                ));
                if STOP.load(Ordering::SeqCst) {
                    break;
                }
            }
            let (page, r) = visit(app, &mut page, &s.url, s.app.as_deref())?;
            let mut row = record(&s.id, &s.name, &s.group, &s.url, "map", &r);
            let shot = format!("{}.png", s.id);
            match crate::site_map::run::screenshot(&page) {
                Ok(png) if std::fs::write(run.join(&shot), &png).is_ok() => row["screenshot"] = json!(shot),
                _ => row["screenshot"] = Value::Null,
            }
            keep(app, &row);
            rows.push(row);
        }
        let stopped = STOP.load(Ordering::SeqCst);
        let seconds = began.elapsed().as_secs();
        let count = |b: &str| rows.iter().filter(|r| r["band"] == b).count();
        let summary = json!({ "at": now(), "asked": word, "sources": rows.len(), "of": sources.len(), "stopped": stopped, "seconds": seconds, "high": count("high"), "medium": count("medium"), "low": count("low"), "screenshots": rows.iter().filter(|r| r["screenshot"].is_string()).count(), "results": rows });
        std::fs::write(run.join("run.json"), serde_json::to_vec_pretty(&summary).unwrap_or_default()).map_err(|e| e.to_string())?;
        let mut lines = vec![format!(
            "Mapped {} of {} job sources in {seconds} s{}: {} high, {} medium, {} low; {} screenshots. Kept in {}.",
            rows.len(),
            sources.len(),
            if stopped { " (stopped)" } else { "" },
            count("high"),
            count("medium"),
            count("low"),
            summary["screenshots"],
            run.display()
        )];
        let mut by: Vec<&Value> = summary["results"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        by.sort_by_key(|r| std::cmp::Reverse(r["score"].as_u64().unwrap_or(0)));
        for r in by {
            lines.push(format!(
                "{} {} · {} ({}) · {} vacancy links",
                r["score"],
                r["band"].as_str().unwrap_or_default(),
                r["name"].as_str().unwrap_or_default(),
                r["group"].as_str().unwrap_or_default(),
                r["reading"]["postings"]
            ));
        }
        Ok(lines.join("\n"))
    })();
    RUNNING.store(false, Ordering::SeqCst);
    if let Ok(text) = &out {
        eprintln!("sources: {}", text.lines().next().unwrap_or_default());
    }
    out
}

/// The words of an order to look for work typed in Lumi ("búscame trabajo para desarrollador rust"), or none. Read by the host before
/// any model: the search that follows is computed (operator, 2026-12-03: "escriba en el chat de Lumi, búscame trabajo para estas
/// cosas. Y Lumi, sin harness, sin nada … consiga hacer todo lo necesario").
pub(crate) fn find_words(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    const ORDERS: [&str; 16] = [
        "búscame trabajo",
        "buscame trabajo",
        "busca trabajo",
        "buscar trabajo",
        "búscame empleo",
        "buscame empleo",
        "busca empleo",
        "búscame vagas",
        "buscame vagas",
        "busca vagas",
        "procura vagas",
        "procure vagas",
        "procura emprego",
        "find me a job",
        "find me jobs",
        "find jobs",
    ];
    let rest = ORDERS.iter().find_map(|o| t.strip_prefix(o))?;
    let rest = rest.strip_prefix(' ')?;
    let words = ["para ", "de ", "como ", "en ", "em ", "for ", "as "].iter().find_map(|c| rest.strip_prefix(c)).unwrap_or(rest).trim();
    // a connector with nothing after it names no work
    (!words.is_empty() && !["para", "de", "como", "en", "em", "for", "as"].contains(&words) && words.chars().count() <= 80)
        .then(|| words.to_owned())
}

/// The words as a board's slug: lower case, the accents of Portuguese and Spanish removed, one dash between words, none at the ends.
pub(crate) fn slug(words: &str) -> String {
    let mut out = String::new();
    for c in words.to_lowercase().chars() {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// The words of work the three languages share a meaning for: Spanish, Portuguese, English, each folded as [`slug`] folds.
const GLOSSARY: [[&str; 3]; 30] = [
    ["desarrollador", "desenvolvedor", "developer"],
    ["desarrolladora", "desenvolvedora", "developer"],
    ["programador", "programador", "programmer"],
    ["programadora", "programadora", "programmer"],
    ["ingeniero", "engenheiro", "engineer"],
    ["ingeniera", "engenheira", "engineer"],
    ["ingenieria", "engenharia", "engineering"],
    ["arquitecto", "arquiteto", "architect"],
    ["arquitecta", "arquiteta", "architect"],
    ["analista", "analista", "analyst"],
    ["cientifico", "cientista", "scientist"],
    ["gerente", "gerente", "manager"],
    ["lider", "lider", "lead"],
    ["pasante", "estagiario", "intern"],
    ["tecnico", "tecnico", "technician"],
    ["consultor", "consultor", "consultant"],
    ["contador", "contador", "accountant"],
    ["abogado", "advogado", "lawyer"],
    ["vendedor", "vendedor", "salesperson"],
    ["datos", "dados", "data"],
    ["sistemas", "sistemas", "systems"],
    ["redes", "redes", "network"],
    ["seguridad", "seguranca", "security"],
    ["soporte", "suporte", "support"],
    ["ventas", "vendas", "sales"],
    ["producto", "produto", "product"],
    ["proyectos", "projetos", "projects"],
    ["calidad", "qualidade", "quality"],
    ["pruebas", "testes", "testing"],
    ["remoto", "remoto", "remote"],
];

/// The words of an order in a source's language: each word the glossary knows, in any of its three languages, becomes that
/// language's; any other word (a technology's name, a company's) stays as typed. English drops the Spanish and Portuguese
/// connectors (`de`, `da`, `do`, `del`, `en`, `em`). An unknown language, or none, leaves the words as typed.
pub(crate) fn words_for(lang: Option<&str>, words: &str) -> String {
    let Some(col) = lang.and_then(|l| ["es", "pt", "en"].iter().position(|k| *k == l)) else {
        return words.split_whitespace().collect::<Vec<_>>().join(" ");
    };
    let mut out: Vec<&str> = Vec::new();
    for word in words.split_whitespace() {
        let folded = slug(word);
        if col == 2 && ["de", "da", "do", "del", "en", "em"].contains(&folded.as_str()) {
            continue;
        }
        out.push(GLOSSARY.iter().find(|row| row.contains(&folded.as_str())).map_or(word, |row| row[col]));
    }
    out.join(" ")
}

/// Whether a vacancy's title names one of the words asked: a word of the title, folded as [`slug`] folds, is one of them, or
/// begins with one of four letters or more ("desenvolvedores" names "desenvolvedor"; "trust" does not name "rust").
///
/// Observed 2026-12-03, `find-01M8Y395SGVSGCX37RYSYD45W3`: RemoteOK's page for "rust" listed "Sr. Customer Success Executive" and
/// "Director, Sales", and all thirty rows were recorded as seen (`B-find-rows-are-not-about-the-words`).
///
/// A connector names nothing ("de", "para", "of"): in `find-01M8Z6YXK9YT8AA4CZP6H5YEWR` "analista de dados" named 737 of Sicredi's
/// 828 titles, "Gerente de Negócios" among them, through "de". With `all`, every word must be named: a board read whole was not
/// filtered by any search, so one word ("analista") would keep every analyst.
pub(crate) fn names(title: &str, words: &str, all: bool) -> bool {
    const CONNECTORS: [&str; 26] = [
        "a", "o", "e", "y", "de", "da", "do", "das", "dos", "del", "la", "el", "los", "las", "en", "em", "para", "por", "com", "con", "of",
        "the", "and", "for", "in", "to",
    ];
    let (title, words) = (slug(title), slug(words));
    let named = |w: &str| title.split('-').any(|t| t == w || (w.len() >= 4 && t.starts_with(w)));
    let mut asked = words.split('-').filter(|w| !w.is_empty() && !CONNECTORS.contains(w)).peekable();
    if asked.peek().is_none() {
        return false;
    }
    if all {
        asked.all(named)
    } else {
        asked.any(named)
    }
}

/// What a source that found nothing for several words is asked next: the last of them, the one that names the craft in the three
/// languages ("desenvolvedor rust", "developer rust": "rust"). None for one word or none: there is nothing narrower to drop.
///
/// Observed 2026-12-03, `find-01M8XWBYVHKE496Q4WHHYRWD7K`: "desenvolvedor rust" and "developer rust" found nothing on the four
/// sources, each page saying so, and the order ended there; "desenvolvedor" alone had read 23 the same day.
pub(crate) fn fewer(words: &str) -> Option<String> {
    let all: Vec<&str> = words.split_whitespace().collect();
    (all.len() > 1).then(|| all[all.len() - 1].to_owned())
}

/// A source's search address for the words; none when the template is not an https address once filled.
pub(crate) fn search_url(template: &str, words: &str) -> Option<Url> {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut q = String::new();
    for b in words.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            q.push(char::from(b));
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    let s = slug(&words);
    if words.is_empty() || (template.contains("{slug}") && s.is_empty()) {
        return None;
    }
    Url::parse(&template.replace("{q}", &q).replace("{slug}", &s)).ok().filter(|u| u.scheme() == "https")
}

/// The expression that reads the vacancies a listing shows: for each link whose host and path fit the source's posting rule, the
/// first line of its text and its address without query, at most thirty, each address once. Read-only; it answers what the page
/// publishes to anybody, and nothing of the person.
///
/// Observed 2026-12-03, first run of the order in the running application: a rule by words in the address ("vagas", "jobs") read
/// the menus (Gupy's list of states, RemoteOK's categories, "Skip to main content"), not vacancies. Hence one rule per source.
pub(crate) fn postings_script(rule: &str, data: Option<&DataRule>, employer: Option<&str>) -> String {
    let rule = serde_json::to_string(rule).unwrap_or_else(|_| "\"$^\"".to_owned());
    let data = serde_json::to_string(&data).unwrap_or_else(|_| "null".to_owned());
    let employer = serde_json::to_string(&employer.unwrap_or_default()).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        r#"(() => {{ try {{
const rule = new RegExp({rule}); const data = {data}; const employer = {employer}; const seen = new Set(); const out = [];
const add = (title, link, company) => {{
  if (!link) return;
  let u; try {{ u = new URL(link, location.href); }} catch {{ return; }}
  title = String(title || '').replace(/\s+/g, ' ').trim().slice(0, 160);
  const href = u.origin + u.pathname;
  if (u.protocol !== 'https:' || !title || seen.has(href) || out.length >= (data ? 1000 : 30)) return;
  seen.add(href); const row = {{ title, href }};
  if (company) row.company = String(company).replace(/\s+/g, ' ').trim().slice(0, 120);
  out.push(row);
}};
if (data) {{
  try {{
    let v = JSON.parse((document.querySelector(data.selector) || {{}}).textContent || 'null');
    for (const k of data.path.split('.').filter(Boolean)) v = v == null ? null : v[k];
    // a row with a field of the address missing has no address
    const linked = (row) => {{ let whole = true; const s = data.link.replace(/\{{(\w+)\}}/g, (m, k) => {{ const x = row[k]; if (x == null || x === '') whole = false; return encodeURIComponent(String(x ?? '')); }}); return whole ? s : ''; }};
    if (Array.isArray(v)) for (const row of v) if (row && typeof row === 'object') add(row[data.title], data.link ? linked(row) : row[data.url], data.company ? row[data.company] : (data.employer || employer));
  }} catch {{}}
}}
if (!out.length) for (const a of document.querySelectorAll('a[href]')) {{
  let u; try {{ u = new URL(a.href, location.href); }} catch {{ continue; }}
  if (!rule.test(u.hostname + u.pathname)) continue;
  add((a.innerText || '').split('\n').map((l) => l.trim()).find((l) => l.length > 2) || '', a.href, employer);
}}
return JSON.stringify(out);
}} catch {{ return JSON.stringify([]); }} }})()"#
    )
}

/// Records postings read on one source's listing as seen in Job Search's store. The path is `/postings`' own: an episode and a step in
/// the history, the episode's id admitted by the broker for the `jobs` domain, the request sent to that domain's runtime, which
/// computes each posting's canonical key and asks the store. The answer is the runtime's counts: `new`, `known`, `dropped`.
fn seen(app: &AppHandle, postings: &[Value]) -> Result<Value, String> {
    use crate::history::{Actor, NewStep};
    use jobs_contract::{DOMAIN, RECORD_MAX, SEEN_RECORD};
    let text = |p: &Value, name: &str| p[name].as_str().unwrap_or_default().to_owned();
    let rows: Vec<Value> = postings
        .iter()
        .take(RECORD_MAX)
        .map(|p| json!({ "title": text(p, "title"), "company": text(p, "company"), "place": "", "url": text(p, "href") }))
        .collect();
    let shared = app.try_state::<crate::history::Shared>().ok_or("the application is still starting")?;
    let history = shared.0.as_ref().map_err(|e| format!("the history is not available: {e}"))?;
    let broker = app.try_state::<std::sync::Arc<broker::Broker>>().ok_or("the application's stores are not ready")?;
    let supervisor = app.try_state::<crate::supervisor::Supervisor>().ok_or("the application is still starting")?;
    let at = chrono::Utc::now;
    let episode =
        history.open_episode("request", "person", SEEN_RECORD, at()).map_err(|e| format!("the history could not record this: {e}"))?;
    let actor = Actor { kind: "person".into(), id: "person".into(), name: "You".into() };
    let step = match history.begin_step(
        &NewStep {
            episode: &episode,
            label_key: "jobs/postings.seen.record",
            label_text: "Job Search: record the postings read on the job sources",
            actor: &actor,
            object_kind: Some("seen-postings"),
        },
        at(),
    ) {
        Ok(step) => step,
        Err(e) => {
            let _ = history.close_episode(&episode, "failed", Some(crate::history::STEP_UNRECORDED), None, at());
            return Err(format!("the history could not record this: {e}"));
        }
    };
    let outcome = crate::tools::Admitted::new(&broker, &episode, DOMAIN)
        .and_then(|_admitted| supervisor.request(DOMAIN, SEEN_RECORD, json!({ "postings": rows }), &episode, Duration::from_secs(15)));
    match outcome {
        Ok(counts) => {
            let _ = history.end_step(&step, "ok", None, Some(&counts), at());
            let _ = history.close_episode(&episode, "done", None, None, at());
            Ok(counts)
        }
        Err(e) => {
            let code =
                serde_json::to_value(e.code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "internal".to_owned());
            let _ = history.end_step(&step, "failed", Some(&code), None, at());
            let _ = history.close_episode(&episode, "failed", Some(&code), None, at());
            Err(format!("{code}: {}", e.detail))
        }
    }
}

/// One source's line of an answer: how many postings its listing gave and what recording them as seen answered.
pub(crate) fn said(name: &str, read: usize, seen: &Result<Value, String>) -> String {
    match seen {
        Ok(c) => {
            let n = |k: &str| c[k].as_u64().unwrap_or(0);
            let dropped =
                if n("dropped") > 0 { format!(", {} not recorded (no title or no https address)", n("dropped")) } else { String::new() };
            format!("{name} · {read} postings: {} new, {} seen before{dropped}", n("new"), n("known"))
        }
        Err(e) => format!("{name} · {read} postings, not recorded as seen ({e})"),
    }
}

/// `/sources record <find id> [<source id> …]`: the postings a find kept on disk, recorded as seen without opening any page.
fn record_kept(app: &AppHandle, rest: &str) -> Result<String, String> {
    let mut words = rest.split_whitespace();
    let id = words.next().filter(|id| id.bytes().all(|b| b.is_ascii_alphanumeric())).ok_or(USAGE)?;
    let only: Vec<&str> = words.collect();
    let file = folder(app)?.join(format!("find-{id}")).join("find.json");
    let kept: Value = serde_json::from_slice(&std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let lines: Vec<String> = kept["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| only.is_empty() || r["id"].as_str().is_some_and(|sid| only.contains(&sid)))
        .map(|r| {
            let postings = r["postings"].as_array().cloned().unwrap_or_default();
            said(r["name"].as_str().unwrap_or_default(), postings.len(), &seen(app, &postings))
        })
        .collect();
    if lines.is_empty() {
        Err("That find kept no listing of those sources.".to_owned())
    } else {
        Ok(lines.join("\n"))
    }
}

/// `búscame trabajo para <words>`: each source that has a search of its own is opened at that search, in its application, one after
/// another with the map's pause; its listing is read and kept with a screenshot. No model takes part.
/// Where an order asks a source for its words: its search with them, or, for a board with no search whose page keeps every vacancy
/// as data (a bank's Gupy board: `?jobName=` filtered nothing on Itaú's, 2026-12-03), the board itself, read whole and kept to the
/// titles that name the words. None: the source is not asked (manual, no posting rule, or neither of the two).
pub(crate) fn asked_at(s: &Source, words: &str) -> Option<Url> {
    if s.manual || s.posting.is_none() {
        return None;
    }
    match s.search.as_deref() {
        Some(t) => search_url(t, words),
        None => s.data.as_ref().and_then(|_| Url::parse(&s.url).ok()).filter(|u| u.scheme() == "https"),
    }
}

pub(crate) fn find(app: &AppHandle, words: &str) -> Result<String, String> {
    let sources: Vec<(Source, String, Url)> = catalogue()
        .into_iter()
        .filter_map(|s| {
            let asked = words_for(s.lang.as_deref(), words);
            asked_at(&s, &asked).map(|u| (s, asked, u))
        })
        .collect();
    if sources.is_empty() {
        return Err("No job source has a search Casement knows for those words.".to_owned());
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("A reading of the job sources is already running; /sources stop ends it.".to_owned());
    }
    STOP.store(false, Ordering::SeqCst);
    let out = (|| {
        let run = folder(app)?.join(format!("find-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&run).map_err(|e| e.to_string())?;
        let began = std::time::Instant::now();
        let mut page: Option<Webview> = None;
        let mut rows = Vec::new();
        for (n, (s, asked, url)) in sources.iter().enumerate() {
            if n > 0 {
                std::thread::sleep(pause(
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()),
                ));
            }
            if STOP.load(Ordering::SeqCst) {
                break;
            }
            eprintln!("sources: find {} of {}: {}", n + 1, sources.len(), s.id);
            let listed = |at: &Webview| -> Vec<Value> {
                crate::site_map::run::eval(
                    at,
                    &postings_script(s.posting.as_deref().unwrap_or("$^"), s.data.as_ref(), s.employer.as_deref()),
                )
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
            };
            let (mut at, mut r) = visit(app, &mut page, url.as_str(), s.app.as_deref())?;
            let mut postings = listed(&at);
            let (mut asked, mut url, mut nothing_for) = (asked.clone(), url.clone(), None::<String>);
            // a source that found nothing for several words is asked once more, with the last of them
            if let Some((narrow, to)) = fewer(&asked)
                .filter(|_| postings.is_empty() && !STOP.load(Ordering::SeqCst))
                .and_then(|w| s.search.as_deref().and_then(|t| search_url(t, &w)).map(|u| (w, u)))
            {
                std::thread::sleep(pause(
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()),
                ));
                eprintln!("sources: find {}: nothing for “{asked}”, asking “{narrow}”", s.id);
                (at, r) = visit(app, &mut page, to.as_str(), s.app.as_deref())?;
                postings = listed(&at);
                nothing_for = Some(std::mem::replace(&mut asked, narrow));
                url = to;
            }
            let shot = format!("{}.png", s.id);
            let kept = crate::site_map::run::screenshot(&at).is_ok_and(|png| std::fs::write(run.join(&shot), &png).is_ok());
            eprintln!("sources: find read {}: {} postings, {} vacancy links", s.id, postings.len(), r.postings);
            // only the rows whose title names the words are recorded as seen; the others stay in the kept find, after them
            let (named, other): (Vec<Value>, Vec<Value>) = postings
                .into_iter()
                .partition(|p| names(p["title"].as_str().unwrap_or_default(), &asked, s.search.is_none() || s.every_word));
            let recorded = seen(app, &named);
            let (about, read) = (named.len(), named.len() + other.len());
            // a board read whole keeps only the rows about the words: Sicredi's holds 828 vacancies (2026-12-03)
            let other = if s.search.is_none() { Vec::new() } else { other };
            let postings: Vec<Value> = named.into_iter().chain(other).collect();
            eprintln!("sources: find {} ({read} read)", said(&s.id, about, &recorded));
            let (counts, refusal) = match recorded {
                Ok(c) => (Some(c), None),
                Err(e) => (None, Some(e)),
            };
            rows.push(json!({ "id": s.id, "name": s.name, "words": asked, "nothing_for": nothing_for, "asked": url.as_str(), "at": now(), "reading": r, "postings": postings, "read": read, "named": about, "seen": counts, "not_recorded": refusal, "screenshot": kept.then_some(shot) }));
        }
        let seconds = began.elapsed().as_secs();
        let total: usize = rows
            .iter()
            .map(|r| r["read"].as_u64().map_or_else(|| r["postings"].as_array().map_or(0, Vec::len), |n| usize::try_from(n).unwrap_or(0)))
            .sum();
        let summary = json!({ "at": now(), "words": words, "sources": rows.len(), "of": sources.len(), "seconds": seconds, "postings": total, "results": rows });
        std::fs::write(run.join("find.json"), serde_json::to_vec_pretty(&summary).unwrap_or_default()).map_err(|e| e.to_string())?;
        let mut lines = vec![format!(
            "Looked for “{words}” in {} job sources in {seconds} s: {total} postings read. Kept in {}.",
            rows.len(),
            run.display()
        )];
        for r in summary["results"].as_array().into_iter().flatten() {
            let list = r["postings"].as_array().cloned().unwrap_or_default();
            let recorded = r["seen"]
                .as_object()
                .map(|c| Value::Object(c.clone()))
                .ok_or_else(|| r["not_recorded"].as_str().unwrap_or("nothing was answered").to_owned());
            let about = r["named"].as_u64().map_or(list.len(), |n| usize::try_from(n).unwrap_or(list.len())).min(list.len());
            let read = r["read"].as_u64().map_or(list.len(), |n| usize::try_from(n).unwrap_or(list.len()));
            let line = said(r["name"].as_str().unwrap_or_default(), about, &recorded);
            let line = if about < read { format!("{line}; {read} read, the others do not name the words") } else { line };
            let asked = r["words"].as_str().unwrap_or(words);
            lines.push(match r["nothing_for"].as_str() {
                Some(first) => format!("{line} (asked as “{asked}”, after nothing for “{first}”)"),
                None if asked == words => line,
                None => format!("{line} (asked as “{asked}”)"),
            });
            for p in list.iter().take(about.min(5)) {
                lines.push(format!("  - {} · {}", p["title"].as_str().unwrap_or_default(), p["href"].as_str().unwrap_or_default()));
            }
        }
        Ok(lines.join("\n"))
    })();
    RUNNING.store(false, Ordering::SeqCst);
    if let Ok(text) = &out {
        eprintln!("sources: {}", text.lines().next().unwrap_or_default());
    }
    out
}

fn run(app: &AppHandle, args: &str) -> Result<String, String> {
    let args = args.trim();
    let (verb, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    match verb.to_ascii_lowercase().as_str() {
        "" | "list" => Ok(listed(app)),
        "map" => map(app, rest),
        // the shape of a JSON script element of the page the active tab shows, to learn where a listing keeps its data
        "shape" => {
            let (selector, path) = rest.split_once("::").map_or((rest.trim(), ""), |(a, b)| (a.trim(), b.trim()));
            if selector.is_empty() {
                return Err("Use /sources shape <selector> :: <path>, for example /sources shape script#__NEXT_DATA__ :: props.pageProps."
                    .to_owned());
            }
            let page = crate::tabs::active_page(app).ok_or("The active tab shows no page.")?;
            crate::site_map::run::eval(&page, &shape_script(selector, path)).map(|v| v.to_string())
        }
        "record" => record_kept(app, rest),
        // what a posting rule finds in the page the active tab shows, before the rule goes into the catalogue
        "try" => {
            let rule = rest.trim();
            // `@<id>`: a catalogue source's own rule and data, as the order reads them
            if let Some(id) = rule.strip_prefix('@') {
                let s = catalogue()
                    .into_iter()
                    .find(|s| s.id == id.trim())
                    .ok_or_else(|| format!("No job source is called “{}”. /sources lists them.", id.trim()))?;
                let posting = s.posting.clone().ok_or_else(|| format!("{} has no posting rule.", s.id))?;
                let page = crate::tabs::active_page(app).ok_or("The active tab shows no page.")?;
                let rows: Vec<Value> =
                    crate::site_map::run::eval(&page, &postings_script(&posting, s.data.as_ref(), s.employer.as_deref()))?
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                let mut lines =
                    vec![format!("{} postings for {} in {}", rows.len(), s.id, page.url().map(|u| u.to_string()).unwrap_or_default())];
                lines.extend(rows.iter().take(5).map(|r| {
                    format!(
                        "  - {} · {} · {}",
                        r["title"].as_str().unwrap_or_default(),
                        r["company"].as_str().unwrap_or("-"),
                        r["href"].as_str().unwrap_or_default()
                    )
                }));
                return Ok(lines.join("\n"));
            }
            if rule.is_empty() || regex_syntax_ok(rule).is_err() {
                return Err("Use /sources try <rule>, a regular expression over host and path, for example /sources try ^www\\.catho\\.com\\.br/vagas/[a-z0-9-]+/\\d+/".to_owned());
            }
            let page = crate::tabs::active_page(app).ok_or("The active tab shows no page.")?;
            let rows: Vec<Value> =
                crate::site_map::run::eval(&page, &postings_script(rule, None, None))?.as_array().cloned().unwrap_or_default();
            let mut lines =
                vec![format!("{} postings for {rule} in {}", rows.len(), page.url().map(|u| u.to_string()).unwrap_or_default())];
            lines.extend(
                rows.iter()
                    .take(5)
                    .map(|r| format!("  - {} · {}", r["title"].as_str().unwrap_or_default(), r["href"].as_str().unwrap_or_default())),
            );
            Ok(lines.join("\n"))
        }
        "stop" => {
            STOP.store(true, Ordering::SeqCst);
            Ok(if RUNNING.load(Ordering::SeqCst) {
                "The map of the sources stops after the page it is on."
            } else {
                "No map of the sources is running."
            }
            .to_owned())
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// `/sources`: the catalogue with its scores, or the map.
#[tauri::command]
pub(crate) async fn sources_run(args: String, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || run(&app, &args)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_source_s_line_says_what_was_new_what_was_known_and_what_could_not_be_recorded() {
        use super::said;
        use serde_json::json;
        assert_eq!(said("Gupy", 12, &Ok(json!({ "new": 9, "known": 3, "dropped": 0 }))), "Gupy · 12 postings: 9 new, 3 seen before");
        assert_eq!(
            said("Vagas.com", 10, &Ok(json!({ "new": 0, "known": 9, "dropped": 1 }))),
            "Vagas.com · 10 postings: 0 new, 9 seen before, 1 not recorded (no title or no https address)"
        );
        assert_eq!(
            said("RemoteOK", 0, &Err("busy: the store is busy".to_owned())),
            "RemoteOK · 0 postings, not recorded as seen (busy: the store is busy)"
        );
    }

    use super::*;

    fn page(postings: u32) -> Reading {
        Reading { host: "www.example.com.br".into(), https: true, postings, text: 4000, links: 80, ..Reading::default() }
    }

    #[test]
    fn a_page_is_settled_only_when_it_answered_drew_and_agrees_with_the_reading_before() {
        let drawn = page(19);
        assert!(settled(Some(&drawn), &drawn));
        // the first reading has nothing to agree with
        assert!(!settled(None, &drawn));
        // Catho busy on load: the page did not answer
        assert!(!settled(Some(&drawn), &Reading { failed: true, ..drawn.clone() }));
        // still drawing: the count moved, no links yet, or the text at the edge of drawn
        assert!(!settled(Some(&page(12)), &drawn));
        assert!(!settled(Some(&Reading { links: 0, ..drawn.clone() }), &Reading { links: 0, ..drawn.clone() }));
        let short = Reading { text: 499, ..drawn.clone() };
        assert!(!settled(Some(&short), &short));
        let edge = Reading { text: 500, ..drawn.clone() };
        assert!(settled(Some(&edge), &edge));
        // the tab is on another site than the reading before
        assert!(!settled(Some(&Reading { host: "www.linkedin.com".into(), ..drawn.clone() }), &drawn));
    }

    #[test]
    fn the_catalogue_parses_and_every_source_has_its_own_id_an_https_address_and_a_known_group() {
        let all = catalogue();
        assert!(all.len() >= 13, "{} sources", all.len());
        for (i, s) in all.iter().enumerate() {
            assert!(!s.id.is_empty() && s.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "{}", s.id);
            assert!(!all[..i].iter().any(|o| o.id == s.id), "{} twice", s.id);
            assert!(Url::parse(&s.url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some()), "{} is not an https address", s.url);
            assert!(["board", "tech", "bank", "exchange", "public"].contains(&s.group.as_str()), "{} group {}", s.id, s.group);
            assert!(!s.name.is_empty() && !s.evidence.is_empty(), "{} has no name or no evidence", s.id);
        }
    }

    #[test]
    fn the_score_follows_the_rule_at_each_edge_of_the_vacancy_links() {
        let at = |n| score(&page(n), Some("https://example.com.br/vagas")).0;
        // https 20, own site 10, drew 10, then the links
        assert_eq!(at(0), 40);
        assert_eq!(at(1), 50);
        assert_eq!(at(2), 50);
        assert_eq!(at(3), 60);
        assert_eq!(at(9), 60);
        assert_eq!(at(10), 70);
        assert_eq!(at(u32::MAX), 70);
    }

    #[test]
    fn a_page_that_did_not_answer_scores_nothing_and_what_stands_in_the_way_takes_points() {
        assert_eq!(score(&Reading { failed: true, ..page(50) }, None), (0, vec!["the page did not answer"]));
        assert_eq!(score(&Reading::default(), None).0, 0, "no host is no page");
        let full = Reading { structured: 2, search: 1, ats_links: 3, ..page(50) };
        assert_eq!(score(&full, Some("https://example.com.br/")).0, 100);
        assert_eq!(score(&Reading { captcha: 1, ..full.clone() }, Some("https://example.com.br/")).0, 75);
        assert_eq!(score(&Reading { captcha: 1, password: 1, ..full.clone() }, Some("https://example.com.br/")).0, 60);
        // a wall and nothing else never goes below zero
        assert_eq!(
            score(&Reading { host: "x.example".into(), captcha: 1, password: 1, ..Reading::default() }, Some("https://example.com.br/")).0,
            0
        );
    }

    #[test]
    fn a_page_on_another_site_loses_the_site_points_unless_it_is_a_hiring_platform() {
        let elsewhere = Reading { host: "www.other.com".into(), ..page(0) };
        assert_eq!(score(&elsewhere, Some("https://example.com.br/")).0, 30);
        assert!(score(&elsewhere, Some("https://example.com.br/")).1.contains(&"landed on another site"));
        let ats = Reading { host: "acme.gupy.io".into(), ats_host: true, ..page(0) };
        assert_eq!(score(&ats, Some("https://example.com.br/")).0, 50, "own-site points and the platform's");
        assert_eq!(score(&elsewhere, None).0, 40, "a page read by itself has no expected site");
    }

    #[test]
    fn a_source_rests_twelve_hours_after_a_map_and_the_pause_stays_between_six_and_fourteen_seconds() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-03T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
        assert!(due(None, now));
        assert!(due(Some(""), now) && due(Some("yesterday"), now), "an unreadable time is never read");
        assert!(!due(Some("2026-12-03T00:00:01Z"), now), "one second short of twelve hours");
        assert!(due(Some("2026-12-03T00:00:00Z"), now), "twelve hours");
        assert!(!due(Some("2026-12-03T12:00:00Z"), now));
        assert_eq!(
            [pause(0), pause(8000), pause(8001), pause(u32::MAX)].map(|d| d.as_millis()),
            [6000, 14000, 6000, 6000 + u128::from(u32::MAX % 8001)]
        );
        assert!((0..20_000).all(|n| (6000..=14000).contains(&pause(n).as_millis())));
    }

    #[test]
    fn the_sources_whose_platform_bars_automation_are_read_only_by_name() {
        let manual: Vec<String> = catalogue().into_iter().filter(|s| s.manual).map(|s| s.id).collect();
        assert_eq!(manual, ["linkedin-jobs", "indeed"]);
    }

    #[test]
    fn a_source_s_application_exists_and_is_a_site() {
        let with_app: Vec<Source> = catalogue().into_iter().filter(|s| s.app.is_some()).collect();
        assert_eq!(with_app.len(), 11);
        for s in with_app {
            let def = crate::apps::find(s.app.as_deref().unwrap_or_default());
            assert!(def.is_some_and(|d| d.start.is_some()), "{} names an application Casement does not have", s.id);
        }
    }

    #[test]
    fn an_order_to_look_for_work_gives_its_words_and_other_text_gives_none() {
        assert_eq!(find_words("Búscame trabajo para desarrollador Rust.").as_deref(), Some("desarrollador rust"));
        assert_eq!(find_words("buscame trabajo de engenheiro de software").as_deref(), Some("engenheiro de software"));
        assert_eq!(find_words("find me a job as rust developer").as_deref(), Some("rust developer"));
        assert_eq!(find_words("procura vagas rust").as_deref(), Some("rust"));
        for none in
            ["", "búscame trabajo", "búscame trabajo para", "búscame trabajo para   ", "búscame trabajos", "qué trabajo hay", "entra"]
        {
            assert_eq!(find_words(none), None, "{none}");
        }
        assert_eq!(find_words(&format!("busca trabajo {}", "a".repeat(80))).map(|w| w.len()), Some(80));
        assert_eq!(find_words(&format!("busca trabajo {}", "a".repeat(81))), None);
    }

    #[test]
    fn a_search_address_takes_the_words_encoded_or_as_a_slug() {
        assert_eq!(slug("  Engenheiro de Software Sênior "), "engenheiro-de-software-senior");
        assert_eq!(slug("Go / Rust"), "go-rust");
        assert_eq!(slug("¿?"), "");
        assert_eq!(
            search_url("https://portal.gupy.io/job-search/term={q}", "rust  remoto").map(String::from).as_deref(),
            Some("https://portal.gupy.io/job-search/term=rust%20remoto")
        );
        assert_eq!(
            search_url("https://x.example/?q={q}", "a&b=c #d ç").map(String::from).as_deref(),
            Some("https://x.example/?q=a%26b%3Dc%20%23d%20%C3%A7")
        );
        assert_eq!(
            search_url("https://www.vagas.com.br/vagas-de-{slug}", "Desenvolvedor Rust").map(String::from).as_deref(),
            Some("https://www.vagas.com.br/vagas-de-desenvolvedor-rust")
        );
        assert_eq!(search_url("https://www.vagas.com.br/vagas-de-{slug}", "¿?"), None);
        assert_eq!(search_url("https://x.example/?q={q}", "  "), None);
        assert_eq!(search_url("http://x.example/?q={q}", "rust"), None);
        for s in catalogue().into_iter().filter(|s| s.search.is_some()) {
            assert!(search_url(s.search.as_deref().unwrap_or_default(), "rust").is_some(), "{}", s.id);
        }
    }

    #[test]
    fn the_postings_script_carries_the_source_s_rule_as_a_string_and_reads_no_value_or_cookie() {
        let script = postings_script(r#"^x\.example/job/"); alert("1"#, None, Some("Bank \"B\""));
        assert!(script.contains(r#"new RegExp("^x\\.example/job/\"); alert(\"1")"#), "{script}");
        assert!(script.contains(r#"const employer = "Bank \"B\"";"#), "the employer goes in as a JSON string");
        // the links of a company's own board carry its name: without it the seen key starts with unknown-company
        assert!(script.contains("a.href, employer);"));
        let named: Vec<(String, String)> = catalogue().into_iter().filter_map(|s| s.employer.clone().map(|e| (s.id, e))).collect();
        assert_eq!(
            named,
            [
                ("santander-carreiras", "Santander"),
                ("nubank-greenhouse", "Nubank"),
                ("c6-greenhouse", "C6 Bank"),
                ("xp-greenhouse", "XP Inc"),
                ("b3-vagas", "B3")
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        for banned in ["document.cookie", "localStorage", "sessionStorage", ".value", "fetch(", "XMLHttpRequest", ".click(", "innerHTML"] {
            let rule = DataRule {
                selector: "script#x".into(),
                path: "a.b".into(),
                title: "name".into(),
                url: "jobUrl".into(),
                company: None,
                link: Some("/jobs/{id}".into()),
                employer: Some("X".into()),
            };
            assert!(
                !postings_script("^a", Some(&rule), Some("Y")).contains(banned) && !shape_script("script#x", "a.b").contains(banned),
                "{banned}"
            );
        }
        // the sources an order asks: a search with a posting rule, or a board kept whole as data; a manual one never
        let searched: Vec<String> = catalogue().into_iter().filter(|s| asked_at(s, "rust").is_some()).map(|s| s.id).collect();
        assert_eq!(
            searched,
            [
                "catho",
                "gupy",
                "infojobs",
                "vagas",
                "remoteok",
                "weworkremotely",
                "itau-gupy",
                "santander-carreiras",
                "c6-greenhouse",
                "sicredi-gupy",
                "pagbank-gupy",
                "xp-greenhouse",
                "b3-vagas"
            ]
        );
        // a search that reads more than the title: every word must be named
        assert!(catalogue().into_iter().filter(|s| s.every_word).map(|s| s.id).eq([
            "santander-carreiras",
            "c6-greenhouse",
            "xp-greenhouse",
            "b3-vagas"
        ]));
    }

    #[test]
    fn a_browser_page_is_read_by_itself_only_on_a_source_s_vacancy_host() {
        let at = |s: &str| source_at(&Url::parse(s).expect("an address")).map(|s| s.id);
        assert_eq!(at("https://vagas.b3.com.br/search/?q=dados").as_deref(), Some("b3-vagas"));
        assert_eq!(at("https://santander.wd3.myworkdayjobs.com/pt-BR/SantanderCareers").as_deref(), Some("santander-carreiras"));
        assert_eq!(at("https://vemproitau.gupy.io/").as_deref(), Some("itau-gupy"));
        assert_eq!(at("https://www.catho.com.br/vagas/rust/").as_deref(), Some("catho"));
        // the bank's own site, a manual source and any other host: not read
        assert_eq!(at("https://www.santander.com.br/institucional/trabalhe-conosco/carreiras"), None);
        assert_eq!(at("https://www.linkedin.com/jobs/search/"), None);
        assert_eq!(at("https://example.org/"), None);
    }

    #[test]
    fn a_board_without_a_search_is_asked_at_its_own_address_only_when_its_page_keeps_the_vacancies_as_data() {
        let itau = catalogue().into_iter().find(|s| s.id == "itau-gupy").expect("itau-gupy");
        assert_eq!(asked_at(&itau, "analista").map(|u| u.to_string()), Some("https://vemproitau.gupy.io/".to_owned()));
        let data = itau.data.clone().expect("data");
        assert_eq!((data.link.as_deref(), data.employer.as_deref()), (Some("/jobs/{id}"), Some("Itaú Unibanco")));
        // no data: not asked; no posting rule, or manual: not asked; an address that is not https: not asked
        assert_eq!(asked_at(&Source { data: None, ..itau.clone() }, "analista"), None);
        assert_eq!(asked_at(&Source { posting: None, ..itau.clone() }, "analista"), None);
        assert_eq!(asked_at(&Source { manual: true, ..itau.clone() }, "analista"), None);
        assert_eq!(asked_at(&Source { url: "http://vemproitau.gupy.io/".into(), ..itau.clone() }, "analista"), None);
        // a source with a search is asked there, with the words
        let catho = catalogue().into_iter().find(|s| s.id == "catho").expect("catho");
        assert_eq!(
            asked_at(&catho, "desenvolvedor").map(|u| u.to_string()),
            Some("https://www.catho.com.br/vagas/desenvolvedor/".to_owned())
        );
    }

    #[test]
    fn the_bands_change_at_40_and_70() {
        assert_eq!([band(0), band(39), band(40), band(69), band(70), band(100)], ["low", "low", "medium", "medium", "high", "high"]);
    }

    #[test]
    fn an_order_names_all_a_group_or_one_source() {
        let all = catalogue();
        assert_eq!(chosen(&all, "").len(), all.len());
        assert_eq!(chosen(&all, " ALL ").len(), all.len());
        assert_eq!(chosen(&all, "gupy").iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["gupy"]);
        assert!(chosen(&all, "board").len() >= 6 && chosen(&all, "board").iter().all(|s| s.group == "board"));
        assert!(chosen(&all, "no-such").is_empty());
    }

    #[test]
    fn the_words_of_an_order_are_put_in_the_language_of_each_source() {
        assert_eq!(words_for(Some("en"), "desarrollador rust"), "developer rust");
        assert_eq!(words_for(Some("en"), "Engenheiro de Dados Sênior"), "engineer data Sênior");
        assert_eq!(words_for(Some("pt"), "Desarrollador  Rust"), "desenvolvedor Rust");
        assert_eq!(words_for(Some("pt"), "ingeniero de datos"), "engenheiro de dados");
        assert_eq!(words_for(Some("es"), "data engineer"), "datos ingeniero");
        // a word the glossary does not hold, and a name with signs, stay as typed
        assert_eq!(words_for(Some("en"), "c++ golang kubernetes"), "c++ golang kubernetes");
        // no language, or one the glossary has no column for: the words as typed, their spaces joined
        assert_eq!(words_for(None, " desarrollador   rust "), "desarrollador rust");
        assert_eq!(words_for(Some("fr"), "desarrollador rust"), "desarrollador rust");
        assert_eq!(words_for(Some("en"), ""), "");
        // a connector alone leaves nothing to ask in English, and no address is made of it
        assert_eq!(words_for(Some("en"), "de"), "");
        assert!(search_url("https://example.org/?q={q}", &words_for(Some("en"), "de")).is_none());
    }

    #[test]
    fn a_rule_to_try_is_refused_only_when_its_brackets_do_not_close_or_it_ends_in_a_lone_backslash() {
        assert!(regex_syntax_ok(r"^www\.catho\.com\.br/vagas/[a-z0-9-]+/\d+/").is_ok());
        assert!(regex_syntax_ok(r"^x/(a|b)[)(]$").is_ok(), "brackets inside a class are letters");
        assert!(regex_syntax_ok(r"^x/\(").is_ok(), "an escaped parenthesis is a letter");
        assert!(regex_syntax_ok("(").is_err() && regex_syntax_ok(")").is_err() && regex_syntax_ok("[a-z").is_err());
        assert!(regex_syntax_ok("a\\").is_err(), "a lone backslash at the end");
        assert!(regex_syntax_ok("").is_ok(), "empty is refused by the command, not here");
    }

    #[test]
    fn a_title_names_the_words_by_a_whole_word_or_by_the_start_of_a_long_one() {
        assert!(names("Principal Blockchain, Payments & Exchange Architect Rust", "rust", false));
        assert!(names("Desenvolvedor(a) de Vendas Sênior", "desenvolvedor", false));
        assert!(names("Vaga para desenvolvedores", "Desenvolvedor Rust", false));
        assert!(names("Engenheiro de Dados SÊNIOR", "senior", false));
        assert!(names("Go developer", "go", false));
        assert!(!names("Sr. Customer Success Executive", "rust", false));
        assert!(!names("Trust and Safety Analyst", "rust", false), "a word inside another does not name it");
        assert!(!names("Google Ads specialist", "go", false), "a short word names only itself");
        assert!(!names("", "rust", false) && !names("Rust engineer", "", false) && !names("Rust engineer", " - ", false));
    }

    #[test]
    fn a_connector_names_nothing_and_a_board_read_whole_needs_every_word() {
        // find-01M8Z6YXK9YT8AA4CZP6H5YEWR: Sicredi's "Gerente de Negócios" was kept for "analista de dados" through "de"
        assert!(!names("0116 - Gerente de Negócios Agro - Agência Águas Claras - Viamão - RS", "analista de dados", false));
        assert!(!names("Agente de Negócios - Rede de Agências", "analista de dados", true));
        assert!(
            !names("Gerente de Negócios", "de", false) && !names("Gerente de Negócios", "de para", true),
            "only connectors name nothing"
        );
        // a search's rows: one word is enough; a board's rows: every word
        assert!(names("Analista de Compliance Jr.", "analista de dados", false));
        assert!(!names("Analista de Compliance Jr.", "analista de dados", true));
        assert!(names("Analista de Dados e Performance Comercial Sr.", "analista de dados", true));
        assert!(names("ANALISTA BANCO DE DADOS SR", "analista dados", true));
        assert!(names("Administrador de Dados Jr.", "dados", true));
    }

    #[test]
    fn a_search_of_several_words_that_found_nothing_is_asked_again_with_the_last_word_and_one_word_is_not() {
        assert_eq!(fewer("desenvolvedor rust").as_deref(), Some("rust"));
        assert_eq!(fewer("  engenheiro   de dados  ").as_deref(), Some("dados"));
        assert_eq!(fewer("rust"), None);
        assert_eq!(fewer("   "), None);
        assert_eq!(fewer(""), None);
        // the narrower words cannot be narrowed again: one more request per source at most
        assert_eq!(fewer(&fewer("developer rust").unwrap()), None);
    }

    #[test]
    fn every_glossary_word_is_folded_and_every_source_language_is_one_the_glossary_has() {
        for row in GLOSSARY {
            for word in row {
                assert_eq!(slug(word), word, "{word}");
            }
        }
        for s in catalogue() {
            assert!(s.lang.as_deref().is_none_or(|l| ["es", "pt", "en"].contains(&l)), "{}", s.id);
            assert!(s.search.is_none() || s.lang.is_some(), "{} has a search and no language", s.id);
        }
    }

    #[test]
    fn the_probe_returns_counts_and_never_a_text_a_value_or_a_cookie() {
        for banned in ["document.cookie", "localStorage", "sessionStorage", ".value", "fetch(", "XMLHttpRequest", ".click(", "innerHTML"] {
            assert!(!PROBE.contains(banned), "{banned}");
        }
        assert!(PROBE.contains("innerText.length"), "the text is only measured");
    }
}
