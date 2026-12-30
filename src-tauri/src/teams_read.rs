//! Teams, read into JSON files: `/teams chats @teams [to <folder>]`, the chats its list shows, and `/teams messages @teams <id or "exact name">
//! [--since <date>] [--until <date>] [--open-unread] [to <folder>]`, the messages of one chat (asked by the edenred and legein sessions,
//! 2026-12-24 and 2026-12-26).
//!
//! Nothing is written in Teams. Reading a chat opens it, and opening one tells the others it was read: a chat with unread messages is
//! left alone unless the line asks for it. Every end has its file, a refusal and a failure too, with `ok`, `complete` and `why`.
//!
//! Read in the live page on 2026-12-26, before this was written (its own loaded data, through React's props):
//!
//! - A row of the list has its chat's id and `hasUnread`; the time of the last message is not in it. Two chats can have one name.
//! - The pane has the id of the chat it shows (`listId`) and every message loaded (`items`, the newest first).
//! - A scroll to the top loads older ones: 55, 99 and 136 in 25 s. `loadPrev` is a function while there are older ones and is gone at the
//!   beginning, from the start in three short chats and after the last load in the long one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

use crate::outlook_save::{list, text, until, GAP, SHOWS_IN};
use crate::page_file::{split_target, unquoted};
use crate::site_map::run::eval;

const USAGE: &str = "Use /teams chats @teams [to <folder>], or /teams messages @teams <id or \"exact name\"> [--since <2026-12-01>] [--until <2026-12-26>] [--open-unread] [to <folder>].";
/// The longest one chat is gone back through.
const BACK_IN: Duration = Duration::from_secs(180);
/// The longest an older part is waited for before the reading stops as not whole.
const OLDER_IN: Duration = Duration::from_secs(20);
/// How long a chat shows no older part before that is taken as its beginning: a part still loading may show none either.
const SETTLES: Duration = Duration::from_secs(4);
/// Messages taken from the page in one answer.
const PART: usize = 40;

/// `T` the rows of chats, `up` the nearest props that hold a key, `C` the id of a row's chat, `U` whether it
/// has unread messages (a state that is not read counts as unread), `P` the pane's own props.
const HEAD: &str = r"(()=>{const n=s=>(s||'').replace(/\s+/g,' ').trim();
const N=t=>t.querySelector('[id^=title-chat-list-item]');
const T=[...document.querySelectorAll('[role=treeitem]')].filter(t=>!t.querySelector('[role=treeitem]')&&N(t));
const F=x=>x[Object.keys(x).find(k=>k.startsWith('__reactFiber'))];
const up=(x,k)=>{let f=x&&F(x);for(let i=0;f&&i<60;i++,f=f.return)if(f.memoizedProps&&k in f.memoizedProps)return f.memoizedProps;return null};
const C=t=>(up(t,'hasUnread')||{}).conversationId||'';
const U=t=>(up(t,'hasUnread')||{}).hasUnread!==false||+getComputedStyle(N(t)).fontWeight>500;
const V=document.querySelector('[data-tid=message-pane-list-viewport]');
const P=up(V,'listId');const I=P&&P.items||[];";

const CHATS: &str = "return{host:location.hostname,chats:T.map(t=>({id:C(t),name:n(N(t).textContent),unread:U(t)}))}";
/// The unread state is read again at the click: a message may have come since the list was read.
const OPEN: &str =
    "const r=T.filter(t=>C(t)===id);const no=r.length>0&&!even&&r.some(U);if(r.length&&!no)r[0].click();return{found:r.length,unread:no}";
const PANE: &str = r"const l=I[I.length-1];return{open:P?P.listId:'',count:I.length,more:!!P&&(typeof P.loadPrev==='function'||(up(V,'loadingPrev')||{}).loadingPrev===true),
oldest:l?String(l.originalArrivalTime||''):''}";
const OLDER: &str = "if(V){V.scrollTop=0;V.dispatchEvent(new Event('scroll'))}return{ok:!!V}";
const ITEMS: &str = r"return{open:P?P.listId:'',items:I.slice(from,from+many).map(x=>x.__typename!=='Message'?null:{id:String(x.id),at:String(x.originalArrivalTime||''),
by:n(x.imDisplayName),by_id:x.fromUserId||'',type:x.messageType||'',content:x.content||'',edited:!!x.editTime,deleted:!!x.deleteTime,
files:(x.files||[]).map(f=>({name:f.title||'',address:f.objectUrl||f.shareUrl||''}))})}";

fn script(body: &str) -> String {
    format!("{HEAD}{body}}})()")
}

/// Opens a chat of the list; one with unread messages only when `even` says so.
fn open(page: &Webview, id: &str, even: bool) -> Result<Value, String> {
    eval(page, &script(&format!("const id={},even={even};{OPEN}", Value::from(id))))
}

#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Chats,
    Messages { chat: String, since: Option<NaiveDate>, until: Option<NaiveDate>, open_unread: bool },
}

#[derive(Debug, PartialEq, Eq)]
struct Line {
    target: String,
    asked: Asked,
    folder: Option<PathBuf>,
}

fn date(text: &str) -> Option<NaiveDate> {
    ["%Y-%m-%d", "%d/%m/%Y"].iter().find_map(|f| NaiveDate::parse_from_str(text, f).ok())
}

/// The next word, or what a pair of quotes holds, and the rest.
fn word(rest: &str) -> Option<(&str, &str)> {
    let (word, left) = match rest.strip_prefix('"') {
        Some(inner) => inner.split_once('"')?,
        None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
    };
    Some((word.trim(), left.trim_start())).filter(|(w, _)| !w.is_empty())
}

fn parse(args: &str) -> Option<Line> {
    let (verb, rest) = args.trim().split_once(char::is_whitespace)?;
    let (target, rest) = split_target(rest);
    let target = target.filter(|t| t.split(':').next().is_some_and(|app| app.eq_ignore_ascii_case("teams")))?.to_owned();
    let (mut asked, mut rest) = match verb.to_ascii_lowercase().as_str() {
        "chats" => (Asked::Chats, rest),
        "messages" | "mensajes" => {
            let (chat, left) = word(rest)?;
            (Asked::Messages { chat: chat.to_owned(), since: None, until: None, open_unread: false }, left)
        }
        _ => return None,
    };
    let mut folder = None;
    while !rest.is_empty() {
        let (option, left) = word(rest)?;
        rest = left;
        if option == "to" {
            folder = Some(unquoted(rest).map(PathBuf::from).filter(|f| f.is_absolute())?);
            break;
        }
        let Asked::Messages { since, until, open_unread, .. } = &mut asked else { return None };
        if option == "--open-unread" {
            *open_unread = true;
            continue;
        }
        let (value, left) = word(rest)?;
        rest = left;
        let day = Some(date(value)?);
        match option {
            "--since" => *since = day,
            "--until" => *until = day,
            _ => return None,
        }
    }
    Some(Line { target, asked, folder })
}

/// Why a reading did not end whole: a word for the program that asked, and a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Why(&'static str, String);

impl From<String> for Why {
    fn from(text: String) -> Self {
        Why("failed", text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Chat {
    id: String,
    name: String,
    unread: bool,
}

fn chats_of(read: &Value) -> Vec<Chat> {
    let mut all: Vec<Chat> = Vec::new();
    for row in list(&read["chats"]) {
        let chat = Chat { id: text(&row["id"]), name: text(&row["name"]), unread: row["unread"] != false };
        if !chat.id.is_empty() && !all.iter().any(|c| c.id == chat.id) {
            all.push(chat);
        }
    }
    all
}

/// The chats the list shows, once it is drawn.
fn chats(page: &Webview) -> Result<Vec<Chat>, Why> {
    let mut last = Value::Null;
    let began = Instant::now();
    while began.elapsed() < SHOWS_IN {
        last = eval(page, &script(CHATS))?;
        let all = chats_of(&last);
        if !all.is_empty() {
            return Ok(all);
        }
        std::thread::sleep(GAP);
    }
    if text(&last["host"]).starts_with("login.") {
        return Err(Why("signed_out", "Teams asks to sign in".to_owned()));
    }
    Err(Why("not_drawn", "Teams did not show its list of chats".to_owned()))
}

/// The one chat asked for: by its id, or by its whole name when only one has it.
fn choose<'a>(all: &'a [Chat], asked: &str) -> Result<&'a Chat, Why> {
    if let Some(chat) = all.iter().find(|c| c.id == asked) {
        return Ok(chat);
    }
    let named: Vec<&Chat> = all.iter().filter(|c| c.name.to_lowercase() == asked.to_lowercase()).collect();
    match named.as_slice() {
        [one] => Ok(one),
        [] => Err(Why("not_found", "no chat that Teams' list shows has that id or that whole name".to_owned())),
        many => Err(Why("ambiguous", format!("{} chats have that name; ask by the id that /teams chats gives", many.len()))),
    }
}

/// The first instant of a day here, in UTC. A day whose midnight does not exist starts at the first hour that does.
fn starts(day: NaiveDate) -> Option<DateTime<Utc>> {
    (0..4).find_map(|hour| Local.from_local_datetime(&day.and_hms_opt(hour, 0, 0)?).earliest()).map(|t| t.with_timezone(&Utc))
}

fn instant(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at).ok().map(|t| t.with_timezone(&Utc))
}

/// Whether a message is of the days asked. One whose time was not read is kept: it is shown with no time and not dropped unsaid.
fn within(at: &str, since: Option<NaiveDate>, until: Option<NaiveDate>) -> bool {
    let Some(at) = instant(at) else { return true };
    let from = since.and_then(starts);
    let end = until.and_then(|d| d.succ_opt()).and_then(starts);
    from.is_none_or(|f| at >= f) && end.is_none_or(|e| at < e)
}

/// One message as the file holds it. What Teams writes by itself (a call, a member added) keeps its type and has no text.
fn message(item: &Value) -> Value {
    let kind = text(&item["type"]);
    let body = text(&item["content"]);
    let said = match kind.as_str() {
        "RichText/Html" => mailbox::html_to_text(&body).trim().to_owned(),
        "Text" => body.trim().to_owned(),
        _ => String::new(),
    };
    let when = instant(&text(&item["at"])).map(|t| t.with_timezone(&Local).to_rfc3339_opts(SecondsFormat::Millis, false));
    // Written by a person and with nothing to show as text (a picture, a card): said, never left as an empty message.
    let no_text = kind == "RichText/Html" && !body.trim().is_empty() && said.is_empty();
    json!({"id": item["id"], "when": when, "from": item["by"], "from_id": item["by_id"], "type": kind, "text": said,
        "content_without_text": no_text, "files": item["files"], "edited": item["edited"], "deleted": item["deleted"]})
}

/// What was read of a chat: its messages, the newest first, and why it stopped before the date asked, when it did.
struct Back {
    items: Vec<Value>,
    short: Option<Why>,
}

/// Whether the messages loaded reach the day asked, or the beginning of the chat; `still` is how long nothing has changed.
fn reached(pane: &Value, since: Option<NaiveDate>, still: Duration) -> bool {
    let older = instant(&text(&pane["oldest"])).zip(since.and_then(starts)).is_some_and(|(oldest, from)| oldest < from);
    older || (pane["more"] == false && pane["count"].as_u64() > Some(0) && still >= SETTLES)
}

/// Goes back through the chat that is open and takes its messages.
fn back(page: &Webview, id: &str, since: Option<NaiveDate>) -> Result<Back, Why> {
    let moved = || Why("moved", "another chat was opened in Teams while this one was read".to_owned());
    let began = Instant::now();
    let mut grew = Instant::now();
    let mut last = (0, true);
    let short = loop {
        let pane = eval(page, &script(PANE))?;
        if pane["open"] != id {
            return Err(moved());
        }
        let now = (pane["count"].as_u64().unwrap_or_default(), pane["more"] == true);
        if now != last {
            last = now;
            grew = Instant::now();
        }
        if reached(&pane, since, grew.elapsed()) {
            break None;
        }
        if began.elapsed() >= BACK_IN || grew.elapsed() >= OLDER_IN {
            break Some(Why("not_reached", "Teams did not load the older messages down to the date asked".to_owned()));
        }
        eval(page, &script(OLDER))?;
        std::thread::sleep(GAP);
    };
    let mut items: Vec<Value> = Vec::new();
    for from in (0..).step_by(PART) {
        let part = eval(page, &script(&format!("const from={from},many={PART};{ITEMS}")))?;
        if part["open"] != id {
            return Err(moved());
        }
        let part = list(&part["items"]);
        // A message that arrives meanwhile moves the others one place; the same one is not taken twice.
        for item in part.iter().filter(|i| !i.is_null()) {
            if !items.iter().any(|had| had["id"] == item["id"]) {
                items.push(item.clone());
            }
        }
        if part.len() < PART {
            break;
        }
    }
    Ok(Back { items, short })
}

/// Why a chat that was clicked shows no messages: Teams stayed where it was, or opened it with nothing in it.
fn not_shown(pane: &Value, id: &str) -> Why {
    if pane["open"] == id {
        Why("no_messages_shown", "Teams opened the chat and showed no messages in it".to_owned())
    } else {
        Why("not_opened", "Teams did not open the chat".to_owned())
    }
}

/// Opens the chat, reads it, and leaves the one that was open.
fn messages(page: &Webview, chat: &Chat, since: Option<NaiveDate>, open_unread: bool) -> Result<Back, Why> {
    let unread =
        || Why("unread", "it has unread messages, and opening it tells the others they were read; --open-unread opens it".to_owned());
    if chat.unread && !open_unread {
        return Err(unread());
    }
    let before = text(&eval(page, &script(PANE))?["open"]);
    // Where the person was; what was read stands when it cannot be put back.
    let put_back = || {
        if before != chat.id && !before.is_empty() {
            let _ = open(page, &before, false);
        }
    };
    if before != chat.id {
        let opened = open(page, &chat.id, open_unread)?;
        if opened["found"] == 0 {
            return Err(Why("not_found", "the chat is no longer in Teams' list".to_owned()));
        }
        if opened["unread"] == true {
            return Err(unread());
        }
        let shows = |now: &Value| now["open"] == chat.id.as_str() && now["count"].as_u64() > Some(0);
        if until(page, &script(PANE), SHOWS_IN, shows)?.is_none() {
            let why = not_shown(&eval(page, &script(PANE))?, &chat.id);
            put_back();
            return Err(why);
        }
    }
    let read = back(page, &chat.id, since);
    put_back();
    read
}

/// What the file of a chat holds.
fn told(asked: &str, days: (Option<NaiveDate>, Option<NaiveDate>), chat: Option<&Chat>, read: &Result<Back, Why>) -> Value {
    let (items, why): (&[Value], Option<&Why>) = match read {
        Ok(back) => (&back.items, back.short.as_ref()),
        Err(why) => (&[], Some(why)),
    };
    let oldest = items.last().and_then(|i| message(i)["when"].as_str().map(str::to_owned));
    let kept: Vec<Value> = items.iter().rev().filter(|i| within(&text(&i["at"]), days.0, days.1)).map(message).collect();
    json!({
        "application": "teams",
        "asked": asked,
        "chat": chat.map(|c| json!({"id": c.id, "name": c.name, "unread": c.unread})),
        "since": days.0.map(|d| d.to_string()),
        "until": days.1.map(|d| d.to_string()),
        "ok": read.is_ok(),
        "complete": why.is_none(),
        "why": why.map(|w| w.0),
        "detail": why.map(|w| &w.1),
        "oldest_seen": oldest,
        "messages": kept,
    })
}

fn told_chats(read: &Result<Vec<Chat>, Why>) -> Value {
    let why = read.as_ref().err();
    let chats: Vec<Value> = read.iter().flatten().map(|c| json!({"id": c.id, "name": c.name, "unread": c.unread})).collect();
    json!({"application": "teams", "chats_are": "those Teams shows in its list; older ones may not be there", "ok": why.is_none(),
        "why": why.map(|w| w.0), "detail": why.map(|w| &w.1), "chats": chats})
}

/// Writes the file and answers where it is, with how many it holds.
fn keep(mut all: Value, folder: &Path) -> Result<(String, usize), String> {
    let now = Local::now();
    all["read_at"] = now.to_rfc3339().into();
    let what = if all["messages"].is_array() { "messages" } else { "chats" };
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = folder.join(format!("{} teams {what}.json", now.format("%Y-%m-%d %H%M%S%3f")));
    let bytes = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let count = list(&all[what]).len();
    let why = all["detail"].as_str().map(|w| format!("\n- {w}.")).unwrap_or_default();
    let answer = match (all["ok"] == true, all["complete"] != false) {
        (true, true) => format!("Read {count} {what} of Teams, all of what was asked: {}", path.display()),
        (true, false) => format!("Read {count} {what} of Teams, not all of what was asked: {}{why}", path.display()),
        _ => format!("Teams' {what} were not read; that is not an empty list: {}{why}", path.display()),
    };
    Ok((answer, count))
}

fn read(page: &Webview, asked: &Asked) -> Value {
    let all = chats(page);
    let Asked::Messages { chat, since, until, open_unread } = asked else { return told_chats(&all) };
    let days = (*since, *until);
    match all.as_ref().map_err(Clone::clone).and_then(|all| choose(all, chat)) {
        Ok(one) => told(chat, days, Some(one), &messages(page, one, *since, *open_unread)),
        Err(why) => told(chat, days, None, &Err(why)),
    }
}

/// What is told when the page was not even looked at.
fn refused(asked: &Asked, why: Why) -> Value {
    match asked {
        Asked::Chats => told_chats(&Err(why)),
        Asked::Messages { chat, since, until, .. } => told(chat, (*since, *until), None, &Err(why)),
    }
}

/// One reading at a time: two would open each other's chats.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// The turn of the Teams tab, given back when dropped, by a panic too.
struct Turn;

impl Drop for Turn {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// `/teams …`: writes the file and answers where it is.
#[tauri::command]
pub(crate) async fn teams_run(args: String, app: AppHandle) -> String {
    let Some(Line { target, asked, folder }) = parse(&args) else { return USAGE.to_owned() };
    let folder = folder.unwrap_or_else(|| crate::paths::data(&["teams"]));
    let answer =
        |kept: Result<(String, usize), String>| kept.map_or_else(|e| format!("Teams was read and the file was not written: {e}."), |k| k.0);
    let page = match crate::tabs::page_for(&app, Some(&target)).await {
        Ok(page) => page,
        Err(why) => return answer(keep(refused(&asked, Why("not_open", why)), &folder)),
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return answer(keep(refused(&asked, Why("busy", "another reading of Teams is under way".to_owned())), &folder));
    }
    let turn = Turn;
    let run = tauri::async_runtime::spawn_blocking(move || {
        let _turn = turn;
        let started = crate::app_state::stamp_now();
        // A chat opens only in a page that is shown, and the window may be minimized.
        let _awake = crate::awake::hold(&page);
        let all = read(&page, &asked);
        let why = all["why"].as_str().map(|w| format!(", {w}")).unwrap_or_default();
        let kept = keep(all, &folder);
        let result = kept.as_ref().map_or_else(Clone::clone, |(_, count)| format!("{count} read{why}"));
        let verb = if asked == Asked::Chats { "chats" } else { "messages" };
        crate::app_state::note_ran(&app, "teams", verb, &started, &result);
        kept
    });
    run.await.map_or_else(|e| format!("Teams was not read: {e}."), answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, name: &str, unread: bool) -> Chat {
        Chat { id: id.to_owned(), name: name.to_owned(), unread }
    }

    fn item(id: &str, at: &str, content: &str) -> Value {
        json!({"id": id, "at": at, "by": "Ana", "by_id": "8:a", "type": "RichText/Html", "content": content, "files": [], "edited": false, "deleted": false})
    }

    #[test]
    fn a_line_names_the_chat_the_days_and_the_folder() {
        let line = parse(r#"messages @teams "Projeto - Geral" --since 2026-12-01 --until 26/12/2026 to C:\some folder"#).unwrap();
        assert_eq!(
            line.asked,
            Asked::Messages {
                chat: "Projeto - Geral".to_owned(),
                since: date("2026-12-01"),
                until: date("2026-12-26"),
                open_unread: false
            }
        );
        assert_eq!(line.folder, Some(PathBuf::from(r"C:\some folder")));
        let line = parse("messages @teams:work 19:abc@thread.v2 --open-unread --since 2026-12-01").unwrap();
        assert!(line.target == "teams:work" && matches!(line.asked, Asked::Messages { open_unread: true, since: Some(_), .. }));
        assert_eq!(parse("chats @teams").unwrap().asked, Asked::Chats);
        for bad in [
            "",
            "chats",
            "chats @outlook",
            "chats @teams --since 2026-12-01",
            "messages @teams",
            r#"messages @teams """#,
            r#"messages @teams "open"#,
            "messages @teams a --since",
            "messages @teams a --since ayer",
            "messages @teams a b",
            "messages @teams a to here",
            "send @teams a",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_name_two_chats_have_is_never_guessed_and_an_id_is_exact() {
        let all = [chat("1", "Geral", false), chat("2", "geral", false), chat("3", "Geral 2", false)];
        assert_eq!(choose(&all, "Geral").unwrap_err().0, "ambiguous");
        assert_eq!(choose(&all, "2").unwrap().id, "2");
        assert_eq!(choose(&all, "GERAL 2").unwrap().id, "3");
        assert_eq!(choose(&all, "Ger").unwrap_err().0, "not_found");
    }

    #[test]
    fn a_row_whose_state_is_not_read_counts_as_unread() {
        let read = json!({"chats": [{"id": "1", "name": "A", "unread": false}, {"id": "2", "name": "B"}, {"id": "1", "name": "A", "unread": false}, {"id": "", "name": "C", "unread": false}]});
        assert_eq!(chats_of(&read), [chat("1", "A", false), chat("2", "B", true)]);
    }

    #[test]
    fn a_chat_is_whole_only_at_its_date_or_its_beginning() {
        let pane = |oldest: &str, more: bool, count: u64| json!({"oldest": oldest, "more": more, "count": count});
        let day = date("2026-12-10");
        let first = starts(day.unwrap()).unwrap();
        let at = |t: DateTime<Utc>| t.to_rfc3339();
        assert!(reached(&pane(&at(first - chrono::Duration::milliseconds(1)), true, 5), day, Duration::ZERO));
        assert!(!reached(&pane(&at(first), true, 5), day, SETTLES), "one more of that day may be older");
        assert!(reached(&pane(&at(first), false, 5), day, SETTLES));
        assert!(!reached(&pane(&at(first), false, 5), day, GAP), "a part still loading may show no older one");
        assert!(!reached(&pane("", false, 0), day, SETTLES), "nothing loaded is not the beginning");
        assert!(!reached(&pane("2020-01-01T00:00:00Z", true, 5), None, SETTLES), "with no date only the beginning is whole");
    }

    #[test]
    fn the_days_asked_keep_their_edges() {
        let (since, last) = (date("2026-12-10"), date("2026-12-11"));
        let first = starts(since.unwrap()).unwrap();
        let end = starts(date("2026-12-12").unwrap()).unwrap();
        let milli = chrono::Duration::milliseconds(1);
        let kept = |t: DateTime<Utc>| within(&t.to_rfc3339(), since, last);
        assert!(kept(first) && kept(end - milli) && within("", since, last));
        assert!(!kept(first - milli) && !kept(end));
    }

    #[test]
    fn the_file_says_why_and_never_tells_a_failure_as_no_messages() {
        let one = chat("1", "Geral", true);
        let days = (None, None);
        let refused = told("1", days, Some(&one), &Err(Why("unread", "x".to_owned())));
        assert!(
            refused["ok"] == false && refused["complete"] == false && refused["why"] == "unread" && refused["chat"]["id"] == "1",
            "{refused}"
        );
        let items = vec![item("2", "2026-12-11T10:00:00Z", "<p>Ol&aacute;</p>"), item("1", "2026-12-10T10:00:00Z", "<p>a</p>")];
        let short = told("1", days, Some(&one), &Ok(Back { items: items.clone(), short: Some(Why("not_reached", "x".to_owned())) }));
        assert!(short["ok"] == true && short["complete"] == false && short["why"] == "not_reached", "{short}");
        let whole = told("1", days, Some(&one), &Ok(Back { items, short: None }));
        assert!(whole["complete"] == true && whole["why"].is_null(), "{whole}");
        assert!(whole["messages"][0]["id"] == "1" && whole["messages"][1]["text"] == "Olá", "the oldest first: {whole}");
        assert_eq!(whole["oldest_seen"], whole["messages"][0]["when"]);
        let none = told_chats(&Err(Why("signed_out", "x".to_owned())));
        assert!(none["ok"] == false && none["why"] == "signed_out", "{none}");
    }

    #[test]
    fn what_teams_writes_by_itself_keeps_its_type_and_no_text() {
        let mut call = item("1", "2026-12-10T10:00:00Z", "<partlist><part>Ana</part></partlist>");
        call["type"] = "Event/Call".into();
        assert!(message(&call)["text"] == "" && message(&call)["type"] == "Event/Call");
        assert!(message(&item("1", "", "a"))["when"].is_null());
        assert_eq!(message(&call)["content_without_text"], false);
    }

    #[test]
    fn a_message_with_content_and_no_text_says_so() {
        let picture = message(&item("1", "2026-12-10T10:00:00Z", r#"<p><img src="https://example.test/a.png"></p>"#));
        assert!(picture["text"] == "" && picture["content_without_text"] == true);
        assert_eq!(message(&item("1", "", "<p>hola</p>"))["content_without_text"], false);
        assert_eq!(message(&item("1", "", ""))["content_without_text"], false);
    }

    #[test]
    fn a_chat_opened_empty_is_not_told_as_one_that_did_not_open() {
        assert_eq!(not_shown(&json!({"open": "a", "count": 0}), "a").0, "no_messages_shown");
        assert_eq!(not_shown(&json!({"open": "b", "count": 9}), "a").0, "not_opened");
        assert_eq!(not_shown(&json!({"open": "", "count": 0}), "a").0, "not_opened");
    }
}
