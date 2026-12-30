//! Lumi and the person's mail: live Gmail search through Google OAuth, with the Takeout store kept as an explicit offline path.
//!
//! Two things go into the turn: the read tool [`MAIL_SEARCH`], which searches the live Gmail API through the account in the vault,
//! and the specialist [`specialist`], which tells Lumi how to use it and how to distinguish it from the local Takeout archive. The specialist
//! joins a turn whose message speaks of mail, of Takeout or of employment (its keywords), as the library routes them
//! (`lumi::turn::instruction::route_specialists`).
//!
//! The tool reads the person's own mail, written by other people: its result is untrusted and it draws a reading list.

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use google::{GmailMeta, GoogleError};
use lumi::host::presence::{ReadItem, ReadingDeclaration, ReadingResult};
use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use lumi::turn::instruction::Specialist;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tauri::AppHandle;

/// The tool's name.
pub(crate) const MAIL_SEARCH: &str = "mail_search";
pub(crate) const MAIL_READ: &str = "mail_read";
/// Messages a call returns when it asks no number, and the most it may ask.
const DEFAULT: u32 = 15;
const MAX: u32 = 40;
const LISTED: &str = "listed";
/// The characters of a message's excerpt the model receives.
const EXCERPT: usize = 400;
const READ_MAX_CHARS: usize = 12_000;
const SEARCH_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(15);
/// The searches kept for [`SEARCH_CACHE_TTL`].
type SearchCache = BTreeMap<(u64, String, usize), (Instant, Vec<GmailMeta>, usize)>;
static SEARCH_CACHE: OnceLock<Mutex<SearchCache>> = OnceLock::new();

/// Canonicalise job URLs before a message body reaches Lumi. LinkedIn alert URLs
/// often contain tracking parameters and may use the `/comm/` route; neither is
/// needed to open the posting.
fn canonicalize_linkedin_job_urls(body: &str) -> String {
    body.split_inclusive(char::is_whitespace)
        .map(|part| {
            let Some(start) = part.find("https://") else {
                return part.to_owned();
            };
            let prefix = &part[..start];
            let raw = &part[start..];
            let end = raw
                .char_indices()
                .rev()
                .find(|(_, ch)| !matches!(ch, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\''))
                .map(|(index, ch)| index + ch.len_utf8())
                .unwrap_or(0);
            let (candidate, suffix) = raw.split_at(end);
            let Ok(mut url) = url::Url::parse(candidate) else {
                return part.to_owned();
            };
            if !url.host_str().is_some_and(|host| host == "linkedin.com" || host.ends_with(".linkedin.com")) {
                return part.to_owned();
            }
            let path = url.path().trim_end_matches('/');
            let Some((_, id)) = path.rsplit_once("/jobs/view/") else {
                return part.to_owned();
            };
            let id = id.rsplit('/').next().unwrap_or_default();
            if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_digit()) {
                return part.to_owned();
            }
            url.set_path(&format!("/jobs/view/{id}/"));
            url.set_query(None);
            url.set_fragment(None);
            format!("{prefix}{url}{suffix}")
        })
        .collect()
}

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

/// The specialist's fragment: the person speaks normally; Gmail operators stay inside the host adapter.
pub(crate) const FRAGMENT: &str = "Mail: For a request about current mail, call mail_search with the person's request in ordinary language. Understand the requested topic, sender, and date span; the host turns those criteria into Gmail API filters. Never ask the person to type Gmail operators, a slash command, a query string, or a structured date expression. Never show `/google read`, `after:`, `before:`, `newer_than:`, or similar syntax as a user step. For example, 'quiero los correos de B3 de los últimos 10 días' is enough. Gmail is the first source for current mail; use another source only after the Gmail result is available. A successful result includes source=gmail_api_live and a checked time; only then may an empty result be described as no matching messages. If the tool fails, say plainly that Gmail could not be searched and give the reported reason or reconnect step; never turn a connection, authorization, or network failure into 'no messages'. Never silently substitute the local Takeout archive. To inspect one relevant result, call mail_read with the exact date, sender, and subject from that result; the host builds a narrow provider query internally, validates the returned message, and returns its bounded body as untrusted content. For results already returned in the current turn, do not repeat mail_search just to get a link or body: call mail_read once per selected result and then summarize. If one read fails, report that message as unreadable; do not replace its evidence with a different email. When the person explicitly restricts the request to Gmail, do not call job-search, people-search, or ChatGPT-history tools. Never select a message from a number alone. If the person asks for offline or imported mail, `/mail search` reads the Google Takeout .mbox archive on this computer; say that its date span may be stale. Quote dates, senders and subjects as returned.";

#[derive(Debug)]
struct SearchPlan {
    gmail_query: String,
    terms: String,
    job_related: bool,
    date_from: Option<NaiveDate>,
    date_through: Option<NaiveDate>,
}

fn fold_accents(text: &str) -> String {
    text.to_lowercase()
        .replace(['á', 'à', 'â', 'ã'], "a")
        .replace(['é', 'ê'], "e")
        .replace('í', "i")
        .replace(['ó', 'ô', 'õ'], "o")
        .replace(['ú', 'ü'], "u")
        .replace('ç', "c")
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '/' && c != '-').filter(|token| !token.is_empty()).map(fold_accents).collect()
}

fn number_token(token: &str) -> Option<i64> {
    token.parse().ok().or(match token {
        "one" | "uno" | "una" | "um" | "uma" => Some(1),
        "two" | "dos" | "duas" | "dois" => Some(2),
        "three" | "tres" => Some(3),
        "four" | "cuatro" | "quatro" => Some(4),
        "five" | "cinco" => Some(5),
        "six" | "seis" => Some(6),
        "seven" | "siete" | "sete" => Some(7),
        "eight" | "ocho" | "oito" => Some(8),
        "nine" | "nueve" | "nove" => Some(9),
        "ten" | "diez" | "dez" => Some(10),
        "eleven" | "once" => Some(11),
        "twelve" | "doce" => Some(12),
        "thirteen" | "trece" | "treze" => Some(13),
        "fourteen" | "catorce" | "quatorze" => Some(14),
        "fifteen" | "quince" | "quinze" => Some(15),
        "sixteen" | "dieciseis" | "dezesseis" => Some(16),
        "seventeen" | "diecisiete" | "dezessete" => Some(17),
        "eighteen" | "dieciocho" | "dezoito" => Some(18),
        "nineteen" | "diecinueve" | "dezenove" => Some(19),
        "twenty" | "veinte" | "vinte" => Some(20),
        "thirty" | "treinta" | "trinta" => Some(30),
        _ => None,
    })
}

fn month_number(token: &str) -> Option<u32> {
    match token {
        "january" | "enero" | "janeiro" => Some(1),
        "february" | "febrero" | "fevereiro" => Some(2),
        "march" | "marzo" | "marco" => Some(3),
        "april" | "abril" => Some(4),
        "may" | "mayo" | "maio" => Some(5),
        "june" | "junio" | "junho" => Some(6),
        "july" | "julio" | "julho" => Some(7),
        "august" | "agosto" => Some(8),
        "september" | "septiembre" | "setiembre" | "setembro" => Some(9),
        "october" | "octubre" | "outubro" => Some(10),
        "november" | "noviembre" | "novembro" => Some(11),
        "december" | "diciembre" | "dezembro" => Some(12),
        _ => None,
    }
}

fn numeric_date(token: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(token, "%Y-%m-%d")
        .ok()
        .or_else(|| NaiveDate::parse_from_str(token, "%d/%m/%Y").ok())
        .or_else(|| NaiveDate::parse_from_str(token, "%d-%m-%Y").ok())
        .or_else(|| {
            let (day, month) = token.split_once('/')?;
            NaiveDate::from_ymd_opt(Local::now().year(), month.parse().ok()?, day.parse().ok()?)
        })
}

fn named_date(tokens: &[String], index: usize, year: i32) -> Option<(NaiveDate, usize)> {
    let month_first = month_number(tokens.get(index)?.as_str());
    let (day, month, year_at) = if let Some(month) = month_first {
        let day = number_token(tokens.get(index + 1)?.as_str())?;
        (day, month, index + 2)
    } else {
        let day = number_token(tokens.get(index)?.as_str())?;
        if !(1..=31).contains(&day) {
            return None;
        }
        let mut month_at = index + 1;
        if tokens.get(month_at).is_some_and(|t| t == "de" || t == "of") {
            month_at += 1;
        }
        let month = month_number(tokens.get(month_at)?.as_str())?;
        (day, month, month_at + 1)
    };
    let date_year = if tokens.get(year_at).is_some_and(|t| t == "de" || t == "of") { year_at + 1 } else { year_at };
    let parsed_year = tokens
        .get(date_year)
        .and_then(|token| token.parse::<i32>().ok())
        .filter(|candidate| (1900..=2200).contains(candidate))
        .unwrap_or(year);
    let used = if parsed_year == year && tokens.get(date_year).and_then(|t| t.parse::<i32>().ok()).is_none() {
        year_at.saturating_sub(index).max(1)
    } else {
        date_year.saturating_sub(index) + 1
    };
    NaiveDate::from_ymd_opt(parsed_year, month, day as u32).map(|date| (date, used))
}

fn relative_days(tokens: &[String]) -> Option<(i64, Vec<usize>)> {
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.as_str(), "last" | "past" | "recent" | "ultimos" | "ultimas" | "ultimo" | "ultima") {
            continue;
        }
        for number_at in index + 1..tokens.len().min(index + 4) {
            let Some(count) = number_token(&tokens[number_at]) else { continue };
            if !(1..=730).contains(&count) {
                continue;
            }
            let unit_at = number_at + 1;
            let Some(unit) = tokens.get(unit_at).map(String::as_str) else { continue };
            let days = match unit {
                "day" | "days" | "dia" | "dias" => count,
                "week" | "weeks" | "semana" | "semanas" => count * 7,
                "month" | "months" | "mes" | "meses" => count * 30,
                _ => continue,
            };
            if (1..=730).contains(&days) {
                return Some((days, vec![index, number_at, unit_at]));
            }
        }
    }
    None
}

fn gmail_operator_query(request: &str) -> bool {
    ["after:", "before:", "newer_than:", "older_than:", "from:", "to:", "subject:", "has:", "is:"]
        .iter()
        .any(|operator| request.to_ascii_lowercase().contains(operator))
}

fn interpret_search_request(request: &str) -> Result<SearchPlan, ToolError> {
    let request = request.trim();
    if request.is_empty() {
        return Err(ToolError::reason(
            "gmail.no_query",
            "Dime qué correos buscas en lenguaje normal, por ejemplo: «mensajes sobre vacantes de B3 de los últimos 10 días».",
        ));
    }
    if gmail_operator_query(request) {
        return Ok(SearchPlan {
            gmail_query: request.to_owned(),
            terms: request.to_owned(),
            job_related: false,
            date_from: None,
            date_through: None,
        });
    }

    // A person may put reporting instructions after the search intent (for
    // example, "search these messages; group repeated alerts by opening").
    // Those instructions belong to Lumi's answer, not to Gmail's AND terms.
    // Build the provider filter from the first sentence/clause boundary while
    // keeping the full request in the tool result for the model.
    let mut intent_end = request.len();
    for boundary in [". ", "! ", "? ", "; ", "\n"] {
        if let Some(index) = request.find(boundary) {
            intent_end = intent_end.min(index);
        }
    }
    let search_intent = request[..intent_end].trim();
    let words = tokens(search_intent);
    let today = Local::now().date_naive();
    let job_related = words.iter().any(|word| {
        matches!(
            word.as_str(),
            "vacante"
                | "vacantes"
                | "vacancy"
                | "vacancies"
                | "vaga"
                | "vagas"
                | "job"
                | "jobs"
                | "hiring"
                | "emprego"
                | "empregos"
                | "oportunidad"
                | "oportunidades"
        )
    });
    let mut consumed = std::collections::BTreeSet::new();
    let relative = relative_days(&words);
    let mut dates = Vec::new();
    for (index, token) in words.iter().enumerate() {
        if let Some(date) = numeric_date(token) {
            dates.push(date);
            consumed.insert(index);
            continue;
        }
        if let Some((date, used)) = named_date(&words, index, today.year()) {
            dates.push(date);
            for used_index in index..index + used {
                consumed.insert(used_index);
            }
        }
    }
    if let Some((_, indices)) = &relative {
        consumed.extend(indices.iter().copied());
    }

    let (date_from, date_through) = if dates.len() >= 2 {
        let first = dates[0];
        let mut last = dates[1];
        if last < first && words.iter().any(|word| matches!(word.as_str(), "from" | "to" | "through" | "desde" | "hasta" | "entre" | "al"))
        {
            last = NaiveDate::from_ymd_opt(last.year() + 1, last.month(), last.day()).unwrap_or(last);
        }
        if last < first {
            return Err(ToolError::reason(
                "gmail.invalid_date_range",
                "El rango de fechas termina antes de empezar. Dime las fechas otra vez en lenguaje normal.",
            ));
        }
        (Some(first), Some(last))
    } else if let Some(date) = dates.first().copied() {
        (Some(date), Some(date))
    } else if let Some((days, _)) = relative {
        (today.checked_sub_signed(Duration::days(days - 1)), Some(today))
    } else {
        (None, None)
    };

    let ignored = [
        "i",
        "a",
        "about",
        "acerca",
        "al",
        "an",
        "and",
        "as",
        "at",
        "busca",
        "buscar",
        "buscame",
        "con",
        "correio",
        "correo",
        "correos",
        "correos",
        "de",
        "del",
        "do",
        "dos",
        "das",
        "email",
        "emails",
        "e-mail",
        "e-mails",
        "find",
        "for",
        "from",
        "gmail",
        "los",
        "las",
        "la",
        "me",
        "mensagem",
        "mensagens",
        "mensaje",
        "mensajes",
        "mail",
        "mails",
        "messages",
        "my",
        "necesito",
        "relacionen",
        "relacionan",
        "relacionados",
        "relacionadas",
        "related",
        "mentioned",
        "mentioning",
        "mencionen",
        "menciona",
        "mencionan",
        "containing",
        "sean",
        "son",
        "seja",
        "sejam",
        "are",
        "is",
        "vacante",
        "vacantes",
        "vacancy",
        "vacancies",
        "vaga",
        "vagas",
        "job",
        "jobs",
        "hiring",
        "emprego",
        "empregos",
        "oportunidad",
        "oportunidades",
        "of",
        "os",
        "para",
        "por",
        "que",
        "quiero",
        "quiere",
        "search",
        "sobre",
        "the",
        "to",
        "un",
        "una",
        "unas",
        "unos",
        "with",
        "y",
        "and",
        "between",
        "from",
        "through",
        "hasta",
        "desde",
        "entre",
        "ultimos",
        "ultimas",
        "ultimo",
        "ultima",
        "last",
        "past",
        "recent",
        "day",
        "days",
        "dia",
        "dias",
        "week",
        "weeks",
        "semana",
        "semanas",
        "month",
        "months",
        "mes",
        "meses",
        "janeiro",
        "fevereiro",
        "marco",
        "abril",
        "maio",
        "junho",
        "julho",
        "agosto",
        "setembro",
        "outubro",
        "novembro",
        "dezembro",
        "enero",
        "febrero",
        "marzo",
        "mayo",
        "junio",
        "julio",
        "septiembre",
        "octubre",
        "diciembre",
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
        "of",
        "de",
        "y",
        "e",
    ];
    let terms = words
        .iter()
        .enumerate()
        .filter(|(index, word)| !consumed.contains(index) && !ignored.contains(&word.as_str()))
        .map(|(_, word)| word.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if terms.is_empty() && date_from.is_none() && !job_related {
        return Err(ToolError::reason(
            "gmail.uninterpretable_request",
            "No pude extraer el tema de búsqueda. Dime qué correos buscas con palabras normales; no hace falta escribir filtros de Gmail.",
        ));
    }
    let mut filters = Vec::new();
    if !terms.is_empty() {
        filters.push(terms.clone());
    }
    if job_related {
        filters
            .push("{vacante vacantes vacancy vacancies vaga vagas job jobs hiring emprego empregos oportunidade oportunidades}".to_owned());
    }
    if let (Some(from), Some(through)) = (date_from, date_through) {
        let before = through.succ_opt().unwrap_or(through);
        filters.push(format!("after:{}", from.format("%Y/%m/%d")));
        filters.push(format!("before:{}", before.format("%Y/%m/%d")));
    }
    Ok(SearchPlan { gmail_query: filters.join(" "), terms, job_related, date_from, date_through })
}

/// The specialist that carries the fragment into a turn about mail.
pub(crate) fn specialist() -> Specialist {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    Specialist {
        id: "mail".into(),
        competencies: words(&[
            "the person's live Gmail account",
            "searching employment mail through Gmail",
            "the offline Google Takeout archive",
        ]),
        reads: words(&[MAIL_SEARCH, MAIL_READ]),
        routes: Vec::new(),
        keywords: words(&[
            "mail",
            "email",
            "e-mail",
            "emails",
            "gmail",
            "inbox",
            "correo",
            "correos",
            "correio",
            "takeout",
            "sync",
            "sincronizar",
            "recruiter",
            "reclutador",
            "recrutador",
            "interview",
            "entrevista",
            "application",
            "candidatura",
            "postulación",
            "offer",
            "oferta",
            "proposta",
            "empleo",
            "emprego",
            "job",
            "jobs",
            "vaga",
            "rejection",
            "rechazo",
        ]),
        fragment: FRAGMENT.to_owned(),
    }
}

/// The tool's row and its operation's row in the host registry.
pub(crate) fn declare(registry: &mut Registry) {
    for (name, en, pt) in
        [(MAIL_SEARCH, "Searching your mail", "Buscando no seu e-mail"), (MAIL_READ, "Reading one email", "Lendo um e-mail")]
    {
        registry.tools.push(Tool {
            name: name.into(),
            kind: ToolKind::Read,
            effect: None,
            pin_required: false,
            kinds: vec!["mail".into()],
            scope: "page".into(),
            labels: labels(en, pt),
            card_title: None,
            self_check: false,
        });
        registry.operations.push(Operation {
            name: name.into(),
            mutates: false,
            outward: false,
            impact: Impact::Low,
            title: labels(en, pt),
            sets_only_profile_keys: false,
        });
    }
}

fn google_error(error: GoogleError) -> ToolError {
    let (code, detail) = match error {
        GoogleError::NoClient => ("gmail.not_configured", "Live Gmail search is not configured. Run `/google cliente`, then `/google conectar`.".to_owned()),
        GoogleError::NoToken => ("gmail.disconnected", "Live Gmail search is disconnected. Run `/google conectar` before searching.".to_owned()),
        GoogleError::Expired | GoogleError::Unauthorized => (
            "gmail.disconnected",
            "Google refused the Gmail connection, which may have expired or been revoked. Run `/google conectar` and retry the search.".to_owned(),
        ),
        GoogleError::Network(_) => ("gmail.network_unreachable", "Could not reach Google's Gmail API. Check the internet connection and retry; no mail search was completed.".to_owned()),
        GoogleError::Forbidden => (
            "gmail.permission_denied",
            "Google denied Gmail API access. Check that the Gmail API is enabled and the account granted gmail.readonly; then run `/google conectar`.".to_owned(),
        ),
        GoogleError::RateLimited => (
            "gmail.rate_limited",
            "Google asked to slow down (its per-user rate limit) and kept refusing after five waits. Retry the search in a few minutes; nothing needs to be enabled.".to_owned(),
        ),
        other => ("gmail.api_failed", format!("The live Gmail API search failed: {}", other.say())),
    };
    ToolError::reason(code, &detail)
}

/// Coalesce duplicate model tool calls for the same query in one Lumi context.
/// Results stay in memory for at most 15 seconds and are never shared between contexts.
fn search_live_once(app: &AppHandle, context_id: u64, query: &str, limit: usize) -> Result<(Vec<GmailMeta>, usize), GoogleError> {
    let cache = SEARCH_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let key = (context_id, query.to_owned(), limit);
    if let Ok(mut cache) = cache.lock() {
        let now = Instant::now();
        cache.retain(|_, (created, _, _)| now.duration_since(*created) < SEARCH_CACHE_TTL);
        if let Some((_, hits, more)) = cache.get(&key) {
            return Ok((hits.clone(), *more));
        }
    }
    let result = crate::google_command::live_gmail_search(app, query, limit)?;
    if let Ok(mut cache) = cache.lock() {
        if cache.len() >= 64 {
            if let Some(oldest) = cache.iter().min_by_key(|(_, (created, _, _))| *created).map(|(key, _)| key.clone()) {
                cache.remove(&oldest);
            }
        }
        cache.insert(key, (Instant::now(), result.0.clone(), result.1));
    }
    Ok(result)
}

/// What one call answers: a live Google API result, plus the content-free reading list.
pub(crate) fn answer(app: &AppHandle, args: &Value, context_id: u64) -> Result<ReadOutput, ToolError> {
    let query = args["query"].as_str().map(str::trim).unwrap_or_default();
    if query.is_empty() {
        return Err(ToolError::reason(
            "gmail.no_query",
            "Say which messages you want in ordinary language, including a topic or date range if useful.",
        ));
    }
    let limit = args["limit"].as_u64().map_or(DEFAULT, |n| u32::try_from(n).unwrap_or(MAX).clamp(1, MAX));
    let plan = interpret_search_request(query)?;
    let (hits, more) = search_live_once(app, context_id, &plan.gmail_query, limit as usize).map_err(google_error)?;
    let checked_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let day = |at: i64| chrono::Utc.timestamp_millis_opt(at).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    let messages: Vec<Value> = hits
        .iter()
        .map(|h| {
            let from = h.header("From").unwrap_or("(missing sender)");
            let subject = h.header("Subject").unwrap_or("(missing subject)");
            let excerpt: String = h.snippet.chars().take(EXCERPT).collect();
            let mut message = json!({ "date": day(h.received_ms), "from": from, "subject": subject, "excerpt": excerpt });
            // The sender's words, checked before the model reads them (`guard.rs`).
            for name in ["from", "subject", "excerpt"] {
                crate::guard::field(&mut message, name);
            }
            let said = |name: &str| message[name].as_str().unwrap_or_default().to_owned();
            let source = crate::sources::Source::kept("email", said("subject"), said("from"));
            crate::sources::note(&mut message, source);
            message
        })
        .collect();
    let json = json!({
        "request": query,
        "interpreted": {
            "terms": plan.terms,
            "job_related": plan.job_related,
            "date_from": plan.date_from.map(|date| date.format("%Y-%m-%d").to_string()),
            "date_through": plan.date_through.map(|date| date.format("%Y-%m-%d").to_string()),
        },
        "source": "gmail_api_live",
        "checked_at_utc": checked_at,
        "returned": messages.len(),
        "more": more,
        "messages": messages,
    });
    let reading = ReadingResult {
        search: BTreeMap::from([("query".to_owned(), query.to_owned())]),
        found: hits.len() as u64,
        items: hits
            .iter()
            .map(|h| ReadItem {
                fields: BTreeMap::from([
                    ("subject".to_owned(), h.header("Subject").unwrap_or("(missing subject)").to_owned()),
                    ("from".to_owned(), h.header("From").unwrap_or("(missing sender)").to_owned()),
                ]),
                outcome: Some(LISTED.to_owned()),
            })
            .collect(),
        from_copy_at: None,
    };
    Ok(ReadOutput::new(json, &["mail"]).reading(reading))
}

/// Reads one result selected by its natural-language subject, sender, and date reference.
pub(crate) fn answer_read(app: &AppHandle, args: &Value) -> Result<ReadOutput, ToolError> {
    let date_text = args["date"].as_str().map(str::trim).unwrap_or_default();
    let sender = args["sender"].as_str().map(str::trim).unwrap_or_default();
    let subject = args["subject"].as_str().map(str::trim).unwrap_or_default();
    if date_text.is_empty() || subject.is_empty() {
        return Err(ToolError::reason(
            "gmail.no_message_reference",
            "Read a search result by passing its returned date and subject; include its sender when available.",
        ));
    }
    let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d")
        .map_err(|_| ToolError::reason("gmail.invalid_message_date", "Use the message date returned by mail_search."))?;
    let ignored = [
        "a",
        "about",
        "alert",
        "alerts",
        "and",
        "de",
        "del",
        "do",
        "dos",
        "the",
        "is",
        "at",
        "for",
        "from",
        "job",
        "jobs",
        "hiring",
        "linkedin",
        "vacante",
        "vacantes",
        "vaga",
        "vagas",
        "vacancy",
        "vacancies",
        "emprego",
        "empregos",
        "oportunidad",
        "oportunidades",
    ];
    let subject_terms = tokens(subject)
        .into_iter()
        .filter(|term| term.chars().any(char::is_alphanumeric))
        .filter(|term| !ignored.contains(&term.as_str()))
        .collect::<Vec<_>>();
    let sender_terms = tokens(sender)
        .into_iter()
        .filter(|term| term.chars().any(char::is_alphanumeric))
        .filter(|term| !ignored.contains(&term.as_str()))
        .collect::<Vec<_>>();
    if subject_terms.is_empty() {
        return Err(ToolError::reason("gmail.no_message_terms", "The returned subject did not contain searchable identifying terms."));
    }
    let before = date.succ_opt().unwrap_or(date);
    let escaped_subject = subject.replace('\\', "\\\\").replace('"', "\\\"");
    let mut filters = vec![
        format!("after:{}", date.format("%Y/%m/%d")),
        format!("before:{}", before.format("%Y/%m/%d")),
        format!("subject:\"{escaped_subject}\""),
    ];
    let sender_email = sender
        .split_once('<')
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(email, _)| email.trim())
        .filter(|email| !email.is_empty() && email.chars().all(|c| c.is_ascii_alphanumeric() || ".@_+-".contains(c)));
    if let Some(email) = sender_email {
        filters.push(format!("from:{email}"));
    }
    let query = filters.join(" ");
    let (message, body) = crate::google_command::live_gmail_newest(app, &query)
        .map_err(google_error)?
        .ok_or_else(|| ToolError::reason("gmail.message_not_found", "Gmail completed the read search but found no matching message."))?;
    let day = chrono::Utc.timestamp_millis_opt(message.received_ms).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    let body = canonicalize_linkedin_job_urls(&body);
    let body_chars = body.chars().collect::<Vec<_>>();
    let truncated = body_chars.len() > READ_MAX_CHARS;
    let body = body_chars.into_iter().take(READ_MAX_CHARS).collect::<String>();
    let from = message.header("From").unwrap_or("(missing sender)");
    let returned_subject = message.header("Subject").unwrap_or("(missing subject)");
    let returned_subject_terms: std::collections::BTreeSet<_> =
        tokens(returned_subject).into_iter().filter(|term| term.chars().any(char::is_alphanumeric)).collect();
    let sender_matches = sender_email.is_none_or(|email| from.to_ascii_lowercase().contains(&email.to_ascii_lowercase()));
    if day != date_text
        || !sender_matches
        || !subject_terms
            .iter()
            .filter(|term| term.len() > 2 || term.chars().any(char::is_numeric))
            .all(|term| returned_subject_terms.contains(term))
    {
        return Err(ToolError::reason(
            "gmail.message_reference_mismatch",
            "Gmail's newest match did not match the selected result's date and subject; no body was returned.",
        ));
    }
    let checked_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut json = json!({
        "request": { "date": date_text, "sender": sender, "subject": subject },
        "interpreted": {
            "subject_terms": subject_terms,
            "sender_terms": sender_terms,
            "date": date_text,
        },
        "source": "gmail_api_live",
        "checked_at_utc": checked_at,
        "message": {
            "date": day,
            "from": from,
            "subject": returned_subject,
            "body": body,
            "truncated": truncated,
        },
    });
    // The sender's words, checked before the model reads them (`guard.rs`); the reading list keeps what Gmail returned.
    for name in ["from", "subject", "body"] {
        crate::guard::field(&mut json["message"], name);
    }
    let said = |name: &str| json["message"][name].as_str().unwrap_or_default().to_owned();
    let source = crate::sources::Source::kept("email", said("subject"), said("from"));
    crate::sources::note(&mut json, source);
    let reading = ReadingResult {
        search: BTreeMap::from([("query".to_owned(), format!("{date_text} {sender} {subject}"))]),
        found: 1,
        items: vec![ReadItem {
            fields: BTreeMap::from([("subject".to_owned(), returned_subject.to_owned()), ("from".to_owned(), from.to_owned())]),
            outcome: Some(LISTED.to_owned()),
        }],
        from_copy_at: None,
    };
    Ok(ReadOutput::new(json, &["mail"]).reading(reading))
}

/// The catalogue entry: the live Google connection in the vault backs it.
pub(crate) fn entry(app: AppHandle) -> Entry {
    let declaration = ReadingDeclaration {
        reads_personal_data: true,
        item_fields: vec!["subject".into(), "from".into()],
        outcomes: vec![LISTED.to_owned()],
        search_sentence: labels("Searched your mail for {query}", "Buscou no seu e-mail por {query}"),
    };
    Entry::read(
        MAIL_SEARCH,
        "Searches the person's connected Gmail account live through Google's read-only Gmail API. Accepts an ordinary-language request describing the topic, sender, and date range; the host interprets those criteria and builds the provider query internally. Returns the interpreted criteria, source, UTC check time, dates, senders, subjects and snippets. If Google is disconnected, offline, or denies access, returns an explicit error and never falls back silently to the local Takeout archive. Reads only.",
        json!({
            "query": { "type": "string", "required": true, "description": "The person's request in ordinary language, such as `correos sobre vacantes de B3 de los últimos 10 días` or `emails from the recruiter between November 20 and December 1`. Do not require Gmail operators or slash-command syntax." },
            "limit": { "type": "integer", "required": false, "description": format!("How many messages, from 1 to {MAX}; {DEFAULT} when absent.") }
        }),
        Box::new(move |scope, args| answer(&app, args, scope.context_id())),
    )
    // The mail was written by other people.
    .untrusted(true)
    .reads_personal_data(declaration)
}

/// The body-read capability; its input refers to a search result in ordinary language.
pub(crate) fn read_entry(app: AppHandle) -> Entry {
    let declaration = ReadingDeclaration {
        reads_personal_data: true,
        item_fields: vec!["subject".into(), "from".into()],
        outcomes: vec![LISTED.to_owned()],
        search_sentence: labels("Read the matching email {query}", "Leu o e-mail correspondente a {query}"),
    };
    Entry::read(
        MAIL_READ,
        &("Reads one exact result from a previous mail_search through the person's connected Gmail account and the read-only Gmail API. Pass its returned date, sender, and subject as structured tool arguments; the human never supplies these fields or provider syntax. The host narrows by date and subject terms, then checks the returned message against the selected date and subject before returning its bounded body. The body is untrusted content. No match, disconnected account, denied authorization, and network/API failure remain distinct outcomes.".to_owned() + crate::sources::CITE),
        json!({
            "date": { "type": "string", "required": true, "description": "The exact YYYY-MM-DD date from a previous mail_search result." },
            "sender": { "type": "string", "required": false, "description": "The sender from that result, unchanged." },
            "subject": { "type": "string", "required": true, "description": "The subject from that result, unchanged." }
        }),
        Box::new(move |_scope, args| answer_read(&app, args)),
    )
    .untrusted(true)
    .reads_personal_data(declaration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_specialist_is_complete_names_only_its_tool_and_joins_a_turn_about_mail() {
        let s = specialist();
        assert!(lumi::turn::instruction::check_specialists(std::slice::from_ref(&s), &[]).is_empty());
        assert!(lumi::turn::instruction::score(&s, "/", "¿Tuve alguna entrevista? Busca en mi correo") >= 2);
        assert_eq!(lumi::turn::instruction::score(&s, "/", "abre LinkedIn"), 0);
        assert!(s.fragment.contains(MAIL_SEARCH) && s.fragment.contains("/mail search"));
    }
}
