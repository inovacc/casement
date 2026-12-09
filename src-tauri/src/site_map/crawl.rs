//! Brought from the earlier browser (`crates/browser/src/sitemap.rs` at 037349f), unchanged but for the path of the
//! domain rules (`site_map/domain.rs`). The operator, 2026-11-27: a full map of the site in the application's folder, "como lo que fue propuesto en the earlier browser".
//!
//! The read-only map of a signed-in site.
//!
//! The crawl is breadth first, by navigation (GET) only: it never clicks a button, never submits a form and never opens a download. It keeps to the
//! site's registrable domain exactly (a lookalike is another site), skips every link whose text or address says it does something ([`skip_reason`]),
//! and records for each page only its shape: the path (query values reduced to their keys), the title, the headings, the menu and section labels, the
//! forms' names and field labels, the tables' captions and column headers. A value of the page (a cell, a field, the text) is never read into the map.
//!
//! The crawl runs over [`Visit`], a seam, so a test feeds it snapshots and needs no window.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::domain::{registrable_domain, site_of};

/// The pages a map holds when Lumi says nothing.
pub const DEFAULT_PAGES: usize = 60;
/// The most pages a map holds, whatever Lumi asks.
pub const MAX_PAGES: usize = 60;

/// The words that make a link something the crawl does not follow: the text or the address names an act (leaving, deleting, paying, issuing,
/// sending, downloading). A word matches at the start of a word of the text or of the path, so `Sair` and `/auth/logout` match and `Saída` does not.
pub(crate) const SKIP_WORDS: &[&str] =
    &["logout", "sair", "excluir", "delete", "remover", "cancelar", "pagar", "emitir", "enviar", "download"];

/// The file endings a link is never followed to.
const SKIP_ENDINGS: &[&str] = &[".pdf", ".xml", ".zip"];

/// Why the crawl does not follow a link: the first word of [`SKIP_WORDS`] the link's text or address starts a word with, or the ending of a file it
/// leads to. `None`: the link may be followed.
#[must_use]
pub fn skip_reason(text: &str, url: &Url) -> Option<String> {
    let path = url.path().to_ascii_lowercase();
    if let Some(end) = SKIP_ENDINGS.iter().find(|e| path.ends_with(*e)) {
        return Some(format!("file {end}"));
    }
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    let mut seen = words(text);
    seen.extend(words(&path));
    seen.extend(words(url.fragment().unwrap_or_default()));
    for word in SKIP_WORDS {
        if seen.iter().any(|w| w.starts_with(word)) {
            return Some((*word).to_owned());
        }
    }
    None
}

/// Whether `url` is on the site `domain`: https, and the registrable domain is exactly the site's. `example.com.evil.net`, `notexample.com` and
/// `example.co` are other sites.
#[must_use]
pub fn same_site(url: &Url, domain: &str) -> bool {
    url.scheme() == "https" && site_of(url.as_str()).as_deref() == Some(domain)
}

/// The address as the map keeps it: the path, then the query's keys (sorted, no values), then a hash route (`#/route`, query reduced the same way).
/// A plain fragment is dropped. The map never holds a value of the query.
#[must_use]
/// Whether a path segment is the id of one record (a number, or eight or more characters of hexadecimal digits and hyphens with a digit among
/// them): the route of a record is kept as its shape, never with the id of one of the account's records.
pub(crate) fn is_id(segment: &str) -> bool {
    if segment.is_empty() {
        return false;
    }
    if segment.bytes().all(|b| b.is_ascii_digit()) {
        // a year is a place of its own (an archive of 2024 is not the archive of 2025), not the id of a record
        return !(segment.len() == 4 && matches!(segment.parse::<u16>(), Ok(1900..=2100)));
    }
    segment.len() >= 8 && segment.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') && segment.bytes().any(|b| b.is_ascii_digit())
}

/// A path with each record id replaced by `{id}`.
pub(crate) fn shape(path: &str) -> String {
    path.split('/').map(|s| if is_id(s) { "{id}" } else { s }).collect::<Vec<_>>().join("/")
}

pub fn redact(url: &Url) -> String {
    let keys = |query: &str| -> String {
        let set: BTreeSet<&str> = query.split('&').filter_map(|p| p.split('=').next()).filter(|k| !k.is_empty()).collect();
        if set.is_empty() {
            String::new()
        } else {
            format!("?{}", set.into_iter().collect::<Vec<_>>().join("&"))
        }
    };
    let mut out = shape(url.path());
    out.push_str(&keys(url.query().unwrap_or_default()));
    if let Some(route) = url.fragment().filter(|f| f.starts_with('/') || f.starts_with("!/")) {
        let (path, query) = route.split_once('?').unwrap_or((route, ""));
        out.push('#');
        out.push_str(&shape(path));
        out.push_str(&keys(query));
    }
    out
}

/// One heading of a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
}

/// A form of a page: its name and the labels of its fields. No value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormEntry {
    pub name: String,
    pub fields: Vec<String>,
}

/// A table or grid of a page: its caption, the headers of its columns and how many data rows it has. No cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableEntry {
    pub caption: String,
    pub columns: Vec<String>,
    /// The number of data rows; absent in a map stored before the reader counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
}

/// One page of the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageEntry {
    /// The host the page was read on (a site has several under one registrable domain); empty in a map stored before the map kept it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    pub path: String,
    pub title: String,
    pub headings: Vec<Heading>,
    pub sections: Vec<String>,
    pub forms: Vec<FormEntry>,
    pub tables: Vec<TableEntry>,
    /// The names of the links that lead to this page, as the pages of the site write them ([`MAX_NAMES`] at most): the words a person asks for the
    /// page by. Empty in a map stored before the map kept them, and for the page a map starts on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reached_by: Vec<String>,
    /// How the page stood when it was read, when not as it should: `box_left` (a box stayed over it), `still_loading`, `not_still` (it never
    /// stopped changing), `not_looked`. Empty for a page read clear and still, and in a map stored before the map kept it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub read: String,
}

/// The most link names a page keeps.
pub const MAX_NAMES: usize = 6;

/// A link the crawl did not follow, with why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
    /// The link's own name on the page (an interface label); empty in a map stored before the map kept it, and for a page that did not load.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The path of the page the link was found on; empty as above.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// The host the link leads to; empty as above.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
}

/// The map of a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteMap {
    /// The registrable domain.
    pub site: String,
    /// When the map was made, in Unix seconds (UTC).
    pub mapped_at: u64,
    /// The labels of the menu the site shows on most of its pages, kept once; a page's `sections` hold only what is its own. Empty in a map
    /// stored before the map kept it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub menu: Vec<String>,
    pub pages: Vec<PageEntry>,
    pub skipped: Vec<Skipped>,
    /// Same-site links the crawl did not reach because the page limit came first.
    pub not_visited: usize,
    /// Links to other sites, counted and never followed.
    pub off_site: usize,
    /// Why the crawl ended early: `stopped` (the person pressed Parar), `session_lost` (the page fell back to the sign-in), `limit` (the page limit). `None`: it ran out of pages to visit.
    pub stopped: Option<String>,
}

const MAX_TEXT: usize = 120;

fn clip(value: &Value) -> String {
    let s: String = value.as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    s.chars().take(MAX_TEXT).collect()
}

fn texts(value: Option<&Value>, key: &str, max: usize) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|v| clip(v.get(key).unwrap_or(&Value::Null))).filter(|s| !s.is_empty()).take(max).collect())
        .unwrap_or_default()
}

/// The regions of a page whose links are its menus.
const MENU_REGIONS: &[&str] = &["nav", "menu", "aside", "header"];

/// What the map keeps of one page snapshot (`page_read.js`): the shape and never a value. The text of the page is not read.
#[must_use]
pub fn page_entry(snapshot: &Value, url: &Url) -> PageEntry {
    let headings = snapshot
        .get("headings")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|h| {
                    let text = clip(h.get("text")?);
                    let level = u8::try_from(h.get("level")?.as_u64()?).ok()?;
                    (!text.is_empty() && (1..=6).contains(&level)).then_some(Heading { level, text })
                })
                .take(40)
                .collect()
        })
        .unwrap_or_default();
    // the menu and section labels: the landmarks' own labels, then the texts of the links in a menu, a sidebar or a header
    let mut sections: Vec<String> = texts(snapshot.get("landmarks"), "label", 20);
    if let Some(links) = snapshot.get("links").and_then(Value::as_array) {
        for l in links {
            if l.get("in").and_then(Value::as_str).is_some_and(|r| MENU_REGIONS.contains(&r)) {
                let t = clip(l.get("text").unwrap_or(&Value::Null));
                if !t.is_empty() {
                    sections.push(t);
                }
            }
        }
    }
    let mut seen = HashSet::new();
    sections.retain(|s| seen.insert(s.clone()));
    sections.truncate(40);
    let forms = snapshot
        .get("forms")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(10)
                .map(|f| FormEntry {
                    name: clip(f.get("name").unwrap_or(&Value::Null)),
                    fields: f
                        .get("fields")
                        .and_then(Value::as_array)
                        .map(|fs| {
                            fs.iter()
                                .filter(|x| x.get("type").and_then(Value::as_str).is_some_and(|t| t != "submit" && t != "button"))
                                .map(|x| {
                                    let label = clip(x.get("label").unwrap_or(&Value::Null));
                                    if label.is_empty() {
                                        clip(x.get("name").unwrap_or(&Value::Null))
                                    } else {
                                        label
                                    }
                                })
                                .filter(|s| !s.is_empty())
                                .take(20)
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let tables = snapshot
        .get("tables")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(10)
                .map(|t| TableEntry {
                    caption: clip(t.get("caption").unwrap_or(&Value::Null)),
                    columns: t
                        .get("columns")
                        .and_then(Value::as_array)
                        .map(|c| c.iter().map(clip).filter(|s| !s.is_empty()).take(20).collect())
                        .unwrap_or_default(),
                    rows: t.get("rows").and_then(Value::as_u64),
                })
                .collect()
        })
        .unwrap_or_default();
    PageEntry {
        host: url.host_str().unwrap_or_default().to_ascii_lowercase(),
        path: redact(url),
        title: clip(snapshot.get("title").unwrap_or(&Value::Null)),
        headings,
        sections,
        forms,
        tables,
        reached_by: Vec::new(),
        read: read_state(snapshot),
    }
}

/// The fixed words a page's read state may be; anything else a snapshot holds there is dropped.
fn read_state(snapshot: &Value) -> String {
    const STATES: &[&str] = &["box_left", "still_loading", "not_still", "not_looked"];
    snapshot.get("read").and_then(Value::as_str).filter(|s| STATES.contains(s)).unwrap_or_default().to_owned()
}

/// The window's side of the crawl: a seam, so a test needs no window.
pub trait Visit {
    /// Loads `url` in the tab being mapped and waits for the load.
    ///
    /// # Errors
    /// A line of the host's own words.
    fn goto(&mut self, url: &Url) -> Result<(), String>;

    /// The page reader's snapshot of the tab's page now.
    ///
    /// # Errors
    /// A line of the host's own words.
    fn snapshot(&mut self) -> Result<Value, String>;

    /// Waits what the rate limit asks (at least 1.5 s between two visits) before the next load.
    fn pace(&mut self);

    /// Whether the person pressed Parar.
    fn stop_requested(&self) -> bool;

    /// The crawl is about to visit page `n` of at most `of`: the host shows it ("Página n de N").
    fn progress(&mut self, n: usize, of: usize);
}

/// What the crawl needs to know of the site.
pub struct Plan<'a> {
    /// The registrable domain; every link is checked against it.
    pub domain: &'a str,
    /// The sign-in host, when known: a page on it means the session was lost.
    pub login_host: Option<&'a str>,
    /// Casement: the one host the map stays on, for an application whose session lives on that host (a bank). A link to another
    /// host of the same site is listed (`other host`) and never loaded. On 2026-12-02 the map of Itaú's signed-in bank
    /// (`internetpf4.itau.com.br`) followed the footer to `www.itau.com.br`, spent its 60 pages there and came back to a page
    /// that was no longer the bank (`docs/BUGS.md`, B-sitemap-leaves-signed-in-app).
    pub only_host: Option<&'a str>,
    /// The page limit, already bounded.
    pub max_pages: usize,
    /// When the map is made, in Unix seconds.
    pub now: u64,
}

/// The page limit Lumi asked for, bounded: [`DEFAULT_PAGES`] when none, at least 1, at most [`MAX_PAGES`].
#[must_use]
pub fn bounded(asked: Option<u64>) -> usize {
    asked.map_or(DEFAULT_PAGES, |n| usize::try_from(n).unwrap_or(MAX_PAGES).clamp(1, MAX_PAGES))
}

fn key_of(url: &Url) -> String {
    format!("{}{}", url.host_str().unwrap_or_default().to_ascii_lowercase(), redact(url))
}

/// Whether a page snapshot is the site's sign-in page: the address is on the sign-in host, or (host unknown) the page has a password field.
fn is_sign_in(url: &Url, snapshot: &Value, login_host: Option<&str>) -> bool {
    match login_host {
        Some(h) => url.host_str().is_some_and(|u| u.eq_ignore_ascii_case(h)),
        None => snapshot.get("forms").and_then(Value::as_array).is_some_and(|fs| {
            fs.iter().any(|f| {
                f.get("fields")
                    .and_then(Value::as_array)
                    .is_some_and(|x| x.iter().any(|i| i.get("type").and_then(Value::as_str) == Some("password")))
            })
        }),
    }
}

struct Crawl<'a> {
    plan: &'a Plan<'a>,
    map: SiteMap,
    seen: HashSet<String>,
    queue: VecDeque<Url>,
    skipped: HashSet<(String, String)>,
    /// The names of the links that lead to each place, by its key.
    names: HashMap<String, Vec<String>>,
    /// The key of each page of the map, in the map's order.
    keys: Vec<String>,
}

impl Crawl<'_> {
    /// The links of a snapshot, the menus first: every one on the site not yet seen joins the queue; every one that does something is recorded as
    /// skipped; a link to another site is counted.
    fn discover(&mut self, snapshot: &Value, from: &Url) {
        let Some(links) = snapshot.get("links").and_then(Value::as_array) else { return };
        let region = |l: &Value| l.get("in").and_then(Value::as_str).is_some_and(|r| MENU_REGIONS.contains(&r));
        let (menus, rest): (Vec<&Value>, Vec<&Value>) = links.iter().partition(|l| region(l));
        for l in menus.into_iter().chain(rest) {
            let Some(href) = l.get("href").and_then(Value::as_str) else { continue };
            let Ok(url) = from.join(href) else { continue };
            if url.scheme() != "https" {
                continue;
            }
            if !same_site(&url, self.plan.domain) {
                self.map.off_site += 1;
                continue;
            }
            // The site's sign-in host is its identity provider (the account page, the sessions, the sign-out), on the site's own registrable
            // domain: never a page of the site to map. A load of it would also read as the session fallen back to the sign-in (BUG-099).
            if self.plan.login_host.is_some_and(|h| url.host_str().is_some_and(|u| u.eq_ignore_ascii_case(h))) {
                let reason = "sign-in host".to_owned();
                if self.skipped.insert((key_of(&url), reason.clone())) {
                    self.map.skipped.push(Skipped {
                        path: redact(&url),
                        reason,
                        text: clip(l.get("text").unwrap_or(&Value::Null)),
                        from: redact(from),
                        host: url.host_str().unwrap_or_default().to_ascii_lowercase(),
                    });
                }
                continue;
            }
            let text = clip(l.get("text").unwrap_or(&Value::Null));
            if self.plan.only_host.is_some_and(|h| !url.host_str().is_some_and(|u| u.eq_ignore_ascii_case(h))) {
                let reason = "other host".to_owned();
                if self.skipped.insert((key_of(&url), reason.clone())) {
                    self.map.skipped.push(Skipped {
                        path: redact(&url),
                        reason,
                        text,
                        from: redact(from),
                        host: url.host_str().unwrap_or_default().to_ascii_lowercase(),
                    });
                }
                continue;
            }
            // Casement: a link with a query, in the address or in its # route, is listed and never followed (the earlier browser's M-6; on
            // 2026-11-27 Agilize's `#/cobranca?metodo=...` showed a payment method selected after the map loaded it).
            let route_query = url.fragment().is_some_and(|f| f.contains('?'));
            let skip = if url.query().is_some() || route_query { Some("query".to_owned()) } else { skip_reason(&text, &url) };
            if let Some(reason) = skip {
                if self.skipped.insert((key_of(&url), reason.clone())) {
                    self.map.skipped.push(Skipped {
                        path: redact(&url),
                        reason,
                        text: text.clone(),
                        from: redact(from),
                        host: url.host_str().unwrap_or_default().to_ascii_lowercase(),
                    });
                }
                continue;
            }
            let key = key_of(&url);
            if !text.is_empty() {
                let names = self.names.entry(key.clone()).or_default();
                if names.len() < MAX_NAMES && !names.iter().any(|n| n.eq_ignore_ascii_case(&text)) {
                    names.push(text);
                }
            }
            if self.seen.insert(key) {
                self.queue.push_back(url);
            }
        }
    }
}

/// Maps the site from the page the tab shows now: that page, then the links of the pages, breadth first, up to `plan.max_pages` pages, one load at a
/// time at the pace the seam keeps. It ends early when the person stops it or the session falls back to the sign-in page; a link that leads to
/// the sign-in page while the start page still opens is skipped (`sign_in`) and the crawl goes on.
pub fn crawl(visit: &mut dyn Visit, start: &Url, plan: &Plan<'_>) -> SiteMap {
    let map = SiteMap {
        site: plan.domain.to_owned(),
        mapped_at: plan.now,
        menu: Vec::new(),
        pages: Vec::new(),
        skipped: Vec::new(),
        not_visited: 0,
        off_site: 0,
        stopped: None,
    };
    let mut c =
        Crawl { plan, map, seen: HashSet::new(), queue: VecDeque::new(), skipped: HashSet::new(), names: HashMap::new(), keys: Vec::new() };
    c.seen.insert(key_of(start));
    // the page the tab shows is the first page
    let mut next: Option<Url> = Some(start.clone());
    let mut first = true;
    while let Some(url) = next.take().or_else(|| c.queue.pop_front()) {
        if c.map.pages.len() >= plan.max_pages {
            c.map.stopped = Some("limit".to_owned());
            c.queue.push_front(url);
            break;
        }
        if visit.stop_requested() {
            c.map.stopped = Some("stopped".to_owned());
            c.queue.push_front(url);
            break;
        }
        // "page n of N": N is what is known to be there (the pages made, this one and what waits), never more than the limit; before the first page
        // is read nothing is known, so the limit stands
        let known = if first { plan.max_pages } else { (c.map.pages.len() + 1 + c.queue.len()).min(plan.max_pages) };
        visit.progress(c.map.pages.len() + 1, known);
        if !first {
            visit.pace();
            if visit.goto(&url).is_err() {
                c.map.skipped.push(Skipped {
                    path: redact(&url),
                    reason: "unreachable".to_owned(),
                    text: String::new(),
                    from: String::new(),
                    host: String::new(),
                });
                continue;
            }
        }
        first = false;
        let Ok(snapshot) = visit.snapshot() else {
            c.map.skipped.push(Skipped {
                path: redact(&url),
                reason: "unreadable".to_owned(),
                text: String::new(),
                from: String::new(),
                host: String::new(),
            });
            continue;
        };
        // where the page really is now (a redirect moves it)
        let here = snapshot.get("url").and_then(Value::as_str).and_then(|u| Url::parse(u).ok()).unwrap_or_else(|| url.clone());
        if is_sign_in(&here, &snapshot, plan.login_host) {
            // A link can lead to the sign-in page with no session lost: an account page of a site nobody signed in to. The page the map started
            // on says which: it is loaded again, and only when it too shows the sign-in (or the first page itself did) the session is lost. A
            // start page that cannot be loaded or read again counts as lost: in doubt the crawl ends, it never reads on blind.
            let lost = c.map.pages.is_empty()
                || visit.goto(start).is_err()
                || visit.snapshot().map_or(true, |again| {
                    let now = again.get("url").and_then(Value::as_str).and_then(|u| Url::parse(u).ok()).unwrap_or_else(|| start.clone());
                    is_sign_in(&now, &again, plan.login_host)
                });
            if lost {
                c.map.stopped = Some("session_lost".to_owned());
                break;
            }
            c.map.skipped.push(Skipped {
                path: redact(&url),
                reason: "sign_in".to_owned(),
                text: String::new(),
                from: String::new(),
                host: String::new(),
            });
            continue;
        }
        if !same_site(&here, plan.domain) {
            c.map.skipped.push(Skipped {
                path: redact(&url),
                reason: "left the site".to_owned(),
                text: String::new(),
                from: String::new(),
                host: String::new(),
            });
            continue;
        }
        if here != url && !c.seen.insert(key_of(&here)) && c.map.pages.iter().any(|p| p.path == redact(&here)) {
            // a redirect to a page the map already holds
            continue;
        }
        c.map.pages.push(page_entry(&snapshot, &here));
        c.keys.push(key_of(&here));
        c.discover(&snapshot, &here);
    }
    // each page keeps the names of the links that lead to it: known only when every page has been read
    for (page, key) in c.map.pages.iter_mut().zip(&c.keys) {
        if let Some(names) = c.names.remove(key) {
            page.reached_by = names;
        }
    }
    c.map.not_visited = c.queue.len();
    share_menu(&mut c.map);
    c.map
}

/// Moves the labels that stand in the `sections` of most pages (more than half, in a map of four pages or more) to the map's one `menu`: the
/// site's menu is kept once and a page keeps what is its own, so a search is not answered by the same menu on every page.
fn share_menu(map: &mut SiteMap) {
    if map.pages.len() < 4 {
        return;
    }
    let mut count: HashMap<&str, usize> = HashMap::new();
    for p in &map.pages {
        for s in &p.sections {
            *count.entry(s.as_str()).or_insert(0) += 1;
        }
    }
    let half = map.pages.len() / 2;
    let shared: HashSet<String> = count.into_iter().filter(|(_, n)| *n > half).map(|(s, _)| s.to_owned()).collect();
    if shared.is_empty() {
        return;
    }
    let mut menu: Vec<String> = Vec::new();
    for p in &map.pages {
        for s in &p.sections {
            if shared.contains(s) && !menu.contains(s) {
                menu.push(s.clone());
            }
        }
    }
    for p in &mut map.pages {
        p.sections.retain(|s| !shared.contains(s));
    }
    map.menu = menu;
}

/// The parameters a sign-in leaves in the address it comes back to: each is good for one use, so the same address opened again is refused.
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
const SIGN_IN_KEYS: &[&str] = &["code", "state", "session_state", "iss", "id_token", "access_token", "token"];

/// `url` without what a sign-in left in it: those parameters are taken out of the query, and a fragment that is such a list (it holds `code=` or
/// `id_token=` and `state=`) is dropped. The address a tab goes back to when a map ends: the one it started on, opened again as it was, answered
/// "page not found" on a portal whose session had just been opened (BUG-108).
#[must_use]
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub fn without_sign_in(url: &Url) -> Url {
    let mut out = url.clone();
    let kept: Vec<(String, String)> =
        url.query_pairs().filter(|(k, _)| !SIGN_IN_KEYS.contains(&k.as_ref())).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    if kept.len() != url.query_pairs().count() {
        if kept.is_empty() {
            out.set_query(None);
        } else {
            out.query_pairs_mut().clear().extend_pairs(kept);
        }
    }
    if let Some(f) = url.fragment() {
        let has = |k: &str| f.split('&').any(|p| p.trim_start_matches('?').starts_with(&format!("{k}=")));
        if has("state") && (has("code") || has("id_token") || has("access_token")) {
            out.set_fragment(None);
        }
    }
    out
}

/// Whether a crawl read nothing of a site: one page with no heading, form or table, and not one link found on it. The tab was read before its
/// page drew (a sign-in still on its way back): such a map is not kept, and never replaces one that is.
#[must_use]
pub fn nothing_read(map: &SiteMap) -> bool {
    map.pages.len() <= 1
        && map.pages.iter().all(|p| p.headings.is_empty() && p.forms.is_empty() && p.tables.is_empty())
        && map.skipped.is_empty()
        && map.not_visited == 0
        && map.off_site == 0
}

/// The names a control that only closes a box goes by, compared whole, folded: the page runtime looks for one of them in what covers a page.
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub const CLOSE_WORDS: &[&str] = &[
    "fechar",
    "close",
    "cerrar",
    "x",
    "{d7}",
    "agora n{e3}o",
    "depois",
    "mais tarde",
    "dispensar",
    "entendi",
    "ok",
    "pular",
    "not now",
    "skip",
    "got it",
    "ahora no",
];

/// Words of a control that agrees to something for the person (terms, consent, cookies): a box whose one control says so is never closed by it.
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub const AGREE_WORDS: &[&str] =
    &["aceit", "acept", "accept", "agree", "concord", "consent", "autoriz", "authoriz", "permit", "allow", "assin", "sign", "confirm"];

/// What the crawl does about what covers a page.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub enum Cover {
    /// Nothing covers the page.
    None,
    /// The page says it is loading: wait and look again.
    Busy,
    /// A box with a control that closes it, or its one control: press the control of this name.
    Close(String),
    /// A box nothing may close: several controls and none that only closes, or a name the host never presses. The page is read as it is.
    Stuck,
}

/// Reads the runtime's `overlay` answer. A control whose name holds a deny word or a destructive word is never pressed
/// (in the earlier browser); Casement never presses one.
#[must_use]
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub fn cover(look: &Value) -> Cover {
    match look.get("kind").and_then(Value::as_str) {
        Some("busy") => Cover::Busy,
        Some("dialog") => match look.get("label").and_then(Value::as_str).map(str::trim).filter(|l| !l.is_empty()) {
            // Casement presses no control at all while it maps (deviation from the earlier browser, which closes a box by its one safe control;
            // its deny lists live in modules Casement does not have). A box leaves the page read as it is.
            Some(_) => Cover::Stuck,
            _ => Cover::Stuck,
        },
        Some("notice") => Cover::Stuck,
        _ => Cover::None,
    }
}

/// Whether a page snapshot shows nothing of a page yet: no heading, no form, no table. A single-page app answers so while it draws.
#[must_use]
pub fn blank(snapshot: &Value) -> bool {
    let none = |k: &str| snapshot.get(k).and_then(Value::as_array).is_none_or(Vec::is_empty);
    none("headings") && none("forms") && none("tables")
}

/// The sections of a map for the summary Lumi gets: pages grouped by the first segment of their path after the site's landing path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub struct Section {
    pub section: String,
    pub pages: usize,
    /// The titles of the first pages of the section (text the site wrote).
    pub titles: Vec<String>,
}

/// The first path segment of `path` after `landing` (a hash route counts as a path): the section a page belongs to.
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
fn section_of(path: &str, landing: Option<&str>) -> String {
    let route = path
        .split_once("#/")
        .map_or_else(|| path.split('?').next().unwrap_or(path).to_owned(), |(_, r)| format!("/{}", r.split('?').next().unwrap_or(r)));
    let rest = landing.and_then(|l| route.strip_prefix(l.trim_end_matches('/'))).unwrap_or(&route);
    let first = rest.trim_start_matches('/').split('/').next().unwrap_or_default();
    if first.is_empty() {
        "(início)".to_owned()
    } else {
        first.to_owned()
    }
}

/// The sections of `map`, in the order the crawl met them, at most 30, each with at most 6 titles.
#[must_use]
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub fn sections(map: &SiteMap, landing: Option<&str>) -> Vec<Section> {
    let mut order: Vec<String> = Vec::new();
    let mut by: BTreeMap<String, Section> = BTreeMap::new();
    for p in &map.pages {
        let name = section_of(&p.path, landing);
        if !by.contains_key(&name) {
            order.push(name.clone());
            by.insert(name.clone(), Section { section: name.clone(), pages: 0, titles: Vec::new() });
        }
        if let Some(s) = by.get_mut(&name) {
            s.pages += 1;
            if s.titles.len() < 6 && !p.title.is_empty() {
                s.titles.push(p.title.clone());
            }
        }
    }
    order.into_iter().filter_map(|n| by.remove(&n)).take(30).collect()
}

/// The file of a site's map under `dir`: `<registrable domain>.json`. `None` when `domain` is not a registrable domain (nothing else may name a file).
#[must_use]
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub fn file_of(dir: &Path, domain: &str) -> Option<PathBuf> {
    (registrable_domain(domain).as_deref() == Some(domain)).then(|| dir.join(format!("{domain}.json")))
}

/// Writes the map whole to a temporary file and renames it over the old one.
///
/// # Errors
/// The file system's error, or that `map.site` names no file.
#[allow(dead_code, reason = "tested but not called by the application: BUGS.md B-sitemap-unwired")]
pub fn save(dir: &Path, map: &SiteMap) -> std::io::Result<PathBuf> {
    let file = file_of(dir, &map.site)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "the site is not a registrable domain"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(map).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, &file)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn url(s: &str) -> Url {
        Url::parse(s).expect("url")
    }

    #[test]
    fn the_route_of_a_record_is_kept_as_its_shape_never_with_the_records_id() {
        assert_eq!(
            redact(&url("https://app.example.com/cliente/#/notificacao/26914ab3-77aa-4c1e-9b1d-0a1b2c3d4e5f")),
            "/cliente/#/notificacao/{id}"
        );
        assert_eq!(redact(&url("https://app.example.com/notas/48213/itens?pagina=2")), "/notas/{id}/itens?pagina");
        assert_eq!(redact(&url("https://app.example.com/cliente/#/fatura/741f5257?x=1")), "/cliente/#/fatura/{id}?x");
        // a word that happens to be hexadecimal letters, a short one, and a name with a hyphen are not ids
        assert_eq!(redact(&url("https://app.example.com/cafe/decada/dados-empresa/a1")), "/cafe/decada/dados-empresa/a1");
        // two records of one route are one place: the second is never queued
        assert_eq!(key_of(&url("https://app.example.com/c/#/n/11111111")), key_of(&url("https://app.example.com/c/#/n/22222222")));
        // two years are two places
        assert_eq!(redact(&url("https://app.example.com/arquivo/2024/notas")), "/arquivo/2024/notas");
        assert_ne!(key_of(&url("https://app.example.com/arquivo/2024")), key_of(&url("https://app.example.com/arquivo/2025")));
    }

    #[test]
    fn the_menu_most_pages_repeat_is_kept_once_and_a_page_keeps_what_is_its_own() {
        let page = |path: &str, sections: &[&str]| PageEntry {
            host: "app.example.com".to_owned(),
            path: path.to_owned(),
            title: String::new(),
            headings: Vec::new(),
            sections: sections.iter().map(|s| (*s).to_owned()).collect(),
            forms: Vec::new(),
            tables: Vec::new(),
            reached_by: Vec::new(),
            read: String::new(),
        };
        let mut map = SiteMap {
            site: "example.com".to_owned(),
            mapped_at: 1,
            menu: Vec::new(),
            pages: vec![
                page("/a", &["Início", "Notas", "Filtros"]),
                page("/b", &["Início", "Notas"]),
                page("/c", &["Início", "Notas", "Anexos"]),
                page("/d", &["Início"]),
            ],
            skipped: Vec::new(),
            not_visited: 0,
            off_site: 0,
            stopped: None,
        };
        share_menu(&mut map);
        assert_eq!(map.menu, ["Início", "Notas"]);
        assert_eq!(
            map.pages.iter().map(|p| p.sections.clone()).collect::<Vec<_>>(),
            [vec!["Filtros".to_owned()], vec![], vec!["Anexos".to_owned()], vec![]]
        );
        // a map of three pages is too small to say what is shared
        let mut small =
            SiteMap { pages: vec![page("/a", &["Início"]), page("/b", &["Início"]), page("/c", &["Início"])], ..map.clone() };
        small.menu.clear();
        share_menu(&mut small);
        assert!(small.menu.is_empty());
        assert_eq!(small.pages[0].sections, ["Início"]);
    }

    #[test]
    fn the_address_a_map_goes_back_to_has_nothing_a_sign_in_left_in_it() {
        let back = |s: &str| without_sign_in(&url(s)).to_string();
        assert_eq!(back("https://app.example.com/cliente/?state=a&session_state=b&iss=c&code=d"), "https://app.example.com/cliente/");
        assert_eq!(
            back("https://app.example.com/cliente/?pagina=2&code=d&state=a#/notas"),
            "https://app.example.com/cliente/?pagina=2#/notas"
        );
        assert_eq!(back("https://app.example.com/cliente/#state=a&session_state=b&code=d"), "https://app.example.com/cliente/");
        // an address with none of it is left as it is
        assert_eq!(back("https://app.example.com/notas?id=7#/lista"), "https://app.example.com/notas?id=7#/lista");
        assert_eq!(back("https://app.example.com/cliente/#/estado"), "https://app.example.com/cliente/#/estado");
    }

    #[test]
    fn a_crawl_that_read_one_page_with_nothing_on_it_read_nothing() {
        let page = |headings: Vec<Heading>| PageEntry {
            host: "app.example.com".to_owned(),
            path: "/c/".to_owned(),
            title: "App".to_owned(),
            headings,
            sections: Vec::new(),
            forms: Vec::new(),
            tables: Vec::new(),
            reached_by: Vec::new(),
            read: String::new(),
        };
        let map = |pages: Vec<PageEntry>, off_site: usize| SiteMap {
            site: "example.com".to_owned(),
            mapped_at: 1,
            menu: Vec::new(),
            pages,
            skipped: Vec::new(),
            not_visited: 0,
            off_site,
            stopped: None,
        };
        assert!(nothing_read(&map(vec![page(Vec::new())], 0)));
        assert!(nothing_read(&map(Vec::new(), 0)));
        // a heading, a link to another site, or a second page: something was read
        assert!(!nothing_read(&map(vec![page(vec![Heading { level: 1, text: "Painel".to_owned() }])], 0)));
        assert!(!nothing_read(&map(vec![page(Vec::new())], 3)));
        assert!(!nothing_read(&map(vec![page(Vec::new()), page(Vec::new())], 0)));
    }

    #[test]
    fn what_covers_a_page_is_waited_for_closed_by_its_own_control_or_left_and_a_denied_name_is_never_pressed() {
        assert_eq!(cover(&json!({"kind": "none"})), Cover::None);
        assert_eq!(cover(&json!({})), Cover::None);
        assert_eq!(cover(&json!({"kind": "busy"})), Cover::Busy);
        // Casement presses nothing while it maps: even a box's one closing control leaves the page read as it is.
        assert_eq!(cover(&json!({"kind": "dialog", "controls": 1, "label": "Acessar o Financeiro"})), Cover::Stuck);
        assert_eq!(cover(&json!({"kind": "dialog", "controls": 2, "label": "Fechar"})), Cover::Stuck);
        // several controls and none that only closes
        assert_eq!(cover(&json!({"kind": "dialog", "controls": 3, "label": ""})), Cover::Stuck);
        // the one control pays, deletes or sends: never pressed
        for label in [
            "Pagar agora",
            "Excluir conta",
            "Enviar",
            "Emitir nota",
            "Aceitar",
            "Aceito os termos",
            "Concordo",
            "Accept all",
            "Autorizar",
            "Confirmar",
        ] {
            assert_eq!(cover(&json!({"kind": "dialog", "controls": 1, "label": label})), Cover::Stuck, "{label}");
        }
        assert_eq!(cover(&json!({"kind": "notice", "controls": 0})), Cover::Stuck);
    }

    #[test]
    fn a_snapshot_with_no_heading_no_form_and_no_table_is_a_page_that_shows_nothing_yet() {
        assert!(blank(&json!({"title": "App", "links": [{"text": "Notas", "href": "/n", "in": "nav"}]})));
        assert!(blank(&json!({"headings": [], "forms": [], "tables": []})));
        assert!(!blank(&json!({"headings": [{"level": 1, "text": "Notas"}]})));
        assert!(!blank(&json!({"tables": [{"caption": "", "columns": ["Número"], "rows": 0}]})));
    }

    /// A value built at run time, never a credential-shaped literal.
    fn made_up(tag: &str) -> String {
        [tag, &std::process::id().to_string(), "q4"].join("-")
    }

    #[test]
    fn a_link_that_does_something_is_skipped_with_its_reason() {
        for (text, address, why) in [
            ("Sair", "https://example.com/cliente/", "sair"),
            ("Menu", "https://example.com/auth/logout", "logout"),
            ("Excluir conta", "https://example.com/a", "excluir"),
            ("Delete", "https://example.com/a", "delete"),
            ("Remover item", "https://example.com/a", "remover"),
            ("Cancelar", "https://example.com/a", "cancelar"),
            ("Pagar boleto", "https://example.com/a", "pagar"),
            ("Emitir nota", "https://example.com/a", "emitir"),
            ("Enviar", "https://example.com/a", "enviar"),
            ("Baixar", "https://example.com/download/x", "download"),
            ("Relatório", "https://example.com/files/r.PDF", "file .pdf"),
            ("Nota", "https://example.com/n.xml", "file .xml"),
            ("Tudo", "https://example.com/all.zip", "file .zip"),
            ("Página", "https://example.com/#/emitir-nota", "emitir"),
        ] {
            assert_eq!(skip_reason(text, &url(address)).as_deref(), Some(why), "{text} {address}");
        }
        for (text, address) in [
            ("Início", "https://example.com/cliente/"),
            ("Notas fiscais", "https://example.com/cliente/notas"),
            ("Saída de caixa", "https://example.com/caixa"),
            ("Relatórios", "https://example.com/r/pdfs"),
        ] {
            assert_eq!(skip_reason(text, &url(address)), None, "{text} {address}");
        }
    }

    #[test]
    fn only_the_sites_own_registrable_domain_is_followed_and_a_lookalike_is_refused() {
        for ok in ["https://example.com/a", "https://www.example.com/a", "https://apps.example.com/cliente/"] {
            assert!(same_site(&url(ok), "example.com"), "{ok}");
        }
        for bad in [
            "https://example.com.evil.net/a",
            "https://notexample.com/",
            "https://examp1e.com/",
            "https://example.co/",
            "https://evil.net/example.com",
            "https://login-example.com/",
            "http://example.com/a",
            "mailto:a@example.com",
        ] {
            assert!(!same_site(&url(bad), "example.com"), "{bad}");
        }
    }

    #[test]
    fn the_query_is_kept_as_its_keys_and_a_hash_route_as_its_path() {
        assert_eq!(redact(&url("https://example.com/a/b?id=123&page=2&id=9")), "/a/b?id&page");
        assert_eq!(redact(&url("https://example.com/a?")), "/a");
        assert_eq!(redact(&url("https://example.com/a#section")), "/a");
        assert_eq!(redact(&url("https://example.com/#/clientes/lista?cpf=1&q=")), "/#/clientes/lista?cpf&q");
        let secret = made_up("v");
        assert!(!redact(&url(&format!("https://example.com/p?token={secret}"))).contains(&secret));
    }

    fn snapshot(at: &str, title: &str, links: &[(&str, &str, &str)]) -> Value {
        json!({
            "title": title,
            "url": at,
            "headings": [{"level": 1, "text": format!("H {title}")}, {"level": 2, "text": "Sub"}],
            "landmarks": [{"role": "navigation", "label": "Principal"}, {"role": "main", "label": ""}],
            "links": links.iter().map(|(t, h, r)| json!({"text": t, "href": h, "in": r})).collect::<Vec<_>>(),
            "forms": [{"name": "busca", "method": "get", "action": "https://example.com/q", "fields": [{"type": "text", "name": "q", "label": "Buscar"}, {"type": "submit", "name": "", "label": "Ok"}]}],
            "tables": [{"caption": "Notas", "columns": ["Número", "Valor"], "rows": 3}],
            "text": "SEGREDO-NO-TEXTO",
        })
    }

    /// A site in memory: address to snapshot.
    struct Site {
        pages: BTreeMap<String, Value>,
        at: String,
        visited: Vec<String>,
        stop_after: Option<usize>,
        progress: Vec<(usize, usize)>,
        paced: usize,
        /// From this many loads on, every page shows the sign-in page (a session that ended).
        lost_after: Option<usize>,
    }

    impl Visit for Site {
        fn goto(&mut self, u: &Url) -> Result<(), String> {
            self.visited.push(u.to_string());
            self.at = u.to_string();
            Ok(())
        }
        fn snapshot(&mut self) -> Result<Value, String> {
            if self.lost_after.is_some_and(|n| self.visited.len() >= n) {
                return Ok(snapshot("https://sso.example.com/auth/realms/x/login", "Entrar", &[]));
            }
            self.pages.get(&self.at).cloned().ok_or_else(|| "no page".to_owned())
        }
        fn pace(&mut self) {
            self.paced += 1;
        }
        fn stop_requested(&self) -> bool {
            self.stop_after.is_some_and(|n| self.visited.len() >= n)
        }
        fn progress(&mut self, n: usize, of: usize) {
            self.progress.push((n, of));
        }
    }

    fn site(pages: Vec<(&str, Value)>, at: &str) -> Site {
        Site {
            pages: pages.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            at: at.to_owned(),
            visited: Vec::new(),
            stop_after: None,
            progress: Vec::new(),
            paced: 0,
            lost_after: None,
        }
    }

    fn plan(max: usize) -> Plan<'static> {
        Plan { domain: "example.com", login_host: Some("sso.example.com"), only_host: None, max_pages: max, now: 7 }
    }

    #[test]
    fn a_map_kept_to_one_host_lists_the_site_s_other_hosts_and_never_loads_them() {
        let pages = || {
            vec![
                (
                    HOME,
                    snapshot(
                        HOME,
                        "Início",
                        &[
                            ("Notas", "https://app.example.com/cliente/notas", "nav"),
                            ("Ajuda", "https://www.example.com/ajuda", "footer"),
                            ("Maiúsculas", "https://APP.example.com/cliente/config", "nav"),
                        ],
                    ),
                ),
                ("https://app.example.com/cliente/notas", snapshot("https://app.example.com/cliente/notas", "Notas", &[])),
                ("https://app.example.com/cliente/config", snapshot("https://app.example.com/cliente/config", "Config", &[])),
                ("https://www.example.com/ajuda", snapshot("https://www.example.com/ajuda", "Ajuda", &[])),
            ]
        };
        let mut kept = site(pages(), HOME);
        let one = Plan { only_host: Some("app.example.com"), ..plan(10) };
        let map = crawl(&mut kept, &url(HOME), &one);
        assert_eq!(
            kept.visited,
            ["https://app.example.com/cliente/notas", "https://app.example.com/cliente/config"],
            "the host in any case is the same host"
        );
        assert_eq!(map.pages.len(), 3);
        assert!(
            map.skipped.iter().any(|s| s.reason == "other host" && s.host == "www.example.com" && s.path == "/ajuda"),
            "{:?}",
            map.skipped.iter().map(|s| &s.reason).collect::<Vec<_>>()
        );
        // without it the same site is followed across its hosts, as before
        let mut free = site(pages(), HOME);
        crawl(&mut free, &url(HOME), &plan(10));
        assert!(free.visited.contains(&"https://www.example.com/ajuda".to_owned()));
    }

    const HOME: &str = "https://app.example.com/cliente/";

    #[test]
    fn a_page_keeps_how_it_stood_when_read_as_a_fixed_word_only() {
        let at = url(HOME);
        let entry = |v: Value| page_entry(&v, &at).read;
        assert_eq!(entry(serde_json::json!({"title": "A", "read": "box_left"})), "box_left");
        assert_eq!(entry(serde_json::json!({"title": "A", "read": "still_loading"})), "still_loading");
        assert_eq!(entry(serde_json::json!({"title": "A"})), "");
        // a page cannot write a word of its own there
        assert_eq!(entry(serde_json::json!({"title": "A", "read": "Pagar agora"})), "");
        let kept = serde_json::to_string(&page_entry(&serde_json::json!({"title": "A"}), &at)).expect("json");
        assert!(!kept.contains("\"read\""), "a page read clear keeps no mark: {kept}");
    }

    fn world() -> Site {
        site(
            vec![
                (
                    HOME,
                    snapshot(
                        HOME,
                        "Início",
                        &[
                            ("Notas", "https://app.example.com/cliente/notas", "nav"),
                            ("Sair", "https://app.example.com/auth/logout", "nav"),
                            ("Fora", "https://example.com.evil.net/cliente/x", "main"),
                            ("Ajuda", "https://evil.net/help", "main"),
                            ("Emitir", "/cliente/emitir", "main"),
                            ("Relatório", "/cliente/r.pdf", "main"),
                            ("Config", "/cliente/config", "aside"),
                        ],
                    ),
                ),
                (
                    "https://app.example.com/cliente/notas",
                    snapshot(
                        "https://app.example.com/cliente/notas",
                        "Notas",
                        &[("Início", HOME, "nav"), ("Detalhe", "/cliente/notas/48213", "main")],
                    ),
                ),
                ("https://app.example.com/cliente/config", snapshot("https://app.example.com/cliente/config", "Config", &[])),
                ("https://app.example.com/cliente/notas/48213", snapshot("https://app.example.com/cliente/notas/48213", "Detalhe", &[])),
            ],
            HOME,
        )
    }

    #[test]
    fn a_map_is_built_from_snapshots_breadth_first_with_the_menus_first_and_never_a_value() {
        let mut w = world();
        let map = crawl(&mut w, &url(HOME), &plan(30));
        let paths: Vec<&str> = map.pages.iter().map(|p| p.path.as_str()).collect();
        // the start, then the menu links (nav before aside), then the rest, then the next level
        assert_eq!(paths, ["/cliente/", "/cliente/notas", "/cliente/config", "/cliente/notas/{id}"]);
        assert_eq!(map.stopped, None);
        assert_eq!(w.visited.len(), 3, "the first page is read in place, the others are navigated to");
        assert_eq!(w.paced, 3, "the pace is kept before every load");
        let skipped: Vec<(&str, &str)> = map.skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect();
        assert!(
            skipped.contains(&("/auth/logout", "logout"))
                && skipped.contains(&("/cliente/emitir", "emitir"))
                && skipped.contains(&("/cliente/r.pdf", "file .pdf")),
            "{skipped:?}"
        );
        assert_eq!(map.off_site, 2, "the lookalike and the other site are counted and never visited");
        assert!(
            w.visited.iter().all(|v| !v.contains("evil.net") && !v.contains("logout") && !v.contains("emitir") && !v.ends_with(".pdf")),
            "{:?}",
            w.visited
        );
        // what a page keeps: title, headings, section and menu labels, form and field labels, table caption and columns
        let home = &map.pages[0];
        assert_eq!(home.title, "Início");
        assert_eq!(home.headings, [Heading { level: 1, text: "H Início".into() }, Heading { level: 2, text: "Sub".into() }]);
        // the label every page repeats is the map's one menu; the page keeps what is its own
        assert_eq!(map.menu, ["Principal"]);
        assert_eq!(home.sections, ["Notas", "Sair", "Config"]);
        // a page keeps the names of the links that lead to it; the page the map starts on is named by the link back to it
        assert_eq!(map.pages[1].reached_by, ["Notas"]);
        assert_eq!(map.pages[2].reached_by, ["Config"]);
        assert_eq!(map.pages[3].reached_by, ["Detalhe"]);
        assert_eq!(home.reached_by, ["Início"]);
        assert_eq!(home.forms, [FormEntry { name: "busca".into(), fields: vec!["Buscar".into()] }]);
        assert_eq!(home.tables, [TableEntry { caption: "Notas".into(), columns: vec!["Número".into(), "Valor".into()], rows: Some(3) }]);
        let old: TableEntry =
            serde_json::from_str(r#"{"caption":"A","columns":[]}"#).expect("a map stored before the row count still parses");
        assert_eq!(old.rows, None);
        assert!(!serde_json::to_string(&old).expect("json").contains("rows"));
        // the page's text is not in the map
        assert!(!serde_json::to_string(&map).expect("json").contains("SEGREDO-NO-TEXTO"));
        // the progress is "page n of N": N is the limit before anything is read, then what is known to be there
        assert_eq!(w.progress, [(1, 30), (2, 3), (3, 4), (4, 4)]);
    }

    #[test]
    fn the_page_limit_the_stop_and_a_lost_session_end_the_crawl_early_and_say_why() {
        let mut w = world();
        let map = crawl(&mut w, &url(HOME), &plan(2));
        assert_eq!((map.pages.len(), map.stopped.as_deref()), (2, Some("limit")));
        assert!(map.not_visited >= 1, "what was left is counted");

        let mut w = world();
        w.stop_after = Some(1);
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_eq!((map.pages.len(), map.stopped.as_deref()), (2, Some("stopped")));
        assert_eq!(w.visited.len(), 1, "no load after the stop");

        // the session ended after the first page: the second page shows the sign-in, and so does the start page when it is loaded again
        let mut w = world();
        w.lost_after = Some(1);
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_eq!(map.stopped.as_deref(), Some("session_lost"));
        assert_eq!(map.pages.len(), 1);
        assert_eq!(w.visited.len(), 2, "the link and the start page again, nothing after: {:?}", w.visited);

        // the first page itself is the sign-in page
        let mut w = world();
        w.lost_after = Some(0);
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_eq!((map.pages.len(), map.stopped.as_deref()), (0, Some("session_lost")));
        assert!(w.visited.is_empty());
    }

    #[test]
    fn a_link_that_leads_to_the_sign_in_page_is_skipped_while_the_start_page_still_opens() {
        // one link of a site nobody signed in to is an account page: it shows the sign-in page, the rest of the site is read
        let mut w = world();
        w.pages.insert(
            "https://app.example.com/cliente/notas".to_owned(),
            snapshot("https://sso.example.com/auth/realms/x/login", "Entrar", &[]),
        );
        let whole = crawl(&mut world(), &url(HOME), &plan(30));
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_ne!(map.stopped.as_deref(), Some("session_lost"));
        // the page behind the sign-in and what only it leads to are not read; the crawl still reads past it
        assert!(map.pages.len() >= 2 && map.pages.len() < whole.pages.len(), "{} of {}", map.pages.len(), whole.pages.len());
        assert!(map.skipped.iter().any(|s| s.reason == "sign_in" && s.path.starts_with("/cliente/notas")), "the link is listed as skipped");
        assert!(map.pages.iter().all(|p| p.title != "Entrar"), "the sign-in page is never kept as a page");
    }

    #[test]
    fn a_link_to_the_sign_in_host_is_never_loaded_is_listed_as_skipped_and_the_crawl_goes_on() {
        // the site's menu has the account page of its identity provider (same registrable domain, the sign-in host), first in the menu
        let account = "https://sso.example.com/auth/realms/x/account/";
        let notas = "https://app.example.com/cliente/notas";
        let mut w = site(
            vec![
                (HOME, snapshot(HOME, "Início", &[("Minha conta", account, "nav"), ("Notas", notas, "nav")])),
                (notas, snapshot(notas, "Notas", &[("Minha conta", account, "nav")])),
                // were it loaded, it would read as the session fallen back to the sign-in
                (account, snapshot(account, "Conta", &[])),
            ],
            HOME,
        );
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_eq!(map.stopped, None, "the session was not lost: {map:?}");
        assert_eq!(map.pages.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["/cliente/", "/cliente/notas"]);
        assert_eq!(w.visited, [notas], "the sign-in host is never loaded");
        assert_eq!(
            map.skipped,
            [Skipped {
                path: "/auth/realms/x/account/".to_owned(),
                reason: "sign-in host".to_owned(),
                text: "Minha conta".to_owned(),
                from: "/cliente/".to_owned(),
                host: "sso.example.com".to_owned()
            }],
            "listed once, with why"
        );
        assert_eq!(map.not_visited, 0);
    }

    #[test]
    fn a_page_that_cannot_be_loaded_or_read_is_recorded_not_fatal_and_the_limit_is_bounded() {
        let mut w = world();
        w.pages.remove("https://app.example.com/cliente/config");
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert!(map.skipped.iter().any(|s| s.path == "/cliente/config" && s.reason == "unreadable"));
        assert_eq!(map.pages.len(), 3);
        assert_eq!(
            (bounded(None), bounded(Some(0)), bounded(Some(5)), bounded(Some(60)), bounded(Some(500)), bounded(Some(u64::MAX))),
            (60, 1, 5, 60, 60, 60)
        );
    }

    #[test]
    fn a_lookalike_domains_links_are_not_followed() {
        // the page's only link leads to a lookalike of the site: nothing may be visited
        let mut w = site(vec![(HOME, snapshot(HOME, "Início", &[("Pagina", "https://example.com.evil.net/cliente/x", "nav")]))], HOME);
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_eq!(map.pages.len(), 1);
        assert!(w.visited.is_empty(), "{:?}", w.visited);
        assert_eq!(map.off_site, 1);
    }

    #[test]
    fn the_sections_group_pages_by_their_first_path_segment_after_the_landing_path() {
        let mut w = world();
        let map = crawl(&mut w, &url(HOME), &plan(30));
        let s = sections(&map, Some("/cliente/"));
        let named: Vec<(&str, usize)> = s.iter().map(|x| (x.section.as_str(), x.pages)).collect();
        assert_eq!(named, [("(início)", 1), ("notas", 2), ("config", 1)]);
        assert_eq!(s[1].titles, ["Notas", "Detalhe"]);
    }

    #[test]
    fn a_map_is_written_whole_under_its_domain_and_nothing_else_names_a_file() {
        let dir = std::env::temp_dir().join(format!("map-{}", std::process::id()));
        let mut w = world();
        let map = crawl(&mut w, &url(HOME), &plan(30));
        let file = save(&dir, &map).expect("saved");
        assert_eq!(file.file_name().and_then(|f| f.to_str()), Some("example.com.json"));
        let back: SiteMap = serde_json::from_slice(&std::fs::read(&file).expect("read")).expect("json");
        assert_eq!(back, map);
        let mut bad = map.clone();
        for name in ["..\\evil", "../evil.com", "a/b.com", "", "com"] {
            bad.site = name.to_owned();
            assert!(save(&dir, &bad).is_err(), "{name:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_link_with_a_query_in_its_address_or_its_route_is_listed_and_never_loaded() {
        // Agilize, 2026-11-27: `#/cobranca?metodo=...` selected a payment method when the map loaded it
        let pix = "https://app.example.com/cliente/#/cobranca?metodo=pix";
        let busca = "https://app.example.com/cliente/busca?q=1";
        let mut w = site(
            vec![
                (HOME, snapshot(HOME, "Início", &[("Pix automático", pix, "main"), ("Busca", busca, "nav")])),
                (pix, snapshot(pix, "Cobrança", &[])),
                (busca, snapshot(busca, "Busca", &[])),
            ],
            HOME,
        );
        let map = crawl(&mut w, &url(HOME), &plan(30));
        assert_eq!(map.pages.len(), 1, "only the start page is read");
        assert_eq!(map.skipped.iter().filter(|s| s.reason == "query").count(), 2);
    }
}
