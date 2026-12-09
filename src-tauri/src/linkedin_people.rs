//! `/hunter linkedin`: the people who wrote by InMail and whom the mail does not know become profiles of their own, and
//! their names are looked for in the kept mail (operator, 2026-11-25: "ahora vamos cruzar con emails, calendar etc").
//!
//! A LinkedIn person has no address, so these profiles live in [`folder`], beside the mail's (`/mail recruiters` moves aside
//! only the files of its own folder, not of this one). Each holds the person's conversations ([`hunter::thread_brief`]),
//! their LinkedIn page, and `mail`: the kept messages that name the person, the calendar invitations among them marked.

use std::path::{Path, PathBuf};

use broker::Broker;
use serde_json::{json, Value};

use crate::hunter::{self, fold, key_words};
use crate::recruiters;

/// The folder of the LinkedIn people's profiles, inside the recruiters' one.
/// `linkedin` in [`recruiters::folder`] (`recruiters\linkedin` under the data root, `paths.rs`; `D:\casement` on the operator's
/// machine). [`run`] creates it.
pub(crate) fn folder() -> PathBuf {
    recruiters::folder().join("linkedin")
}
/// The messages of the mail kept per person, best match first.
const MAIL_HITS: u32 = 20;
/// What a written profile keeps from the one it replaces: the parts other commands add.
const KEPT: &[&str] = &["linkedin", "careers", "notes"];

/// The saved InMail conversations that no mail profile's name matches, the way `/hunter messages` matches them.
pub(crate) fn unknown_inmail<'a>(mail_profiles: &[(PathBuf, Value)], threads: &'a [(String, Value)]) -> Vec<&'a (String, Value)> {
    let mut copy = mail_profiles.to_vec();
    let (_, used) = hunter::cross_messages(&mut copy, threads);
    threads
        .iter()
        .filter(|(f, t)| {
            !used.contains(f) && t["row"]["label"] == "InMail" && !key_words(t["participants"].as_str().unwrap_or_default()).is_empty()
        })
        .collect()
}

/// A profile's file: the person's name folded, words joined by `-`.
pub(crate) fn file_name(name: &str) -> String {
    let words: Vec<String> = fold(name).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect();
    format!("{}.json", words.join("-"))
}

/// A kept message is a calendar invitation or reminder: Google Calendar sent it, or its subject says it invites.
pub(crate) fn is_calendar(from: &str, subject: &str) -> bool {
    let s = subject.to_lowercase();
    from.eq_ignore_ascii_case("calendar-notification@google.com")
        || [
            "invitation:",
            "updated invitation",
            "convite:",
            "convite atualizado",
            "invitación:",
            "invitación actualizada",
            "canceled event",
            "evento cancelado",
        ]
        .iter()
        .any(|w| s.starts_with(w) || s.contains(w))
}

/// The message as the profile keeps it.
pub(crate) fn hit_record(h: &mail_store::Hit) -> Value {
    let date = chrono::DateTime::from_timestamp(h.received_at, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    json!({
        "message_id": h.message_id, "date": date, "from": h.from_address, "from_name": h.from_name, "subject": h.subject,
        "class": h.class, "snippet": h.snippet, "calendar": is_calendar(&h.from_address, &h.subject),
        "from_linkedin": h.from_address.to_lowercase().ends_with("linkedin.com"),
    })
}

/// The unknown conversations grouped by person: one person who wrote several InMails is one profile
/// (2026-11-25: Rafaela Bernardino's three conversations were written over one another into one file).
pub(crate) fn by_person<'a>(unknown: &[&'a (String, Value)]) -> Vec<Vec<&'a (String, Value)>> {
    let mut groups: std::collections::BTreeMap<String, Vec<&'a (String, Value)>> = std::collections::BTreeMap::new();
    for t in unknown {
        groups.entry(file_name(t.1["participants"].as_str().unwrap_or_default())).or_default().push(t);
    }
    groups.into_values().collect()
}

/// The profile of the person of `threads` (one person's conversations), with the mail that names them.
pub(crate) fn profile_of(threads: &[&(String, Value)], mail: Vec<Value>, built_at: &str) -> Value {
    let t = &threads[0].1;
    let name = t["participants"].as_str().unwrap_or_default();
    let last_mail = mail.iter().filter_map(|m| m["date"].as_str()).max().map(str::to_owned);
    let profile = threads.iter().find_map(|(_, t)| t["thread"]["profiles"].get(0).cloned()).unwrap_or(Value::Null);
    json!({
        "name": name,
        "email": Value::Null,
        "source": "linkedin",
        "label": t["row"]["label"],
        "linkedin_profile": profile,
        "title": t["thread"]["title"],
        "last_contact": last_mail,
        "linkedin_messages": threads.iter().map(|(f, t)| hunter::thread_brief(f, t)).collect::<Vec<_>>(),
        "mail": mail.clone(),
        "mail_total": mail.len(),
        "mail_from_linkedin": mail.iter().filter(|m| m["from_linkedin"] == true).count(),
        "calendar": mail.iter().filter(|m| m["calendar"] == true).cloned().collect::<Vec<_>>(),
        "built_at": built_at,
    })
}

/// Writes `v` to `path`, keeping the members of [`KEPT`] the file already holds.
fn write_keeping(path: &Path, mut v: Value) -> std::io::Result<()> {
    if let Ok(Ok(old)) = std::fs::read(path).map(|b| serde_json::from_slice::<Value>(&b)) {
        for key in KEPT {
            if let Some(kept) = old.get(*key) {
                v[*key] = kept.clone();
            }
        }
    }
    std::fs::write(path, serde_json::to_vec_pretty(&v).map_err(std::io::Error::other)?)
}

/// `/hunter linkedin`.
pub(crate) fn run(broker: &Broker) -> String {
    let threads = crate::linkedin_inbox::saved_threads();
    if threads.is_empty() {
        return "No LinkedIn conversation is saved yet; /linkedin messages save keeps them.".to_owned();
    }
    let mail_profiles = hunter::profiles_in(&recruiters::folder());
    let unknown = unknown_inmail(&mail_profiles, &threads);
    let people = by_person(&unknown);
    let names: Vec<String> = people.iter().map(|g| key_words(g[0].1["participants"].as_str().unwrap_or_default()).join(" ")).collect();
    let found = broker.shell_read(crate::stores::MAIL, |conn| {
        names
            .iter()
            .map(|n| mail_store::search(conn, n, MAIL_HITS).map(|hits| hits.iter().map(hit_record).collect::<Vec<_>>()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    });
    let found = match found {
        Ok(f) => f,
        Err(why) => return format!("The kept mail could not be read ({why})."),
    };
    let folder = folder();
    if let Err(why) = std::fs::create_dir_all(&folder) {
        return format!("{} could not be made ({why}).", folder.display());
    }
    let built_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (mut written, mut failed, mut in_mail, mut in_calendar) = (0, Vec::new(), Vec::new(), Vec::new());
    for (group, mail) in people.iter().zip(found) {
        let p = profile_of(group, mail, &built_at);
        let name = p["name"].as_str().unwrap_or_default().to_owned();
        let other = p["mail_total"].as_u64().unwrap_or(0) - p["mail_from_linkedin"].as_u64().unwrap_or(0);
        if p["mail_total"].as_u64().unwrap_or(0) > 0 {
            in_mail.push(format!("{name} ({} messages, {other} not from LinkedIn)", p["mail_total"]));
        }
        if p["calendar"].as_array().is_some_and(|a| !a.is_empty()) {
            in_calendar.push(name.clone());
        }
        match write_keeping(&folder.join(file_name(&name)), p) {
            Ok(()) => written += 1,
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    let mut out = format!(
        "LinkedIn people the mail profiles do not know: {} people in {} InMail conversations; {written} profiles written to {}.\nNamed in the kept mail: {} of them. In a calendar invitation: {}.",
        people.len(),
        unknown.len(),
        folder.display(),
        in_mail.len(),
        in_calendar.len()
    );
    if !in_mail.is_empty() {
        out.push_str(&format!("\nIn the mail: {}.", in_mail.join("; ")));
    }
    if !in_calendar.is_empty() {
        out.push_str(&format!("\nIn the calendar: {}.", in_calendar.join(", ")));
    }
    if !failed.is_empty() {
        out.push_str(&format!("\nNot written: {}", failed.join("; ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(who: &str, label: &str) -> Value {
        json!({"participants": who, "row": {"label": label}, "thread": {"title": who, "profiles": ["https://www.linkedin.com/in/x"], "messages": [{"date": "OCT 6", "sender": who, "text": "Oi, vaga"}]}})
    }

    #[test]
    fn the_inmail_people_no_mail_profile_names_are_the_unknown_ones() {
        let profiles = vec![(PathBuf::from("a.json"), json!({"name": "Laura Neves"}))];
        let threads = vec![
            ("t1.json".to_owned(), thread("Laura Rodrigues Neves", "InMail")),
            ("t2.json".to_owned(), thread("Bruno Teste", "InMail")),
            ("t3.json".to_owned(), thread("Ana Conexão", "")),
            ("t4.json".to_owned(), thread("Madonna", "InMail")),
        ];
        let unknown: Vec<&str> = unknown_inmail(&profiles, &threads).iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(unknown, ["t2.json"], "known by the mail, not InMail, and a one-word name are left out");
    }

    #[test]
    fn a_profile_carries_the_conversation_and_the_mail_that_names_the_person() {
        let hit = |from: &str, subject: &str, at: i64| mail_store::Hit {
            message_id: format!("{at}"),
            received_at: at,
            from_address: from.into(),
            from_name: String::new(),
            subject: subject.into(),
            class: String::new(),
            snippet: String::new(),
        };
        let mail = vec![
            hit_record(&hit("messages-noreply@linkedin.com", "Bruno sent you a message", 1_760_000_000)),
            hit_record(&hit("calendar-notification@google.com", "Invitation: Tech screen with Bruno", 1_761_000_000)),
        ];
        let one = ("t2.json".to_owned(), thread("Bruno Teste", "InMail"));
        let two = ("t5.json".to_owned(), thread("Bruno Teste", "InMail"));
        let other = ("t6.json".to_owned(), thread("Ana Lopes", "InMail"));
        let groups = by_person(&[&one, &other, &two]);
        assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2], "one person's two conversations are one profile");
        let p = profile_of(&groups[1], mail, "now");
        assert_eq!(p["linkedin_messages"].as_array().map(Vec::len), Some(2));
        assert_eq!((p["mail_total"].as_u64(), p["mail_from_linkedin"].as_u64()), (Some(2), Some(1)));
        assert_eq!(p["calendar"].as_array().map(Vec::len), Some(1));
        assert_eq!(p["last_contact"], "2025-10-20");
        assert_eq!(p["linkedin_messages"][0]["file"], "t2.json");
        assert_eq!(file_name("João da Silva"), "joao-da-silva.json");
        assert!(!is_calendar("ana@x.com", "Re: vaga"));
        assert!(is_calendar("ana@x.com", "Convite: Entrevista"));
    }
}
