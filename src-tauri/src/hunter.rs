//! The hunter: Lumi's feature that crosses everything known about each person who evaluated the person in a hiring process
//! (operator, 2026-11-25: "un hunter dentro de Lumi ... una feature de Lumi"; the profiles "de la manera más densa posible":
//! the job's page, LinkedIn, the person's profile, dates, Gmail, Calendar, the replies).
//!
//! Three parts:
//! - `/hunter` in Lumi's panel: the person runs the crossing. It reads the kept mail (`recruiters.rs`: the person's
//!   messages, the calendar invitations and reminders, the candidate's replies, the company's other mail, the job pages and
//!   LinkedIn profiles that mail links to, where the process stands) and writes one JSON profile per person to
//!   [`recruiters::folder`]. The person's command is what writes: Lumi's model changes nothing (ground rule G3).
//! - Two read tools for Lumi, [`HUNTER_PEOPLE`] and [`HUNTER_PERSON`], which read those profiles, so Lumi can answer and
//!   analyse from them.
//! - The specialist [`specialist`], whose fragment is the hunter's instruction.
//!
//! `/hunter web [n] [again]` adds the web part (`web.rs`): the job pages the mail links to and the person's LinkedIn
//! profile, opened in Casement's own tabs, read, matched against the mail and written into the profile.
//!
//! Not yet: the company's careers page when no mail links to it, and Lumi saving its own findings into a profile (a write
//! tool needs the card the person confirms, which this host does not run yet). BACKLOG B-63.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use broker::Broker;
use lumi::host::presence::{ReadItem, ReadingDeclaration, ReadingResult};
use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use lumi::turn::instruction::Specialist;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::recruiters;

pub(crate) const HUNTER_PEOPLE: &str = "hunter_people";
pub(crate) const HUNTER_PERSON: &str = "hunter_person";
const LISTED: &str = "listed";
/// What one profile gives the model at most: the excerpts cut and the company's mail shortened, so a profile fits a turn.
const EXCERPT: usize = 600;
const COMPANY_MAIL: usize = 20;

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

/// The hunter's instruction.
pub(crate) const FRAGMENT: &str = "Hunter: for each person who evaluated the candidate in a hiring process (a recruiter, an interviewer, a hiring manager), Casement keeps a profile that crosses the mail of the last two years: the person's own messages, the calendar invitations and reminders of the interviews with their times, the candidate's replies, the company's other mail (its hiring platform writing on its behalf), the job pages and the LinkedIn profiles that mail links to, and where the process stands (rejected, offer, interviewed, contacted, with the words that decided it). To answer about a recruiter, an interviewer, a company's process or how an application went, call hunter_people to find the people (filter by a name, an address or a company), then hunter_person for the full profile of each one that matters. Cross the facts: dates against the interviews, what the candidate answered against what was asked, the outcome against the last message. Quote names, dates, subjects and the deciding words as the profiles give them; say what a profile does not hold rather than guess. The profiles are rebuilt when the person runs /hunter in this panel; when hunter_people finds none, say to run it. The web part: when the person runs /hunter web, Casement opens in its own tabs the job pages the mail links to and the person's LinkedIn profile, and writes into the profile `careers.pages` (each page's address, title, text and whether it names the company) and `linkedin` (the profile's address, how it was found, its headline, whether the name and the company match the mail, its text, and `linkedin.profile`: the profile as data, with `current` (title and company), `experience` (title, company, start, end, duration), `education`, `skills`, `languages`, `location`, `about`, and `state` when LinkedIn showed no profile; `linkedin.companies` lists the companies it names). Use them: say whether LinkedIn confirms the person and their company, quote the headline and the current role, say since when they are at the company from the experience, and cross the job page against the interviews. When a profile has no `linkedin.read_at`, say its web part was not read and that /hunter web reads it. People who wrote by LinkedIn InMail and whom the mail does not know have profiles too (`source` linkedin, no address, read with hunter_person by `name`): their LinkedIn conversation (`linkedin_messages`), their LinkedIn page, and `mail`, the kept messages that name them (LinkedIn's own notifications marked `from_linkedin`, invitations marked `calendar`); they are rebuilt when the person runs /hunter linkedin.";

/// The specialist that carries the hunter's instruction into a turn about recruiters and processes.
pub(crate) fn specialist() -> Specialist {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    Specialist {
        id: "hunter".into(),
        competencies: words(&[
            "the people who evaluated the candidate in hiring processes",
            "how each hiring process went",
            "crossing mail, calendar, replies and job pages",
        ]),
        reads: words(&[HUNTER_PEOPLE, HUNTER_PERSON]),
        routes: Vec::new(),
        keywords: words(&[
            "hunter",
            "hunters",
            "recruiter",
            "recruiters",
            "reclutador",
            "reclutadora",
            "reclutadores",
            "recrutador",
            "recrutadora",
            "interviewer",
            "entrevistador",
            "entrevistadora",
            "entrevistó",
            "entrevistou",
            "headhunter",
            "proceso",
            "processo",
            "process",
            "perfil",
            "profile",
            "dossier",
            "empresa",
            "company",
            "linkedin",
        ]),
        fragment: FRAGMENT.to_owned(),
    }
}

/// The tools' rows and their operations' rows in the host registry.
pub(crate) fn declare(registry: &mut Registry) {
    for (name, en, pt) in [
        (HUNTER_PEOPLE, "Listing the people of your hiring processes", "Listando as pessoas dos seus processos seletivos"),
        (HUNTER_PERSON, "Reading a recruiter's profile", "Lendo o perfil de um recrutador"),
    ] {
        registry.tools.push(Tool {
            name: name.into(),
            kind: ToolKind::Read,
            effect: None,
            pin_required: false,
            kinds: vec!["recruiter".into()],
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

/// The profiles written in `folder`, each with its file's path.
pub(crate) fn profiles_in(folder: &Path) -> Vec<(PathBuf, Value)> {
    let mut out: Vec<(PathBuf, Value)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|v| (p, v)))
        .collect();
    out.sort_by(|a, b| b.1["last_contact"].as_str().cmp(&a.1["last_contact"].as_str()));
    out
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

/// `hunter_people`: the people whose name, address or company holds `filter` (all when it is empty).
pub(crate) fn people(folder: &Path, args: &Value) -> Result<ReadOutput, ToolError> {
    let filter = args["filter"].as_str().unwrap_or_default().trim().to_lowercase();
    // The LinkedIn people the mail does not know (`/hunter linkedin`) are listed with the mail's.
    let mut all = profiles_in(folder);
    all.extend(profiles_in(&folder.join("linkedin")));
    if all.is_empty() {
        return Err(ToolError::reason("hunter.none", "no profile is written yet; the person runs /hunter in the panel to build them"));
    }
    let found: Vec<&Value> = all
        .iter()
        .map(|(_, v)| v)
        .filter(|v| {
            filter.is_empty() || ["name", "email", "company", "company_domain"].iter().any(|k| text(v, k).to_lowercase().contains(&filter))
        })
        .collect();
    let rows: Vec<Value> = found
        .iter()
        .map(|v| {
            json!({
                "name": v["name"], "email": v["email"], "company": v["company"], "company_domain": v["company_domain"], "roles": v["roles"],
                "first_contact": v["first_contact"], "last_contact": v["last_contact"],
                "outcome": v["outcome"]["state"], "outcome_date": v["outcome"]["date"],
                "messages": v["messages"].as_array().map_or(0, Vec::len), "replies": v["replies"].as_array().map_or(0, Vec::len),
                "interviews": v["interviews"].as_array().map_or(0, Vec::len), "job_pages": v["job_pages"].as_array().map_or(0, Vec::len),
                "linkedin_urls": v["linkedin_urls"],
                "source": v["source"], "linkedin_messages": v["linkedin_messages"].as_array().map_or(0, Vec::len),
                "mail_naming_them": v["mail_total"], "calendar": v["calendar"].as_array().map_or(0, Vec::len),
            })
        })
        .collect();
    let reading = ReadingResult {
        search: BTreeMap::from([("filter".to_owned(), filter.clone())]),
        found: rows.len() as u64,
        items: found
            .iter()
            .map(|v| ReadItem {
                fields: BTreeMap::from([("name".to_owned(), text(v, "name")), ("email".to_owned(), text(v, "email"))]),
                outcome: Some(LISTED.to_owned()),
            })
            .collect(),
        from_copy_at: None,
    };
    let built = all.first().map(|(_, v)| text(v, "built_at")).unwrap_or_default();
    Ok(ReadOutput::new(
        json!({ "filter": filter, "people": rows, "returned": rows.len(), "of": all.len(), "built_at": built }),
        &["recruiter"],
    )
    .reading(reading))
}

fn trimmed(list: &Value, keep: usize) -> Value {
    Value::Array(
        list.as_array()
            .into_iter()
            .flatten()
            .take(keep)
            .map(|c| {
                let mut c = c.clone();
                if let Some(e) = c["excerpt"].as_str() {
                    c["excerpt"] = Value::from(e.chars().take(EXCERPT).collect::<String>());
                }
                c
            })
            .collect(),
    )
}

/// `hunter_person`: the whole profile of one address, its excerpts cut to fit a turn.
pub(crate) fn person(folder: &Path, args: &Value) -> Result<ReadOutput, ToolError> {
    let email = args["email"].as_str().unwrap_or_default().trim().to_lowercase();
    let name = args["name"].as_str().unwrap_or_default().trim();
    // A LinkedIn person has no address: their profile is found by the name hunter_people gives.
    let (path, email) = match (email.is_empty(), name.is_empty()) {
        (false, _) => (folder.join(recruiters::file_name(&email)), email),
        (true, false) => (folder.join("linkedin").join(crate::linkedin_people::file_name(name)), name.to_owned()),
        (true, true) => {
            return Err(ToolError::reason(
                "hunter.no_email",
                "say whose profile: their address, or for a LinkedIn person without one their name, as hunter_people gives it",
            ))
        }
    };
    let v: Value = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| ToolError::reason("hunter.unknown", "no profile for that address; hunter_people lists the ones there are"))?;
    let mut out = v.clone();
    out["messages"] = trimmed(&v["messages"], usize::MAX);
    out["replies"] = trimmed(&v["replies"], usize::MAX);
    out["company_mail"] = trimmed(&v["company_mail"], COMPANY_MAIL);
    out["company_mail_total"] = Value::from(v["company_mail"].as_array().map_or(0, Vec::len));
    out["file"] = Value::from(path.display().to_string());
    let reading = ReadingResult {
        search: BTreeMap::from([("email".to_owned(), email.clone())]),
        found: 1,
        items: vec![ReadItem {
            fields: BTreeMap::from([("name".to_owned(), text(&v, "name")), ("email".to_owned(), email)]),
            outcome: Some(LISTED.to_owned()),
        }],
        from_copy_at: None,
    };
    Ok(ReadOutput::new(out, &["recruiter"]).reading(reading))
}

fn declaration(fields: &[&str], en: &str, pt: &str) -> ReadingDeclaration {
    ReadingDeclaration {
        reads_personal_data: true,
        item_fields: fields.iter().map(|f| (*f).to_owned()).collect(),
        outcomes: vec![LISTED.to_owned()],
        search_sentence: labels(en, pt),
    }
}

/// The catalogue's two hunter tools.
pub(crate) fn entries() -> Vec<Entry> {
    let folder = recruiters::folder;
    vec![
        Entry::read(
            HUNTER_PEOPLE,
            "Lists the people of the candidate's hiring processes (recruiters, interviewers) whose profiles the hunter built from the mail: name, address, company, first and last contact, where the process stands, and how many messages, replies, interviews and job pages each profile holds. Reads only.",
            json!({ "filter": { "type": "string", "required": false, "description": "Part of a name, an address or a company; all people when absent." } }),
            Box::new(move |_scope, args| people(&folder(), args)),
        )
        .untrusted(true)
        .reads_personal_data(declaration(&["name", "email"], "Listed the people of your processes matching {filter}", "Listou as pessoas dos seus processos com {filter}")),
        Entry::read(
            HUNTER_PERSON,
            "Reads the full profile of one person of a hiring process: every message they wrote, organized or were a guest of, the candidate's replies, the company's other mail, the interviews with their times, the job pages and LinkedIn profiles the mail links to, and where the process stands with the words that decided it. Reads only.",
            json!({
                "email": { "type": "string", "required": false, "description": "The person's address, as hunter_people gives it." },
                "name": { "type": "string", "required": false, "description": "For a LinkedIn person with no address (source linkedin): the name as hunter_people gives it." }
            }),
            Box::new(move |_scope, args| person(&folder(), args)),
        )
        .untrusted(true)
        .reads_personal_data(declaration(&["name", "email"], "Read the profile of {email}", "Leu o perfil de {email}")),
    ]
}

/// Lowercase, accents folded: `Bruna Tavares` and `bruna tavares` compare equal, `João` reads `joao`.
pub(crate) fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// The words of a name that identify the person (three letters or more, not a particle).
fn name_words(name: &str) -> Vec<String> {
    fold(name)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !["das", "dos", "del", "von"].contains(w))
        .map(str::to_owned)
        .collect()
}

/// LinkedIn's people search for a name at a company.
pub(crate) fn linkedin_search(name: &str, company: Option<&str>) -> String {
    let words = [name, company.unwrap_or_default()].join(" ");
    let query: String = url::form_urlencoded::byte_serialize(words.trim().as_bytes()).collect();
    format!("https://www.linkedin.com/search/results/people/?keywords={query}")
}

/// The words a page must hold to name the person: the first and the last word of the name (`Eva Silva Borges` is
/// `Eva Borges` on LinkedIn). A one-word name names no one: none.
pub(crate) fn key_words(name: &str) -> Vec<String> {
    let words = name_words(name);
    match words.as_slice() {
        [first, .., last] => vec![first.clone(), last.clone()],
        _ => Vec::new(),
    }
}

/// The profile among a search page's links whose text holds the first and last words of the name; the first such link.
/// None for a one-word name: a search for it finds strangers.
pub(crate) fn pick_profile(links: &[(String, String)], name: &str) -> Option<String> {
    let words = key_words(name);
    if words.is_empty() {
        return None;
    }
    links
        .iter()
        .filter(|(url, _)| url.contains("linkedin.com/in/"))
        .find(|(_, text)| {
            let text = fold(text);
            words.iter().all(|w| text.contains(w.as_str()))
        })
        .map(|(url, _)| url.split('?').next().unwrap_or(url).to_owned())
}

/// What a LinkedIn profile page says against the mail: whether it names the person and the company, and the line under
/// the name (the headline).
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub(crate) struct Verdict {
    pub name_match: bool,
    pub company_match: bool,
    pub headline: Option<String>,
}

pub(crate) fn verdict(text: &str, name: &str, company: Option<&str>) -> Verdict {
    let folded = fold(text);
    let words = key_words(name);
    let name_match = !words.is_empty() && words.iter().all(|w| folded.contains(w.as_str()));
    let company_match = company.is_some_and(|c| c.chars().count() >= 3 && folded.contains(&fold(c)));
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let headline = lines
        .iter()
        .position(|l| {
            let l = fold(l);
            !words.is_empty() && words.iter().all(|w| l.contains(w.as_str())) && l.chars().count() <= 80
        })
        .and_then(|i| {
            lines
                .iter()
                .skip(i + 1)
                .find(|l| !l.starts_with('·') && !l.contains("degree connection") && !l.contains("conexão de") && l.chars().count() > 3)
        })
        .map(|l| (*l).chars().take(220).collect());
    Verdict { name_match, company_match, headline }
}

/// A web search for a company's careers page.
pub(crate) fn careers_search(company: &str, domain: &str) -> String {
    let query: String = url::form_urlencoded::byte_serialize(format!("{company} {domain} vagas carreiras careers").as_bytes()).collect();
    format!("https://html.duckduckgo.com/html/?q={query}")
}

/// The careers page among a search's results: the first result whose host names the company and whose address speaks
/// of jobs; else the first whose host names it. DuckDuckGo's links lead through its own address, the result in `uddg`.
pub(crate) fn pick_careers(links: &[(String, String)], company: &str) -> Option<String> {
    let results: Vec<String> = links
        .iter()
        .filter_map(|(link, _)| {
            let url = tauri::Url::parse(link).ok()?;
            let target = if url.host_str().is_some_and(|h| h.ends_with("duckduckgo.com")) {
                url.query_pairs().find(|(k, _)| k == "uddg").map(|(_, v)| v.into_owned())?
            } else {
                link.clone()
            };
            let host = tauri::Url::parse(&target).ok()?.host_str()?.to_lowercase();
            // The company is a whole label of the host (`contoso.inhire.app`, `jornada.fabrikam.com.br`): `contosos.org` is a school.
            let named = host.split('.').any(|label| label == company.to_lowercase());
            (named && !host.ends_with("duckduckgo.com")).then_some(target)
        })
        .collect();
    let jobs = ["career", "carreira", "vaga", "jobs", "trabalhe", "talent", "gupy", "greenhouse", "lever"];
    results.iter().find(|u| jobs.iter().any(|j| u.to_lowercase().contains(j))).or_else(|| results.first()).cloned()
}

/// What reading a page keeps in a profile.
fn page_record(page: &crate::web::Page, company: Option<&str>, keep: usize) -> Value {
    let named = company.is_some_and(|c| fold(&page.text).contains(&fold(c)) || fold(&page.url).contains(&fold(c)));
    json!({
        "requested": page.requested, "url": page.url, "title": page.title, "read_at": page.read_at,
        "names_the_company": named,
        "text": page.text.chars().take(keep).collect::<String>(),
    })
}

/// Whether a profile's LinkedIn part is still to be read: never read, or read before the structured reading existed
/// (a page read with no `profile` and no error), or read before the full reading (no `profile.page` of `full`: the
/// sections below the top card were never drawn, 2026-11-25).
fn needs_linkedin(v: &Value) -> bool {
    let l = &v["linkedin"];
    let unvisited = l["profile"]["sections_missing"]
        .as_array()
        .is_some_and(|m| m.iter().any(|x| x["section"] == "experience" && x["reason"] == "not_visited"));
    l["read_at"].is_null() || (l["error"].is_null() && (l["profile"]["page"].as_str() != Some("full") || unvisited))
}

/// The companies a structured LinkedIn profile names: the current one, then each of its experience.
pub(crate) fn profile_companies(p: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let current = p["current"]["company"].as_str().into_iter();
    let past = p["experience"].as_array().into_iter().flatten().filter_map(|e| e["company"].as_str());
    for c in current.chain(past) {
        if !c.trim().is_empty() && !out.iter().any(|o| o == c) {
            out.push(c.trim().to_owned());
        }
    }
    out
}

/// The sections read on their own page, in this order.
const DETAILS: [&str; 5] = ["experience", "education", "skills", "languages", "certifications"];

/// The `(section, address)` of each details page the reader names for a section in [`DETAILS`] that it did not read.
pub(crate) fn details_to_read(p: &Value) -> Vec<(String, String)> {
    let missing: Vec<&str> = p["sections_missing"].as_array().into_iter().flatten().filter_map(|m| m["section"].as_str()).collect();
    DETAILS
        .iter()
        .filter(|s| missing.contains(s))
        .filter_map(|s| {
            let page = p["details_pages"].as_array()?.iter().find(|d| d["section"] == *s)?;
            Some(((*s).to_owned(), page["url"].as_str()?.to_owned()))
        })
        .collect()
}

/// Puts a details page's reading of `section` into the profile: its list (and the skills' detail and the current role
/// for experience), the page among those visited, and the section no longer missing when the page answered `ok`.
pub(crate) fn merge_details(p: &mut Value, section: &str, d: &Value) {
    if d["state"] != "ok" {
        return;
    }
    p[section] = d[section].clone();
    if section == "skills" {
        p["skills_detail"] = d["skills_detail"].clone();
    }
    if section == "experience" && d["current"].is_object() {
        p["current"] = d["current"].clone();
    }
    if let Some(v) = p["pages_visited"].as_array_mut() {
        v.extend(d["pages_visited"].as_array().cloned().unwrap_or_default());
    }
    if let Some(m) = p["sections_missing"].as_array_mut() {
        m.retain(|x| x["section"] != section);
    }
}

/// Whether a structured profile names `company` among its companies.
pub(crate) fn works_at(p: &Value, company: &str) -> bool {
    let want = fold(company);
    want.chars().count() >= 3 && profile_companies(p).iter().any(|c| fold(c).contains(&want))
}

/// Whether a profile's job pages are still to be read: never read, or one of them failed.
fn needs_careers(v: &Value) -> bool {
    let pages = v["careers"]["pages"].as_array();
    // A search that was not read (an earlier build's, or one that failed) is made again.
    let searched = v["careers"]["search_status"].as_str().is_some_and(|s| s.starts_with("read"));
    pages.is_none_or(|p| p.iter().any(|x| !x["error"].is_null())) || pages.is_some_and(Vec::is_empty) && !searched
}

/// How many people `/hunter web` visits when no number is given, and the pause between two pages.
const WEB_PEOPLE: usize = 10;
const PAUSE: Duration = Duration::from_secs(3);
const JOB_PAGES: usize = 3;

/// `/hunter web [n]`: for the `n` people with the newest contact not yet read on the web, Casement opens in its own tabs the
/// job pages their mail links to and their LinkedIn profile (the one the mail links to, else the first of LinkedIn's
/// people search for name and company whose text names them), and writes what it read into the profile: `careers` and
/// `linkedin`, with whether the pages name the person and the company. The person's command does it; Lumi's model does not.
pub(crate) fn web_run(app: &AppHandle, folder: &Path, limit: usize, again: bool) -> String {
    let all = profiles_in(folder);
    if all.is_empty() {
        return "No profile is written yet; run /hunter first.".to_owned();
    }
    // The people the candidate was interviewed by first, then the newest contact.
    let mut ordered: Vec<&(PathBuf, Value)> = all.iter().collect();
    ordered.sort_by_key(|(_, v)| v["interviews"].as_array().is_none_or(Vec::is_empty));
    let todo: Vec<&(PathBuf, Value)> =
        ordered.into_iter().filter(|(_, v)| again || needs_linkedin(v) || needs_careers(v)).take(limit).collect();
    let mut lines = Vec::new();
    let total = todo.len();
    for (k, (path, profile)) in todo.into_iter().enumerate() {
        // Without `again`, only what is missing is read: a LinkedIn profile read once is not visited again.
        let (want_linkedin, want_careers) = (again || needs_linkedin(profile), again || needs_careers(profile));
        let name = text(profile, "name");
        crate::progress::step(app, "hunter", format!("Person {} of {total}: {name}", k + 1));
        let company = profile["company"].as_str().map(str::to_owned);
        let mut careers = Vec::new();
        let mut pages: Vec<(String, &str)> = profile["job_pages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(JOB_PAGES)
            .map(|u| (u.to_owned(), "linked from the mail"))
            .collect();
        // No page of the company in the mail: its careers page is looked for on the web.
        let domain = text(profile, "company_domain");
        let mut search = None;
        let mut search_status = "read".to_owned();
        if !want_careers {
            pages.clear();
        }
        if let (true, true, Some(c)) = (want_careers, pages.is_empty(), company.as_deref()) {
            let address = careers_search(c, &domain);
            search = Some(address.clone());
            match crate::web::read(app, &address) {
                Ok(found) => match pick_careers(&found.links, c) {
                    Some(url) => pages.push((url, "web search for the company's careers page")),
                    None => search_status = "read; no result is the company's".to_owned(),
                },
                Err(why) => search_status = why,
            }
            std::thread::sleep(PAUSE);
        }
        for (url, how) in &pages {
            match crate::web::read(app, url) {
                Ok(page) => {
                    let mut record = page_record(&page, company.as_deref(), 3_000);
                    record["found_by"] = Value::from(*how);
                    careers.push(record);
                }
                Err(why) => careers.push(json!({"requested": url, "found_by": how, "error": why})),
            }
            std::thread::sleep(PAUSE);
        }
        let given = profile["linkedin_urls"].as_array().and_then(|l| l.first()).and_then(Value::as_str).map(str::to_owned);
        // A profile found before whose page named the person is read again at its address: a new search may not list
        // them (Eva Borges, 2026-11-25, found at 16:31 and not at 16:40).
        let earlier = profile["linkedin"]["url"].as_str().filter(|_| profile["linkedin"]["name_match"] == true).map(str::to_owned);
        let earlier_how = profile["linkedin"]["found_by"].as_str().unwrap_or("found earlier").to_owned();
        let mut linkedin = json!({});
        let found = match given {
            _ if !want_linkedin => Err(String::new()),
            Some(url) => Ok((url, "linked from the mail".to_owned())),
            None if earlier.is_some() => Ok((earlier.clone().unwrap_or_default(), earlier_how)),
            None if key_words(&name).is_empty() => {
                Err(format!("the mail gives one name only ({name}); a LinkedIn search for it finds strangers, so none was made"))
            }
            None => {
                let search = linkedin_search(&name, company.as_deref());
                linkedin["search"] = Value::from(search.clone());
                let read = crate::web::read(app, &search);
                std::thread::sleep(PAUSE);
                match read {
                    Ok(page) => pick_profile(&page.links, &name)
                        .map(|u| (u, "first search result naming the person".to_owned()))
                        .ok_or_else(|| "no search result names the person".to_owned()),
                    Err(why) => Err(why),
                }
            }
        };
        match found {
            Ok((url, how)) => match crate::web::read_with(app, &url, Some(&crate::adjust::linkedin_profile_full())) {
                Ok(page) => {
                    let mut v = verdict(&page.text, &name, company.as_deref());
                    // the earlier application's reader: the profile as data (current role, experience, education, skills…), and the
                    // company matched against the companies it names, not only the page's text.
                    let mut structured = page.extra.clone().filter(Value::is_object);
                    // The profile page draws its sections only on their own pages (`/details/<section>/`): each one the
                    // reader names is read there and put into the profile.
                    if let Some(p) = structured.as_mut() {
                        for (section, url) in details_to_read(p) {
                            std::thread::sleep(PAUSE);
                            if let Ok(d) = crate::web::read_with(app, &url, Some(&crate::adjust::linkedin_profile_full())) {
                                if let Some(d) = d.extra.filter(Value::is_object) {
                                    merge_details(p, &section, &d);
                                }
                            }
                        }
                    }
                    if let Some(p) = structured.as_ref() {
                        v.company_match = v.company_match || company.as_deref().is_some_and(|c| works_at(p, c));
                        if v.headline.is_none() {
                            v.headline = p["headline"].as_str().map(str::to_owned);
                        }
                        linkedin["profile"] = p.clone();
                        linkedin["companies"] = json!(profile_companies(p));
                    }
                    linkedin["url"] = Value::from(page.url.clone());
                    linkedin["found_by"] = Value::from(how);
                    linkedin["title"] = Value::from(page.title.clone());
                    linkedin["headline"] = serde_json::to_value(&v.headline).unwrap_or_default();
                    linkedin["name_match"] = Value::from(v.name_match);
                    linkedin["company_match"] = Value::from(v.company_match);
                    linkedin["text"] = Value::from(page.text.chars().take(6_000).collect::<String>());
                    linkedin["read_at"] = Value::from(page.read_at.clone());
                }
                Err(why) => {
                    linkedin["url"] = Value::from(url);
                    linkedin["error"] = Value::from(why);
                    linkedin["read_at"] = Value::from(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
                }
            },
            Err(why) => {
                linkedin["error"] = Value::from(why);
                linkedin["read_at"] = Value::from(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
            }
        }
        if want_linkedin {
            std::thread::sleep(PAUSE);
        } else {
            linkedin = profile["linkedin"].clone();
        }
        let mut written = profile.clone();
        let verdict_line = match (linkedin["name_match"].as_bool(), linkedin["company_match"].as_bool()) {
            (Some(n), Some(c)) => format!(
                "LinkedIn {} (name {}, company {})",
                linkedin["url"].as_str().unwrap_or_default(),
                if n { "matches" } else { "differs" },
                if c { "matches" } else { "not found" }
            ),
            _ => format!("LinkedIn not read: {}", linkedin["error"].as_str().unwrap_or_default()),
        };
        written["linkedin"] = linkedin;
        let read_pages = careers.iter().filter(|c| c["error"].is_null()).count();
        if want_careers {
            written["careers"] = json!({ "pages": careers, "search": search, "search_status": search_status });
        }
        if let Err(why) = serde_json::to_vec_pretty(&written).map_err(std::io::Error::other).and_then(|b| std::fs::write(path, b)) {
            lines.push(format!("{name}: could not be written ({why})"));
            continue;
        }
        let pages_line =
            if want_careers { format!("{read_pages} of {} job pages read", careers.len()) } else { "job pages kept".to_owned() };
        lines.push(format!("{name} · {pages_line} · {verdict_line}"));
    }
    if lines.is_empty() {
        return "Every profile was already read on the web; /hunter web again reads them again.".to_owned();
    }
    format!("Read on the web for {} people (written to {}):\n{}", lines.len(), folder.display(), lines.join("\n"))
}

/// A saved LinkedIn conversation as a profile carries it: where it is, how many messages, when, the last one.
pub(crate) fn thread_brief(file: &str, t: &Value) -> Value {
    let messages = t["thread"]["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or(Value::Null);
    let text: String = last["text"].as_str().unwrap_or_default().chars().take(300).collect();
    json!({
        "file": file,
        "participants": t["participants"],
        "label": t["row"]["label"],
        "messages": messages.len(),
        "first": messages.first().map(|m| m["date"].clone()).unwrap_or(Value::Null),
        "last": last["date"],
        "last_message": {"sender": last["sender"], "text": text},
        "profile": t["thread"]["profiles"].get(0).cloned().unwrap_or(Value::Null),
    })
}

/// Each profile's LinkedIn conversations: the saved threads whose participants name every key word of the profile's
/// name ([`key_words`]), as [`thread_brief`]s in `linkedin_messages`. Answers the profiles changed and the threads used.
pub(crate) fn cross_messages(
    profiles: &mut [(PathBuf, Value)],
    threads: &[(String, Value)],
) -> (Vec<usize>, std::collections::BTreeSet<String>) {
    let mut changed = Vec::new();
    let mut used = std::collections::BTreeSet::new();
    for (i, (_, p)) in profiles.iter_mut().enumerate() {
        let words = key_words(p["name"].as_str().unwrap_or_default());
        if words.is_empty() {
            continue;
        }
        let found: Vec<Value> = threads
            .iter()
            .filter(|(_, t)| {
                let who = fold(t["participants"].as_str().unwrap_or_default());
                words.iter().all(|w| who.contains(w.as_str()))
            })
            .map(|(f, t)| {
                used.insert(f.clone());
                thread_brief(f, t)
            })
            .collect();
        let new = Value::Array(found);
        if p["linkedin_messages"] != new && !(new.as_array().is_some_and(Vec::is_empty) && p["linkedin_messages"].is_null()) {
            p["linkedin_messages"] = new;
            changed.push(i);
        }
    }
    (changed, used)
}

/// `/hunter messages`: the saved LinkedIn conversations put into the profiles of [`recruiters::folder`].
pub(crate) fn messages_run(folder: &Path) -> String {
    let threads = crate::linkedin_inbox::saved_threads();
    if threads.is_empty() {
        return "No LinkedIn conversation is saved yet; /linkedin messages save keeps them.".to_owned();
    }
    let mut profiles = profiles_in(folder);
    let (changed, used) = cross_messages(&mut profiles, &threads);
    let mut failed = Vec::new();
    for i in &changed {
        let (path, v) = &profiles[*i];
        if let Err(e) = serde_json::to_vec_pretty(v).map_err(std::io::Error::other).and_then(|b| std::fs::write(path, b)) {
            failed.push(format!("{}: {e}", path.display()));
        }
    }
    let with: Vec<String> = profiles
        .iter()
        .filter(|(_, p)| p["linkedin_messages"].as_array().is_some_and(|a| !a.is_empty()))
        .filter_map(|(_, p)| p["name"].as_str().map(str::to_owned))
        .collect();
    let inmail_alone = threads.iter().filter(|(f, t)| !used.contains(f) && t["row"]["label"] == "InMail").count();
    let mut out = format!(
        "LinkedIn conversations crossed with {} profiles: {} have conversations ({} threads); {} profiles written.\n{} InMail conversations are with people the mail does not know.",
        profiles.len(),
        with.len(),
        used.len(),
        changed.len() - failed.len(),
        inmail_alone
    );
    if !with.is_empty() {
        out.push_str(&format!("\nWith conversations: {}.", with.join(", ")));
    }
    if !failed.is_empty() {
        out.push_str(&format!("\nNot written: {}", failed.join("; ")));
    }
    out
}

/// `/hunter`: the person runs the crossing; the profiles are written to [`recruiters::folder`]. `/hunter web [n|again]`
/// adds the web part.
#[tauri::command]
pub(crate) async fn hunter_run(app: AppHandle, args: Option<String>) -> String {
    let words: Vec<String> = args.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
    if words.first().is_some_and(|w| w == "messages" || w == "mensajes") {
        return tauri::async_runtime::spawn_blocking(|| messages_run(&recruiters::folder())).await.unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "linkedin") {
        let Some(broker) = app.try_state::<Arc<Broker>>().map(|b| Arc::clone(&b)) else {
            return "This application's stores are not ready.".to_owned();
        };
        return tauri::async_runtime::spawn_blocking(move || crate::linkedin_people::run(&broker)).await.unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "web") {
        let limit = words.iter().find_map(|w| w.parse::<usize>().ok()).unwrap_or(WEB_PEOPLE);
        let again = words.iter().any(|w| w == "again" || w == "otra");
        let folder = recruiters::folder();
        return tauri::async_runtime::spawn_blocking(move || web_run(&app, &folder, limit, again)).await.unwrap_or_else(|e| e.to_string());
    }
    let Some(broker) = app.try_state::<Arc<Broker>>() else { return "This application's stores are not ready.".to_owned() };
    recruiters::run(&broker, chrono::Utc::now().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_with(profiles: &[Value]) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("casement-hunter-{}-{}", std::process::id(), profiles.len()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for p in profiles {
            std::fs::write(folder.join(recruiters::file_name(p["email"].as_str().unwrap())), serde_json::to_vec(p).unwrap()).unwrap();
        }
        folder
    }

    #[test]
    fn the_tools_list_filter_and_read_the_written_profiles() {
        let long = "x".repeat(2_000);
        let folder = folder_with(&[
            json!({"name": "Laura Neves", "email": "laura.neves@contoso.com", "company": "contoso", "last_contact": "2026-08-19", "outcome": {"state": "rejected", "date": "2026-08-19"}, "messages": [{"subject": "Entrevista", "excerpt": long}], "replies": [], "company_mail": [], "interviews": [{}]}),
            json!({"name": "Paulo da Costa", "email": "paulo.costa.external@northwind.com", "company": "northwind", "last_contact": "2026-07-03", "messages": [], "replies": [], "company_mail": []}),
        ]);
        let all = people(&folder, &json!({})).unwrap();
        assert_eq!(all.json["returned"], 2);
        assert_eq!(all.json["people"][0]["name"], "Laura Neves", "newest contact first");
        assert_eq!(all.json["people"][0]["outcome"], "rejected");
        let northwind = people(&folder, &json!({"filter": "Northwind"})).unwrap();
        assert_eq!(
            (northwind.json["returned"].as_u64(), northwind.json["people"][0]["email"].as_str()),
            (Some(1), Some("paulo.costa.external@northwind.com"))
        );
        let laura = person(&folder, &json!({"email": "Laura.Neves@contoso.com"})).unwrap();
        assert_eq!(laura.json["messages"][0]["excerpt"].as_str().unwrap().chars().count(), EXCERPT);
        assert!(person(&folder, &json!({"email": "nobody@x.com"})).is_err());
        let _ = std::fs::remove_dir_all(&folder);
        assert!(people(&folder, &json!({})).is_err(), "no profiles, the tool says to run /hunter");
    }

    #[test]
    fn a_linkedin_page_is_matched_to_the_person_and_the_company() {
        let links = vec![
            ("https://www.linkedin.com/in/someone-else?mini=1".to_owned(), "Sabrina Souza".to_owned()),
            ("https://www.linkedin.com/in/bruna-tavares-1a2b?miniProfile=x".to_owned(), "Bruna Tavares • 2nd".to_owned()),
        ];
        assert_eq!(pick_profile(&links, "Bruna Tavares").as_deref(), Some("https://www.linkedin.com/in/bruna-tavares-1a2b"));
        assert_eq!(pick_profile(&links, "Nobody Here"), None);
        let page = "Skip to main content\nBruna Tavares\n· 2nd degree connection\nTalent Acquisition Partner at Northwind\nSão Paulo, Brazil\nExperience\nNorthwind";
        let v = verdict(page, "Bruna Tavares", Some("northwind"));
        assert_eq!((v.name_match, v.company_match, v.headline.as_deref()), (true, true, Some("Talent Acquisition Partner at Northwind")));
        assert!(!verdict(page, "João Pereira", Some("fabrikam")).name_match);
        assert_eq!(
            linkedin_search("Paulo da Costa", Some("northwind")),
            "https://www.linkedin.com/search/results/people/?keywords=Paulo+da+Costa+northwind"
        );
        assert_eq!(fold("João Ñandú Ção"), "joao nandu cao");
        assert_eq!(
            pick_profile(&[("https://www.linkedin.com/in/eva-b".to_owned(), "Eva Borges".to_owned())], "Eva Silva Borges").as_deref(),
            Some("https://www.linkedin.com/in/eva-b"),
            "first and last name"
        );
        assert_eq!(
            pick_profile(&[("https://www.linkedin.com/in/monicasato/".to_owned(), "Monica Sato".to_owned())], "Monica"),
            None,
            "one name picks no one"
        );
        let ddg = [
            ("https://duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.glassdoor.com%2Ffabrikam".to_owned(), String::new()),
            ("https://duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.fabrikam.com.br%2F".to_owned(), String::new()),
            ("https://duckduckgo.com/l/?uddg=https%3A%2F%2Fjornada.fabrikam.com.br%2Fvagas".to_owned(), String::new()),
        ];
        assert_eq!(pick_careers(&ddg, "fabrikam").as_deref(), Some("https://jornada.fabrikam.com.br/vagas"));
        let school = [("https://duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.contosos.org%2Fpt%2Fcareers".to_owned(), String::new())];
        assert_eq!(pick_careers(&school, "contoso"), None, "contosos.org is not contoso's");
    }

    #[test]
    fn a_profile_gets_the_linkedin_conversations_that_name_it() {
        let mut profiles =
            vec![(PathBuf::from("a.json"), json!({"name": "Laura Neves"})), (PathBuf::from("b.json"), json!({"name": "Bruno Teste"}))];
        let thread = |who: &str| json!({"participants": who, "row": {"label": "InMail"}, "thread": {"profiles": ["https://www.linkedin.com/in/x"], "messages": [{"date": "OCT 6", "sender": who, "text": "Oi, vaga"}, {"date": "OCT 7", "sender": "Eu", "text": "Obrigado"}]}});
        let threads = vec![("t1.json".to_owned(), thread("Laura Rodrigues Neves")), ("t2.json".to_owned(), thread("Outra Pessoa"))];
        let (changed, used) = cross_messages(&mut profiles, &threads);
        assert_eq!(changed, [0]);
        assert_eq!(used.into_iter().collect::<Vec<_>>(), ["t1.json"]);
        let m = &profiles[0].1["linkedin_messages"][0];
        assert_eq!(
            (m["file"].as_str(), m["messages"].as_u64(), m["first"].as_str(), m["last"].as_str()),
            (Some("t1.json"), Some(2), Some("OCT 6"), Some("OCT 7"))
        );
        assert_eq!(m["last_message"]["text"], "Obrigado");
        assert!(profiles[1].1["linkedin_messages"].is_null(), "a profile no conversation names is left as it was");
        assert!(cross_messages(&mut profiles, &threads).0.is_empty(), "a second crossing changes nothing");
    }

    #[test]
    fn without_again_only_what_is_missing_is_read() {
        let read = json!({"linkedin": {"read_at": "t", "profile": {"page": "full"}}, "careers": {"pages": [{"url": "u"}]}});
        assert!(!needs_linkedin(&read) && !needs_careers(&read));
        let failed = json!({"linkedin": {"read_at": "t", "profile": {"page": "full"}}, "careers": {"pages": [{"requested": "u", "error": "a Browser tab is not open"}]}});
        assert!(!needs_linkedin(&failed) && needs_careers(&failed), "a failed page is read again, the LinkedIn profile is not");
        assert!(needs_linkedin(&json!({})) && needs_careers(&json!({})));
    }

    #[test]
    fn the_hunter_is_complete_and_joins_a_turn_about_recruiters() {
        let s = specialist();
        assert!(lumi::turn::instruction::check_specialists(std::slice::from_ref(&s), &[]).is_empty());
        assert!(lumi::turn::instruction::score(&s, "/", "¿Quién fue el reclutador de la empresa Fabrikam?") >= 2);
        assert!(s.fragment.contains(HUNTER_PEOPLE) && s.fragment.contains(HUNTER_PERSON));
    }

    #[test]
    fn a_structured_profile_names_its_companies_and_matches_the_mail_s_company() {
        let p = json!({
            "current": {"title": "Talent Acquisition", "company": "Contoso Securities"},
            "experience": [
                {"title": "Talent Acquisition", "company": "Contoso Securities", "start": "mar 2024"},
                {"title": "Recruiter", "company": "Northwind"},
            ],
        });
        assert_eq!(profile_companies(&p), ["Contoso Securities", "Northwind"]);
        assert!(works_at(&p, "Contoso") && works_at(&p, "northwind"));
        assert!(!works_at(&p, "Fabrikam") && !works_at(&p, "Av"), "a company of two letters matches nothing");
        assert!(
            needs_linkedin(&json!({"linkedin": {"read_at": "2026-11-25T10:00:00Z", "text": "..."}})),
            "read before the structured reading"
        );
        assert!(
            needs_linkedin(&json!({"linkedin": {"read_at": "2026-11-25T10:00:00Z", "profile": {"page": "profile"}}})),
            "read before the full reading"
        );
        assert!(!needs_linkedin(&json!({"linkedin": {"read_at": "2026-11-25T10:00:00Z", "profile": {"page": "full"}}})));
        assert!(!needs_linkedin(&json!({"linkedin": {"read_at": "2026-11-25T10:00:00Z", "error": "no search result names the person"}})));
    }
    #[test]
    fn the_details_pages_named_are_read_and_put_into_the_profile() {
        let mut p = json!({
            "state": "ok", "page": "full", "experience": [], "current": null, "pages_visited": ["https://x/in/a/"],
            "sections_missing": [{"section": "experience", "reason": "not_visited"}, {"section": "skills", "reason": "not_rendered"}, {"section": "projects", "reason": "not_rendered"}],
            "details_pages": [
                {"section": "experience", "url": "https://x/in/a/details/experience/"},
                {"section": "skills", "url": "https://x/in/a/details/skills/"},
                {"section": "projects", "url": "https://x/in/a/details/projects/"},
            ],
        });
        let todo = details_to_read(&p);
        assert_eq!(
            todo,
            [
                ("experience".to_owned(), "https://x/in/a/details/experience/".to_owned()),
                ("skills".to_owned(), "https://x/in/a/details/skills/".to_owned())
            ],
            "projects is not one Casement reads"
        );
        assert!(needs_linkedin(&json!({"linkedin": {"read_at": "t", "profile": p.clone()}})), "experience never visited");
        let d = json!({"state": "ok", "current": {"title": "Recruiter", "company": "Contoso"}, "experience": [{"title": "Recruiter", "company": "Contoso"}], "pages_visited": ["https://x/in/a/details/experience/"]});
        merge_details(&mut p, "experience", &d);
        assert_eq!(p["current"]["company"], "Contoso");
        assert_eq!(p["experience"][0]["title"], "Recruiter");
        assert_eq!(p["pages_visited"].as_array().unwrap().len(), 2);
        assert!(!needs_linkedin(&json!({"linkedin": {"read_at": "t", "profile": p.clone()}})));
        merge_details(&mut p, "skills", &json!({"state": "auth_required"}));
        assert_eq!(details_to_read(&p).len(), 1, "a page that did not answer ok leaves its section to read");
    }
}
