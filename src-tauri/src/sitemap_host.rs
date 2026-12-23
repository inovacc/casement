//! The host's side of the site map (PROPOSED, `spec/26` sections 29.6 and 29.7, flag `q-26-65`): the maps of the sites looked at,
//! kept in memory, and what one look hands them. No Tauri type is here, so the logic is tested with made-up observations and no
//! webview. The observer that reads the page is `observer.rs`; the panel's command is `map_command.rs`.
//!
//! What the library does (templates, views, blocks, bounds, fingerprint, expiry, read output, curl export) is `lumi::sitemap`; this
//! file only builds the `Observation` from what the observer collected, folds it with the secret filter and the clock the caller
//! passes, and keeps the last debug trace. At most [`MAX_SITES`] maps are kept; starting one more drops the least recently used.

use crate::protocol::{self, NetEvent};
use lumi::sitemap::observe::Observation;
use lumi::sitemap::read::SiteOutput;
use lumi::sitemap::trace::Decision;
use lumi::sitemap::{Config, FoldOptions, Outcome, SecretFilter, SiteMap, Time};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// A look that nobody ends ends by itself after this long (the command's rule, not the library's).
pub const LOOK_LIMIT_SECONDS: u64 = 600;
/// The folder, under the app's data directory, that `/map save` writes.
pub const FOLDER: &str = "sitemap";
/// `/map show` and the first lines of `/map stop` are bounded to this many characters and lines.
pub const SHOW_CHARS: usize = 6000;
pub const STOP_LINES: usize = 14;
/// The most site maps kept at once.
pub const MAX_SITES: usize = 8;
/// The longest file name stem `/map save` builds from a site.
const MAX_STEM: usize = 120;

/// What the observer collected during a look, plain data: the page shown at the end, the queued events, how many were dropped when
/// the queue was full and how many were ignored (unreadable or past a bound), whether the removal of the observer's receivers was
/// confirmed, and the two snapshots' JSON as the engine's protocol returned them.
#[derive(Debug, Default)]
pub struct Collected {
    pub page_url: String,
    pub events: Vec<NetEvent>,
    pub dropped: u64,
    pub ignored: u64,
    pub receivers_removed: bool,
    pub document: Option<String>,
    pub ax: Option<String>,
}

/// The secret filter (`secret_rules.rs`) as the fold's `SecretFilter`: a finding flags the string; a filter that fails flags it too.
pub struct LumiFilter(pub lumi::host::secret_filter::Filter);

impl SecretFilter for LumiFilter {
    fn is_flagged(&self, s: &str) -> bool {
        self.0.scan(s).map_or(true, |found| !found.is_empty())
    }
}

struct Look {
    site: String,
    id: String,
}

/// What a finished look reports.
#[derive(Clone, Debug)]
pub struct Summary {
    pub site: String,
    pub outcome: Outcome,
    pub view: String,
    pub requests: usize,
    pub forms: usize,
    pub controls: usize,
    pub dropped_events: u64,
    pub ignored_events: u64,
    pub receivers_removed: bool,
    /// The bounds that cut the reading of the page's snapshots, in words.
    pub cut: Vec<String>,
}

/// The maps of this run, the look in progress and the last trace.
#[derive(Default)]
pub struct Host {
    maps: BTreeMap<String, SiteMap>,
    /// When each map was last used (a counter), for the least-recently-used order.
    used: BTreeMap<String, u64>,
    tick: u64,
    current: Option<String>,
    look: Option<Look>,
    trace: Vec<Decision>,
    debug: bool,
    last: Option<Summary>,
}

/// A registered name: dot-separated labels of 1 to 63 lower-case letters, digits and `-` (not at an end), at most 253 characters, with
/// at most one trailing dot, which is dropped. A host that is not one (`..`, `a..b`, a name with a slash or a space) is not a site.
fn registered_name(d: &str) -> Result<String, String> {
    let d = d.strip_suffix('.').unwrap_or(d);
    let bad = || format!("The host {:?} is not a name this map keeps a site under.", d.chars().take(40).collect::<String>());
    if d.is_empty() || d.len() > 253 {
        return Err(bad());
    }
    for label in d.split('.') {
        let ok = (1..=63).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-');
        if !ok {
            return Err(bad());
        }
    }
    Ok(d.to_owned())
}

/// The site of an address: parsed by the URL parser, only a registered name or an IP address as host, lower case, without a
/// leading `www.`. Only `http` and `https` addresses have one.
pub fn site_of_url(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url.trim())
        .map_err(|_| "That is not an address (about:blank, a blank string and other non-addresses are refused).".to_owned())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(
            "Only a page at an http or https address is mapped; this one is not (about:blank and other schemes are refused).".to_owned()
        );
    }
    let host = match parsed.host() {
        Some(url::Host::Domain(d)) => registered_name(d)?,
        Some(url::Host::Ipv4(a)) => a.to_string(),
        Some(url::Host::Ipv6(a)) => a.to_string(),
        None => return Err("The address has no host.".to_owned()),
    };
    Ok(host.strip_prefix("www.").filter(|rest| !rest.is_empty()).map_or(host.clone(), str::to_owned))
}

/// Device names Windows reserves, whatever the extension.
fn reserved(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| lower.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit()))
}

/// FNV-1a, to tell two long names that were cut to the same stem apart.
fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// The stem of the files `/map save` writes for a site, safe by construction: lower-case letters, digits, `-` and `.` only, never
/// empty, never starting with a dot, never a reserved device name (the first label is checked, since `con.x.json` is the device
/// too), at most [`MAX_STEM`] characters (a longer name is cut and ends with a hash of the whole).
pub fn file_stem(site: &str) -> String {
    let mut s: String = site
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '-' | '.' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '-',
        })
        .collect();
    s = s.trim_matches('.').to_owned();
    if s.is_empty() {
        s = "site".to_owned();
    }
    if reserved(s.split('.').next().unwrap_or("")) {
        s = format!("site-{s}");
    }
    if s.len() > MAX_STEM {
        s.truncate(MAX_STEM - 9);
        s = format!("{}-{:08x}", s.trim_end_matches('.'), fnv(site));
    }
    s
}

/// Whether `path` is a file directly in `dir`, by components, with nothing but normal names between.
fn inside(dir: &Path, path: &Path) -> bool {
    path.parent() == Some(dir) && path.strip_prefix(dir).is_ok_and(|r| r.components().all(|c| matches!(c, Component::Normal(_))))
}

fn first_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = lines.iter().take(n).copied().collect::<Vec<_>>().join("\n");
    if lines.len() > n {
        out.push_str(&format!("\n... ({} more lines; /map show has them)", lines.len() - n));
    }
    out
}

impl Host {
    pub fn set_debug(&mut self, on: bool) {
        self.debug = on;
    }

    pub fn look_site(&self) -> Option<&str> {
        self.look.as_ref().map(|l| l.site.as_str())
    }

    fn touch(&mut self, site: &str) {
        self.tick += 1;
        self.used.insert(site.to_owned(), self.tick);
    }

    /// Starts a look at `site` (a bare host). One look at a time. At most [`MAX_SITES`] maps are kept: starting a look at a ninth
    /// site drops the map least recently used, and its name is returned. The hosts of the site are the host and its `www.` form: a
    /// heuristic of this host, since an authorization (25.4, 25.5, section 26) that names hosts is not what starts a look here.
    pub fn start(&mut self, site: &str, now: Time) -> Result<Option<String>, String> {
        if let Some(l) = &self.look {
            return Err(format!("A look is already running on {}. /map stop ends it.", l.site));
        }
        let mut dropped = None;
        if !self.maps.contains_key(site) && self.maps.len() >= MAX_SITES {
            let victim = self.maps.keys().min_by_key(|k| self.used.get(*k).copied().unwrap_or(0)).cloned();
            if let Some(v) = victim {
                self.maps.remove(&v);
                self.used.remove(&v);
                dropped = Some(v);
            }
        }
        let www = format!("www.{site}");
        self.maps.entry(site.to_owned()).or_insert_with(|| SiteMap::new([site, www.as_str()], Config::default()));
        self.touch(site);
        self.current = Some(site.to_owned());
        self.look = Some(Look { site: site.to_owned(), id: format!("look-{}", now.0) });
        Ok(dropped)
    }

    /// Ends the look without folding anything (the observer could not attach, or the page's address could not be read).
    pub fn cancel(&mut self) {
        self.look = None;
    }

    /// Ends the look: builds the observation of the page shown from what was collected and folds it into the site's map. The look is
    /// closed first, so every error below leaves none open.
    pub fn finish(&mut self, c: Collected, now: Time, filter: &dyn SecretFilter) -> Result<Summary, String> {
        let look = self.look.take().ok_or_else(|| "No look is running. /map start begins one.".to_owned())?;
        let mut cut = Vec::new();
        let controls = c.ax.as_deref().map(protocol::parse_controls).unwrap_or_default();
        let forms = c.document.as_deref().map(protocol::parse_forms).unwrap_or_default();
        cut.extend(controls.cut);
        cut.extend(forms.cut);
        let obs =
            Observation { page_url: c.page_url.clone(), controls: controls.items, forms: forms.items, requests: protocol::join(&c.events) };
        let debug = self.debug;
        let map = self.maps.get_mut(&look.site).ok_or_else(|| "The map of the site is gone.".to_owned())?;
        let folded = map
            .fold(&look.id, now, &obs, filter, FoldOptions { capture: true, trace: debug })
            .map_err(|e| format!("The page was not folded: {e} (the page shown at the end was not at {}).", look.site))?;
        self.trace = folded.trace;
        self.touch(&look.site);
        let s = Summary {
            site: look.site,
            outcome: folded.outcome,
            view: folded.view,
            requests: obs.requests.len(),
            forms: obs.forms.len(),
            controls: obs.controls.len(),
            dropped_events: c.dropped,
            ignored_events: c.ignored,
            receivers_removed: c.receivers_removed,
            cut,
        };
        self.last = Some(s.clone());
        Ok(s)
    }

    fn map(&self) -> Option<&SiteMap> {
        self.current.as_ref().and_then(|s| self.maps.get(s))
    }

    /// The read tool's output for the current site.
    pub fn read(&self, now: Time) -> Option<SiteOutput> {
        self.map().map(|m| m.read(now, true))
    }

    fn read_pretty(&self, now: Time) -> Option<String> {
        self.read(now).and_then(|o| serde_json::to_string_pretty(&o).ok())
    }

    fn counts(m: &SiteMap) -> String {
        let hosts: u64 = m.other_hosts().values().map(|h| h.count).sum();
        format!(
            "{} views, {} URL templates, {} blocks; requests to {} other hosts: {} in all",
            m.views().len(),
            m.url_templates().len(),
            m.blocks().len(),
            m.other_hosts().len(),
            hosts
        )
    }

    /// `/map` alone.
    pub fn status(&self) -> String {
        let look = self
            .look_site()
            .map_or("no look is running".to_owned(), |s| format!("a look is running on {s} (it ends by itself after 10 minutes)"));
        let site = match self.map() {
            Some(m) => format!(
                "Current map: {} ({}); {} of at most {MAX_SITES} site maps kept.",
                m.site().join(", "),
                Self::counts(m),
                self.maps.len()
            ),
            None => "No map yet.".to_owned(),
        };
        let last = self.last.as_ref().map_or(String::new(), |s| format!(" Last look: {:?} at {}.", s.outcome, s.view));
        format!(
            "Site map (PROPOSED, spec/26 sections 29.6 and 29.7): {look}. {site}{last} Debug trace: {}.\n{USAGE}",
            if self.debug { "on" } else { "off" }
        )
    }

    /// `/map stop`'s answer.
    pub fn describe(&self, s: &Summary, now: Time) -> String {
        let Some(m) = self.maps.get(&s.site) else { return "No map.".to_owned() };
        let others: Vec<String> = m.other_hosts().iter().map(|(h, c)| format!("{h} {}", c.count)).collect();
        let mut left = format!(
            "Left out: requests to other hosts [{}]; events dropped when the queue was full: {}; events ignored (unreadable or past a bound): {}.",
            if others.is_empty() { "none".to_owned() } else { others.join(", ") },
            s.dropped_events,
            s.ignored_events
        );
        if !s.cut.is_empty() {
            left.push_str(&format!("\nReading cut by a bound: {}.", s.cut.join("; ")));
        }
        if !s.receivers_removed {
            left.push_str("\nWARNING: the removal of the observer's receivers from the page was not confirmed by the engine; it may still be listening until the page is closed.");
        }
        let read = self.read_pretty(now).map(|t| first_lines(&t, STOP_LINES)).unwrap_or_default();
        format!(
            "Look on {} ended: {:?} (view {}). Seen: {} requests, {} forms, {} controls. Map: {}.\n{left}\nRead output, as observed and not as complete:\n{read}",
            s.site,
            s.outcome,
            s.view,
            s.requests,
            s.forms,
            s.controls,
            Self::counts(m)
        )
    }

    /// `/map show`: the read tool's output, bounded.
    pub fn show(&self, now: Time) -> String {
        match self.read_pretty(now) {
            None => "No map yet. /map start, then browse, then /map stop.".to_owned(),
            Some(t) if t.chars().count() > SHOW_CHARS => {
                format!(
                    "{}\n... (cut at {SHOW_CHARS} characters; /map save writes all of it)",
                    t.chars().take(SHOW_CHARS).collect::<String>()
                )
            }
            Some(t) => t,
        }
    }

    /// `/map clear`: the current site's map is dropped.
    pub fn clear(&mut self) -> String {
        match self.current.take() {
            Some(site) if self.look_site() == Some(site.as_str()) => {
                self.current = Some(site.clone());
                format!("A look is running on {site}; /map stop first.")
            }
            Some(site) => {
                self.maps.remove(&site);
                self.used.remove(&site);
                self.trace.clear();
                self.last = None;
                format!("The map of {site} was dropped.")
            }
            None => "No map to drop.".to_owned(),
        }
    }

    /// `/map save`: `<site>.read.json`, `<site>.trace.json` and `<site>.curl.txt` under `<data>/sitemap/`. The folder's path. The file
    /// names are built by [`file_stem`] and each path is checked to lie directly in the folder before anything is written.
    pub fn save(&self, data_dir: &Path, now: Time) -> Result<PathBuf, String> {
        let (Some(map), Some(site)) = (self.map(), self.current.as_deref()) else {
            return Err("No map yet. /map start, then browse, then /map stop.".to_owned());
        };
        let dir = data_dir.join(FOLDER);
        std::fs::create_dir_all(&dir).map_err(|e| format!("The folder {} could not be made: {e}", dir.display()))?;
        let stem = file_stem(site);
        let write = |ext: &str, text: String| -> Result<(), String> {
            let path = dir.join(format!("{stem}.{ext}"));
            if !inside(&dir, &path) {
                return Err(format!("{} is not inside the folder; nothing was written.", path.display()));
            }
            std::fs::write(&path, text).map_err(|e| format!("{} could not be written: {e}", path.display()))
        };
        let read = serde_json::to_string_pretty(&map.read(now, true)).map_err(|e| e.to_string())?;
        let trace = serde_json::to_string_pretty(&self.trace).map_err(|e| e.to_string())?;
        write("read.json", read)?;
        write("trace.json", trace)?;
        write("curl.txt", map.export_curl())?;
        Ok(dir)
    }
}

/// The usage line of the command.
pub const USAGE: &str = "Usage: /map | /map start | /map stop | /map open <url> | /map show | /map save | /map clear | /map debug on|off";

#[cfg(test)]
mod tests {
    use super::*;
    use lumi::sitemap::export::NOT_A_HAR;
    use serde_json::Value;

    const NOW: Time = Time(1_795_000_000);

    /// A filter that flags a string holding the marker. The marker is built at run time: no credential-shaped literal in the source.
    fn marker() -> String {
        format!("sk{}", "Q9".repeat(10))
    }

    fn filter(marker: String) -> impl SecretFilter {
        move |s: &str| s.contains(&marker)
    }

    fn will(id: &str, url: &str, method: &str, ct: Option<&str>, body: Option<&str>) -> NetEvent {
        NetEvent::Will {
            id: id.into(),
            url: url.into(),
            method: method.into(),
            content_type: ct.map(Into::into),
            body: body.map(Into::into),
        }
    }

    fn resp(id: &str, status: u16, ct: &str) -> NetEvent {
        NetEvent::Response { id: id.into(), status: Some(status), content_type: Some(ct.into()) }
    }

    fn collected(page: &str, events: Vec<NetEvent>) -> Collected {
        Collected { page_url: page.into(), events, dropped: 3, ignored: 2, receivers_removed: true, document: None, ax: None }
    }

    fn two_and_one() -> Collected {
        collected(
            "https://shop.example/orders/8841?tab=items",
            vec![
                will("1", "https://shop.example/orders/8841?tab=items", "GET", None, None),
                resp("1", 200, "text/html"),
                will(
                    "2",
                    "https://shop.example/api/orders/8841",
                    "PUT",
                    Some("application/json"),
                    Some(r#"{"note":"hello","lines":[{"qty":2}]}"#),
                ),
                resp("2", 200, "application/json"),
                will("3", "https://cdn.example/app.js", "GET", None, None),
                resp("3", 200, "text/javascript"),
            ],
        )
    }

    fn run(c: Collected, debug: bool, f: &dyn SecretFilter) -> Host {
        let mut h = Host::default();
        h.set_debug(debug);
        h.start("shop.example", NOW).unwrap();
        h.finish(c, NOW, f).unwrap();
        h
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("browser-host-map-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn two_requests_to_the_site_and_one_to_another_host_give_templates_and_a_host_count() {
        let h = run(two_and_one(), false, &filter(marker()));
        let m = h.map().unwrap();
        let templates: Vec<&str> = m.url_templates().keys().map(String::as_str).collect();
        assert_eq!(templates, ["https://shop.example/api/orders/{{1}}", "https://shop.example/orders/{{1}}?tab={{2}}"]);
        assert_eq!(m.other_hosts().get("cdn.example").map(|c| c.count), Some(1));
        assert_eq!(m.views().len(), 1);
        assert!(m.blocks().contains_key("PUT https://shop.example/api/orders/{{1}}"));
        let said = h.describe(h.last.as_ref().unwrap(), NOW);
        assert!(said.contains("Mapped") && said.contains("cdn.example 1") && said.contains("dropped when the queue was full: 3"), "{said}");
        assert!(said.contains("ignored (unreadable or past a bound): 2"), "{said}");
        assert!(!said.contains("WARNING"), "{said}");
    }

    #[test]
    fn a_receiver_removal_that_was_not_confirmed_and_a_cut_reading_are_said() {
        let mut h = Host::default();
        h.start("shop.example", NOW).unwrap();
        let mut c = collected("https://shop.example/", vec![]);
        c.receivers_removed = false;
        c.document = Some("not json".to_owned());
        let s = h.finish(c, NOW, &filter(marker())).unwrap();
        let said = h.describe(&s, NOW);
        assert!(said.contains("WARNING") && said.contains("not confirmed"), "{said}");
        assert!(said.contains("Reading cut by a bound") && said.contains("document"), "{said}");
    }

    #[test]
    fn a_flagged_value_becomes_a_placeholder_and_is_in_no_output() {
        let marker = marker();
        let mut c = collected(
            "https://shop.example/home",
            vec![
                will(
                    "1",
                    "https://shop.example/api/save",
                    "POST",
                    Some("application/json"),
                    Some(&format!(r#"{{"{marker}":"v","ok":1}}"#)),
                ),
                resp("1", 200, "application/json"),
            ],
        );
        c.ax = Some(format!(r#"{{"nodes":[{{"role":{{"value":"button"}},"name":{{"value":"Pay {marker}"}}}}]}}"#));
        c.document = Some(format!(
            r#"{{"root":{{"nodeName":"DOCUMENT","children":[{{"nodeName":"FORM","attributes":["action","/save","method","post"],"children":[
            {{"nodeName":"INPUT","attributes":["name","{marker}","type","text"]}}]}}]}}}}"#
        ));
        let h = run(c, true, &filter(marker.clone()));
        let read = h.read_pretty(NOW).unwrap();
        let trace = serde_json::to_string(&h.trace).unwrap();
        let curl = h.map().unwrap().export_curl();
        for (what, text) in [("read", &read), ("trace", &trace), ("curl", &curl)] {
            assert!(!text.contains(&marker), "the flagged value is in the {what} output");
        }
        assert!(read.contains("{{redacted}}"), "{read}");
    }

    #[test]
    fn debug_off_gives_an_empty_trace_and_debug_on_a_trace_with_no_value_of_the_page() {
        let page = "https://shop.example/orders/8841?tab=SecretTabValue77";
        let make = || {
            let mut c = collected(
                page,
                vec![
                    will(
                        "1",
                        "https://shop.example/api/orders/8841",
                        "PUT",
                        Some("application/json"),
                        Some(r#"{"note":"BodyValueNine99"}"#),
                    ),
                    resp("1", 200, "application/json"),
                ],
            );
            c.ax = Some(r#"{"nodes":[{"role":{"value":"button"},"name":{"value":"ControlNameAlpha"}}]}"#.to_owned());
            c
        };
        let off = run(make(), false, &filter(marker()));
        assert!(off.trace.is_empty());
        let on = run(make(), true, &filter(marker()));
        assert!(!on.trace.is_empty());
        let text = serde_json::to_string(&on.trace).unwrap();
        for value in ["SecretTabValue77", "BodyValueNine99", "ControlNameAlpha"] {
            assert!(!text.contains(value), "{value} is in the trace: {text}");
        }
    }

    #[test]
    fn save_writes_three_files_that_parse_and_the_curl_text_says_it_is_not_a_har() {
        let h = run(two_and_one(), true, &filter(marker()));
        let dir = temp("save");
        let out = h.save(&dir, NOW).unwrap();
        assert_eq!(out, dir.join(FOLDER));
        let read: Value = serde_json::from_str(&std::fs::read_to_string(out.join("shop.example.read.json")).unwrap()).unwrap();
        assert_eq!(read["site"][0], "shop.example");
        let trace: Value = serde_json::from_str(&std::fs::read_to_string(out.join("shop.example.trace.json")).unwrap()).unwrap();
        assert!(trace.as_array().is_some_and(|t| !t.is_empty()));
        let curl = std::fs::read_to_string(out.join("shop.example.curl.txt")).unwrap();
        assert!(curl.starts_with(NOT_A_HAR) && curl.contains("not a HAR"), "{curl}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_blank_page_and_other_schemes_are_refused_and_a_site_is_the_host() {
        for url in ["about:blank", "file:///c:/x", "ftp://example.com/", "", "https://"] {
            assert!(site_of_url(url).is_err(), "{url}");
        }
        assert_eq!(site_of_url("https://WWW.Shop.Example:8443/a?b#c").as_deref(), Ok("shop.example"));
        assert_eq!(site_of_url("http://user@example.org/x").as_deref(), Ok("example.org"));
        assert_eq!(site_of_url("http://127.0.0.1:8080/").as_deref(), Ok("127.0.0.1"));
    }

    /// Starts and finishes a look at `url`'s site and saves, if `url` gives a site; every file it wrote must be directly in the
    /// folder. `None` when the address gave no site.
    fn saved_names(url: &str, tag: &str) -> Option<Vec<String>> {
        let site = site_of_url(url).ok()?;
        let dir = temp(tag);
        let mut h = Host::default();
        h.start(&site, NOW).unwrap();
        h.finish(collected(url, vec![]), NOW, &filter(marker())).ok()?;
        let out = h.save(&dir, NOW).unwrap();
        assert_eq!(out, dir.join(FOLDER), "{url}");
        let names: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        // nothing was written anywhere else under the temp folder
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1, "{url}");
        let _ = std::fs::remove_dir_all(&dir);
        Some(names)
    }

    #[test]
    fn a_site_name_never_yields_a_path_outside_the_folder() {
        assert!(saved_names("http://../x", "dots").is_none(), "an authority of dots is no site");
        assert!(saved_names("http://a..b/", "empty-label").is_none(), "an empty label is no site");
        let con = saved_names("http://CON/", "con").expect("`con` is a valid host name");
        assert!(con.iter().all(|n| n.starts_with("site-con.")), "{con:?}");
        let host300 = format!("http://{}/", vec!["a".repeat(60); 5].join("."));
        assert!(saved_names(&host300, "long300").is_none(), "a 300-character host is no site");
        let long = format!("http://{}.com/", vec!["b".repeat(60); 4].join("."));
        let names = saved_names(&long, "long247").expect("247 characters is a valid host");
        assert!(names.iter().all(|n| n.len() <= MAX_STEM + ".trace.json".len() && !n.contains("..")), "{names:?}");
        for hostile in ["", ".", "..", "../..", "a/b", "c:\\x", "nul", "com1.example", "LPT9", &"x".repeat(400)] {
            let stem = file_stem(hostile);
            assert!(!stem.is_empty() && stem.len() <= MAX_STEM && !stem.starts_with('.'), "{hostile:?} -> {stem:?}");
            assert!(stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.'), "{stem:?}");
            assert!(!reserved(stem.split('.').next().unwrap()), "{stem:?}");
        }
        assert!(inside(Path::new("a/sitemap"), Path::new("a/sitemap/x.json")));
        assert!(!inside(Path::new("a/sitemap"), Path::new("a/sitemap/../x.json")));
    }

    #[test]
    fn a_second_start_is_refused_and_a_finish_without_a_look_too() {
        let mut h = Host::default();
        assert!(h.finish(Collected::default(), NOW, &filter(marker())).is_err());
        h.start("shop.example", NOW).unwrap();
        assert!(h.start("other.example", NOW).unwrap_err().contains("already running"));
    }

    #[test]
    fn a_finish_error_leaves_no_look_open() {
        for page in ["https://elsewhere.example/x", "", "not an address"] {
            let mut h = Host::default();
            h.start("shop.example", NOW).unwrap();
            assert!(h.finish(collected(page, vec![]), NOW, &filter(marker())).is_err(), "{page:?}");
            assert!(h.look_site().is_none(), "{page:?}");
            assert!(h.start("shop.example", NOW).is_ok(), "{page:?}");
        }
    }

    #[test]
    fn a_page_at_another_site_is_not_folded_and_a_second_look_renews_the_view() {
        let mut h = Host::default();
        h.start("shop.example", NOW).unwrap();
        assert!(h.finish(collected("https://elsewhere.example/x", vec![]), NOW, &filter(marker())).is_err());
        assert!(h.look_site().is_none());
        for (i, expected) in [Outcome::Mapped, Outcome::Renewed].into_iter().enumerate() {
            let at = Time(NOW.0 + 5 * i as i64);
            h.start("shop.example", at).unwrap();
            let s = h.finish(collected("https://www.shop.example/orders/8841", vec![]), at, &filter(marker())).unwrap();
            assert_eq!(s.outcome, expected);
        }
    }

    #[test]
    fn the_ninth_site_drops_the_least_recently_used_and_says_which() {
        let mut h = Host::default();
        for i in 1..=MAX_SITES {
            assert_eq!(h.start(&format!("s{i}.example"), NOW).unwrap(), None);
            h.cancel();
        }
        // s1 is used again, so s2 is now the one least recently used
        assert_eq!(h.start("s1.example", NOW).unwrap(), None);
        h.cancel();
        assert_eq!(h.start("s9.example", NOW).unwrap().as_deref(), Some("s2.example"));
        assert_eq!(h.maps.len(), MAX_SITES);
        assert!(h.maps.contains_key("s1.example") && h.maps.contains_key("s9.example") && !h.maps.contains_key("s2.example"));
    }

    #[test]
    fn clear_drops_the_map_but_not_while_a_look_runs() {
        let mut h = run(two_and_one(), false, &filter(marker()));
        h.start("shop.example", NOW).unwrap();
        assert!(h.clear().contains("/map stop first"));
        h.cancel();
        assert!(h.clear().contains("was dropped"));
        assert!(h.read(NOW).is_none());
    }
}
