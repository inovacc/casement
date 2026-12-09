//! The person's LinkedIn messages, read in Casement's LinkedIn tab (operator, 2026-11-25: "Vamos analizar todos los
//! mensajes de LinkedIn").
//!
//! `/linkedin inbox` opens LinkedIn's messaging page in the LinkedIn application's tab, makes the conversation list
//! grow to its end (it scrolls the list to its bottom, and presses "Load more conversations" when LinkedIn shows it,
//! until the list stops growing), then reads it with the earlier application's inbox reader (`adjust.rs` `linkedin_inbox`): for each
//! conversation its participants, time, the last message's preview, whether it is unread, its label (InMail…). Nothing
//! is opened: an unread conversation stays unread. The list is written to [`folder`]`\inbox.json`, each row with the
//! hunter's profile of the person when one is named the same (`hunter.rs`).
//!
//! What a conversation holds beyond its last message needs it opened; that is the next slice, and opening one that is
//! unread marks it read on LinkedIn.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

/// Where the LinkedIn reading is kept: `linkedin` under the data root (`paths.rs`; `D:\casement\linkedin` on the operator's machine).
pub(crate) fn folder() -> std::path::PathBuf {
    crate::paths::data(&["linkedin"])
}
const MESSAGING: &str = "https://www.linkedin.com/messaging/";
/// How long the list is grown at most, and how many still rounds end it.
const GROW_FOR: Duration = Duration::from_secs(240);
const STILL: usize = 4;
const STEP: Duration = Duration::from_millis(1_500);

/// The list's rows, and whether LinkedIn shows its "load more" control.
const COUNT: &str = "(function () { var l = document.querySelector('.msg-conversations-container__conversations-list') || document.querySelector('ul.msg-conversations-container__conversations-list'); var rows = document.querySelectorAll('li.msg-conversation-listitem'); var more = Array.prototype.some.call(document.querySelectorAll('button'), function (b) { return /^(load more conversations|carregar mais conversas|cargar m[aá]s conversaciones)$/i.test((b.innerText || '').trim()); }); return [rows.length, more, !!l]; })()";
/// One step of growth: the list scrolled to its bottom, and "load more" pressed when it is shown (it loads older
/// conversations into the list; it sends nothing).
const GROW: &str = "(function () { var rows = document.querySelectorAll('li.msg-conversation-listitem'); var last = rows[rows.length - 1]; var l = last && last.closest('.msg-conversations-container__conversations-list, ul, [class*=conversations-list]'); var box = l; while (box && !(box.scrollHeight > box.clientHeight + 2)) box = box.parentElement; if (box) box.scrollTop = box.scrollHeight; if (last) last.scrollIntoView({ block: 'end' }); var b = Array.prototype.find.call(document.querySelectorAll('button'), function (x) { return /^(load more conversations|carregar mais conversas|cargar m[aá]s conversaciones)$/i.test((x.innerText || '').trim()); }); if (b) b.click(); return !!b; })()";

/// Makes the list grow until it stops; answers the rows seen.
fn grow(app: &AppHandle, page: &Webview) -> usize {
    let start = Instant::now();
    let (mut last, mut still) = (0usize, 0usize);
    while start.elapsed() < GROW_FOR && still < STILL {
        let _ = crate::web::eval(page, GROW);
        std::thread::sleep(STEP);
        let rows = crate::web::eval(page, COUNT).and_then(|v| v[0].as_u64()).unwrap_or(0) as usize;
        if rows > last {
            (last, still) = (rows, 0);
            crate::progress::step(app, "linkedin", format!("Loading the conversation list: {rows} so far"));
        } else {
            still += 1;
        }
    }
    last
}

/// The hunter's people by the words of their name (`hunter::key_words`), for the crossing.
fn people(folder: &Path) -> Vec<(Vec<String>, Value)> {
    crate::hunter::profiles_in(folder)
        .into_iter()
        .filter_map(|(path, v)| {
            let name = v["name"].as_str()?.to_owned();
            let words = crate::hunter::key_words(&name);
            (!words.is_empty()).then(|| {
                (words, json!({"name": name, "company": v["company"], "file": path.file_name().map(|f| f.to_string_lossy().into_owned())}))
            })
        })
        .collect()
}

/// The inbox reading with each row crossed with the hunter's people: a row whose participants name every key word of a
/// person gets `hunter`.
pub(crate) fn crossed(mut reading: Value, people: &[(Vec<String>, Value)]) -> Value {
    if let Some(items) = reading["items"].as_array_mut() {
        for item in items {
            let who = crate::hunter::fold(item["participants"].as_str().unwrap_or_default());
            let found: Vec<Value> =
                people.iter().filter(|(words, _)| words.iter().all(|w| who.contains(w.as_str()))).map(|(_, p)| p.clone()).collect();
            if !found.is_empty() {
                item["hunter"] = Value::Array(found);
            }
        }
    }
    reading
}

/// A line per count, for the panel.
pub(crate) fn summary(v: &Value, grown: usize, file: &Path) -> String {
    let items = v["items"].as_array().cloned().unwrap_or_default();
    let unread = items.iter().filter(|i| i["unread"] == true).count();
    let inmail = items.iter().filter(|i| i["label"].as_str().is_some_and(|l| l.to_lowercase().contains("inmail"))).count();
    let hunter: Vec<String> =
        items.iter().filter(|i| i["hunter"].is_array()).filter_map(|i| i["participants"].as_str().map(str::to_owned)).collect();
    let mut out = format!(
        "LinkedIn inbox: {} conversations read ({} rows loaded), {unread} unread, {inmail} InMail; written to {}.",
        items.len(),
        grown,
        file.display()
    );
    if let Some(n) = v["rows_not_drawn"].as_u64() {
        out.push_str(&format!(" {n} rows were never drawn by LinkedIn and are not in it."));
    }
    if !hunter.is_empty() {
        out.push_str(&format!("\nPeople the hunter knows: {}.", hunter.join(", ")));
    }
    out
}

/// LinkedIn's messaging page, opened in the LinkedIn tab, the tab brought to the front: LinkedIn draws a list only in
/// a tab that is shown.
fn messaging(app: &AppHandle) -> Result<Webview, String> {
    crate::progress::step(app, "linkedin", "Opening LinkedIn messaging in the LinkedIn tab");
    crate::tabs::ensure_app(app, "linkedin")?;
    crate::tabs::select_app(app, "linkedin")?;
    crate::web::open_rendered(app, MESSAGING)
}

/// How many conversations the list read last had (`inbox.json`).
fn known_rows() -> Option<usize> {
    std::fs::read(folder().join("inbox.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["items"].as_array().map(Vec::len))
}

/// `/linkedin inbox`.
pub(crate) fn inbox_run(app: &AppHandle) -> String {
    let page = match messaging(app) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let grown = grow(app, &page);
    let Some(reading) = crate::web::run_extra_for(&page, &crate::adjust::linkedin_inbox(), Duration::from_secs(150)) else {
        return "The LinkedIn inbox could not be read.".to_owned();
    };
    if reading["state"] != "ok" {
        return format!("The LinkedIn inbox was not read: {} {}", reading["state"], reading["error"]);
    }
    let read = reading["items"].as_array().map_or(0, Vec::len);
    if let Some(known) = known_rows().filter(|k| *k > read) {
        return format!("The LinkedIn list showed only {read} of the {known} conversations read before; the earlier list is kept.");
    }
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut out = crossed(reading, &people(&crate::recruiters::folder()));
    out["read_at"] = Value::from(now);
    out["rows_loaded"] = Value::from(grown);
    let folder = folder();
    let file = folder.join("inbox.json");
    let written =
        std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, serde_json::to_vec_pretty(&out).unwrap_or_default()));
    match written {
        Ok(()) => summary(&out, grown, &file),
        Err(e) => format!("The inbox was read but could not be written to {} ({e}).", file.display()),
    }
}

/// Where each conversation is saved whole.
pub(crate) fn threads_folder() -> std::path::PathBuf {
    folder().join("threads")
}

/// A conversation's file name: its thread id with anything but letters, digits, `-` and `_` made `_`.
pub(crate) fn file_name(thread_id: &str) -> String {
    let s: String = thread_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("{s}.json")
}

/// The key a list row is known by between runs: its participants, its time and its last message's preview (three rows
/// shared participants and time on 2026-11-25).
pub(crate) fn row_key(item: &Value) -> String {
    format!(
        "{}|{}|{}",
        item["participants"].as_str().unwrap_or_default(),
        item["time"].as_str().unwrap_or_default(),
        item["snippet"].as_str().unwrap_or_default()
    )
}

/// LinkedIn's page of a thread: it loads this many messages at a time.
pub(crate) const PAGE: usize = 20;

/// Whether a saved thread may have been cut: it ends exactly on a page (20, 40…). One read again past a page (27, 41)
/// reached its first message. (`>= 20` kept 15 complete threads flagged after they were read again, 2026-11-25.)
pub(crate) fn may_be_cut(messages: usize) -> bool {
    messages > 0 && messages.is_multiple_of(PAGE)
}

/// The index without the rows whose saved thread may have been cut ([`PAGE`]), or whose file is gone, so they are read again.
pub(crate) fn without_cut(folder: &Path, index: &mut serde_json::Map<String, Value>) -> usize {
    let before = index.len();
    index.retain(|_, file| {
        let saved = file.as_str().and_then(|f| std::fs::read(folder.join(f)).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        saved.is_some_and(|v| !may_be_cut(v["thread"]["messages"].as_array().map_or(0, Vec::len)))
    });
    before - index.len()
}

/// The order rows are opened in: read ones first, in the list's order, then the unread ones (opening one marks it read
/// on LinkedIn), each row not saved yet (or every row, `again`), at most `limit`.
pub(crate) fn order(items: &[Value], saved: &serde_json::Map<String, Value>, again: bool, limit: usize) -> Vec<usize> {
    let wanted = |i: &usize| again || !saved.contains_key(&row_key(&items[*i]));
    let read = (0..items.len()).filter(|i| items[*i]["unread"] != true).filter(wanted);
    let unread = (0..items.len()).filter(|i| items[*i]["unread"] == true).filter(wanted);
    read.chain(unread).take(limit).collect()
}

/// `/linkedin save [n] [again]`: every conversation of the list opened in turn and written whole to [`threads_folder`],
/// one file per thread, with `index.json` (row key -> file) so a later run goes on where this one stopped.
pub(crate) fn save_run(app: &AppHandle, limit: usize, again: bool) -> String {
    let page = match messaging(app) {
        Ok(p) => p,
        Err(e) => return e,
    };
    grow(app, &page);
    let Some(list) = crate::web::run_extra_for(&page, &crate::adjust::linkedin_inbox(), Duration::from_secs(150)) else {
        return "The LinkedIn inbox could not be read.".to_owned();
    };
    let items = list["items"].as_array().cloned().unwrap_or_default();
    if list["state"] != "ok" || items.is_empty() {
        return format!("The LinkedIn inbox was not read: {} {}", list["state"], list["error"]);
    }
    if let Some(known) = known_rows().filter(|k| *k > items.len()) {
        return format!("The LinkedIn list showed only {} of the {known} conversations read before, so nothing was saved; run it again with the LinkedIn tab shown.", items.len());
    }
    let folder = threads_folder();
    if let Err(e) = std::fs::create_dir_all(&folder) {
        return format!("{} could not be made ({e}).", folder.display());
    }
    let index_file = folder.join("index.json");
    let mut index: serde_json::Map<String, Value> =
        std::fs::read(&index_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Keys of the earlier shape (participants|time) are matched to this run's rows again.
    let old: Vec<(String, Value)> =
        index.iter().filter(|(k, _)| k.matches('|').count() == 1).map(|(k, v)| (k.clone(), v.clone())).collect();
    for (k, v) in old {
        let same: Vec<&Value> = items
            .iter()
            .filter(|i| format!("{}|{}", i["participants"].as_str().unwrap_or_default(), i["time"].as_str().unwrap_or_default()) == k)
            .collect();
        // Only a key matched to exactly one row is moved; any other is kept as it is.
        if let [one] = same.as_slice() {
            index.remove(&k);
            index.insert(row_key(one), v);
        }
    }
    // A file named by more than one key keeps the key of a row in this list.
    let current: std::collections::HashSet<String> = items.iter().map(row_key).collect();
    let mut files: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for f in index.values().filter_map(Value::as_str) {
        *files.entry(f.to_owned()).or_default() += 1;
    }
    index.retain(|k, f| files.get(f.as_str().unwrap_or_default()).is_none_or(|n| *n < 2) || current.contains(k));
    let cut = without_cut(&folder, &mut index);
    let todo = order(&items, &index, again, limit);
    let (mut saved, mut messages, mut failed) = (0usize, 0usize, Vec::<String>::new());
    let total = todo.len();
    for (k, i) in todo.into_iter().enumerate() {
        let item = &items[i];
        let who = item["participants"].as_str().unwrap_or_default().to_owned();
        crate::progress::step(app, "linkedin", format!("Conversation {} of {total}: {who} ({saved} saved so far)", k + 1));
        let _ = crate::web::eval(&page, &crate::adjust::linkedin_thread(&format!("show({i})")));
        std::thread::sleep(Duration::from_millis(900));
        let before = crate::web::eval(&page, "location.href").and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        let opened =
            crate::web::eval(&page, &crate::adjust::linkedin_thread(&format!("open({i})"))).and_then(|v| v.as_str().map(str::to_owned));
        match opened {
            Some(names) if crate::hunter::fold(&names) == crate::hunter::fold(&who) => {}
            Some(names) => {
                failed.push(format!("{who}: row {i} names {names}"));
                continue;
            }
            None => {
                failed.push(format!("{who}: row {i} was not drawn"));
                continue;
            }
        }
        // The thread's address changes when it opens (the first row's may already be open).
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(400));
            let now = crate::web::eval(&page, "location.href").and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
            if now != before && now.contains("/messaging/thread/") {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(800));
        let Some(thread) = crate::web::run_extra_for(&page, &crate::adjust::linkedin_thread_read(), Duration::from_secs(120)) else {
            failed.push(format!("{who}: not read"));
            continue;
        };
        let Some(id) = thread["thread_id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned) else {
            failed.push(format!("{who}: {}", thread["error"].as_str().unwrap_or("no thread address")));
            continue;
        };
        let n = thread["messages"].as_array().map_or(0, Vec::len);
        let name = file_name(&id);
        let record = json!({
            "participants": who,
            "row": item,
            "read_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "thread": thread,
        });
        if let Err(e) = std::fs::write(folder.join(&name), serde_json::to_vec_pretty(&record).unwrap_or_default()) {
            failed.push(format!("{who}: not written ({e})"));
            continue;
        }
        // One key per file: a key that named this file before (an earlier shape) goes.
        index.retain(|_, f| f.as_str() != Some(name.as_str()));
        index.insert(row_key(item), Value::from(name));
        let _ = std::fs::write(&index_file, serde_json::to_vec_pretty(&index).unwrap_or_default());
        saved += 1;
        messages += n;
        std::thread::sleep(Duration::from_millis(1_200));
    }
    let mut out = format!(
        "LinkedIn conversations saved: {saved} ({messages} messages) in {}; {} of {} rows saved in all.",
        folder.display(),
        index.len(),
        items.len()
    );
    if cut > 0 {
        out.push_str(&format!(" {cut} saved earlier ending exactly on a page of {PAGE} messages were read again."));
    }
    if !failed.is_empty() {
        out.push_str(&format!("\nNot saved ({}): {}", failed.len(), failed.iter().take(10).cloned().collect::<Vec<_>>().join("; ")));
    }
    out
}

/// The saved conversations' state, worked out here (operator, 2026-11-25: the calculation of whether it is complete is
/// Lumi's): how many threads and messages, whose they are, how many may be cut ([`PAGE`]), and whether the index and the
/// files agree. The person is the sender found in the most threads (they are in every conversation they answered).
pub(crate) fn status_of(threads: &[Value], index_len: usize, list_len: Option<usize>) -> String {
    let messages: usize = threads.iter().map(|t| t["thread"]["messages"].as_array().map_or(0, Vec::len)).sum();
    let mut by_thread: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for t in threads {
        let senders: std::collections::BTreeSet<String> =
            t["thread"]["messages"].as_array().into_iter().flatten().filter_map(|m| m["sender"].as_str().map(str::to_owned)).collect();
        for s in senders {
            *by_thread.entry(s).or_default() += 1;
        }
    }
    let me = by_thread.iter().max_by_key(|(_, n)| **n).map(|(s, _)| s.clone()).unwrap_or_default();
    let mine = |t: &Value| t["thread"]["messages"].as_array().map_or(0, |m| m.iter().filter(|m| m["sender"] == me.as_str()).count());
    let mine_total: usize = threads.iter().map(mine).sum();
    let replied = threads.iter().filter(|t| mine(t) > 0).count();
    let cut: Vec<String> = threads
        .iter()
        .filter_map(|t| {
            let n = t["thread"]["messages"].as_array().map_or(0, Vec::len);
            may_be_cut(n).then(|| format!("{} ({n})", t["participants"].as_str().unwrap_or_default()))
        })
        .collect();
    let unread = threads.iter().filter(|t| t["row"]["unread"] == true).count();
    let mut out = format!(
        "LinkedIn conversations saved: {} threads, {messages} messages; {mine_total} of them yours ({me}), you answered in {replied} threads; {unread} were unread when saved.",
        threads.len()
    );
    if let Some(n) = list_len {
        out.push_str(&format!("\nThe list read last had {n} conversations; {} are saved.", threads.len().min(n)));
    }
    if index_len != threads.len() {
        out.push_str(&format!("\nThe index names {index_len} of the {} files.", threads.len()));
    }
    if cut.is_empty() {
        out.push_str("\nNo thread looks cut.");
    } else {
        out.push_str(&format!(
            "\n{} threads end exactly on a page of {PAGE} messages and may be cut (LinkedIn loads {PAGE} at a time); /linkedin messages save reads them again: {}.",
            cut.len(),
            cut.join(", ")
        ));
    }
    out
}

/// The saved conversations, each with its file's name.
pub(crate) fn saved_threads() -> Vec<(String, Value)> {
    std::fs::read_dir(threads_folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name() != "index.json" && e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?)))
        .collect()
}

/// `/linkedin messages status`: [`status_of`] over [`threads_folder`].
pub(crate) fn status_run() -> String {
    let folder = threads_folder();
    if !folder.is_dir() {
        return format!("Nothing is saved yet in {}.", folder.display());
    }
    let threads: Vec<Value> = saved_threads().into_iter().map(|(_, v)| v).collect();
    // The files the index names, each once.
    let index_len = std::fs::read(folder.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Map<String, Value>>(&b).ok())
        .map_or(0, |m| m.values().filter_map(Value::as_str).collect::<std::collections::HashSet<_>>().len());
    let list_len = std::fs::read(self::folder().join("inbox.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["items"].as_array().map(Vec::len));
    status_of(&threads, index_len, list_len)
}

/// `/linkedin inbox` in the panel.
#[tauri::command]
pub(crate) async fn linkedin_run(app: AppHandle, args: Option<String>) -> String {
    let mut words: Vec<String> = args.unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
    // `/linkedin messages [save]` (operator, 2026-11-25); `/linkedin inbox` and `/linkedin save` still answer until
    // DEPRECATED_UNTIL, with a note naming the new command.
    let old = matches!(words.first().map(String::as_str), Some("inbox" | "save" | "guardar"));
    if !old {
        if !matches!(words.first().map(String::as_str), Some("messages" | "mensajes")) {
            return format!("/linkedin {} is not known; /linkedin messages reads the list, /linkedin messages save [n] [again] saves each conversation whole.", words.join(" "));
        }
        words.remove(0);
    }
    if !old && matches!(words.first().map(String::as_str), Some("status" | "estado")) {
        return tauri::async_runtime::spawn_blocking(status_run).await.unwrap_or_else(|e| e.to_string());
    }
    let save = matches!(words.first().map(String::as_str), Some("save" | "guardar"));
    let answer = if save {
        let limit = words.iter().find_map(|w| w.parse::<usize>().ok()).unwrap_or(usize::MAX);
        let again = words.iter().any(|w| w == "again" || w == "otra");
        tauri::async_runtime::spawn_blocking(move || save_run(&app, limit, again)).await.unwrap_or_else(|e| e.to_string())
    } else {
        tauri::async_runtime::spawn_blocking(move || inbox_run(&app)).await.unwrap_or_else(|e| e.to_string())
    };
    if old {
        let new = if save { "/linkedin messages save" } else { "/linkedin messages" };
        eprintln!("deprecated command /linkedin {} used; it is {new} now", words.first().map(String::as_str).unwrap_or_default());
        return format!("{answer}\n(This command is {new} now; the old name answers until {DEPRECATED_UNTIL}.)");
    }
    answer
}

/// The day `/linkedin inbox` and `/linkedin save` stop answering (docs/BACKLOG.md B-66).
pub(crate) const DEPRECATED_UNTIL: &str = "2026-12-26";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_crossed_with_the_hunter_person_it_names_and_counted() {
        let people = vec![(crate::hunter::key_words("Laura Neves"), json!({"name": "Laura Neves", "company": "Contoso"}))];
        let reading = json!({"state": "ok", "items": [
            {"participants": "Laura Rodrigues Neves", "unread": true, "label": "InMail", "snippet": "Oi"},
            {"participants": "Bruno Teste", "unread": false, "snippet": "You: ok"},
        ]});
        let v = crossed(reading, &people);
        assert_eq!(v["items"][0]["hunter"][0]["company"], "Contoso");
        assert!(v["items"][1]["hunter"].is_null());
        let s = summary(&v, 2, Path::new(r"D:\x\inbox.json"));
        assert!(s.starts_with("LinkedIn inbox: 2 conversations read (2 rows loaded), 1 unread, 1 InMail;"), "{s}");
        assert!(s.contains("People the hunter knows: Laura Rodrigues Neves."));
    }

    #[test]
    fn read_rows_are_opened_first_unread_last_and_saved_ones_skipped() {
        let items = vec![
            json!({"participants": "A", "time": "Nov 24", "unread": true}),
            json!({"participants": "B", "time": "Nov 23", "unread": false}),
            json!({"participants": "C", "time": "Nov 22", "unread": false}),
        ];
        let mut saved = serde_json::Map::new();
        assert_eq!(order(&items, &saved, false, usize::MAX), [1, 2, 0]);
        saved.insert("C|Nov 22|".into(), Value::from("x.json"));
        assert_eq!(order(&items, &saved, false, usize::MAX), [1, 0]);
        assert_eq!(order(&items, &saved, true, 2), [1, 2]);
        assert_eq!(file_name("2-AbC==/x"), "2-AbC___x.json");
    }

    #[test]
    fn the_status_counts_the_person_s_own_messages_and_names_the_threads_that_may_be_cut() {
        let t = |who: &str, msgs: Vec<(&str, &str)>| json!({"participants": who, "row": {"unread": false}, "thread": {"messages": msgs.iter().map(|(s, x)| json!({"sender": s, "text": x})).collect::<Vec<_>>()}});
        let threads = vec![
            t("Ana", vec![("Ana", "oi"), ("Eu Mesmo", "ola")]),
            t("Bruno", vec![("Bruno", "hi"), ("Eu Mesmo", "hey"), ("Eu Mesmo", "ok")]),
            t("Carla", (0..PAGE).map(|_| ("Carla", "x")).collect()),
        ];
        let s = status_of(&threads, 3, Some(4));
        assert!(
            s.starts_with("LinkedIn conversations saved: 3 threads, 25 messages; 3 of them yours (Eu Mesmo), you answered in 2 threads;"),
            "{s}"
        );
        assert!(s.contains("1 threads end exactly on a page of 20 messages and may be cut") && s.ends_with(": Carla (20)."), "{s}");
        assert!(!may_be_cut(27) && !may_be_cut(0) && may_be_cut(40), "a thread read past a page reached its start");
        assert!(s.contains("The list read last had 4 conversations; 3 are saved."));
        assert!(status_of(&threads[..2], 2, None).ends_with("No thread looks cut."));
    }

    #[test]
    fn a_thread_saved_with_a_full_page_of_messages_is_read_again() {
        let folder = std::env::temp_dir().join(format!("casement-cut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let thread = |n: usize| json!({"thread": {"messages": vec![json!({"text": "x"}); n]}});
        std::fs::write(folder.join("short.json"), thread(3).to_string()).unwrap();
        std::fs::write(folder.join("full.json"), thread(PAGE).to_string()).unwrap();
        let mut index = serde_json::Map::new();
        index.insert("a".into(), Value::from("short.json"));
        index.insert("b".into(), Value::from("full.json"));
        index.insert("c".into(), Value::from("gone.json"));
        assert_eq!(without_cut(&folder, &mut index), 2);
        assert_eq!(index.keys().collect::<Vec<_>>(), ["a"]);
        let _ = std::fs::remove_dir_all(&folder);
        assert_ne!(
            row_key(&json!({"participants": "A", "time": "Nov 1", "snippet": "x"})),
            row_key(&json!({"participants": "A", "time": "Nov 1", "snippet": "y"}))
        );
    }
}
