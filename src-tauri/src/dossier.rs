//! A person's file on one matter, kept on Casement's disk so it is not searched for again (operator, 2026-11-27: "tráelo todo
//! de Gmail, tráelo todo de WhatsApp y almacénalo local en el disco D, en alguna estructura que crees, y para tenerlo a la
//! mano"). `dossiers\<name>\` under the data root (`paths.rs`; `B:\casement` on the operator's machine):
//!
//! - `dossier.json`: its sources, the mail's sender domains and the phrases its messages name, the date it starts on, and
//!   the titles of its WhatsApp chats (`/dossier sources <name> <json>`);
//! - `mail\<date>_<id>.md`: each message of the kept mail that matches (`mail_store::mentioning`), whole;
//! - `whatsapp\<chat>.md`: each chat as the peer gave it to Lumi (`ask_peer`), taken from what Casement keeps sealed;
//! - `index.json`: what is in the folder, by count, date, sender and subject.
//!
//! `/dossier save <name>` writes it again from the sources, the same files for the same messages. Lumi reads it with
//! [`DOSSIER_READ`]. The folder is in clear, as the mail store beside it is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use broker::Broker;
use chrono::{NaiveDate, TimeZone, Utc};
use lumi::host::registry::{Impact, Labels, Operation, Registry, Tool, ToolKind};
use lumi::tools::{Entry, ReadOutput, ToolError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

/// Where the dossiers are kept: `dossiers` under the data root (`paths.rs`; `B:\casement\dossiers` on the operator's machine).
/// A dossier's own folder is created by `/dossier sources` and [`save`].
pub(crate) fn root() -> PathBuf {
    crate::paths::data(&["dossiers"])
}
pub(crate) const DOSSIER_READ: &str = "dossier_read";
/// The most text one read gives the model.
const READ_CAP: usize = 20_000;

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub(crate) struct Sources {
    #[serde(default)]
    pub mail_domains: Vec<String>,
    #[serde(default)]
    pub mail_phrases: Vec<String>,
    /// `YYYY-MM-DD`; absent, all the kept mail.
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub chats: Vec<String>,
}

/// A dossier's name: lower-case letters, digits and `-`, so it never leaves the root.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn dir_of(root: &Path, name: &str) -> PathBuf {
    root.join(name)
}

pub(crate) fn sources(root: &Path, name: &str) -> Option<Sources> {
    std::fs::read(dir_of(root, name).join("dossier.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

fn slug(s: &str, most: usize) -> String {
    let mut out: String = s.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out.trim_matches('-').chars().take(most).collect()
}

fn day(at: i64) -> String {
    Utc.timestamp_opt(at, 0).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// A short stable name for a message from its id.
fn short(id: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    format!("{:012x}", h.finish() & 0xffff_ffff_ffff)
}

pub(crate) fn mail_file(m: &mail_store::Seen) -> (String, String) {
    let name =
        format!("{}_{}_{}.md", day(m.received_at), slug(m.from_address.split('@').nth(1).unwrap_or("mail"), 30), short(&m.message_id));
    let text = format!(
        "# {}\n\n- Date: {}\n- From: {} <{}>\n- Message-Id: {}\n\n{}\n",
        if m.subject.is_empty() { "(no subject)" } else { &m.subject },
        Utc.timestamp_opt(m.received_at, 0).single().map(|d| d.to_rfc3339()).unwrap_or_default(),
        m.from_name,
        m.from_address,
        m.message_id,
        m.body.trim()
    );
    (name, text)
}

/// One received line as text: a string as it came, an object as `<time> — <who>: <text>` from the members it has.
pub(crate) fn line_text(l: &Value) -> String {
    if let Some(s) = l.as_str() {
        return s.to_owned();
    }
    let pick = |keys: &[&str]| keys.iter().find_map(|k| l.get(*k).and_then(Value::as_str)).unwrap_or_default().to_owned();
    let at = pick(&["at", "time", "timestamp", "date"]);
    let who = pick(&["from", "author", "sender", "who"]);
    let text = pick(&["text", "body", "message", "content"]);
    if text.is_empty() && who.is_empty() {
        return l.to_string();
    }
    format!("{at} — {who}: {text}")
}

/// What `/dossier save` wrote.
#[derive(Default, Debug)]
pub(crate) struct Saved {
    pub mail: usize,
    pub chats: Vec<(String, usize, bool)>,
    pub missing_chats: Vec<String>,
}

/// Writes the folder from the sources: the matching mail and the chats received, then `index.json`.
pub(crate) fn save(
    dir: &Path,
    src: &Sources,
    mail: &[mail_store::Seen],
    chats: &BTreeMap<String, (Vec<Value>, bool, String)>,
    attached: &[Value],
    archive: &Value,
) -> std::io::Result<Saved> {
    std::fs::create_dir_all(dir.join("mail"))?;
    std::fs::create_dir_all(dir.join("whatsapp"))?;
    let mut saved = Saved::default();
    let mut mail_index = Vec::new();
    for m in mail {
        let (name, text) = mail_file(m);
        std::fs::write(dir.join("mail").join(&name), text)?;
        mail_index
            .push(json!({ "file": format!("mail/{name}"), "date": day(m.received_at), "from": m.from_address, "subject": m.subject }));
        saved.mail += 1;
    }
    let mut chat_index = Vec::new();
    for title in &src.chats {
        let Some((lines, complete, at)) = chats.get(title) else {
            saved.missing_chats.push(title.clone());
            continue;
        };
        let name = format!("{}.md", slug(title, 60));
        let mut text = format!("# {title}\n\n- Received from the peer: {at}\n- Lines: {}\n- Complete: {complete}\n\n", lines.len());
        for l in lines {
            text.push_str(&line_text(l));
            text.push('\n');
        }
        std::fs::write(dir.join("whatsapp").join(&name), text)?;
        std::fs::write(
            dir.join("whatsapp").join(format!("{}.json", slug(title, 60))),
            serde_json::to_vec_pretty(lines).unwrap_or_default(),
        )?;
        chat_index.push(
            json!({ "title": title, "file": format!("whatsapp/{name}"), "lines": lines.len(), "complete": complete, "received_at": at }),
        );
        saved.chats.push((title.clone(), lines.len(), *complete));
    }
    let index = json!({
        "saved_at": Utc::now().to_rfc3339(),
        "sources": src,
        "archive": archive,
        "mail": mail_index,
        "chats": chat_index,
        "missing_chats": saved.missing_chats,
        "attachments": attached,
    });
    std::fs::write(dir.join("index.json"), serde_json::to_vec_pretty(&index).unwrap_or_default())?;
    Ok(saved)
}

/// The files of a chat export worth keeping in a file on a matter: documents and pictures, not voice notes or video.
const DOCUMENTS: &[&str] = &["pdf", "xml", "doc", "docx", "xls", "xlsx", "csv", "jpg", "jpeg", "png"];

/// The newest WhatsApp export of the chat `title` in `dir`: the phone names it `Conversa do WhatsApp com <title>.zip`
/// (pt) or `WhatsApp Chat with <title>.zip` (en), with ` (n)` when saved twice.
pub(crate) fn export_of(dir: &Path, title: &str) -> Option<PathBuf> {
    let folded = title.to_lowercase();
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.ends_with(".zip")
                && ["conversa do whatsapp com ", "whatsapp chat with ", "whatsapp chat - "]
                    .iter()
                    .any(|p| n.strip_prefix(p).is_some_and(|r| r.starts_with(&folded)))
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// Copies the documents of the export `zip` of the chat `title` into `anexos\<chat>\`, each under its own name; the index
/// entries of what is there. A name already there with the same size is not written again.
pub(crate) fn attachments(dir: &Path, title: &str, zip: &Path) -> std::io::Result<Vec<Value>> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?).map_err(std::io::Error::other)?;
    let folder = slug(title, 60);
    let to = dir.join("anexos").join(&folder);
    std::fs::create_dir_all(&to)?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(std::io::Error::other)?;
        // The entry's own name, never its path: nothing leaves the folder.
        let Some(name) = entry.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) else { continue };
        let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !DOCUMENTS.contains(&ext.as_str()) {
            continue;
        }
        let path = to.join(&name);
        if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(entry.size()) {
            let mut file = std::fs::File::create(&path)?;
            std::io::copy(&mut entry, &mut file)?;
        }
        out.push(json!({ "chat": title, "file": format!("anexos/{folder}/{name}"), "bytes": entry.size(), "from": zip.file_name().map(|n| n.to_string_lossy().into_owned()) }));
    }
    Ok(out)
}

/// What the archive held when the dossier was saved, and what of the matching mail is not in it: with no such words an absence
/// here reads as an absence in the mailbox (BUGS `B-dossier-does-not-say-what-it-covers`).
fn covered((messages, span): (u64, Option<(i64, i64)>), before_since: usize) -> Value {
    json!({
        "messages": messages,
        "first": span.map(|(first, _)| day(first)),
        "last": span.map(|(_, last)| day(last)),
        "matching_left_out": { "before_since": before_since },
        "rule": "a mail is here when its sender's domain is one of mail_domains, exactly, or its subject, sender or text holds one of mail_phrases; a mail sent to those domains is here only by a phrase",
    })
}

fn since_of(src: &Sources) -> i64 {
    src.since
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(0, |d| d.and_utc().timestamp())
}

/// What [`received_chats`] returns, by title.
type ReceivedChats = BTreeMap<String, (Vec<Value>, bool, String)>;

/// The chats Casement keeps sealed from a peer, by the title asked: the transfer with the most lines for each title.
fn received_chats(app: &AppHandle, titles: &[String]) -> Result<ReceivedChats, String> {
    let dir = crate::peers_lumi::received_dir(app).ok_or("the received folder could not be found")?;
    let key = crate::peers_lumi::key_of(app)?;
    let (all, _) = crate::peers_lumi::all(&key, &dir);
    let mut out: BTreeMap<String, (Vec<Value>, bool, String)> = BTreeMap::new();
    for title in titles {
        let folded = title.to_lowercase();
        let best =
            all.iter().filter(|t| t.args.to_string().to_lowercase().contains(&folded) && !t.lines.is_empty()).max_by_key(|t| t.lines.len());
        if let Some(t) = best {
            out.insert(title.clone(), (t.lines.clone(), t.complete, t.at.clone()));
        }
    }
    Ok(out)
}

fn usage() -> String {
    let mut text = String::from(
        "Use /dossier to list them, /dossier sources <name> {\"mail_domains\":[…],\"mail_phrases\":[…],\"since\":\"YYYY-MM-DD\",\"chats\":[…]} to set what goes in, and /dossier save <name> to write it to ",
    );
    text.push_str(&root().join("<name>").display().to_string());
    text.push_str("\\.");
    text
}

pub(crate) fn run(app: &AppHandle, args: &str) -> String {
    let root = root();
    let args = args.trim();
    let (verb, rest) = args.split_once(char::is_whitespace).map_or((args, ""), |(v, r)| (v, r.trim()));
    match verb.to_ascii_lowercase().as_str() {
        "" => {
            let names: Vec<String> = std::fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().join("dossier.json").is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            if names.is_empty() {
                format!("No dossier yet. {}", usage())
            } else {
                format!("Dossiers in {}: {}.", root.display(), names.join(", "))
            }
        }
        "sources" => {
            let (name, json) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(n, j)| (n, j.trim()));
            if !valid_name(name) {
                return usage();
            }
            let Ok(src) = serde_json::from_str::<Sources>(json) else { return format!("The sources are not readable JSON. {}", usage()) };
            let dir = dir_of(&root, name);
            match std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(dir.join("dossier.json"), serde_json::to_vec_pretty(&src).unwrap_or_default()))
            {
                Ok(()) => format!(
                    "The sources of {name}: {} mail domains, {} phrases, since {}, {} chats. /dossier save {name} writes it.",
                    src.mail_domains.len(),
                    src.mail_phrases.len(),
                    src.since.as_deref().unwrap_or("the start of the kept mail"),
                    src.chats.len()
                ),
                Err(e) => format!("The sources could not be written: {e}"),
            }
        }
        "save" => {
            if !valid_name(rest) {
                return usage();
            }
            let Some(src) = sources(&root, rest) else { return format!("{rest} has no sources yet. {}", usage()) };
            let Some(broker) = app.try_state::<Arc<Broker>>() else { return "This application's stores are not ready.".to_owned() };
            let domains: Vec<String> = src.mail_domains.iter().map(|d| d.to_lowercase()).collect();
            let (mut mail, held) = match broker.shell_read(crate::stores::MAIL, |conn| {
                let mail = mail_store::mentioning(conn, &domains, &src.mail_phrases, i64::MIN).map_err(|e| e.to_string())?;
                Ok((mail, mail_store::counts(conn).map_err(|e| e.to_string())?))
            }) {
                Ok(read) => read,
                Err(e) => return format!("The mail could not be read: {e}"),
            };
            // Oldest first: the ones before the date asked are counted, not written.
            let since = since_of(&src);
            let before = if src.since.is_some() { mail.partition_point(|m| m.received_at < since) } else { 0 };
            mail.drain(..before);
            let archive = covered(held, before);
            let chats = match received_chats(app, &src.chats) {
                Ok(c) => c,
                Err(e) => return format!("The chats received from the peer cannot be read: {e}."),
            };
            let last = mail.last().map(|m| day(m.received_at)).unwrap_or_default();
            let first = mail.first().map(|m| day(m.received_at)).unwrap_or_default();
            let mut attached = Vec::new();
            let downloads = app.path().download_dir().ok();
            for title in &src.chats {
                let Some(zip) = downloads.as_deref().and_then(|d| export_of(d, title)) else { continue };
                match attachments(&dir_of(&root, rest), title, &zip) {
                    Ok(mut files) => attached.append(&mut files),
                    Err(e) => return format!("The attachments of “{title}” could not be read from {}: {e}", zip.display()),
                }
            }
            match save(&dir_of(&root, rest), &src, &mail, &chats, &attached, &archive) {
                Ok(s) => {
                    let chats = s
                        .chats
                        .iter()
                        .map(|(t, n, c)| format!("“{t}” {n} lines{}", if *c { "" } else { " (incomplete)" }))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let missing = if s.missing_chats.is_empty() {
                        String::new()
                    } else {
                        format!(" Not received from the peer yet: {} (ask Lumi to bring each one).", s.missing_chats.join(", "))
                    };
                    let left_out = if before == 0 {
                        String::new()
                    } else {
                        format!(" {before} older matching messages are left out by the date of the sources.")
                    };
                    let held = match held.1 {
                        Some((from, to)) => format!(" The mail archive goes from {} to {} today.", day(from), day(to)),
                        None => " The mail archive is empty.".to_owned(),
                    };
                    format!(
                        "Saved {rest} in {}: {} messages ({first} to {last}); chats: {}; {} documents of the chats in anexos\\.{missing}{left_out}{held}",
                        dir_of(&root, rest).display(),
                        s.mail,
                        if chats.is_empty() { "none".to_owned() } else { chats },
                        attached.len()
                    )
                }
                Err(e) => format!("The dossier could not be written: {e}"),
            }
        }
        _ => usage(),
    }
}

#[tauri::command]
pub async fn dossier_run(args: String, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || run(&app, &args)).await.map_err(|e| e.to_string())
}

fn labels(en: &str, pt: &str) -> Labels {
    BTreeMap::from([("en".to_owned(), en.to_owned()), ("pt-BR".to_owned(), pt.to_owned())])
}

pub(crate) fn declare(r: &mut Registry) {
    r.tools.push(Tool {
        name: DOSSIER_READ.into(),
        kind: ToolKind::Read,
        effect: None,
        pin_required: false,
        kinds: vec!["dossier".into()],
        scope: "page".into(),
        labels: labels("Reading a dossier", "Lendo um dossiê"),
        card_title: None,
        self_check: false,
    });
    r.operations.push(Operation {
        name: DOSSIER_READ.into(),
        mutates: false,
        outward: false,
        impact: Impact::Low,
        title: labels("Read a dossier", "Ler um dossiê"),
        sets_only_profile_keys: false,
    });
}

/// The index of a dossier, or one of its files (a path the index lists).
/// How many index entries one read of a part gives.
const PAGE: usize = 60;

/// What one read of a dossier asks: its summary (nothing set), one part's entries (`part`: mail, chats or attachments,
/// those holding every word of `query`, from `offset`), or one file whole (`file`).
#[derive(Default)]
pub(crate) struct Ask<'a> {
    pub file: Option<&'a str>,
    pub part: Option<&'a str>,
    pub query: Option<&'a str>,
    pub offset: usize,
}

pub(crate) fn read(root: &Path, name: &str, ask: &Ask<'_>) -> Result<Value, ToolError> {
    if !valid_name(name) || !dir_of(root, name).join("index.json").is_file() {
        return Err(ToolError::reason("dossier.unknown", "no such dossier has been saved; /dossier lists them"));
    }
    let dir = dir_of(root, name);
    let index: Value = std::fs::read(dir.join("index.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let list = |k: &str| index[k].as_array().cloned().unwrap_or_default();
    let Some(file) = ask.file else {
        let Some(part) = ask.part else {
            let mail = list("mail");
            let mut by_chat: BTreeMap<String, usize> = BTreeMap::new();
            for a in list("attachments") {
                *by_chat.entry(a["chat"].as_str().unwrap_or_default().to_owned()).or_default() += 1;
            }
            return Ok(json!({
                "saved_at": index["saved_at"], "sources": index["sources"], "archive": index["archive"],
                "mail": { "count": mail.len(), "first": mail.first().map(|m| m["date"].clone()), "last": mail.last().map(|m| m["date"].clone()) },
                "chats": list("chats"), "missing_chats": index["missing_chats"],
                "attachments": { "count": list("attachments").len(), "by_chat": by_chat },
                "next": "read part mail, chats or attachments (query to filter, offset to page), then a file whole",
            }));
        };
        if !["mail", "chats", "attachments"].contains(&part) {
            return Err(ToolError::reason("dossier.part", "part is mail, chats or attachments"));
        }
        let words: Vec<String> = ask.query.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
        let hit: Vec<Value> = list(part)
            .into_iter()
            .filter(|e| {
                let s = e.to_string().to_lowercase();
                words.iter().all(|w| s.contains(w.as_str()))
            })
            .collect();
        let page: Vec<Value> = hit.iter().skip(ask.offset).take(PAGE).cloned().collect();
        return Ok(
            json!({ "part": part, "matched": hit.len(), "offset": ask.offset, "entries": page, "more": ask.offset + PAGE < hit.len() }),
        );
    };
    if file.starts_with("anexos/") {
        let att = list("attachments")
            .into_iter()
            .find(|e| e["file"] == file)
            .ok_or_else(|| ToolError::reason("dossier.not_listed", "that file is not in the dossier's index"))?;
        let mut read = json!({ "file": file, "attachment": att, "path": dir.join(file.replace('/', "\\")).display().to_string(), "text": null, "note": "a document kept as it came (PDF or picture); its name, chat and size are what this tool reads" });
        crate::sources::note(&mut read, crate::sources::Source::kept("document", file, name));
        return Ok(read);
    }
    let listed =
        index["mail"].as_array().into_iter().flatten().chain(index["chats"].as_array().into_iter().flatten()).any(|e| e["file"] == file);
    if !listed {
        return Err(ToolError::reason("dossier.not_listed", "that file is not in the dossier's index"));
    }
    let text = std::fs::read_to_string(dir.join(file)).map_err(|_| ToolError::reason("dossier.io", "the file cannot be read"))?;
    let cut: String = text.chars().take(READ_CAP).collect();
    let mut read = json!({ "file": file, "chars": text.chars().count(), "text": cut, "more": text.chars().count() > READ_CAP });
    crate::sources::note(&mut read, crate::sources::Source::kept("document", file, name));
    Ok(read)
}

pub(crate) fn entry() -> Entry {
    Entry::read(
        DOSSIER_READ,
        "Reads a dossier the person saved on this computer (name: e.g. empresa). With only name: its summary (counts, dates, chats, attachments per chat). With part (mail, chats or attachments): that part's entries, 60 at a time (offset), filtered by query words (e.g. part attachments, query nfs). With file (a path an entry gives): that message or chat whole, or an attachment's details. Use it before searching the mail or asking a peer again for what a dossier holds. Reads only.",
        json!({
            "name": { "type": "string", "required": true, "description": "The dossier, as /dossier lists it." },
            "part": { "type": "string", "required": false, "description": "mail, chats or attachments." },
            "query": { "type": "string", "required": false, "description": "Words every listed entry holds (subject, sender, file name)." },
            "offset": { "type": "integer", "required": false, "description": "Where the page starts; 0 first." },
            "file": { "type": "string", "required": false, "description": "A file an entry gives, e.g. mail/2026-10-13_….md, whatsapp/….md or anexos/…/NFS 02.pdf." }
        }),
        Box::new(|_scope, args| {
            let ask = Ask { file: args["file"].as_str(), part: args["part"].as_str(), query: args["query"].as_str(), offset: args["offset"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0)) };
            let v = read(&root(), args["name"].as_str().unwrap_or_default(), &ask)?;
            Ok(ReadOutput::new(v, &["dossier"]))
        }),
    )
    // Mail and chats are written by other people.
    .untrusted(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(id: &str, at: i64, from: &str, subject: &str) -> mail_store::Seen {
        mail_store::Seen {
            message_id: id.into(),
            received_at: at,
            from_address: from.into(),
            from_name: "N".into(),
            subject: subject.into(),
            body: "corpo".into(),
            class: "other".into(),
            unsubscribe: false,
            from_volume: 1,
        }
    }

    #[test]
    fn a_dossier_is_written_from_its_sources_and_read_only_by_what_its_index_lists() {
        let root = std::env::temp_dir().join(format!("casement-dossier-{}", ulid::Ulid::new()));
        let src = Sources {
            mail_domains: vec!["agilize.com.br".into()],
            mail_phrases: vec![],
            since: Some("2026-10-01".into()),
            chats: vec!["Agilize Suporte".into(), "Contador".into()],
        };
        let mail = vec![seen("<a@x>", 1_795_000_000, "x@agilize.com.br", "Pagamento confirmado")];
        let mut chats = BTreeMap::new();
        chats.insert(
            "Agilize Suporte".to_owned(),
            (
                vec![json!({"at": "2026-10-14T20:43", "from": "Agilize", "text": "Olá"}), json!("linha simples")],
                true,
                "2026-11-27T00:00:00Z".to_owned(),
            ),
        );
        let archive = covered((9, Some((1_000_000_000, 1_795_000_000))), 2);
        let s = save(&root.join("empresa"), &src, &mail, &chats, &[], &archive).unwrap();
        assert_eq!((s.mail, s.chats.len(), s.missing_chats.clone()), (1, 1, vec!["Contador".to_owned()]));
        let summary = read(&root, "empresa", &Ask::default()).unwrap();
        assert_eq!(summary["mail"]["count"], 1);
        assert_eq!((summary["archive"]["first"].as_str(), summary["archive"]["last"].as_str()), (Some("2001-09-09"), Some("2026-11-18")));
        assert_eq!(summary["archive"]["matching_left_out"]["before_since"], 2);
        let page = read(&root, "empresa", &Ask { part: Some("mail"), query: Some("pagamento"), ..Ask::default() }).unwrap();
        assert_eq!(page["matched"], 1);
        assert_eq!(read(&root, "empresa", &Ask { part: Some("mail"), query: Some("nada"), ..Ask::default() }).unwrap()["matched"], 0);
        let file = page["entries"][0]["file"].as_str().unwrap().to_owned();
        assert!(file.starts_with("mail/") && file.contains("agilize-com-br"));
        assert!(read(&root, "empresa", &Ask { file: Some(&file), ..Ask::default() }).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Pagamento confirmado"));
        let chat = read(&root, "empresa", &Ask { file: Some("whatsapp/agilize-suporte.md"), ..Ask::default() }).unwrap();
        assert!(
            chat["text"].as_str().unwrap().contains("2026-10-14T20:43 — Agilize: Olá")
                && chat["text"].as_str().unwrap().contains("linha simples")
        );
        assert!(
            read(&root, "empresa", &Ask { file: Some("../../x"), ..Ask::default() }).is_err()
                && read(&root, "Empresa", &Ask::default()).is_err()
        );
        // a second save writes the same files
        save(&root.join("empresa"), &src, &mail, &chats, &[], &archive).unwrap();
        assert_eq!(std::fs::read_dir(root.join("empresa").join("mail")).unwrap().count(), 1);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_start_date_is_read_as_the_day_s_first_second() {
        assert_eq!(day(since_of(&Sources { since: Some("2026-10-14".into()), ..Default::default() })), "2026-10-14");
        assert_eq!(since_of(&Sources::default()), 0);
    }

    #[test]
    fn a_chat_export_gives_its_documents_never_its_voice_notes_nor_a_path_outside() {
        let root = std::env::temp_dir().join(format!("casement-dossier-zip-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("Conversa do WhatsApp com Contador Direto for Devs (2).zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                ("Conversa do WhatsApp com Contador.txt", "chat"),
                ("NFS 02.pdf", "%PDF nota"),
                ("PTT-1.opus", "voz"),
                ("../escape.pdf", "x"),
            ] {
                w.start_file(name, o).unwrap();
                std::io::Write::write_all(&mut w, body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        assert_eq!(export_of(&root, "Contador Direto for Devs"), Some(zip_path.clone()));
        assert_eq!(export_of(&root, "Agilize"), None);
        let got = attachments(&root.join("d"), "Contador Direto for Devs", &zip_path).unwrap();
        let files: Vec<&str> = got.iter().map(|v| v["file"].as_str().unwrap()).collect();
        assert_eq!(files, ["anexos/contador-direto-for-devs/NFS 02.pdf"]);
        assert_eq!(
            std::fs::read_to_string(root.join("d").join("anexos").join("contador-direto-for-devs").join("NFS 02.pdf")).unwrap(),
            "%PDF nota"
        );
        assert!(!root.join("escape.pdf").exists() && !root.join("d").join("escape.pdf").exists());
        std::fs::remove_dir_all(root).ok();
    }
}
