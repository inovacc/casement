//! The person's ChatGPT history kept on Casement's disk (operator, 2026-11-27: "se abre un chat y tú internamente consigues
//! traer toda la estructura del chat y colocarlo en un archivo dentro del disco de Casement y poder recorrer todos los chats,
//! todos los proyectos"). `/chatgpt export` reads, through the ChatGPT tab's own signed-in session, every conversation, archived
//! ones, every project with its instructions and the chats inside it, and writes `chatgpt\` under the data root (`paths.rs`; `D:\casement` on the operator's machine):
//!
//! - `index.json`: every conversation (id, title, dates, project, file) and every project (id, name, chats);
//! - `projects\<project>.json`: the project as ChatGPT gives it (name, instructions, dates);
//! - `conversations\<id>.json`: the conversation as ChatGPT gives it, and `<id>.md` its messages in order, the branch shown.
//!
//! Proven in the tab's DevTools console before this was written (2026-11-27, desktop-hand captures `…1795752427553-e2zzkn.png` and
//! `…1795752844229-7knfss.png`): `/api/auth/session` gives the session's token; `/backend-api/conversations?offset&limit=100`
//! pages the list (P2: 200, 100 items; P7: a second page of 100, 1 archived with `is_archived=true`, 19 of the first 100 in a
//! project); `/backend-api/gizmos/snorlax/sidebar` pages the projects by a string `cursor` (P3, P5); `/backend-api/gizmos/<id>/
//! conversations?cursor=` pages a project's chats (P6); `/backend-api/conversation/<id>` gives one with its `mapping` and
//! `current_node` (P4); a fetch started in the page and read back from a page variable comes back whole (P8, P9).
//!
//! The token never leaves the page: each request is made by the page and only its answer is read. Nothing is sent to ChatGPT
//! but reads. A second run writes only the conversations whose `update_time` changed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, Webview};

/// Where the history is kept: `chatgpt` under the data root (`paths.rs`; `D:\casement\chatgpt` on the operator's machine).
/// [`export`] creates `conversations` and `projects` in it.
pub(crate) fn root() -> PathBuf {
    crate::paths::data(&["chatgpt"])
}
/// The gap between two requests, so the export reads like a person scrolling, not a burst.
const GAP: Duration = Duration::from_millis(400);
/// The longest one request may take.
const ONE: Duration = Duration::from_secs(60);
/// The most pages of any one list: past it the list is cut and the answer says so.
const MOST_PAGES: usize = 200;

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The turn of the ChatGPT tab: `/chatgpt export` and `/chatgpt save` both drive the same page, so only one runs. It is
/// given back when dropped, by a panic too.
pub(crate) struct TabTurn(());

impl TabTurn {
    pub(crate) fn take() -> Option<Self> {
        // `then`, not `then_some`: a turn built and dropped on a refusal would give back the one in use.
        (!RUNNING.swap(true, Ordering::SeqCst)).then(|| Self(()))
    }
}

impl Drop for TabTurn {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// One request made by the page with its session, and its answer: the HTTP status and the JSON it gave.
fn get(page: &Webview, key: &str, path: &str) -> Result<(u16, Value), String> {
    let var = format!("__casement_export_{key}");
    let path_js = serde_json::to_string(path).unwrap_or_default();
    let start = format!(
        "(window.{var}={{state:'pending'}},fetch('/api/auth/session').then(r=>r.json()).then(s=>fetch({path_js},{{headers:{{Authorization:'Bearer '+s.accessToken}}}})).then(r=>r.text().then(t=>{{window.{var}={{state:'done',status:r.status,text:t}}}})).catch(e=>{{window.{var}={{state:'error',status:0,text:String(e)}}}}),'started')"
    );
    // A value, not a text: `eval` reads a text as JSON once more.
    crate::site_map::run::eval(page, &format!("({{started:{start}}})"))?;
    let deadline = Instant::now() + ONE;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let read = crate::site_map::run::eval(page, &format!("(window.{var}&&window.{var}.state!=='pending'?window.{var}:null)"))?;
        if read.is_object() {
            crate::site_map::run::eval(page, &format!("(delete window.{var},true)")).ok();
            let status = read["status"].as_u64().and_then(|s| u16::try_from(s).ok()).unwrap_or(0);
            let text = read["text"].as_str().unwrap_or_default();
            if read["state"] == "error" {
                return Err(format!("the page could not reach ChatGPT ({text})"));
            }
            return Ok((status, serde_json::from_str(text).unwrap_or(Value::Null)));
        }
        if Instant::now() > deadline {
            return Err("ChatGPT did not answer in time".into());
        }
    }
}

/// What `get_ok` answers when ChatGPT still asks to slow down after every wait: the export stops there instead of failing
/// each conversation after it. Seen 2026-11-27: a 429 on every conversation after about 700, 415 of them failed at
/// three tries each, about one a minute, while the list itself still answered 200 (console probe, same tab).
const SLOW: &str = "ChatGPT kept asking to slow down";
/// The waits after a 429, growing, before the next try of the same request.
const BACKOFF: [u64; 4] = [20, 60, 180, 600];

/// `get`, waiting longer each time ChatGPT asks to slow down (429).
fn get_ok(page: &Webview, key: &str, path: &str) -> Result<Value, String> {
    for attempt in 0..=BACKOFF.len() {
        std::thread::sleep(GAP);
        let (status, v) = get(page, key, path)?;
        match status {
            200 => return Ok(v),
            429 => match BACKOFF.get(attempt) {
                Some(wait) => std::thread::sleep(Duration::from_secs(*wait)),
                None => break,
            },
            401 | 403 => return Err("ChatGPT refused the session: sign in to ChatGPT in its tab, then run /chatgpt export again".into()),
            other => return Err(format!("ChatGPT answered {other} for {}", path.split('?').next().unwrap_or(path))),
        }
    }
    Err(SLOW.into())
}

/// The messages of a conversation in order: from its `current_node` up through each `parent`, then reversed (the branch the
/// person last saw); each as `(role, time, text)`, empty and system messages left out.
pub(crate) fn messages(conv: &Value) -> Vec<(String, f64, String)> {
    let mapping = &conv["mapping"];
    let mut out = Vec::new();
    let mut node = conv["current_node"].as_str().map(str::to_owned);
    let mut guard = 0;
    while let Some(id) = node {
        guard += 1;
        if guard > 100_000 {
            break;
        }
        let n = &mapping[&id];
        let m = &n["message"];
        let role = m["author"]["role"].as_str().unwrap_or_default();
        let text = m["content"]["parts"]
            .as_array()
            .map(|ps| ps.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default();
        let text = if text.is_empty() { m["content"]["text"].as_str().unwrap_or_default().to_owned() } else { text };
        if !text.trim().is_empty() && role != "system" {
            out.push((role.to_owned(), m["create_time"].as_f64().unwrap_or(0.0), text));
        }
        node = n["parent"].as_str().map(str::to_owned);
    }
    out.reverse();
    out
}

fn day(t: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    chrono::DateTime::from_timestamp(t as i64, 0).map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

/// A time ChatGPT gives either as seconds or as an RFC 3339 text, as seconds.
fn seconds(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp() as f64))
        .unwrap_or(0.0)
}

pub(crate) fn markdown(conv: &Value, project: Option<&str>) -> String {
    let mut s = format!(
        "# {}\n\n- Id: {}\n- Created: {}\n- Updated: {}\n",
        conv["title"].as_str().unwrap_or("(untitled)"),
        conv["conversation_id"].as_str().unwrap_or_default(),
        day(seconds(&conv["create_time"])),
        day(seconds(&conv["update_time"]))
    );
    if let Some(p) = project {
        s.push_str(&format!("- Project: {p}\n"));
    }
    s.push('\n');
    for (role, at, text) in messages(conv) {
        s.push_str(&format!("## {role} · {}\n\n{}\n\n", day(at), text.trim()));
    }
    s
}

fn slug(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    out.trim_matches('-').chars().take(60).collect()
}

/// An id ChatGPT gives, kept only when it is made of letters, digits and `-`, so it never leaves the folder as a file name.
fn safe_id(id: &str) -> Option<&str> {
    (!id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(id)
}

struct Listed {
    title: String,
    update: f64,
    project: Option<String>,
    archived: bool,
}

/// What [`list`] returns.
type Listing = (BTreeMap<String, Listed>, Vec<Value>, Vec<String>);

/// Every conversation the account lists, archived ones and every project's, with every project.
fn list(page: &Webview, note: &dyn Fn(String)) -> Result<Listing, String> {
    let mut found: BTreeMap<String, Listed> = BTreeMap::new();
    let mut cut = Vec::new();
    for archived in [false, true] {
        let mut offset = 0;
        for n in 0.. {
            if n == MOST_PAGES {
                cut.push(if archived { "archived list" } else { "conversation list" }.to_owned());
                break;
            }
            let v = get_ok(
                page,
                "list",
                &format!(
                    "/backend-api/conversations?offset={offset}&limit=100&order=updated{}",
                    if archived { "&is_archived=true" } else { "" }
                ),
            )?;
            let items = v["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                break;
            }
            for i in &items {
                if let Some(id) = i["id"].as_str().and_then(safe_id) {
                    found.entry(id.to_owned()).or_insert(Listed {
                        title: i["title"].as_str().unwrap_or_default().to_owned(),
                        update: seconds(&i["update_time"]),
                        project: i["gizmo_id"].as_str().map(str::to_owned),
                        archived,
                    });
                }
            }
            offset += items.len();
            note(format!("ChatGPT export: {} conversations listed…", found.len()));
        }
    }
    let mut projects = Vec::new();
    let mut cursor: Option<String> = None;
    for n in 0.. {
        if n == MOST_PAGES {
            cut.push("project list".into());
            break;
        }
        let path = match &cursor {
            Some(c) => format!("/backend-api/gizmos/snorlax/sidebar?conversations_per_gizmo=0&cursor={}", urlencoding(c)),
            None => "/backend-api/gizmos/snorlax/sidebar?conversations_per_gizmo=0".to_owned(),
        };
        let v = get_ok(page, "projects", &path)?;
        let items = v["items"].as_array().cloned().unwrap_or_default();
        projects.extend(items.iter().map(|i| i["gizmo"]["gizmo"].clone()));
        cursor = v["cursor"].as_str().map(str::to_owned);
        if items.is_empty() || cursor.is_none() {
            break;
        }
    }
    for p in &projects {
        let Some(gid) = p["id"].as_str().and_then(safe_id) else { continue };
        let mut cursor = "0".to_owned();
        for n in 0.. {
            if n == MOST_PAGES {
                cut.push(format!("chats of project {gid}"));
                break;
            }
            let v = get_ok(page, "project", &format!("/backend-api/gizmos/{gid}/conversations?cursor={}", urlencoding(&cursor)))?;
            for i in v["items"].as_array().into_iter().flatten() {
                if let Some(id) = i["id"].as_str().and_then(safe_id) {
                    let e = found.entry(id.to_owned()).or_insert(Listed {
                        title: i["title"].as_str().unwrap_or_default().to_owned(),
                        update: seconds(&i["update_time"]),
                        project: None,
                        archived: false,
                    });
                    e.project = Some(gid.to_owned());
                }
            }
            match v["cursor"].as_str() {
                Some(c) if !c.is_empty() => cursor = c.to_owned(),
                _ => break,
            }
        }
        note(format!("ChatGPT export: {} projects read, {} conversations listed…", projects.len(), found.len()));
    }
    Ok((found, projects, cut))
}

fn urlencoding(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The update time each kept conversation had when it was written, from the last `index.json`: its `kept`, or, in an index
/// written before `kept` existed (only at the end of a run, when every listed conversation had been read), its `update_time`.
fn kept_updates(root: &Path) -> BTreeMap<String, f64> {
    let index: Value = std::fs::read(root.join("index.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    index["conversations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let at = if c.get("kept").is_some() { c["kept"].as_f64() } else { c["update_time"].as_f64() };
            Some((c["id"].as_str()?.to_owned(), at?))
        })
        .collect()
}

/// `index.json`: every listed conversation with whether it is on disk (`kept`, the update time its file holds, or null),
/// every project, what failed and what was cut; `complete` only when a run read the whole list.
#[allow(clippy::too_many_arguments)]
fn write_index(
    root: &Path,
    found: &BTreeMap<String, Listed>,
    names: &BTreeMap<String, String>,
    projects: &[Value],
    kept: &BTreeMap<String, f64>,
    failed: &[String],
    cut: &[String],
    complete: bool,
) -> Result<(), String> {
    let conversations: Vec<Value> = found
        .iter()
        .map(|(id, l)| json!({ "id": id, "title": l.title, "update_time": l.update, "updated": day(l.update), "project": l.project, "project_name": l.project.as_ref().and_then(|g| names.get(g)), "archived": l.archived, "file": format!("conversations/{id}.md"), "kept": kept.get(id) }))
        .collect();
    let project_rows: Vec<Value> = projects
        .iter()
        .map(|p| {
            let gid = p["id"].as_str().unwrap_or_default();
            json!({ "id": gid, "name": p["display"]["name"], "created_at": p["created_at"], "chats": found.values().filter(|l| l.project.as_deref() == Some(gid)).count(), "file": format!("projects/{gid}.json"), "slug": slug(p["display"]["name"].as_str().unwrap_or(gid)) })
        })
        .collect();
    let index = json!({ "exported_at": chrono::Utc::now().to_rfc3339(), "complete": complete, "on_disk": kept.len(), "conversations": conversations, "projects": project_rows, "failed": failed, "cut": cut });
    // Written whole beside it, then moved over it, so a reader never meets half a file.
    let tmp = root.join("index.json.part");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&index).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, root.join("index.json")).map_err(|e| e.to_string())
}

/// The update time a conversation file on disk was written with, read from the file itself, so a run that never wrote
/// its `index.json` (stopped, or still running when Casement closed) is not read again from the start.
fn kept_update(file: &Path) -> Option<f64> {
    let v: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    Some(seconds(&v["update_time"])).filter(|u| *u > 0.0)
}

/// The conversations in the order they are read: the most recently updated first, so this week's are on disk first.
fn newest_first(found: &BTreeMap<String, Listed>) -> Vec<(&String, &Listed)> {
    let mut order: Vec<(&String, &Listed)> = found.iter().collect();
    order.sort_by(|a, b| b.1.update.total_cmp(&a.1.update));
    order
}

fn export(page: &Webview, root: &Path, note: &dyn Fn(String)) -> Result<String, String> {
    let (found, projects, cut) = list(page, note)?;
    std::fs::create_dir_all(root.join("conversations")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("projects")).map_err(|e| e.to_string())?;
    let names: BTreeMap<String, String> = projects
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?.to_owned(), p["display"]["name"].as_str().unwrap_or_default().to_owned())))
        .collect();
    for p in &projects {
        let Some(gid) = p["id"].as_str().and_then(safe_id) else { continue };
        std::fs::write(root.join("projects").join(format!("{gid}.json")), serde_json::to_vec_pretty(p).unwrap_or_default())
            .map_err(|e| e.to_string())?;
    }
    let before = kept_updates(root);
    // What is on disk for each conversation: the update time its file was written with. The index carries it as `kept`,
    // and is written as soon as the list is known and again every ten conversations, so Lumi's `chatgpt_read` finds the
    // chats already kept while the export still runs (asked 2026-11-27: Lumi could not read a chat that was on disk,
    // because `index.json` only appeared at the end).
    let mut kept: BTreeMap<String, f64> = BTreeMap::new();
    let (mut written, mut same, mut failed) = (0, 0, Vec::new());
    let total = found.len();
    let mut stopped_at = None;
    let order = newest_first(&found);
    for (id, _) in &order {
        let file = root.join("conversations").join(format!("{id}.json"));
        if let Some(u) = before.get(*id).copied().or_else(|| kept_update(&file)).filter(|_| file.is_file()) {
            kept.insert((*id).clone(), u);
        }
    }
    write_index(root, &found, &names, &projects, &kept, &failed, &cut, false)?;
    for (n, (id, l)) in order.into_iter().enumerate() {
        let file = root.join("conversations").join(format!("{id}.json"));
        if kept.get(id).is_some_and(|u| (u - l.update).abs() < 1.0) {
            same += 1;
            continue;
        }
        match get_ok(page, "conv", &format!("/backend-api/conversation/{id}")) {
            Ok(conv) => {
                let project = l.project.as_deref().map(|g| names.get(g).map_or(g, String::as_str));
                std::fs::write(&file, serde_json::to_vec_pretty(&conv).unwrap_or_default()).map_err(|e| e.to_string())?;
                std::fs::write(root.join("conversations").join(format!("{id}.md")), markdown(&conv, project)).map_err(|e| e.to_string())?;
                kept.insert(id.clone(), l.update);
                written += 1;
            }
            Err(e) if e == SLOW => {
                stopped_at = Some(n + 1);
                break;
            }
            Err(e) => failed.push(format!("{id}: {e}")),
        }
        if n % 10 == 0 {
            write_index(root, &found, &names, &projects, &kept, &failed, &cut, false)?;
            note(format!("ChatGPT export: {}/{total} conversations ({written} written, {same} unchanged)…", n + 1));
        }
    }
    write_index(root, &found, &names, &projects, &kept, &failed, &cut, stopped_at.is_none())?;
    let mut answer = format!(
        "ChatGPT exported to {}: {total} conversations ({written} written, {same} unchanged), {} projects.",
        root.display(),
        projects.len()
    );
    if let Some(at) = stopped_at {
        answer.push_str(&format!(
            " Stopped at {at}/{total}: ChatGPT kept asking to slow down; run /chatgpt export again later, it keeps what is on disk."
        ));
    }
    if !failed.is_empty() {
        answer.push_str(&format!(" {} could not be read; /chatgpt export tries them again.", failed.len()));
    }
    if !cut.is_empty() {
        answer.push_str(&format!(" Cut at {MOST_PAGES} pages: {}.", cut.join(", ")));
    }
    Ok(answer)
}

/// Whether the person lets Casement read ChatGPT's page (`/preference chatgpt.page-read on`).
pub(crate) fn can_read(app: &AppHandle) -> bool {
    let store = app.try_state::<crate::theme::Store>();
    store.and_then(|s| s.0.lock().ok().map(|p| p.site_capability("chatgpt", "page_read"))).unwrap_or(false)
}

/// `/chatgpt export`: starts the export on a thread of its own; Lumi's panel shows how far it is and what it kept.
pub(crate) fn start(app: &AppHandle) -> String {
    if !can_read(app) {
        return "Turn on `/preference chatgpt.page-read on` first: the export reads your ChatGPT history through its tab.".into();
    }
    let Some(page) = crate::tabs::page_of(app, &["chatgpt"]) else {
        return "Open ChatGPT first (/app open chatgpt), signed in; then /chatgpt export.".into();
    };
    let Some(turn) = TabTurn::take() else {
        return "An export or a save is already reading the ChatGPT tab; its note shows how far it is.".into();
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let _turn = turn;
        let note = |text: String| {
            let _ = app.emit_to("lumi", "chatgpt-export", json!({ "text": text }));
        };
        let result = export(&page, &root(), &note);
        note(result.unwrap_or_else(|e| format!("ChatGPT export stopped: {e}.")));
    });
    format!(
        "Exporting your ChatGPT history to {} through its tab; the note shows how far it is. Leave the ChatGPT tab open.",
        root().display()
    )
}

#[tauri::command]
pub async fn chatgpt_run(args: String, app: AppHandle) -> String {
    let args = args.trim();
    let (verb, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    match (verb.to_ascii_lowercase().as_str(), rest.trim()) {
        ("export" | "exportar", "") => start(&app),
        ("save" | "guardar", address) => crate::chatgpt_save::start(&app, address),
        ("open" | "abrir", name) => crate::chatgpt_open::run(&app, name).await,
        _ => format!(
            "Use /chatgpt export: keeps every ChatGPT conversation and project in {}. /chatgpt save [address]: keeps one chat, the one the tab shows or the one at the address, as a markdown file. {}",
            root().display(),
            crate::chatgpt_open::USAGE
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_reads_as_its_shown_branch_in_order_without_system_or_empty_messages() {
        let conv = json!({
            "title": "Ideia", "conversation_id": "c1", "create_time": 1_790_000_000.0, "update_time": "2026-10-01T10:00:00Z", "current_node": "d",
            "mapping": {
                "root": { "message": null, "parent": null },
                "a": { "message": { "author": {"role": "system"}, "content": {"parts": ["sys"]}, "create_time": 1.0 }, "parent": "root" },
                "b": { "message": { "author": {"role": "user"}, "content": {"parts": ["Quero um app"]}, "create_time": 2.0 }, "parent": "a" },
                "x": { "message": { "author": {"role": "assistant"}, "content": {"parts": ["ramo antigo"]}, "create_time": 3.0 }, "parent": "b" },
                "c": { "message": { "author": {"role": "assistant"}, "content": {"parts": ["Assim:"]}, "create_time": 3.5 }, "parent": "b" },
                "d": { "message": { "author": {"role": "user"}, "content": {"parts": [""]}, "create_time": 4.0 }, "parent": "c" }
            }
        });
        let m = messages(&conv);
        assert_eq!(m.iter().map(|(r, _, t)| format!("{r}:{t}")).collect::<Vec<_>>(), ["user:Quero um app", "assistant:Assim:"]);
        let md = markdown(&conv, Some("Casement"));
        assert!(
            md.starts_with("# Ideia") && md.contains("- Project: Casement") && md.contains("2026-10-01") && !md.contains("ramo antigo")
        );
    }

    #[test]
    fn only_one_command_reads_the_tab_and_a_panic_gives_the_turn_back() {
        let first = TabTurn::take().expect("free");
        assert!(TabTurn::take().is_none());
        assert!(TabTurn::take().is_none(), "a refusal must not free the tab");
        drop(first);
        let held = std::thread::spawn(|| {
            let _turn = TabTurn::take().expect("free again");
            panic!("the reading failed");
        });
        assert!(held.join().is_err());
        assert!(TabTurn::take().is_some());
    }

    #[test]
    fn ids_and_cursors_never_leave_the_folder_or_the_query() {
        assert_eq!(safe_id("g-p-6a12"), Some("g-p-6a12"));
        assert_eq!(safe_id("../x"), None);
        assert_eq!(safe_id(""), None);
        assert_eq!(urlencoding("a b&c=d/"), "a%20b%26c%3Dd%2F");
    }

    #[test]
    fn the_newest_are_read_first_and_a_file_on_disk_says_when_it_was_written() {
        let listed = |update: f64| Listed { title: String::new(), update, project: None, archived: false };
        let found =
            BTreeMap::from([("6a-old".to_owned(), listed(10.0)), ("6b-new".to_owned(), listed(30.0)), ("6a-mid".to_owned(), listed(20.0))]);
        assert_eq!(newest_first(&found).iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["6b-new", "6a-mid", "6a-old"]);

        let dir = std::env::temp_dir().join(format!("casement-chatgpt-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("c.json");
        std::fs::write(&file, br#"{"update_time": 1795700000.25}"#).unwrap();
        assert_eq!(kept_update(&file), Some(1_795_700_000.25));
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(kept_update(&file), None);
        assert_eq!(kept_update(&dir.join("missing.json")), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_index_written_mid_run_says_which_chats_are_on_disk_and_lumi_reads_only_those() {
        let root = std::env::temp_dir().join(format!("casement-chatgpt-index-{}", std::process::id()));
        std::fs::create_dir_all(root.join("conversations")).unwrap();
        let listed = |title: &str, update: f64| Listed { title: title.to_owned(), update, project: None, archived: false };
        let found = BTreeMap::from([
            ("c-jira".to_owned(), listed("Jira para cuentas personales", 30.0)),
            ("c-old".to_owned(), listed("Receita", 10.0)),
        ]);
        std::fs::write(root.join("conversations").join("c-jira.md"), "# Jira para cuentas personales\n\nJira Free").unwrap();
        let kept = BTreeMap::from([("c-jira".to_owned(), 30.0)]);
        write_index(&root, &found, &BTreeMap::new(), &[], &kept, &[], &[], false).unwrap();

        // The next run keeps only what is on disk, never a listed time it has not read.
        assert_eq!(kept_updates(&root), BTreeMap::from([("c-jira".to_owned(), 30.0)]));
        let summary = crate::chatgpt_lumi::chatgpt(&root, &json!({})).unwrap();
        assert_eq!(
            (summary["complete"].clone(), summary["on_disk"].clone(), summary["conversations"].clone()),
            (json!(false), json!(1), json!(2))
        );
        let hit = crate::chatgpt_lumi::chatgpt(&root, &json!({ "part": "conversations", "query": "jira" })).unwrap();
        assert_eq!((hit["entries"][0]["id"].clone(), hit["entries"][0]["on_disk"].clone()), (json!("c-jira"), json!(true)));
        assert!(crate::chatgpt_lumi::chatgpt(&root, &json!({ "id": "c-jira" })).unwrap()["text"].as_str().unwrap().contains("Jira Free"));
        assert!(crate::chatgpt_lumi::chatgpt(&root, &json!({ "id": "c-old" })).is_err());
        std::fs::remove_dir_all(&root).ok();
    }
}
