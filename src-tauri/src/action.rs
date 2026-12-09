//! `/action <period>`: one sweep across the person's sources over a time range (specs `lumi/spec/26-capabilities-proposed.md`
//! section 26.2, H-202; operator, 2026-12-04: "el comando central va a ser /action last 30 days, last 15 days, last 2 weeks,
//! last week … Todo lo que esté habilitado lo marco. Y tú haces una búsqueda total, trayendo un resultado y documentando").
//!
//! `action_sources` reads the period and lists the sources with whether each can be swept now; the panel's card
//! (`src/action-picker.tsx`) lets the person tick them; `action_run` sweeps the ticked ones, one `acquisition/1` request each,
//! Casement playing both parties of the protocol, and writes the findings under `%LOCALAPPDATA%\Lumi\Casement\action\<UTC>\`
//! (section 26.1). It only reads: nothing is sent, marked, archived or changed in a source.
//!
//! Readers today: Jira, through the signed-in Jira page and the site's own search API, proven in the live page on
//! 2026-12-04 (`/tab run`, `POST /rest/api/2/search/jql` with `nextPageToken`: 130 issues in 2 pages for 2026-11-19..12-04).
//! Gmail, when the person connected Google in Casement (`/google conectar`) with `gmail.readonly` granted, through the Gmail API
//! and no tab (operator, 2026-12-04: "ya tienes la comunicación directa por API … si no, abre la pestaña"), proven in Casement the
//! same day (`/google gmail after:<epoch> before:<epoch>`: 201 messages for 2026-11-19..12-04). Google Calendar the same way, with
//! `calendar.events` granted, through `events.list` on the primary calendar (`shared/google` `calendar.rs`). Google Chat is
//! listed with its reason until its reader exists: the Google connection has no Chat scope.

use std::path::{Path, PathBuf};
use std::time::{Duration as Wall, Instant};

use chrono::{DateTime, Duration, Local, SecondsFormat, TimeZone, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::Digest as _;
use tauri::{AppHandle, Webview};

const USAGE: &str = "Use /action <period>: last N days (1-366), last N weeks (1-52), last week, last month, today or yesterday \
(also últimos N días, última semana, último mes, hoy, ayer; últimos N dias, último mês, hoje, ontem).";

/// The protocol's limits per source (section 26.2 step 3).
const MAX_SECONDS: u64 = 900;
const MAX_ITEMS: usize = 500;
const MAX_BYTES: u64 = 52_428_800;
const MAX_SCREENSHOTS: u32 = 50;

/// Casement's applications that have an `acquisition/1` source value: (application id, source value, name).
const SOURCES: [(&str, &str, &str); 4] = [
    ("gmail", "gmail", "Gmail"),
    ("google-chat", "google_chat", "Google Chat"),
    ("google-calendar", "google_calendar", "Google Calendar"),
    ("jira", "jira", "Jira"),
];

/// The card's note under a source read through the Google API.
const API_NOTE: &str = "through the Google API: no tab is opened";

/// A period read: its two ends and the words it was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Window {
    pub from: DateTime<Local>,
    pub to: DateTime<Local>,
    pub label: String,
}

fn midnight(day: chrono::NaiveDate) -> Option<DateTime<Local>> {
    Local.from_local_datetime(&day.and_hms_opt(0, 0, 0)?).earliest()
}

/// Reads one of the forms of section 26.2 step 1, in English, Spanish or Portuguese; None for anything else.
pub(crate) fn period(text: &str, now: DateTime<Local>) -> Option<Window> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let back = |hours: i64| Some((now.checked_sub_signed(Duration::try_hours(hours)?)?, now));
    let ends = match words.as_slice() {
        ["today" | "hoy" | "hoje"] => Some((midnight(now.date_naive())?, now)),
        ["yesterday" | "ayer" | "ontem"] => {
            let today = midnight(now.date_naive())?;
            Some((midnight(now.date_naive().pred_opt()?)?, today))
        }
        ["last", "week"] | ["última" | "ultima", "semana"] => back(7 * 24),
        ["last", "month"] | ["último" | "ultimo", "mes" | "mês"] => back(30 * 24),
        ["last" | "últimos" | "ultimos" | "últimas" | "ultimas", n, unit] => {
            let n: i64 = n.parse().ok()?;
            match *unit {
                "day" | "days" | "día" | "días" | "dia" | "dias" if (1..=366).contains(&n) => back(n.checked_mul(24)?),
                "week" | "weeks" | "semana" | "semanas" if (1..=52).contains(&n) => back(n.checked_mul(7 * 24)?),
                _ => None,
            }
        }
        _ => None,
    }?;
    Some(Window { from: ends.0, to: ends.1, label: words.join(" ") })
}

#[derive(Serialize)]
struct SourceState {
    source: &'static str,
    name: &'static str,
    ready: bool,
    reason: Option<String>,
}

/// The Jira page and its site (`https://<name>.atlassian.net`), when a Jira tab shows a signed-in site.
fn jira_page(app: &AppHandle) -> Result<(Webview, String), String> {
    let page = crate::tabs::page_of(app, &["jira"]).ok_or("open the Jira tab first (/app jira)")?;
    let url = page.url().map_err(|e| e.to_string())?;
    if url.host_str().is_some_and(|h| h.ends_with(".atlassian.net")) {
        Ok((page.clone(), url.origin().ascii_serialization()))
    } else {
        Err("sign in first: the Jira tab is not on a site of yours (<name>.atlassian.net)".to_owned())
    }
}

/// How a source is read: through its page in a tab, or through the provider's API with no tab opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Page,
    Api,
}

/// The Google API scope that lets `/action` read an application without its tab, when there is a reader for it.
fn api_scope(application: &str) -> Option<&'static str> {
    match application {
        "gmail" => Some("gmail.readonly"),
        "google-calendar" => Some("calendar.events"),
        _ => None,
    }
}

/// How `application` can be swept now, or why it cannot. A Google source whose API the person connected, with the scope
/// granted, is read through the API and its tab is never opened (operator, 2026-12-04: "Lo que tú tengas habilitado de Google
/// por API y puede ser usado, no necesitas abrir la pestaña. Si no, abre la pestaña"); otherwise it goes through its page.
fn state(app: &AppHandle, application: &str) -> Result<Route, String> {
    if let Some(scope) = api_scope(application) {
        if crate::google_command::api_ready(app, scope).is_ok() {
            return Ok(Route::Api);
        }
    }
    match application {
        "jira" => jira_page(app).map(|_| Route::Page),
        _ => {
            // A Google page left on workspace.google.com or accounts.google.com is signed out (seen 2026-12-04).
            let signed_out = crate::tabs::page_of(app, &[application])
                .and_then(|p| p.url().ok())
                .and_then(|u| u.host_str().map(str::to_owned))
                .is_some_and(|h| h == "workspace.google.com" || h == "accounts.google.com");
            Err(if signed_out { "sign in first; no reader yet" } else { "no reader yet" }.to_owned())
        }
    }
}

/// The period read and every source with whether it can be swept now. An unreadable period is the usage line. Async: a
/// synchronous command runs on the main thread, where reading a page's address waits on that same thread (seen 2026-12-04:
/// the card never came and /action stayed working).
#[tauri::command]
pub(crate) async fn action_sources(period: String, app: AppHandle) -> Result<Value, String> {
    let w = self::period(&period, Local::now()).ok_or(USAGE)?;
    let sources: Vec<SourceState> = SOURCES
        .iter()
        .map(|(application, source, name)| match state(&app, application) {
            Ok(Route::Page) => SourceState { source, name, ready: true, reason: None },
            Ok(Route::Api) => SourceState { source, name, ready: true, reason: Some(API_NOTE.to_owned()) },
            Err(why) => SourceState { source, name, ready: false, reason: Some(why) },
        })
        .collect();
    Ok(json!({
        "label": w.label,
        "from": w.from.to_rfc3339_opts(SecondsFormat::Secs, false),
        "to": w.to.to_rfc3339_opts(SecondsFormat::Secs, false),
        "sources": sources,
    }))
}

/// `%LOCALAPPDATA%\Lumi\Casement` (section 26.1).
fn home() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    Ok(PathBuf::from(base).join("Lumi").join("Casement"))
}

/// The request of section 26.2 step 3.
fn request(source: &str, investigation: &str, from: &str, to: &str) -> Value {
    let basis = if matches!(source, "google_calendar" | "google_meet") { "event" } else { "source_activity" };
    json!({
        "protocol_version": "acquisition/1",
        "request_id": crate::jira_record::uuid(),
        "investigation_id": investigation,
        "source": source,
        "objective": format!("Everything in {source} between {from} and {to}"),
        "natural_language_instruction": format!("Read every item of {source} in that window, as the person would by searching and scrolling, without changing anything"),
        "time_range": { "from": from, "to": to, "basis": basis },
        "allowed_actions": ["navigate", "search", "open", "read", "scroll", "select_text", "screenshot"],
        "execution_limits": { "max_duration_seconds": MAX_SECONDS, "max_items": MAX_ITEMS, "max_bytes": MAX_BYTES, "max_screenshots": MAX_SCREENSHOTS },
    })
}

/// What one source's sweep left: the records kept, the failures, and why it is partial when it is.
#[derive(Default)]
struct Swept {
    records: Vec<Value>,
    rejected: Vec<Value>,
    partial: Vec<String>,
}

/// JQL time in the site's form. Jira reads it in the signed-in user's time zone, taken to be the machine's.
fn jql_time(t: &DateTime<Local>) -> String {
    t.format("%Y-%m-%d %H:%M").to_string()
}

fn sweep_jira(page: &Webview, site: &str, w: &Window, req: &Value, execution: &str) -> Swept {
    let mut out = Swept::default();
    let jql = format!("updated >= \"{}\" AND updated <= \"{}\" ORDER BY updated DESC", jql_time(&w.from), jql_time(&w.to));
    let fields: Vec<&str> = crate::jira_record::FIELDS.split(',').collect();
    let started = Instant::now();
    let mut token: Option<String> = None;
    let mut bytes: u64 = 0;
    loop {
        if started.elapsed() > Wall::from_secs(MAX_SECONDS) {
            out.partial.push(format!("max_duration_seconds {MAX_SECONDS} reached"));
            break;
        }
        let mut body = json!({ "jql": jql, "fields": fields, "maxResults": 100 });
        if let Some(t) = &token {
            body["nextPageToken"] = json!(t);
        }
        let line = format!(
            "fetch('/rest/api/2/search/jql',{{method:'POST',headers:{{'Content-Type':'application/json','Accept':'application/json'}},body:JSON.stringify({body})}}).then(r => r.ok ? r.json() : {{ refused: r.status }})"
        );
        let answer = match crate::tabs::run_in(page, &line) {
            Ok(a) if a["value"]["issues"].is_array() => a["value"].clone(),
            Ok(a) => {
                out.partial.push(format!("the search answered {}", a["value"]));
                break;
            }
            Err(why) => {
                out.partial.push(format!("the search failed: {why}"));
                break;
            }
        };
        let acquired_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        for issue in answer["issues"].as_array().into_iter().flatten() {
            if out.records.len() >= MAX_ITEMS {
                out.partial.push(format!("max_items {MAX_ITEMS} reached"));
                return out;
            }
            let mut record =
                crate::jira_record::record(issue, site, req["request_id"].as_str().unwrap_or_default(), execution, &acquired_at);
            record["provenance"]["steps"][1] =
                json!(format!("Found by the site's own search in that page (POST /rest/api/2/search/jql, {jql})"));
            let size = serde_json::to_vec(&record).map_or(0, |b| b.len() as u64);
            bytes = bytes.saturating_add(size);
            if bytes > MAX_BYTES {
                out.partial.push(format!("max_bytes {MAX_BYTES} reached"));
                return out;
            }
            if record["source_locator"].as_str().is_some_and(|l| !l.is_empty())
                && record["content_sha256"].as_str().is_some_and(|s| s.len() == 64)
            {
                out.records.push(record);
            } else {
                out.rejected.push(json!({ "evidence_id": record["evidence_id"], "rule": "source_locator and content_sha256 required", "at": acquired_at }));
            }
        }
        token = answer["nextPageToken"].as_str().map(str::to_owned);
        if token.is_none() {
            break;
        }
    }
    out
}

/// Gmail's search for the window, in epoch seconds: `after:` and `before:` with a number are instants, not days (proven in
/// Casement on 2026-12-04: `/google gmail after:1795107593 before:1796403593` listed the 2026-11-19..12-04 window, 201 messages).
fn gmail_query(w: &Window) -> String {
    format!("after:{} before:{}", w.from.timestamp(), w.to.timestamp())
}

/// One Gmail message as an `acquisition/1` record: its headers and its text, as the Gmail API returned them.
fn gmail_record(m: &google::GmailMeta, body: Option<&str>, request_id: &str, execution: &str, acquired_at: &str, query: &str) -> Value {
    let header = |name: &str| m.header(name).map(|v| v.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let (from, subject) = (header("From"), header("Subject"));
    let event_at = Utc.timestamp_millis_opt(m.received_ms).single().map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true));
    let day = event_at.as_deref().map_or("?", |t| &t[..10]);
    let mut text = String::new();
    for name in ["Date", "From", "To", "Cc", "Subject"] {
        let v = header(name);
        if !v.is_empty() {
            text.push_str(&format!("{name}: {v}\n"));
        }
    }
    text.push('\n');
    text.push_str(body.map(str::trim).filter(|b| !b.is_empty()).unwrap_or(m.snippet.as_str()));
    let sha = sha2::Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut participants: Vec<Value> = Vec::new();
    for name in ["From", "To", "Cc"] {
        for p in header(name).split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if !participants.iter().any(|x| x["display_name"] == p) {
                participants.push(json!({ "display_name": p }));
            }
        }
    }
    let mut limitations = vec![json!(
        "Read through the Gmail API (gmail.readonly) with the person's OAuth token, not through a page: acquisition/1 has no \
         method for a provider's API, so acquisition_method says ui_download"
    )];
    if body.is_none() {
        limitations.push(json!("The message's text could not be read; the content holds Gmail's snippet"));
    }
    let mut out = json!({
        "protocol_version": "acquisition/1",
        "evidence_id": crate::jira_record::uuid(),
        "request_id": request_id,
        "execution_id": execution,
        "source": "gmail",
        "source_locator": format!("{day} · {from} · {subject} — https://mail.google.com/mail/u/0/#all/{}", m.id),
        "event_at": event_at,
        "acquired_at": acquired_at,
        "title": subject,
        "participants": participants,
        "project_context": "",
        "content": { "kind": "text", "text": text, "media_type": "text/plain" },
        "content_sha256": sha,
        "acquisition_method": "ui_download",
        "related_entities": [],
        "provenance": {
            "acquirer": "casement",
            "acquirer_version": env!("CARGO_PKG_VERSION"),
            "steps": [
                "Used the person's Google connection sealed in Casement's vault (OAuth, gmail.readonly); no tab was opened".to_owned(),
                format!("Found by Gmail's own search through the API (users.messages.list, q={query})"),
                format!("Read message {} through the API (users.messages.get): its headers and its text as Gmail returned them", m.id),
            ],
        },
        "sensitivity": "internal",
        "completeness": if body.is_some() { "complete" } else { "partial" },
        "limitations": limitations,
    });
    if !from.is_empty() {
        out["author"] = json!({ "display_name": from });
    }
    out
}

fn sweep_gmail(app: &AppHandle, w: &Window, req: &Value, execution: &str) -> Swept {
    let mut out = Swept::default();
    let query = gmail_query(w);
    let (found, left) = match crate::google_command::live_gmail_with_text(app, &query, MAX_ITEMS) {
        Ok(found) => found,
        Err(e) => {
            out.partial.push(format!("the Gmail API answered: {}", e.say()));
            return out;
        }
    };
    if left > 0 {
        out.partial.push(format!("max_items {MAX_ITEMS} reached: {left} more messages in the window"));
    }
    let acquired_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let mut bytes: u64 = 0;
    for (m, body) in &found {
        let record = gmail_record(m, body.as_deref(), req["request_id"].as_str().unwrap_or_default(), execution, &acquired_at, &query);
        bytes = bytes.saturating_add(serde_json::to_vec(&record).map_or(0, |b| b.len() as u64));
        if bytes > MAX_BYTES {
            out.partial.push(format!("max_bytes {MAX_BYTES} reached"));
            break;
        }
        if body.is_none() {
            out.partial.push(format!("message {} kept with its snippet only", m.id));
        }
        out.records.push(record);
    }
    out
}

/// One calendar event as an `acquisition/1` record: when, who, where and what, as Calendar returned it.
fn calendar_record(e: &google::CalendarEvent, request_id: &str, execution: &str, acquired_at: &str, window: &str) -> Value {
    let title =
        if e.summary.trim().is_empty() { "(sem título)".to_owned() } else { e.summary.split_whitespace().collect::<Vec<_>>().join(" ") };
    let start = e.start.text();
    let mut text = format!("Event: {title}\nStart: {start}\nEnd: {}\n", e.end.text());
    let organizer = e.organizer.label();
    if !organizer.is_empty() {
        text.push_str(&format!("Organizer: {organizer}\n"));
    }
    for a in &e.attendees {
        let who = a.label();
        if !who.is_empty() {
            text.push_str(&format!("Attendee: {who}{}\n", a.response.as_deref().map(|r| format!(" ({r})")).unwrap_or_default()));
        }
    }
    for (name, value) in [("Location", &e.location), ("Meet", &e.meet), ("Status", &e.status)] {
        if !value.trim().is_empty() {
            text.push_str(&format!("{name}: {}\n", value.trim()));
        }
    }
    if !e.description.trim().is_empty() {
        text.push('\n');
        text.push_str(e.description.trim());
    }
    let sha = sha2::Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut participants: Vec<Value> = Vec::new();
    for who in std::iter::once(&e.organizer).chain(e.attendees.iter()).map(google::CalendarPerson::label).filter(|w| !w.is_empty()) {
        if !participants.iter().any(|p| p["display_name"] == who) {
            participants.push(json!({ "display_name": who }));
        }
    }
    let event_at = DateTime::parse_from_rfc3339(start)
        .map(|t| t.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Secs, true))
        .ok()
        .or_else(|| (start.len() == 10).then(|| format!("{start}T00:00:00Z")));
    let mut related: Vec<Value> = Vec::new();
    if !e.meet.is_empty() {
        related.push(json!({ "kind": "meeting", "value": e.meet }));
    }
    let mut out = json!({
        "protocol_version": "acquisition/1",
        "evidence_id": crate::jira_record::uuid(),
        "request_id": request_id,
        "execution_id": execution,
        "source": "google_calendar",
        "source_locator": format!("{} · {title} — {}", start.get(..16).unwrap_or(start), e.link),
        "event_at": event_at,
        "acquired_at": acquired_at,
        "title": title,
        "participants": participants,
        "project_context": "",
        "content": { "kind": "text", "text": text, "media_type": "text/plain" },
        "content_sha256": sha,
        "acquisition_method": "ui_download",
        "related_entities": related,
        "provenance": {
            "acquirer": "casement",
            "acquirer_version": env!("CARGO_PKG_VERSION"),
            "steps": [
                "Used the person's Google connection sealed in Casement's vault (OAuth, calendar.events); no tab was opened".to_owned(),
                format!("Listed the primary calendar's events through the API (events.list, singleEvents, {window})"),
                format!("Copied event {} as Calendar returned it", e.id),
            ],
        },
        "sensitivity": "internal",
        "completeness": "complete",
        "limitations": [
            "Read through the Google Calendar API with the person's OAuth token, not through a page: acquisition/1 has no method \
             for a provider's API, so acquisition_method says ui_download"
        ],
    });
    if !organizer.is_empty() {
        out["author"] = json!({ "display_name": organizer });
    }
    out
}

fn sweep_calendar(app: &AppHandle, w: &Window, req: &Value, execution: &str) -> Swept {
    let mut out = Swept::default();
    let (from, to) = (w.from.to_rfc3339_opts(SecondsFormat::Secs, false), w.to.to_rfc3339_opts(SecondsFormat::Secs, false));
    let (events, more) = match crate::google_command::live_calendar_events(app, &from, &to, MAX_ITEMS) {
        Ok(found) => found,
        Err(e) => {
            out.partial.push(format!("the Calendar API answered: {}", e.say()));
            return out;
        }
    };
    if more {
        out.partial.push(format!("max_items {MAX_ITEMS} reached: the window has more events"));
    }
    let acquired_at = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let window = format!("timeMin={from}, timeMax={to}");
    let mut bytes: u64 = 0;
    for e in &events {
        let record = calendar_record(e, req["request_id"].as_str().unwrap_or_default(), execution, &acquired_at, &window);
        bytes = bytes.saturating_add(serde_json::to_vec(&record).map_or(0, |b| b.len() as u64));
        if bytes > MAX_BYTES {
            out.partial.push(format!("max_bytes {MAX_BYTES} reached"));
            break;
        }
        out.records.push(record);
    }
    out
}

fn write(path: &Path, value: &Value) -> Result<(), String> {
    let body = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, body).map_err(|e| format!("{}: {e}", path.display()))
}

/// Sweeps the ticked sources over `from`..`to` (as `action_sources` returned them) and writes the findings.
#[tauri::command]
pub(crate) async fn action_run(label: String, from: String, to: String, sources: Vec<String>, app: AppHandle) -> Result<String, String> {
    let parse = |s: &str| DateTime::parse_from_rfc3339(s).map(|t| t.with_timezone(&Local)).map_err(|e| format!("{s}: {e}"));
    let w = Window { from: parse(&from)?, to: parse(&to)?, label };
    if w.from > w.to {
        return Err("the period starts after it ends".to_owned());
    }
    if sources.is_empty() {
        return Ok("No source was ticked: nothing was swept.".to_owned());
    }
    tauri::async_runtime::spawn_blocking(move || run(&app, &w, &sources)).await.map_err(|e| e.to_string())?
}

fn run(app: &AppHandle, w: &Window, sources: &[String]) -> Result<String, String> {
    let investigation = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let folder = home()?.join("action").join(&investigation);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let (from, to) = (w.from.to_rfc3339_opts(SecondsFormat::Secs, false), w.to.to_rfc3339_opts(SecondsFormat::Secs, false));
    let mut findings = format!("# Hallazgos — /action {}\n\nDe {from} a {to}. Carpeta: `{}`.\n", w.label, folder.display());
    let mut answer = Vec::new();
    for source in sources {
        let Some((application, source, name)) = SOURCES.iter().find(|(_, s, _)| s == source).copied() else {
            answer.push(format!("{source}: not a source of Casement"));
            continue;
        };
        let req = request(source, &investigation, &from, &to);
        write(&folder.join(format!("request-{source}.json")), &req)?;
        let execution = crate::jira_record::uuid();
        let swept = match (application, state(app, application)) {
            ("jira", Ok(Route::Page)) => {
                let (page, site) = jira_page(app)?;
                sweep_jira(&page, &site, w, &req, &execution)
            }
            ("gmail", Ok(Route::Api)) => sweep_gmail(app, w, &req, &execution),
            ("google-calendar", Ok(Route::Api)) => sweep_calendar(app, w, &req, &execution),
            (_, Err(why)) => Swept { partial: vec![why], ..Swept::default() },
            (_, Ok(_)) => Swept { partial: vec!["no reader yet".to_owned()], ..Swept::default() },
        };
        let dir = folder.join(source);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for r in &swept.records {
            write(&dir.join(format!("{}.json", r["evidence_id"].as_str().unwrap_or("record"))), r)?;
        }
        if !swept.rejected.is_empty() {
            write(&dir.join("rejected.json"), &json!(swept.rejected))?;
        }
        let complete = swept.partial.is_empty() && swept.rejected.is_empty();
        let how = if complete { "completo".to_owned() } else { format!("parcial: {}", swept.partial.join("; ")) };
        findings.push_str(&format!(
            "\n## {name} (`{source}`)\n\n{} registros, {} rechazados, {how}.\n\n",
            swept.records.len(),
            swept.rejected.len()
        ));
        for r in &swept.records {
            findings.push_str(&format!("- {}\n", r["source_locator"].as_str().unwrap_or_default()));
        }
        answer.push(format!("{name}: {} registros, {how}", swept.records.len()));
    }
    findings.push_str("\nLos registros no se comprobaron aún contra `evidence-record.v1.schema.json` dentro de Casement; el importador de evidencia los comprueba.\n");
    std::fs::write(folder.join("FINDINGS.md"), findings).map_err(|e| e.to_string())?;
    Ok(format!("/action {}: de {from} a {to}\n{}\nHallazgos: {}", w.label, answer.join("\n"), folder.join("FINDINGS.md").display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, h, 30, 0).single().unwrap()
    }

    #[test]
    fn rolling_periods_end_now() {
        let now = at(2026, 12, 4, 9);
        let w = period("last 15 days", now).unwrap();
        assert_eq!((w.from, w.to), (now - Duration::days(15), now));
        assert_eq!(period("Last 2 Weeks", now).unwrap().from, now - Duration::days(14));
        assert_eq!(period("last week", now).unwrap().from, now - Duration::days(7));
        assert_eq!(period("last month", now).unwrap().from, now - Duration::days(30));
        assert_eq!(period("últimos 15 días", now).unwrap().from, now - Duration::days(15));
        assert_eq!(period("última semana", now).unwrap().from, now - Duration::days(7));
        assert_eq!(period("último mês", now).unwrap().from, now - Duration::days(30));
    }

    #[test]
    fn today_and_yesterday_are_calendar_days() {
        let now = at(2026, 12, 4, 9);
        let today = Local.with_ymd_and_hms(2026, 12, 4, 0, 0, 0).single().unwrap();
        assert_eq!(period("today", now).unwrap(), Window { from: today, to: now, label: "today".into() });
        let y = period("ayer", now).unwrap();
        assert_eq!((y.from, y.to), (Local.with_ymd_and_hms(2026, 12, 3, 0, 0, 0).single().unwrap(), today));
    }

    #[test]
    fn edges_and_what_is_not_a_period() {
        let now = at(2026, 12, 4, 9);
        assert!(period("last 1 day", now).is_some());
        assert!(period("last 366 days", now).is_some());
        assert!(period("last 367 days", now).is_none());
        assert!(period("last 0 days", now).is_none());
        assert!(period("last 52 weeks", now).is_some());
        assert!(period("last 53 weeks", now).is_none());
        assert!(period("last -3 days", now).is_none());
        for no in ["", " ", "last", "last days", "last 15", "15 days", "next week", "last 15 years"] {
            assert!(period(no, now).is_none(), "{no:?}");
        }
    }

    #[test]
    fn the_request_carries_every_field_the_schema_requires() {
        let r = request("google_calendar", "20261204T120000Z", "a", "b");
        for field in [
            "protocol_version",
            "request_id",
            "investigation_id",
            "source",
            "objective",
            "natural_language_instruction",
            "time_range",
            "allowed_actions",
            "execution_limits",
        ] {
            assert!(!r[field].is_null(), "{field}");
        }
        assert_eq!(r["time_range"]["basis"], "event");
        assert_eq!(request("jira", "x", "a", "b")["time_range"]["basis"], "source_activity");
        assert_eq!(r["execution_limits"]["max_bytes"], MAX_BYTES);
    }

    #[test]
    fn the_gmail_query_is_the_window_in_epoch_seconds() {
        let w = Window { from: at(2026, 11, 19, 13), to: at(2026, 12, 4, 13), label: "x".into() };
        assert_eq!(gmail_query(&w), format!("after:{} before:{}", at(2026, 11, 19, 13).timestamp(), at(2026, 12, 4, 13).timestamp()));
        assert!(!gmail_query(&w).contains('/'), "a date form would be read as a day, not an instant");
    }

    fn mail(snippet: &str) -> google::GmailMeta {
        google::GmailMeta {
            id: "18c0ffee".into(),
            received_ms: 1_796_400_000_000,
            snippet: snippet.into(),
            headers: [
                ("From", "Ana <ana@example.test>"),
                ("To", "b@example.test, c@example.test"),
                ("Subject", "Fatura\n de novembro"),
                ("Date", "Thu, 4 Dec 2026"),
            ]
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect(),
        }
    }

    #[test]
    fn a_gmail_message_becomes_a_record_with_every_field_and_its_text() {
        let r = gmail_record(&mail("snip"), Some("  corpo da mensagem \n"), "req", "exe", "2026-12-04T17:00:00Z", "after:1 before:2");
        for field in [
            "protocol_version",
            "evidence_id",
            "request_id",
            "execution_id",
            "source",
            "source_locator",
            "acquired_at",
            "title",
            "content",
            "content_sha256",
            "acquisition_method",
            "provenance",
            "sensitivity",
            "completeness",
            "limitations",
        ] {
            assert!(!r[field].is_null(), "{field}");
        }
        assert_eq!(r["source"], "gmail");
        assert_eq!(r["title"], "Fatura de novembro", "a folded header is one line");
        assert_eq!(r["completeness"], "complete");
        assert_eq!(r["author"]["display_name"], "Ana <ana@example.test>");
        assert_eq!(r["participants"].as_array().map(Vec::len), Some(3));
        assert!(r["source_locator"].as_str().is_some_and(|l| l.ends_with("#all/18c0ffee")));
        let text = r["content"]["text"].as_str().unwrap_or_default();
        assert!(text.starts_with("Date: Thu, 4 Dec 2026\nFrom: Ana"));
        assert!(text.ends_with("\n\ncorpo da mensagem"));
        assert_eq!(r["content_sha256"].as_str().map(str::len), Some(64));
        assert!(r["provenance"]["steps"][1].as_str().is_some_and(|s| s.contains("after:1 before:2")));
    }

    #[test]
    fn a_message_without_its_text_keeps_the_snippet_and_says_so() {
        let r = gmail_record(&mail("o resumo"), None, "req", "exe", "t", "q");
        assert_eq!(r["completeness"], "partial");
        assert!(r["content"]["text"].as_str().is_some_and(|t| t.ends_with("\n\no resumo")));
        assert_eq!(r["limitations"].as_array().map(Vec::len), Some(2));
        let empty = gmail_record(&mail("o resumo"), Some("   "), "req", "exe", "t", "q");
        assert!(empty["content"]["text"].as_str().is_some_and(|t| t.ends_with("\n\no resumo")), "an empty text falls back to the snippet");
    }

    #[test]
    fn gmail_and_calendar_have_an_api_reader_and_chat_goes_through_its_tab() {
        assert_eq!(api_scope("gmail"), Some("gmail.readonly"));
        assert_eq!(api_scope("google-calendar"), Some("calendar.events"));
        for other in ["google-chat", "jira", "google_calendar", ""] {
            assert_eq!(api_scope(other), None, "{other}");
        }
    }

    fn event(json: &str) -> google::CalendarEvent {
        serde_json::from_str(json).unwrap_or_default()
    }

    #[test]
    fn a_calendar_event_becomes_a_record_with_its_time_people_and_meeting() {
        let e = event(
            r#"{"id":"e1","status":"confirmed","htmlLink":"https://www.google.com/calendar/event?eid=x","summary":"Daily  do\ntime","description":" pauta ","start":{"dateTime":"2026-12-01T09:00:00-03:00"},"end":{"dateTime":"2026-12-01T09:15:00-03:00"},"organizer":{"email":"a@example.test","displayName":"Ana"},"attendees":[{"email":"a@example.test","displayName":"Ana","responseStatus":"accepted"},{"email":"b@example.test","responseStatus":"needsAction"}],"hangoutLink":"https://meet.google.com/abc-defg-hij"}"#,
        );
        let r = calendar_record(&e, "req", "exe", "2026-12-04T17:00:00Z", "timeMin=a, timeMax=b");
        for field in [
            "protocol_version",
            "evidence_id",
            "request_id",
            "execution_id",
            "source",
            "source_locator",
            "acquired_at",
            "title",
            "content",
            "content_sha256",
            "acquisition_method",
            "provenance",
            "sensitivity",
            "completeness",
            "limitations",
        ] {
            assert!(!r[field].is_null(), "{field}");
        }
        assert_eq!(r["source"], "google_calendar");
        assert_eq!(r["title"], "Daily do time");
        assert_eq!(r["event_at"], "2026-12-01T12:00:00Z", "the start, in UTC");
        assert_eq!(r["author"]["display_name"], "Ana <a@example.test>");
        assert_eq!(r["participants"].as_array().map(Vec::len), Some(2), "the organizer who also attends is one participant");
        assert_eq!(r["related_entities"][0]["value"], "https://meet.google.com/abc-defg-hij");
        assert_eq!(r["source_locator"], "2026-12-01T09:00 · Daily do time — https://www.google.com/calendar/event?eid=x");
        let text = r["content"]["text"].as_str().unwrap_or_default();
        assert!(text.contains("Attendee: b@example.test (needsAction)\n") && text.ends_with("\n\npauta"), "{text}");
    }

    #[test]
    fn an_all_day_event_and_an_event_with_nothing_but_an_id() {
        let r = calendar_record(
            &event(r#"{"id":"e2","summary":"Feriado","start":{"date":"2026-12-25"},"end":{"date":"2026-12-26"}}"#),
            "r",
            "x",
            "t",
            "w",
        );
        assert_eq!(r["event_at"], "2026-12-25T00:00:00Z");
        assert!(r["source_locator"].as_str().is_some_and(|l| l.starts_with("2026-12-25 · Feriado")));
        let bare = calendar_record(&event(r#"{"id":"e3"}"#), "r", "x", "t", "w");
        assert_eq!(bare["title"], "(sem título)");
        assert!(bare["event_at"].is_null());
        assert!(bare.get("author").is_none());
        assert_eq!(bare["participants"].as_array().map(Vec::len), Some(0));
    }
}
