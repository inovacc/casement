//! The people who evaluated the person in a hiring process, read from the kept mail (operator, 2026-11-25: "los perfiles de
//! las personas que me analizaron ... el calendario ... el email de la persona y la empresa ... sálvalo como un perfil en
//! JSON ... una carpeta llamada recruiters").
//!
//! From the mail of the last [`crate::mail::DAYS`] days that speaks of hiring (`mail_store::hiring`), every person is taken
//! who wrote it (a recruiter's or an interviewer's own address, not a system's), organized the calendar event it carries or
//! was a guest of it. One profile per address goes to [`folder`] as JSON: name, address, the company's domain, first and
//! last contact, every message with the part the person had in it, and the interviews (the calendar events, with their
//! time, and Google Calendar's reminders of them). Members another step adds to a profile (`linkedin`, `careers`,
//! `notes`) are kept when the profile is written again.
//!
//! The calendar is read from the invitations and reminders Google Calendar sent to Gmail; reading the calendar itself waits
//! for the Google connection (BACKLOG B-61).

use std::collections::BTreeMap;
use std::path::Path;

use broker::Broker;
use serde::Serialize;
use serde_json::Value;

/// Where the profiles are written: beside the mail store, `recruiters` under the data root (`paths.rs`; `D:\casement\recruiters`
/// on the operator's machine). [`write`] creates it.
pub(crate) fn folder() -> std::path::PathBuf {
    crate::paths::data(&["recruiters"])
}
/// Where a profile no longer produced is moved.
const DROPPED: &str = "dropped";
/// The members of a written profile that the mail does not produce, kept when it is written again.
const KEPT: &[&str] = &["linkedin", "careers", "notes", "linkedin_messages"];

/// Parts of an address's local part that name a system or a shared mailbox, not a person.
const MACHINE_PARTS: &[&str] = &[
    "noreply",
    "no",
    "reply",
    "donotreply",
    "naoresponda",
    "nao",
    "responda",
    "noresponder",
    "notification",
    "notifications",
    "mailer",
    "calendar",
    "schedule",
    "bounce",
    "jobs",
    "careers",
    "career",
    "recruiting",
    "recruitment",
    "talent",
    "hiring",
    "vagas",
    "selecao",
    "people",
    "hr",
    "rh",
    "contato",
    "contact",
    "info",
    "hello",
    "team",
    "support",
    "suporte",
    "news",
    "newsletter",
    "marketing",
    "shortlist",
    "apply",
    "staffing",
    "interviews",
    "process",
    "system",
    "admin",
    "alerts",
    "alert",
    "noreplypeople",
    "postmaster",
    "mailer-daemon",
    "recrutamento",
    "equipe",
    "atendimento",
    "novidades",
    "comunicacao",
    "eventos",
    "content",
    "friends",
    "research",
    "learn",
    "announce",
    "sac",
    "vendas",
    "comercial",
    "relacionamento",
    "ouvidoria",
];
/// Labels of a domain that belong to a hiring platform or a mail-sending service, not to an employer.
const MACHINE_DOMAINS: &[&str] = &[
    "greenhouse-mail",
    "greenhouse",
    "gupy",
    "inhire",
    "successfactors",
    "myworkday",
    "workday",
    "lever",
    "ashbyhq",
    "smartrecruiters",
    "icims",
    "teamtailor",
    "linkedin",
    "google",
    "ses-mail",
    "emkt",
    "mkt",
    "contato",
    "inbound",
    "notifications",
    "jobgether",
    "glassdoor",
    "indeed",
    "substack",
    "medium",
    "github",
    "calendly",
    "marketing",
    "email",
    "mails",
    "beehiiv",
    "meetup",
    "pinpoint",
    "csod",
];
/// Mailbox providers: an address there names no company.
const CONSUMER_DOMAINS: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "hotmail.com",
    "outlook.com",
    "live.com",
    "yahoo.com",
    "icloud.com",
    "proton.me",
    "protonmail.com",
    "uol.com.br",
    "bol.com.br",
];

fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split(['.', '_', '-', '+']).filter(|p| !p.is_empty())
}

/// Whether `address` is a system's or a shared mailbox's rather than a person's.
pub(crate) fn is_machine(address: &str) -> bool {
    let Some((local, domain)) = address.to_lowercase().rsplit_once('@').map(|(l, d)| (l.to_owned(), d.to_owned())) else { return true };
    let local_part = parts(&local).any(|p| MACHINE_PARTS.contains(&p)) || MACHINE_PARTS.contains(&local.as_str());
    let domain_part = domain.split('.').any(|label| MACHINE_DOMAINS.contains(&label) || label.starts_with("emkt"));
    // A generated local part (`90de8c61-bb07-...`): a platform's, not a person's.
    let generated = local.chars().filter(char::is_ascii_digit).count() >= 6;
    local_part || domain_part || generated
}

/// The address in a line that holds only an address.
fn address_of(line: &str) -> Option<String> {
    let line = line.trim().trim_matches(|c| c == '<' || c == '>');
    let (local, domain) = line.split_once('@')?;
    let ok = !local.is_empty() && domain.contains('.') && !line.contains(char::is_whitespace) && !line.contains('/');
    ok.then(|| line.to_lowercase())
}

/// A calendar invitation's people (Google Calendar's text: an `Organizer` block with a name and an address, then a
/// `Guests` block of names and addresses): each one's name when the invitation gives it, address and part.
pub(crate) fn calendar_people(body: &str) -> Vec<(Option<String>, String, &'static str)> {
    let mut out = Vec::new();
    let (mut block, mut name): (Option<&'static str>, Option<String>) = (None, None);
    for line in body.lines().map(str::trim) {
        match line {
            "Organizer" | "Organizador" => {
                (block, name) = (Some("organizer"), None);
                continue;
            }
            "Guests" | "Convidados" | "Invitados" => {
                (block, name) = (Some("guest"), None);
                continue;
            }
            _ => {}
        }
        let Some(role) = block else { continue };
        if line.starts_with("View all guest info")
            || line.starts_with("Ver todas")
            || line.starts_with("Reply for")
            || line.starts_with("Invitation from Google")
        {
            block = None;
            continue;
        }
        if line.is_empty() || line.starts_with("http") {
            continue;
        }
        match address_of(line) {
            Some(address) => {
                out.push((name.take(), address, role));
                if role == "organizer" {
                    block = None;
                }
            }
            // `<name> - creator` is the calendar's owner, the candidate: no one's name to keep.
            None if line.ends_with("- creator") => name = None,
            None => name = Some(line.trim_end_matches(" - organizer").trim_end_matches(" - optional").trim().to_owned()),
        }
    }
    out
}

/// A name from an address's local part: `paulo.costa.external` reads `Paulo Costa`.
fn name_from(address: &str) -> String {
    let local = address.split('@').next().unwrap_or_default();
    parts(local)
        .filter(|p| *p != "external" && !p.chars().all(|c| c.is_ascii_digit()))
        .map(|p| {
            let p: String = p.chars().filter(|c| !c.is_ascii_digit()).collect();
            let mut chars = p.chars();
            chars.next().map(|f| f.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
        })
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn company_of(address: &str) -> Option<String> {
    let domain = address.rsplit_once('@')?.1.to_lowercase();
    (!CONSUMER_DOMAINS.contains(&domain.as_str())).then_some(domain)
}

fn day(at: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(at, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// Whether a subject names an interview.
fn interview_subject(subject: &str) -> bool {
    let s = subject.to_lowercase();
    ["interview", "entrevista", "technical", "técnica", "tecnica", "live coding", "tech screen"].iter().any(|w| s.contains(w))
}

/// Words of a subject that speak of a hiring process the candidate is in, not of an offer to many.
const PROCESS_WORDS: &[&str] = &[
    "processo seletivo",
    "proceso de selec",
    "retorno",
    "candidatura",
    "application",
    "next steps",
    "próximos passos",
    "assessment",
    "teste técnico",
    "desafio técnico",
    "parecer",
    "feedback do processo",
    "offer letter",
    "proposta de emprego",
];

/// A sender at most this many of whose messages are kept can be a person writing to a list (Greenhouse sends a recruiter's
/// mail with a `List-Unsubscribe`); one with more is a newsletter.
const LIST_VOLUME: i64 = 10;

/// Whether a message is mail sent to a list rather than to the candidate: it offers to unsubscribe, and either its sender
/// sends many or its subject names no process.
pub(crate) fn bulk(m: &mail_store::Seen) -> bool {
    let s = m.subject.to_lowercase();
    let process = interview_subject(&s) || PROCESS_WORDS.iter().any(|w| s.contains(w));
    let hiring = mail_store::HIRING_CLASSES.contains(&m.class.as_str());
    m.unsubscribe && !hiring && (m.from_volume >= LIST_VOLUME || !process)
}

/// A calendar mail's event title, without Google Calendar's prefix and its `@ <time>` tail; and whether it was cancelled.
fn event_title(subject: &str) -> (String, bool) {
    let mut s = subject.trim();
    let mut canceled = false;
    for prefix in [
        "Notification: ",
        "Invitation from an unknown sender: ",
        "Updated invitation: ",
        "Invitation: ",
        "Canceled: ",
        "Cancelled: ",
        "Canceled event: ",
        "Cancelled event: ",
        "Convite: ",
        "Notificação: ",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            canceled |= prefix.starts_with("Cancel");
            s = rest;
        }
    }
    let s = s.split(" @ ").next().unwrap_or(s).trim();
    (s.to_owned(), canceled)
}

/// The event's time as Google Calendar writes it on its second line (`Friday Jul 3, 2026 ⋅ 11:00 – 12:00`).
fn event_when(body: &str) -> Option<String> {
    body.lines().map(str::trim).find(|l| l.contains(" ⋅ ")).map(str::to_owned)
}

/// One message in a profile.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Contact {
    pub date: String,
    pub subject: String,
    pub class: String,
    /// `sender`, `organizer` or `guest` for the person's own messages; `me` for the person's replies; `company` for the
    /// rest of the company's mail.
    pub role: String,
    pub from: String,
    /// The start of the text, its whitespace folded.
    pub excerpt: String,
    /// The addresses the text links to (a tracking link is kept as it is: it is what the mail holds).
    pub links: Vec<String>,
    pub message_id: String,
}

/// The characters of a message's text a profile keeps.
const EXCERPT: usize = 1_200;
/// The company mail a profile keeps, newest.
const COMPANY_MAIL: usize = 60;

fn excerpt(body: &str) -> String {
    body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(EXCERPT).collect()
}

/// The addresses a text links to, in order, once each; a link on a line that speaks of the candidate (the person's own
/// profile, as a recruiter's mail quotes it) is left out.
pub(crate) fn links(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in body.lines() {
        let lower = line.to_lowercase();
        if lower.contains("candidat") {
            continue;
        }
        for token in line.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | '"' | '\'' | '[' | ']')) {
            if !(token.starts_with("https://") || token.starts_with("http://")) {
                continue;
            }
            let url: String = token.trim_end_matches(['.', ',', ';', ':', '!', '?']).chars().take(400).collect();
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

/// Whether a link leads to a job posting or a company's careers page.
pub(crate) fn job_page(url: &str) -> bool {
    let u = url.to_lowercase();
    let skip = [
        "unsubscribe",
        "interview-kit",
        "privacy",
        "calendar.google",
        "meet.google",
        "/login",
        "track",
        "click.",
        "/schedule",
        "/alerts",
        "search-results",
        "/jobs/search",
        "/comm/jobs/",
        "/agendar",
        "facebook.com",
        "instagram.com",
        "twitter.com",
        "x.com/",
    ];
    let job = [
        "gupy.io",
        "greenhouse.io",
        "lever.co",
        "inhire.app",
        "myworkdayjobs",
        "smartrecruiters",
        "ashbyhq",
        "teamtailor",
        "linkedin.com/jobs/view",
        "/jobs/",
        "/job/",
        "/vagas",
        "/vaga/",
        "/careers",
        "/carreiras",
        "jobs.",
        "careers.",
        "carreiras.",
        "trabalheconosco",
        "workable.com",
    ];
    !skip.iter().any(|s| u.contains(s)) && job.iter().any(|j| u.contains(j))
}

/// Whether a link is a LinkedIn profile.
pub(crate) fn linkedin_profile(url: &str) -> bool {
    url.to_lowercase().contains("linkedin.com/in/")
}

fn contact(m: &mail_store::Seen, role: &str) -> Contact {
    Contact {
        date: day(m.received_at),
        subject: m.subject.clone(),
        class: m.class.clone(),
        role: role.to_owned(),
        from: if m.from_name.is_empty() { m.from_address.clone() } else { format!("{} <{}>", m.from_name, m.from_address) },
        excerpt: excerpt(&m.body),
        links: links(&m.body),
        message_id: m.message_id.clone(),
    }
}

/// A subject without its reply and forward marks, lowercase: a reply's subject reads as the one it answers.
pub(crate) fn thread_of(subject: &str) -> String {
    let mut s = subject.trim().to_lowercase();
    loop {
        let before = s.len();
        for prefix in ["re:", "res:", "fwd:", "fw:", "enc:", "tr:", "rv:"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim_start().to_owned();
            }
        }
        if s.len() == before {
            return s;
        }
    }
}

/// The company a domain names: its label before the public suffix (`northwind.com` reads `northwind`, `fabrikam.com.br` reads `stone`).
pub(crate) fn company_label(domain: &str) -> String {
    let labels: Vec<&str> = domain.split('.').collect();
    let suffix2 = ["com.br", "co.uk", "com.ar", "com.mx", "com.co", "net.br", "org.br"];
    let n = labels.len();
    let joined = if n >= 2 { format!("{}.{}", labels[n - 2], labels[n - 1]) } else { String::new() };
    let i = if suffix2.contains(&joined.as_str()) && n >= 3 { n - 3 } else { n.saturating_sub(2) };
    labels.get(i).copied().unwrap_or(domain).to_owned()
}

/// Where a hiring process stands, as its mail says: the latest decisive message.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// `rejected`, `offer`, `interviewed` or `contacted`.
    pub state: String,
    pub date: String,
    pub subject: String,
    /// The words that decided it.
    pub evidence: String,
}

const REJECTED: &[&str] = &[
    "não seguirá",
    "nao seguira",
    "decidimos seguir com outr",
    "decidimos não seguir",
    "decidimos nao seguir",
    "not move forward",
    "not to move forward",
    "unfortunately",
    "infelizmente",
    "escolhendo outra pessoa",
    "não foi selecionad",
    "nao foi selecionad",
    "no longer under consideration",
    "foi cancelada",
    "não seguir com a sua candidatura",
    "decided to pursue other",
    "lamentamos",
];

fn outcome(mail: &[&Contact], interviewed: bool) -> Outcome {
    let mut latest: Option<Outcome> = None;
    for c in mail {
        let text = format!("{} {}", c.subject, c.excerpt).to_lowercase();
        let decided = if c.class == "offer" {
            Some(("offer", "classified as an offer".to_owned()))
        } else {
            REJECTED.iter().find(|w| text.contains(*w)).map(|w| ("rejected", (*w).to_owned()))
        };
        if let Some((state, evidence)) = decided {
            if latest.as_ref().is_none_or(|l| c.date >= l.date) {
                latest = Some(Outcome { state: state.to_owned(), date: c.date.clone(), subject: c.subject.clone(), evidence });
            }
        }
    }
    latest.unwrap_or_else(|| {
        let last = mail.iter().max_by(|a, b| a.date.cmp(&b.date));
        Outcome {
            state: if interviewed { "interviewed" } else { "contacted" }.to_owned(),
            date: last.map(|c| c.date.clone()).unwrap_or_default(),
            subject: last.map(|c| c.subject.clone()).unwrap_or_default(),
            evidence: String::new(),
        }
    })
}

/// One interview in a profile.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Interview {
    /// The day of the mail that announced it.
    pub date: String,
    pub title: String,
    pub when: Option<String>,
    pub canceled: bool,
}

/// One person, as the mail shows them.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Profile {
    pub name: String,
    pub email: String,
    pub company_domain: Option<String>,
    /// The company the domain names (`northwind`), for the searches of the company's mail and pages.
    pub company: Option<String>,
    pub roles: Vec<String>,
    pub first_contact: String,
    pub last_contact: String,
    pub outcome: Option<Outcome>,
    pub interviews: Vec<Interview>,
    /// The person's own messages: the ones they wrote, organized or were a guest of.
    pub messages: Vec<Contact>,
    /// The person's (the candidate's) replies: sent messages of the same threads.
    pub replies: Vec<Contact>,
    /// The rest of the company's mail: its other people, its hiring platform writing on its behalf.
    pub company_mail: Vec<Contact>,
    /// Job postings and careers pages the mail links to.
    pub job_pages: Vec<String>,
    /// LinkedIn profiles the mail links to (a signature, a recruiter's message).
    pub linkedin_urls: Vec<String>,
}

/// The profiles of the people in `seen`, but the person's own addresses (`own`, lowercase) and systems'. Ordered by last
/// contact, newest first.
pub(crate) fn build(seen: &[mail_store::Seen], own: &[String]) -> Vec<Profile> {
    let mut people: BTreeMap<String, Profile> = BTreeMap::new();
    let mut add = |address: &str, name: Option<String>, role: &str, m: &mail_store::Seen, interview: Option<Interview>| {
        let address = address.to_lowercase();
        if own.contains(&address) || is_machine(&address) {
            return;
        }
        let p = people.entry(address.clone()).or_insert_with(|| Profile {
            name: String::new(),
            email: address.clone(),
            company_domain: company_of(&address),
            company: company_of(&address).map(|d| company_label(&d)),
            roles: Vec::new(),
            first_contact: day(m.received_at),
            last_contact: day(m.received_at),
            outcome: None,
            interviews: Vec::new(),
            messages: Vec::new(),
            replies: Vec::new(),
            company_mail: Vec::new(),
            job_pages: Vec::new(),
            linkedin_urls: Vec::new(),
        });
        if let Some(name) = name.filter(|n| !n.is_empty() && !n.contains('@')) {
            if p.name.is_empty() || role == "sender" {
                p.name = name;
            }
        }
        if !p.roles.iter().any(|r| r == role) {
            p.roles.push(role.to_owned());
        }
        p.last_contact = day(m.received_at);
        if !p.messages.iter().any(|c| c.message_id == m.message_id && c.role == role) {
            p.messages.push(contact(m, role));
        }
        if let Some(i) = interview {
            if !p.interviews.contains(&i) {
                p.interviews.push(i);
            }
        }
    };
    for m in seen {
        let interview = interview_subject(&m.subject).then(|| {
            let (title, canceled) = event_title(&m.subject);
            Interview { date: day(m.received_at), title, when: event_when(&m.body), canceled }
        });
        if !bulk(m) {
            add(&m.from_address, Some(m.from_name.clone()), "sender", m, interview.clone());
        }
        for (name, address, role) in calendar_people(&m.body) {
            add(&address, name, role, m, interview.clone());
        }
    }
    // Google Calendar's reminders carry no people: one joins the profiles whose interview has the same title.
    for m in seen.iter().filter(|m| m.from_address.eq_ignore_ascii_case("calendar-notification@google.com")) {
        let (title, canceled) = event_title(&m.subject);
        let reminder = Interview { date: day(m.received_at), title: title.clone(), when: event_when(&m.body), canceled };
        for p in people.values_mut() {
            let key = |t: &str| t.chars().take(40).collect::<String>().to_lowercase();
            if p.interviews.iter().any(|i| key(&i.title) == key(&title)) && !p.interviews.contains(&reminder) {
                p.interviews.push(reminder.clone());
            }
        }
    }
    let mut out: Vec<Profile> = people
        .into_values()
        .map(|mut p| {
            if p.name.is_empty() {
                p.name = name_from(&p.email);
            }
            p
        })
        .collect();
    out.sort_by(|a, b| b.last_contact.cmp(&a.last_contact).then(a.email.cmp(&b.email)));
    out
}

/// Joins to each profile the candidate's replies (`sent`, the same threads as the person's messages), the rest of its
/// company's mail (`about`, by the company's domain or its name in a subject), the job pages and LinkedIn profiles all of
/// that mail links to, and where the process stands.
pub(crate) fn enrich(profiles: &mut [Profile], sent: &[mail_store::Seen], about: &[mail_store::Seen]) {
    for p in profiles.iter_mut() {
        let threads: Vec<String> = p.messages.iter().map(|c| thread_of(&c.subject)).collect();
        p.replies = sent.iter().filter(|m| threads.contains(&thread_of(&m.subject))).map(|m| contact(m, "me")).collect();
        if let (Some(domain), Some(company)) = (p.company_domain.clone(), p.company.clone()) {
            let own: Vec<&str> = p.messages.iter().map(|c| c.message_id.as_str()).collect();
            let mut mail: Vec<Contact> = about
                .iter()
                .filter(|m| !own.contains(&m.message_id.as_str()))
                .filter(|m| {
                    let from_domain = m.from_address.rsplit_once('@').map(|(_, d)| d.to_lowercase()).unwrap_or_default();
                    from_domain == domain || m.subject.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == company)
                })
                .map(|m| contact(m, "company"))
                .collect();
            mail.reverse();
            mail.truncate(COMPANY_MAIL);
            p.company_mail = mail;
        }
        let all: Vec<&Contact> = p.messages.iter().chain(&p.replies).chain(&p.company_mail).collect();
        for c in &all {
            for link in &c.links {
                // A job page is the company's: its address names the company (a posting of another on a platform, or a
                // LinkedIn alert that lists it among others, is not its page).
                let names_company = p.company.as_deref().is_some_and(|c| link.to_lowercase().contains(c));
                if job_page(link) && names_company && !p.job_pages.contains(link) {
                    p.job_pages.push(link.clone());
                }
                if linkedin_profile(link) && !p.linkedin_urls.contains(link) {
                    p.linkedin_urls.push(link.clone());
                }
            }
        }
        let decided = outcome(&all, !p.interviews.is_empty());
        p.outcome = Some(decided);
    }
}

/// The file of a profile: its address, `@` written `_at_`.
pub(crate) fn file_name(email: &str) -> String {
    let slug: String = email
        .replace('@', "_at_")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
        .collect();
    format!("{slug}.json")
}

/// Writes each profile to `folder`, keeping the members of [`KEPT`] a written file already holds. The count is of the files
/// written.
///
/// # Errors
/// The folder could not be made or a file could not be written.
pub(crate) fn write(folder: &Path, profiles: &[Profile], built_at: &str, source: &str) -> std::io::Result<usize> {
    std::fs::create_dir_all(folder)?;
    for p in profiles {
        let path = folder.join(file_name(&p.email));
        let mut value = serde_json::to_value(p).map_err(std::io::Error::other)?;
        value["built_at"] = Value::from(built_at);
        value["source"] = Value::from(source);
        if let Ok(Ok(old)) = std::fs::read(&path).map(|b| serde_json::from_slice::<Value>(&b)) {
            for key in KEPT {
                if let Some(kept) = old.get(*key) {
                    value[*key] = kept.clone();
                }
            }
        }
        std::fs::write(&path, serde_json::to_vec_pretty(&value).map_err(std::io::Error::other)?)?;
    }
    // A profile an earlier run wrote and this one did not (its person is no longer read as one) is moved aside, not
    // deleted: `dropped` keeps it with whatever was added to it.
    let made: Vec<String> = profiles.iter().map(|p| file_name(&p.email)).collect();
    for entry in std::fs::read_dir(folder)?.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file() && name.ends_with(".json") && !made.contains(&name) {
            let dropped = folder.join(DROPPED);
            std::fs::create_dir_all(&dropped)?;
            std::fs::rename(entry.path(), dropped.join(&name))?;
        }
    }
    Ok(profiles.len())
}

/// `/mail recruiters`: reads the hiring mail of the window, writes the profiles to [`folder`] and lists them.
pub(crate) fn run(broker: &Broker, now: i64) -> String {
    let since = now - crate::mail::DAYS * 86_400;
    let read = broker.shell_read(crate::stores::MAIL, |conn| {
        let seen = mail_store::hiring(conn, since).map_err(|e| e.to_string())?;
        let own = mail_store::own_addresses(conn).map_err(|e| e.to_string())?;
        let mut profiles = build(&seen, &own);
        let mut domains: Vec<String> = profiles.iter().filter_map(|p| p.company_domain.clone()).collect();
        let mut names: Vec<String> = profiles.iter().filter_map(|p| p.company.clone()).collect();
        domains.sort();
        domains.dedup();
        names.sort();
        names.dedup();
        let sent = mail_store::sent(conn, since).map_err(|e| e.to_string())?;
        let about = mail_store::about_companies(conn, &domains, &names, since).map_err(|e| e.to_string())?;
        enrich(&mut profiles, &sent, &about);
        Ok((seen.len(), profiles))
    });
    let (seen, profiles) = match read {
        Ok(read) => read,
        Err(why) => return format!("The kept mail could not be read ({why})."),
    };
    let built_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let folder = folder();
    match write(&folder, &profiles, &built_at, &crate::stores::mail_file().to_string_lossy()) {
        Err(why) => format!("The profiles could not be written to {} ({why}).", folder.display()),
        Ok(n) => {
            let lines: Vec<String> = profiles
                .iter()
                .map(|p| {
                    let company = p.company_domain.as_deref().unwrap_or("no company domain");
                    let state = p.outcome.as_ref().map_or("", |o| o.state.as_str());
                    format!(
                        "{} · {} · {} · {state} · {} messages, {} replies, {} company mail, {} interviews · last {}",
                        p.name,
                        p.email,
                        company,
                        p.messages.len(),
                        p.replies.len(),
                        p.company_mail.len(),
                        p.interviews.len(),
                        p.last_contact
                    )
                })
                .collect();
            format!("{n} people from {seen} hiring messages written to {}:\n{}", folder.display(), lines.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVITE: &str = "This event isn't in your calendar yet\n\nInterview with Northwind\nFriday Jul 3, 2026 ⋅ 11:00 – 12:00\nBrasilia Standard Time - São Paulo\n\nJoin with Google Meet\nhttps://meet.google.com/abc\n\nOrganizer\nPaulo da Costa\npaulo.costa.external@northwind.com\n\nGuests\nme@gmail.com\nschedule@ivy.greenhouse.io\nAna Lopes - optional\nana.lopes@northwind.com\nView all guest info  \nhttps://calendar.google.com/x\n";

    fn seen(id: &str, at: i64, from: &str, name: &str, subject: &str, body: &str) -> mail_store::Seen {
        mail_store::Seen {
            message_id: id.into(),
            received_at: at,
            from_address: from.into(),
            from_name: name.into(),
            subject: subject.into(),
            body: body.into(),
            class: "uncertain".into(),
            unsubscribe: false,
            from_volume: 1,
        }
    }

    #[test]
    fn an_invitation_gives_its_organizer_and_its_guests_with_their_names() {
        let people = calendar_people(INVITE);
        assert_eq!(
            people,
            [
                (Some("Paulo da Costa".to_owned()), "paulo.costa.external@northwind.com".to_owned(), "organizer"),
                (None, "me@gmail.com".to_owned(), "guest"),
                (None, "schedule@ivy.greenhouse.io".to_owned(), "guest"),
                (Some("Ana Lopes".to_owned()), "ana.lopes@northwind.com".to_owned(), "guest"),
            ]
        );
    }

    #[test]
    fn systems_and_shared_mailboxes_are_not_people() {
        for machine in [
            "noreply.interview@umbrella.com",
            "no-reply@us.greenhouse-mail.io",
            "technical.interviews@initech.com",
            "recruiting.process@initech.com",
            "oracle@contato.ppay.me",
            "schedule@ivy.greenhouse.io",
            "calendar-notification@google.com",
            "hiring@globex.com",
            "naoresponda@successfactors.com",
            "shortlist@hooli.com",
        ] {
            assert!(is_machine(machine), "{machine}");
        }
        for person in [
            "paulo.costa.external@northwind.com",
            "laura.neves@contoso.com",
            "eva.borges23@example.test",
            "monica@talentbridge.example",
            "lucas.prado@fabrikam.com",
        ] {
            assert!(!is_machine(person), "{person}");
        }
        assert_eq!(name_from("paulo.costa.external@northwind.com"), "Paulo Costa");
        assert_eq!(name_from("eva.borges23@example.test"), "Eva Borges");
    }

    #[test]
    fn a_profile_joins_the_mail_the_invitation_and_the_calendar_reminder_and_leaves_out_the_person_and_the_systems() {
        let mail = [
            seen(
                "1",
                1_782_000_000,
                "paulo.costa.external@northwind.com",
                "",
                "Invitation from an unknown sender: Interview with Northwind @ Fri Jul 3, 2026 11:00 - 12:00 (GMT-3) (me@gmail.com)",
                INVITE,
            ),
            seen(
                "2",
                1_782_100_000,
                "calendar-notification@google.com",
                "",
                "Notification: Interview with Northwind @ Fri Jul 3, 2026 11:00 - 12:00 (GMT-3) (Me)",
                "You have an upcoming event\n\nInterview with Northwind\nFriday Jul 3, 2026 ⋅ 11:00 – 12:00\n",
            ),
            seen(
                "3",
                1_783_000_000,
                "bruna.tavares.external@northwind.com",
                "Bruna Tavares",
                "Northwind | Retorno do processo seletivo",
                "decidimos seguir com outros perfis",
            ),
            seen("4", 1_783_100_000, "me@gmail.com", "Me", "Re: Northwind | Retorno do processo seletivo", "obrigado"),
        ];
        let profiles = build(&mail, &["me@gmail.com".to_owned()]);
        let emails: Vec<&str> = profiles.iter().map(|p| p.email.as_str()).collect();
        assert_eq!(emails, ["bruna.tavares.external@northwind.com", "ana.lopes@northwind.com", "paulo.costa.external@northwind.com"]);
        let paulo = &profiles[2];
        assert_eq!((paulo.name.as_str(), paulo.company_domain.as_deref()), ("Paulo da Costa", Some("northwind.com")));
        assert_eq!(paulo.roles, ["sender", "organizer"]);
        assert_eq!(paulo.interviews.len(), 2, "the invitation and Google Calendar's reminder: {:?}", paulo.interviews);
        assert_eq!(paulo.interviews[0].title, "Interview with Northwind");
        assert_eq!(paulo.interviews[0].when.as_deref(), Some("Friday Jul 3, 2026 ⋅ 11:00 – 12:00"));
        assert_eq!(profiles[0].name, "Bruna Tavares");
        assert!(profiles[0].interviews.is_empty());
    }

    #[test]
    fn a_profile_holds_the_replies_the_company_mail_the_pages_and_where_the_process_stands() {
        let mail = [seen("3", 1_783_000_000, "bruna.tavares.external@northwind.com", "Bruna Tavares", "Northwind | Retorno do processo seletivo", "Olá! Decidimos seguir com outros perfis.\nVaga: https://jobs.northwind.com/br/123.\nLinkedIn: https://www.linkedin.com/in/bruna-s\nLinkedin do candidato: https://www.linkedin.com/in/me")];
        let mut profiles = build(&mail, &[]);
        let sent = [
            seen("9", 1_783_100_000, "me@gmail.com", "Me", "RE: Northwind | Retorno do processo seletivo", "Obrigado"),
            seen("8", 1_783_100_000, "me@gmail.com", "Me", "Dinner", "x"),
        ];
        let about = [
            seen(
                "5",
                1_781_000_000,
                "no-reply@us.greenhouse-mail.io",
                "",
                "Northwind | Agradecemos pela sua candidatura!",
                "https://boards.greenhouse.io/northwind/jobs/9",
            ),
            seen("6", 1_781_000_001, "no-reply@us.greenhouse-mail.io", "", "Fabrikam | candidatura", "x"),
            mail[0].clone(),
        ];
        enrich(&mut profiles, &sent, &about);
        let p = &profiles[0];
        assert_eq!(p.company.as_deref(), Some("northwind"));
        assert_eq!(p.replies.iter().map(|c| c.message_id.as_str()).collect::<Vec<_>>(), ["9"]);
        assert_eq!(
            p.company_mail.iter().map(|c| c.message_id.as_str()).collect::<Vec<_>>(),
            ["5"],
            "the platform's mail naming Northwind, not Stone's, not the person's own"
        );
        assert_eq!(p.job_pages, ["https://jobs.northwind.com/br/123", "https://boards.greenhouse.io/northwind/jobs/9"]);
        assert_eq!(p.linkedin_urls, ["https://www.linkedin.com/in/bruna-s"], "the candidate's own profile is left out");
        let o = p.outcome.as_ref().unwrap();
        assert_eq!((o.state.as_str(), o.evidence.as_str()), ("rejected", "decidimos seguir com outr"));
        assert_eq!(company_label("fabrikam.com.br"), "fabrikam");
        assert_eq!(thread_of("RES: Fwd: Re: Entrevista"), "entrevista");
    }

    #[test]
    fn mail_to_a_list_is_no_one_s_but_a_recruiter_s_through_a_hiring_platform_is() {
        let list = |subject: &str, volume: i64| mail_store::Seen {
            unsubscribe: true,
            from_volume: volume,
            ..seen("x", 1, "a.b@c.com", "A B", subject, "")
        };
        assert!(bulk(&list("Why even senior developers fail the Rust interview", 63)), "a newsletter");
        assert!(bulk(&list("Oportunidade Consultor SAP SD - Remoto", 2)), "an offer to many");
        assert!(!bulk(&list("Northwind | Retorno do processo seletivo", 4)), "a recruiter through Greenhouse");
        assert!(!bulk(&list("Schedule your interview with Northwind", 3)));
        assert!(!bulk(&seen("x", 1, "eva@gmail.com", "Eva", "Desenvolvedor Java Sênior (vaga)", "")), "no list, a person");
        assert!(is_machine("00000000-0000-0000-0000-000000000000@pinpoint.email") && is_machine("pessoa.r@agencia4.emktlw-09.example"));
        assert!(is_machine("recrutamento.acme@csod.com") && is_machine("comunicacao@marketing.contoso.com"));
        let invite = "Guests\nAlex Doe - creator\ncaio.teixeira@contoso.com\nView all guest info";
        assert_eq!(calendar_people(invite), [(None, "caio.teixeira@contoso.com".to_owned(), "guest")]);
    }

    #[test]
    fn writing_again_keeps_what_another_step_added() {
        let folder = std::env::temp_dir().join(format!("casement-recruiters-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let profiles = build(&[seen("3", 1_783_000_000, "laura.neves@contoso.com", "Laura Neves", "Entrevista RH | Contoso", "x")], &[]);
        write(&folder, &profiles, "t1", "db").unwrap();
        let path = folder.join("laura.neves_at_contoso.com.json");
        let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["linkedin"] = serde_json::json!({"url": "https://www.linkedin.com/in/x"});
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        write(&folder, &profiles, "t2", "db").unwrap();
        let again: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((again["built_at"].as_str(), again["linkedin"]["url"].as_str()), (Some("t2"), Some("https://www.linkedin.com/in/x")));
        assert_eq!(again["name"], "Laura Neves");
        write(&folder, &[], "t3", "db").unwrap();
        assert!(!path.exists() && folder.join(DROPPED).join("laura.neves_at_contoso.com.json").exists(), "moved aside, not deleted");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
