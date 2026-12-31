//! A mail of Outlook saved as an `.eml` file, its attachments inside: `/mail save @outlook <words of the subject> [--at <day/month/year hour:minute>]
//! [--query "<search>"] [#<n>] [to <folder>]`
//! (asked by the edenred session on 2026-12-23 with Dyam's words: "eso tiene que ser parte de casement").
//!
//! The person's own Outlook does it: its page is asked for the file through the menu of the message, as a person asks for it.
//! Nothing is answered, moved, flagged or deleted, and no control is pressed unless exactly one has the text looked for: the same
//! menu holds "Excluir" and "Bloquear".
//!
//! Proven in the live page before this was written (2026-12-23, Outlook on the web in Portuguese, through `/tab run @outlook`, with
//! the window minimized; three mails saved, one of them of the size another hand had saved it with):
//!
//! - A row of the list is `[role=option]` with `data-convid`. Its texts are the sender's initials (not always), the sender, the subject,
//!   the time (whole in `title`: `Ter, 22/12/2026 16:52`) and the first words of the body.
//! - In a search the words looked for are elements of their own inside the subject, so a text is the outermost element with text of its own
//!   (2026-12-26: ten rows of a search read 7 letters of subjects of 107 to 156; nine of the inbox read the same both ways).
//! - The list draws about ten rows, and draws others when it is scrolled. While the window is minimized the engine sends no `scroll`
//!   event and the page keeps the old rows; with the event sent by hand it draws the new ones.
//! - The open message has headings whose ids do not depend on the language: `CONV_…_SUBJECT`, `MSG_…_FROM`, `MSG_…_DATETIME`. The text
//!   of the last is the `title` of the message's time in the list, so it says which message is open.
//! - The row of a conversation has an `[aria-expanded]` button; expanded, its messages are `[role=listitem]` beside the row. `click()` on
//!   one does not open it: mouse down, mouse up and click on the sender's name do.
//! - The button "Mais ações para a mensagem" (with a no-break space) opens the menu that holds "Baixar" and, under it, "Baixar como EML".
//!   The component above that button holds the same actions in its property `menuItems` with the menu closed, each with a key that is not
//!   a text of the page: `SaveEmail`, and `SaveEmailAsEML` in its `subMenuProps`. Its `onClick` gives the file with no menu opened
//!   (2026-12-26, three times in the live page; asked by Dyam: "Es solo identificar dónde es accionado").
//! - For some mails, mostly invitations of Google Calendar, Outlook makes no file and says nothing (edenred, 2026-12-26).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::{AppHandle, Webview};

use crate::hunter::fold;
use crate::page_file::{split_target, unquoted};
use crate::site_map::run::eval;

const USAGE: &str = "Use /mail save @outlook <words of the subject> [--at <22/12/2026 16:51>] [--query \"<search>\"] [#<n>, one message of a conversation, 1 is the newest] [to <folder>].";

/// The gap between two questions to the page.
pub(crate) const GAP: Duration = Duration::from_millis(400);
/// The longest the page is waited for: to show a message, a menu, or the messages of a conversation.
pub(crate) const SHOWS_IN: Duration = Duration::from_secs(12);
/// The longest the reading pane is waited for. The first mail opened after Casement started took more than 12 s once (2026-12-26); the same
/// one took 0.2 s later.
const PANE_IN: Duration = Duration::from_secs(30);
/// The longest a file is waited for once it was asked for.
const SAVED_IN: Duration = Duration::from_secs(60);
/// How far, in seconds, the time a file carries may be from the one Outlook shows for its message.
const LATE: u64 = 15 * 60;
/// Views of the list that are read, about ten mails each: a search reads the newest hundred or so, not the whole mailbox.
const MOST_VIEWS: usize = 12;
/// Views read when the line gives a date to go down to: 17 took 22 s and four months of an inbox on 2026-12-26.
const MOST_DATED: usize = 60;
/// Messages of one conversation saved by one line: the line holds Lumi's panel while it runs.
const MOST_MESSAGES: usize = 10;
/// Mails named when several match.
const MOST_NAMED: usize = 12;

/// What every script below begins with. `one` presses the only control found, and none when there are several or none.
const HEAD: &str = r"(()=>{const n=s=>(s||'').replace(/\s+/g,' ').trim();
const O=[...document.querySelectorAll('[role=listbox] [role=option][data-convid]')];
let S=O[0];while(S&&!(S.scrollHeight>S.clientHeight+50&&/^(auto|scroll)$/.test(getComputedStyle(S).overflowY)))S=S.parentElement;
const own=x=>[...x.childNodes].some(c=>c.nodeType===3&&c.data);
const D=e=>[...e.querySelectorAll('span,div')].filter(x=>{if(!n(x.textContent)||x.children.length&&!own(x))return false;
for(let p=x.parentElement;p&&p!==e;p=p.parentElement)if(own(p))return false;return true});
const W=L=>n((L.find(x=>/\d{1,2}\D\d{1,2}\D\d{4}/.test(x.title||''))||{}).title);
const P=L=>L.length>1&&n(L[0].textContent).length<=2?1:0;
const one=a=>{if(a.length===1)a[0].click();return{found:a.length}};
const M=document.querySelector('[role=main]')||document.createElement('i');
const H=e=>[...M.querySelectorAll('[id^=MSG_][id$=_'+e+']')];
const R=id=>O.filter(x=>x.getAttribute('data-convid')===id);
const T=id=>{const r=R(id)[0];return r?[...r.parentElement.querySelectorAll('[role=listitem]')]:[]};
";

/// The rows drawn now, where the list is, and the page's language.
const ROWS: &str = r"return{rows:O.map(r=>{const L=D(r);let i=L.findIndex(x=>(x.title||'').includes('@'));if(i<0)i=P(L);
return{id:r.getAttribute('data-convid'),who:n((L[i]||{}).textContent),subject:n((L[i+1]||{}).textContent),when:W(L),
thread:!!r.querySelector('[aria-expanded]'),unread:/^(\S+ )?Não lid/.test(r.getAttribute('aria-label')||'')}}),
top:S?Math.round(S.scrollTop):0,total:Math.max(0,...O.map(r=>Number(r.getAttribute('aria-setsize'))||0)),ends:!S||S.scrollTop>=S.scrollHeight-S.clientHeight-2,lang:document.documentElement.lang}";
const DOWN: &str = "if(S){S.scrollTop+=Math.round(S.clientHeight*0.9);S.dispatchEvent(new Event('scroll'))}return{ok:true}";
/// To `at`, a place of the list.
const TO: &str = "if(S){S.scrollTop=at;S.dispatchEvent(new Event('scroll'))}return{ok:true}";
const OPEN: &str = "return one(R(id))";
/// Types the search and sends it, unless the box holds one already.
const SEARCH: &str = r"const x=document.querySelector('#topSearchInput');if(!x)return{state:'none'};if(x.value)return{state:'used'};
x.focus();document.execCommand('insertText',false,q);
for(const t of['keydown','keypress','keyup'])x.dispatchEvent(new KeyboardEvent(t,{key:'Enter',code:'Enter',keyCode:13,which:13,bubbles:true,cancelable:true}));
return{state:x.value===q?'sent':'none'}";
/// Whether the search is on, and whether it shows mails or says there are none.
const FOUND: &str = r"const L=document.querySelector('#MailList');return{in:[...document.querySelectorAll('button')].some(b=>b.getAttribute('aria-label')==='Sair da pesquisa'),
rows:O.length>0,none:!O.length&&!!L&&/não encontramos nenhum/i.test(L.innerText)}";
const LEAVE: &str = r"return one([...document.querySelectorAll('button')].filter(b=>b.getAttribute('aria-label')==='Sair da pesquisa'))";
/// The message shown: the subject, and the key, sender and time of each message the reading pane holds.
/// Some invitations have nothing under `CONV_`: their subject is the one heading whose id is empty (five read on 2026-12-26: three have
/// `CONV_`, two do not).
const SHOWN: &str = r"let s=[...M.querySelectorAll('[id^=CONV_][id$=_SUBJECT]')];
if(!s.length&&H('MEETING').length)s=[...M.querySelectorAll('[role=heading]')].filter(x=>!x.id);
return{subject:s.map(x=>n(x.innerText)),
keys:H('DATETIME').map(x=>x.id),who:H('FROM').map(x=>n(x.innerText)),when:H('DATETIME').map(x=>n(x.innerText))}";
/// Expands the conversation; pressed once, since a second press would fold it.
const EXPAND: &str = "const r=R(id)[0];const b=r&&r.querySelector('[aria-expanded]');if(b&&b.getAttribute('aria-expanded')==='false')b.click();return{ok:!!b}";
const MESSAGES: &str = r"const t=T(id);return{messages:t.map(e=>{const L=D(e).filter(x=>x.tagName==='SPAN');
return{who:n((L[P(L)]||{}).textContent),when:W(D(e))}}),of:t.length?Number(t[0].getAttribute('aria-setsize'))||t.length:0}";
/// Opens the message at place `at` of the conversation.
const PICK: &str = r"const e=T(id)[at];const L=e?D(e).filter(x=>x.tagName==='SPAN'):[];const s=L[P(L)];
if(s)for(const t of['mousedown','mouseup','click'])s.dispatchEvent(new MouseEvent(t,{bubbles:true,cancelable:true,view:window}));return{found:s?1:0}";
/// Runs the action behind "Baixar como EML" from the button's own component, with its menu closed.
const EML: &str = r"const b=[...M.querySelectorAll('button')].filter(b=>n(b.getAttribute('aria-label'))==='Mais ações para a mensagem');
if(b.length!==1)return{found:0};let f=b[0][Object.keys(b[0]).find(k=>k.startsWith('__reactFiber'))];
while(f&&!(f.memoizedProps&&f.memoizedProps.menuItems))f=f.return;
const K=(L,k)=>(L||[]).filter(x=>x.key===k);
const a=K(f&&f.memoizedProps.menuItems.overflowActions,'SaveEmail').flatMap(x=>K((x.subMenuProps||{}).items,'SaveEmailAsEML'));
const on=a.filter(x=>!x.disabled);
if(on.length===1)on[0].onClick(new MouseEvent('click',{bubbles:true,cancelable:true}));return{found:on.length,off:a.length-on.length}";

pub(crate) fn script(body: &str) -> String {
    format!("{HEAD}{body}}})()")
}

/// `body` for the row `id`.
fn of_row(id: &str, body: &str) -> String {
    script(&format!("const id={};{body}", Value::from(id)))
}

/// What a line asks.
#[derive(Debug, PartialEq, Eq)]
struct Asked<'a> {
    target: &'a str,
    words: Vec<String>,
    /// The place of one message of a conversation, from 1.
    place: Option<usize>,
    /// The time Outlook shows for the mail, as [`stamp`] writes it: tells mails of one subject apart.
    at: Option<String>,
    /// A search the mail is looked for in, instead of the folder shown.
    query: Option<String>,
    folder: Option<PathBuf>,
}

fn parse(args: &str) -> Result<Asked<'_>, String> {
    let (target, rest) = split_target(args);
    let target = target
        .filter(|t| t.split(':').next().is_some_and(|app| app.eq_ignore_ascii_case("outlook")))
        .ok_or_else(|| format!("{USAGE} Only Outlook's mail is saved this way; Gmail's comes whole with /mail sync."))?;
    // The last " to " with a whole path after it: "reply to Ana" is a subject.
    let split = rest.rfind(" to ").and_then(|at| {
        let folder = PathBuf::from(unquoted(rest[at + 4..].trim())?);
        folder.is_absolute().then(|| (rest[..at].trim(), folder))
    });
    let (subject, folder) = split.map_or((rest, None), |(subject, folder)| (subject, Some(folder)));
    let (subject, query) = match subject.split_once(" --query \"") {
        Some((before, after)) => {
            let (query, left) = after.split_once('"').filter(|(q, _)| !q.trim().is_empty()).ok_or_else(|| USAGE.to_owned())?;
            (format!("{before}{left}"), Some(query.trim().to_owned()))
        }
        None => (subject.to_owned(), None),
    };
    let subject = subject.trim();
    let (subject, place) = match subject.rsplit_once(char::is_whitespace) {
        Some((before, last)) if last.strip_prefix('#').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => {
            let place = last[1..].parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| USAGE.to_owned())?;
            (before, Some(place))
        }
        _ => (subject, None),
    };
    let (subject, at) = match subject.rsplit_once(" --at ") {
        Some((before, when)) => {
            let at = stamp(when);
            if at.is_empty() {
                return Err(format!("{USAGE} The time is written as Outlook shows it: 22/12/2026 16:51."));
            }
            (before, Some(at))
        }
        None => (subject, None),
    };
    let words = words_of(subject);
    if words.is_empty() {
        return Err(USAGE.to_owned());
    }
    Ok(Asked { target, words, place, at, query, folder })
}

/// The words of a subject, folded.
pub(crate) fn words_of(subject: &str) -> Vec<String> {
    fold(subject).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Whether `subject` holds every one of the folded `words`.
pub(crate) fn holds(subject: &str, words: &[String]) -> bool {
    let subject = fold(subject);
    words.iter().all(|w| subject.contains(w.as_str()))
}

pub(crate) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub(crate) fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// One row of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) id: String,
    pub(crate) who: String,
    pub(crate) subject: String,
    pub(crate) when: String,
    /// Whether it is a conversation of several messages.
    pub(crate) thread: bool,
    pub(crate) unread: bool,
    /// Where the list was when it was read: only the rows near the view are in the page.
    pub(crate) top: i64,
}

/// Adds the rows of one read that were not met yet.
fn take(rows: &mut Vec<Row>, read: &Value) {
    let top = read["top"].as_i64().unwrap_or_default();
    for row in list(&read["rows"]) {
        let id = text(&row["id"]);
        if id.is_empty() || rows.iter().any(|r| r.id == id) {
            continue;
        }
        rows.push(Row {
            id,
            who: text(&row["who"]),
            subject: text(&row["subject"]),
            when: text(&row["when"]),
            thread: row["thread"] == true,
            unread: row["unread"] == true,
            top,
        });
    }
}

/// The mail to save, or what is said instead: none matches, or several do. Of several, the one whose whole subject was given is it.
fn choose<'a>(rows: &'a [Row], words: &[String], at: Option<&str>) -> Result<&'a Row, String> {
    let mut found: Vec<&Row> = rows.iter().filter(|r| holds(&r.subject, words) && at.is_none_or(|at| stamp(&r.when) == at)).collect();
    let whole: Vec<&Row> = found.iter().copied().filter(|r| words_of(&r.subject) == words).collect();
    if whole.len() == 1 {
        found = whole;
    }
    match found.as_slice() {
        [] => Err(format!(
            "No mail among the newest {} of the folder Outlook shows has those words in its subject{}. Nothing was saved.",
            rows.len(),
            if at.is_some() { " and that time" } else { "" }
        )),
        [one] => Ok(*one),
        several => {
            let mut lines = vec![format!(
                "{} mails have those words in their subject; none was saved. Give more words, or --at and the time:",
                several.len()
            )];
            lines.extend(several.iter().take(MOST_NAMED).map(|r| {
                let when = if r.when.is_empty() { "a conversation" } else { r.when.as_str() };
                format!("- {} | {} | {when}", r.subject, r.who)
            }));
            if several.len() > MOST_NAMED {
                lines.push(format!("and {} more.", several.len() - MOST_NAMED));
            }
            Err(lines.join("\n"))
        }
    }
}

/// The time of a message as the first words of its file's name, `2026-12-22 1651 `, so that two answers of one conversation, which
/// have one subject, are told apart; empty when the time is not read. `when` is `Ter, 22/12/2026 16:51`: day, month, year.
pub(crate) fn stamp(when: &str) -> String {
    let numbers: Vec<u32> = when.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect();
    match numbers.as_slice() {
        [day @ 1..=31, month @ 1..=12, year @ 1970..=9999, hour @ 0..=23, minute @ 0..=59] => {
            format!("{year:04}-{month:02}-{day:02} {hour:02}{minute:02} ")
        }
        _ => String::new(),
    }
}

/// Whether a file written at `at` (UNIX seconds, its `Date`) can be the message shown at `when` on this machine's clock: a mail is
/// received some time after it was written. A time that is not read refuses nothing.
fn same_time(at: i64, when: &str) -> bool {
    let shown = chrono::NaiveDateTime::parse_from_str(stamp(when).trim(), "%Y-%m-%d %H%M");
    let shown = shown.ok().and_then(|t| t.and_local_timezone(chrono::Local).earliest());
    shown.is_none_or(|t| t.timestamp().abs_diff(at) <= LATE)
}

/// Asks the page the same until `ready` takes its answer, or none does in `most`.
pub(crate) fn until(page: &Webview, script: &str, most: Duration, ready: impl Fn(&Value) -> bool) -> Result<Option<Value>, String> {
    let began = Instant::now();
    loop {
        let now = eval(page, script)?;
        if ready(&now) {
            return Ok(Some(now));
        }
        if began.elapsed() >= most {
            return Ok(None);
        }
        std::thread::sleep(GAP);
    }
}

/// Presses the one control `script` looks for, once it is there; `what` names it when it is not, or when there are several.
pub(crate) fn press(page: &Webview, script: &str, what: &str) -> Result<(), String> {
    match until(page, script, SHOWS_IN, |now| now["found"] == 1)? {
        Some(_) => Ok(()),
        None => Err(format!("Outlook did not show exactly one \"{what}\"")),
    }
}

/// What was read of a list.
#[derive(Debug)]
pub(crate) struct Read {
    pub(crate) rows: Vec<Row>,
    /// Whether it was read to its end, or past the date asked.
    pub(crate) whole: bool,
}

/// Whether every row of one view is older than `since` (as [`stamp`] writes it). The whole view, since a pinned mail stands above
/// newer ones.
fn past(view: &Value, since: &str) -> bool {
    let rows = list(&view["rows"]);
    !rows.is_empty()
        && rows.iter().all(|r| {
            let when = stamp(&text(&r["when"]));
            !when.is_empty() && when.as_str() < since
        })
}

/// Searches Outlook for `query`, does `work` over what it shows, told whether there is any mail, and leaves the search. That there is none
/// the page says with words of its own, so a list that did not load is an error and not that.
pub(crate) fn searched<T>(page: &Webview, query: &str, work: impl FnOnce(bool) -> Result<T, String>) -> Result<T, String> {
    enter(page, query)?;
    let shown = until(page, &script(FOUND), SHOWS_IN, |now| now["in"] == true && (now["rows"] == true || now["none"] == true));
    let done = match shown {
        Ok(Some(now)) => work(now["rows"] == true),
        Ok(None) => Err("Outlook did not show what its search found".to_owned()),
        Err(why) => Err(why),
    };
    leave(page);
    done
}

fn enter(page: &Webview, query: &str) -> Result<(), String> {
    let typed = eval(page, &script(&format!("const q={};{SEARCH}", Value::from(query))))?;
    match typed["state"].as_str() {
        Some("sent") => Ok(()),
        Some("used") => Err("Outlook's search box already holds a search, so it was left as it is".to_owned()),
        _ => Err("Outlook shows no search box".to_owned()),
    }
}

/// Out of the search; a page that keeps it is left as it is.
fn leave(page: &Webview) {
    let _ = eval(page, &script(LEAVE));
}

/// The rows of the list, from the newest down to [`MOST_VIEWS`] views; with `since`, down to that time or [`MOST_DATED`] views.
pub(crate) fn rows(page: &Webview, since: Option<&str>) -> Result<Read, String> {
    let read = script(ROWS);
    eval(page, &script(&format!("const at=0;{TO}")))?;
    // A list with no row may still be filling: with the window minimized it took over a minute once (edenred, 2026-12-23).
    let mut now = until(page, &read, SHOWS_IN, |now| !list(&now["rows"]).is_empty())?
        .ok_or("Outlook drew no mail in its list, so nothing was searched: bring its tab and Casement's window to the front and ask again, or see whether it is signed out or on another view than Mail")?;
    let lang = text(&now["lang"]);
    if !lang.to_ascii_lowercase().starts_with("pt") {
        return Err(format!("Outlook is shown in \"{lang}\", and its menu is known to Casement only in Portuguese"));
    }
    let mut met = Vec::new();
    take(&mut met, &now);
    let most = if since.is_some() { MOST_DATED } else { MOST_VIEWS };
    // How many rows there are in all, which one of the rows says.
    let mut total = 0;
    for _ in 1..most {
        if since.is_some_and(|since| past(&now, since)) {
            return Ok(Read { rows: met, whole: true });
        }
        total = total.max(now["total"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or_default());
        if now["ends"] == true {
            if total > 0 && met.len() >= total {
                return Ok(Read { rows: met, whole: true });
            }
            // The end can be the end of what is loaded so far (Codex review, 2026-12-26). A list that stays there without having
            // given as many rows as it says is not told as whole.
            if until(page, &read, SHOWS_IN, |later| later["ends"] != true)?.is_none() {
                break;
            }
        }
        eval(page, &script(DOWN))?;
        std::thread::sleep(GAP);
        // The rows change a moment after the list moves; a view that shows no other is taken as it is.
        let before = now["rows"].clone();
        now = match until(page, &read, GAP * 5, |later| later["rows"] != before && !list(&later["rows"]).is_empty())? {
            Some(later) => later,
            None => eval(page, &read)?,
        };
        take(&mut met, &now);
    }
    Ok(Read { rows: met, whole: false })
}

/// A message in its file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Saved {
    pub(crate) path: PathBuf,
    bytes: usize,
    attachments: usize,
    who: String,
    when: String,
}

/// Saves the message the reading pane shows once it is the one wanted: of a mail with `words` in its subject, at the time `when` when
/// one is given, and none of `done` (two messages of one minute have one time and two keys).
fn save_shown(page: &Webview, words: &[String], when: Option<&str>, folder: &Path, done: &mut Vec<String>) -> Result<Saved, String> {
    let wanted = |now: &Value| {
        let (subjects, keys, times) = (list(&now["subject"]), list(&now["keys"]), list(&now["when"]));
        matches!((subjects, keys, times), ([subject], [key], [time])
            if holds(&text(subject), words) && !done.contains(&text(key)) && when.is_none_or(|w| text(time) == w))
    };
    let shown = until(page, &script(SHOWN), PANE_IN, wanted)?.ok_or("Outlook did not show that message alone in its reading pane")?;
    let (who, time) = (text(&shown["who"][0]), text(&shown["when"][0]));
    done.push(text(&shown["keys"][0]));

    // Waited for from here and not from the menu on (Codex review, 2026-12-23): the page does not say which request a file answers, so
    // an `.eml` the person asks for by hand in this tab would be taken for this one. That leaves the second or so the file takes; one of
    // another subject is told below, with where it is.
    let file = crate::downloads::next_file(page, folder, &stamp(&time), "eml");
    let off = std::cell::Cell::new(false);
    let asked = until(page, &script(EML), SHOWS_IN, |now| {
        off.set(now["off"] == 1);
        now["found"] == 1
    })?;
    if asked.is_none() {
        // Read on 2026-12-26: Outlook turns the three ways to save off for some invitations.
        return Err(if off.get() {
            "Outlook has \"Baixar como EML\" turned off for that message, so it gives no file of it".to_owned()
        } else {
            "Outlook did not show exactly one \"Baixar como EML\"".to_owned()
        });
    }
    let path = file.wait(SAVED_IN).map_err(|why| format!("Outlook was asked for the file of that message and {why}"))?;
    let source = std::fs::read(&path).map_err(|e| format!("the saved file could not be read: {e}"))?;
    let mail =
        mailbox::one(&source, 0, Vec::new()).ok_or_else(|| format!("the file is there and does not read as a mail: {}", path.display()))?;
    if !holds(&mail.subject, words) {
        return Err(format!("the file saved is of another mail: {}", path.display()));
    }
    if !same_time(mail.at, &time) {
        return Err(format!(
            "the file saved carries another time than the {time} Outlook shows, so it may be of another mail: {}",
            path.display()
        ));
    }
    let attachments = mail.attachments.iter().filter(|a| !a.inline).count();
    Ok(Saved { path, bytes: source.len(), attachments, who, when: time })
}

/// The places to save of a conversation of `count` messages, from 0: the one asked for, or the newest [`MOST_MESSAGES`].
fn places(count: usize, asked: Option<usize>) -> Result<Vec<usize>, String> {
    match asked {
        Some(n) if (1..=count).contains(&n) => Ok(vec![n - 1]),
        Some(n) => Err(format!("The conversation shows {count} messages; there is no #{n}. Nothing was saved.")),
        None => Ok((0..count.min(MOST_MESSAGES)).collect()),
    }
}

/// What is said at the end.
fn told(row: &Row, saved: &[Saved], of: usize, stopped: Option<&str>) -> String {
    let mut lines = vec![match (saved.len(), of) {
        (0, _) => "No mail was saved.".to_owned(),
        (1, 1) => format!("Saved the mail \"{}\".", row.subject),
        (n, of) => format!("Saved {n} of the {of} messages of the conversation \"{}\".", row.subject),
    }];
    lines.extend(saved.iter().map(|s| {
        let attached = match s.attachments {
            0 => "no attachment".to_owned(),
            1 => "1 attachment inside".to_owned(),
            n => format!("{n} attachments inside"),
        };
        format!("- {} ({} bytes, {attached}), from {}, {}", s.path.display(), s.bytes, s.who, s.when)
    }));
    if let Some(why) = stopped {
        lines.push(format!("It stopped there: {why}."));
    } else if saved.len() > 1 && saved.len() < of {
        lines.push(format!("One line saves {MOST_MESSAGES} at most; #<n> saves one of the others."));
    }
    if row.unread {
        lines.push("It had something not read: Outlook marks a mail as read when it is opened.".to_owned());
    }
    lines.join("\n")
}

/// Finds the mail, in the search asked when there is one, and saves it; the answer, and how many files there are.
fn save(page: &Webview, asked: &Asked<'_>, folder: &Path) -> Result<(String, usize), String> {
    let Some(query) = &asked.query else { return save_here(page, asked, folder) };
    searched(page, query, |any| {
        if any {
            save_here(page, asked, folder)
        } else {
            Ok((format!("Outlook's search for \"{query}\" shows no mail. Nothing was saved."), 0))
        }
    })
}

/// Opens `row`: the time of each message it holds, the newest first, and how many it says there are. A mail alone is one message.
pub(crate) fn open(page: &Webview, row: &Row) -> Result<(Vec<String>, usize), String> {
    eval(page, &script(&format!("const at={};{TO}", row.top)))?;
    press(page, &of_row(&row.id, OPEN), "row of that mail")?;
    if !row.thread {
        return Ok((vec![row.when.clone()], 1));
    }
    eval(page, &of_row(&row.id, EXPAND))?;
    let messages = of_row(&row.id, MESSAGES);
    let whole = |now: &Value| !list(&now["messages"]).is_empty() && now["of"] == list(&now["messages"]).len();
    let drawn = match until(page, &messages, SHOWS_IN, whole)? {
        Some(drawn) => drawn,
        // A long conversation may not draw all of it: what is there is saved, and the answer says how many there are.
        None => eval(page, &messages)?,
    };
    if list(&drawn["messages"]).is_empty() {
        return Err("Outlook did not show the messages of the conversation".to_owned());
    }
    let times: Vec<String> = list(&drawn["messages"]).iter().map(|m| text(&m["when"])).collect();
    let of = drawn["of"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(times.len()).max(times.len());
    Ok((times, of))
}

/// Saves the message at place `at` of the open `row`, the one of the time `when`.
pub(crate) fn save_message(
    page: &Webview,
    row: &Row,
    words: &[String],
    at: usize,
    when: &str,
    folder: &Path,
    done: &mut Vec<String>,
) -> Result<Saved, String> {
    if row.thread {
        press(page, &of_row(&row.id, &format!("const at={at};{PICK}")), "message of the conversation")?;
    }
    // The pane can keep the mail before this one, of the same subject too: its time says which one is shown.
    let when = Some(when).filter(|w| row.thread || !w.is_empty());
    save_shown(page, words, when, folder, done)
}

fn save_here(page: &Webview, asked: &Asked<'_>, folder: &Path) -> Result<(String, usize), String> {
    let rows = rows(page, asked.at.as_deref())?.rows;
    let row = match choose(&rows, &asked.words, asked.at.as_deref()) {
        Ok(row) => row,
        Err(answer) => return Ok((answer, 0)),
    };
    if asked.place.is_some() && !row.thread {
        return Ok((format!("\"{}\" is one mail, not a conversation: ask without #. Nothing was saved.", row.subject), 0));
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let (times, of) = open(page, row)?;
    let mut done = Vec::new();
    if !row.thread {
        let saved = save_message(page, row, &asked.words, 0, &times[0], folder, &mut done)?;
        return Ok((told(row, &[saved], 1, None), 1));
    }
    let wanted = match places(times.len(), asked.place) {
        Ok(wanted) => wanted,
        Err(answer) => return Ok((answer, 0)),
    };
    let (mut saved, mut stopped) = (Vec::new(), None);
    for at in wanted {
        match save_message(page, row, &asked.words, at, &times[at], folder, &mut done) {
            Ok(one) => saved.push(one),
            Err(why) => {
                stopped = Some(why);
                break;
            }
        }
    }
    Ok((told(row, &saved, of, stopped.as_deref()), saved.len()))
}

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The turn of the Outlook tab, given back when dropped, by a panic too.
struct Turn;

impl Drop for Turn {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Runs `work` over the page of Outlook, one at a time, off the main thread, and notes the run. `done` ends "3 …" and `not` the failure.
pub(crate) async fn with_page(
    app: &AppHandle,
    target: &str,
    verb: &'static str,
    done: &'static str,
    not: &'static str,
    work: impl FnOnce(&Webview) -> Result<(String, usize), String> + Send + 'static,
) -> String {
    let page = match crate::tabs::page_for(app, Some(target)).await {
        Ok(page) => page,
        Err(why) => return why,
    };
    if RUNNING.swap(true, Ordering::SeqCst) {
        return "Another reading of Outlook's mail is under way; ask again when it ends.".to_owned();
    }
    let turn = Turn;
    let app = app.clone();
    let run = tauri::async_runtime::spawn_blocking(move || {
        let _turn = turn;
        let started = crate::app_state::stamp_now();
        // The list is drawn only in a page that is shown, and the window may be minimized.
        let _awake = crate::awake::hold(&page);
        let result = work(&page);
        let kept = match &result {
            Ok((_, count)) => format!("{count} {done}"),
            Err(why) => format!("not {not}: {why}"),
        };
        crate::app_state::note_ran(&app, "outlook", verb, &started, &kept);
        result.map(|(answer, _)| answer)
    });
    match run.await {
        Ok(Ok(answer)) => answer,
        Ok(Err(why)) => format!("The mail was not {not}: {why}."),
        Err(why) => format!("The mail was not {not}: {why}."),
    }
}

/// `/mail save @outlook …`: saves the mail and answers its file.
pub(crate) async fn run(app: &AppHandle, args: &str) -> String {
    let target = match parse(args) {
        Ok(asked) => asked.target.to_owned(),
        Err(why) => return why,
    };
    let args = args.to_owned();
    with_page(app, &target, "save", "mail files saved", "saved", move |page| {
        let asked = parse(&args)?;
        let folder = asked.folder.clone().unwrap_or_else(|| crate::paths::data(&["mail", "outlook"]));
        save(page, &asked, &folder)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, subject: &str) -> Row {
        Row {
            id: id.to_owned(),
            who: "Ana".to_owned(),
            subject: subject.to_owned(),
            when: "Ter, 22/12/2026 16:52".to_owned(),
            thread: false,
            unread: false,
            top: 0,
        }
    }

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn a_line_names_the_words_the_message_and_the_folder() {
        let asked = parse("@outlook Handover de Férias").unwrap();
        assert_eq!((asked.target, asked.words, asked.place, asked.folder), ("outlook", words("handover de ferias"), None, None));
        let asked = parse(r#"@outlook:work "Alinhamento técnico" #2 to "B:\my docs""#).unwrap();
        assert_eq!(asked.target, "outlook:work");
        assert_eq!((asked.words, asked.place, asked.folder), (words("alinhamento tecnico"), Some(2), Some(PathBuf::from(r"B:\my docs"))));
        // " to " with no whole path after it is part of the subject, and so is a # with no number.
        let asked = parse("@outlook reply to Ana #x").unwrap();
        assert_eq!((asked.words, asked.place, asked.folder), (words("reply to ana x"), None, None));
        for wrong in ["", "Handover", "@outlook", "@outlook | -", "@outlook Handover #0", "@gmail Handover"] {
            assert!(parse(wrong).unwrap_err().starts_with(USAGE), "{wrong}");
        }
    }

    #[test]
    fn one_match_is_chosen_and_several_or_none_are_told() {
        let rows = [
            row("a", "Projeto Alfa – Norte/Sul | Handover de Férias"),
            row("b", "Projeto Alfa | Alinhamento técnico inicial"),
            row("c", "Alinhamento geral"),
        ];
        assert_eq!(choose(&rows, &words("handover ferias"), None).unwrap().id, "a");
        assert_eq!(choose(&rows, &words("alinhamento tecnico"), None).unwrap().id, "b");
        let several = choose(&rows, &words("alinhamento"), None).unwrap_err();
        assert!(several.starts_with("2 mails") && several.contains("none was saved") && several.lines().count() == 3, "{several}");
        assert!(choose(&rows, &words("fatura"), None).unwrap_err().starts_with("No mail among the newest 3"));
        let many: Vec<Row> = (0..MOST_NAMED + 3).map(|n| row(&n.to_string(), "Ata")).collect();
        assert!(choose(&many, &words("ata"), None).unwrap_err().ends_with("and 3 more."));
    }

    #[test]
    fn a_line_names_a_search_and_a_view_is_past_a_time_only_whole() {
        let asked = parse("@outlook Ata de obra --query \"ata obra\" --at 22/09/2026 11:11 #2").unwrap();
        assert_eq!((asked.words, asked.query.as_deref(), asked.place), (words("ata de obra"), Some("ata obra"), Some(2)));
        assert_eq!(asked.at.as_deref(), Some("2026-09-22 1111 "));
        assert!(parse("@outlook Ata --query \"").is_err() && parse("@outlook Ata --query \"\"").is_err());
        let view = |times: &[&str]| json!({"rows": times.iter().map(|t| json!({"when": t})).collect::<Vec<_>>()});
        assert!(past(&view(&["Seg, 21/09/2026 23:59"]), "2026-09-22 0000 "));
        assert!(!past(&view(&["Ter, 22/09/2026 00:00"]), "2026-09-22 0000 "), "the edge is inside");
        assert!(!past(&view(&["Seg, 21/09/2026 10:00", "Qua, 23/09/2026 10:00"]), "2026-09-22 0000 "), "a pinned mail");
        assert!(!past(&view(&[]), "2026-09-22 0000 ") && !past(&view(&[""]), "2026-09-22 0000 "));
    }

    #[test]
    fn the_rows_of_two_views_are_kept_once_each_with_where_they_were() {
        let mut rows = Vec::new();
        let seen = |id: &str| json!({ "id": id, "who": "Ana", "subject": "Ata", "when": "", "thread": true, "unread": false });
        take(&mut rows, &json!({ "rows": [seen("a"), seen("b"), seen("")], "top": 0 }));
        take(&mut rows, &json!({ "rows": [seen("b"), seen("c")], "top": 653 }));
        assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.top)).collect::<Vec<_>>(), [("a", 0), ("b", 0), ("c", 653)]);
        take(&mut rows, &Value::Null);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn a_file_begins_with_the_time_of_its_message_when_it_is_read() {
        assert_eq!(stamp("Ter, 22/12/2026 16:52"), "2026-12-22 1652 ");
        assert_eq!(stamp("Qui, 01/01/2026 00:00"), "2026-01-01 0000 ");
        for unread in ["", "Ter, 16:52", "12/22/2026 16:52", "Ter, 22/12/2026", "22/12/2026 24:00", "22/12/99999999999 16:52"] {
            assert_eq!(stamp(unread), "", "{unread}");
        }
    }

    #[test]
    fn of_several_mails_the_whole_subject_or_the_time_says_which() {
        let words = |s: &str| words_of(s);
        let mut rows = vec![row("a", "Ata da reunião"), row("b", "RES: Ata da reunião"), row("c", "Ata da reunião (2)")];
        assert_eq!(choose(&rows, &words("ata da reuniao"), None).unwrap().id, "a");
        rows.push(row("d", "Ata da reunião"));
        assert!(choose(&rows, &words("ata da reuniao"), None).is_err(), "two mails of that whole subject");
        rows[3].when = "Seg, 21/12/2026 14:20".to_owned();
        let asked = parse("@outlook Ata da reunião --at 21/12/2026 14:20").unwrap();
        assert_eq!(choose(&rows, &asked.words, asked.at.as_deref()).unwrap().id, "d");
        assert!(choose(&rows, &asked.words, Some("2026-12-21 1421 ")).unwrap_err().contains("and that time"));
        assert!(parse("@outlook Ata --at ontem").unwrap_err().contains("22/12/2026 16:51"));
    }

    #[test]
    fn a_file_of_one_subject_and_another_time_is_not_the_message_shown() {
        let shown = "Ter, 22/12/2026 14:19";
        let at = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap().and_hms_opt(14, 19, 0).unwrap();
        let at = at.and_local_timezone(chrono::Local).unwrap().timestamp();
        assert!(same_time(at, shown) && same_time(at - 900, shown));
        assert!(!same_time(at - 901, shown));
        assert!(!same_time(at - 86_340, shown), "the mail of the day before");
        assert!(same_time(at, "not read"));
    }

    #[test]
    fn a_conversation_gives_its_newest_messages_or_the_one_asked() {
        assert_eq!(places(2, None).unwrap(), [0, 1]);
        assert_eq!(places(MOST_MESSAGES + 1, None).unwrap().len(), MOST_MESSAGES);
        assert_eq!(places(2, Some(2)).unwrap(), [1]);
        assert!(places(2, Some(3)).unwrap_err().contains("no #3"));
        assert!(places(2, Some(0)).is_err());
    }

    #[test]
    fn the_end_says_each_file_and_what_is_missing() {
        let saved = |n: usize| Saved {
            path: PathBuf::from(format!(r"D:\m\{n}.eml")),
            bytes: 10,
            attachments: n,
            who: "Ana".to_owned(),
            when: "Ter, 22/12/2026 16:52".to_owned(),
        };
        let one = told(&row("a", "Ata"), &[saved(1)], 1, None);
        assert_eq!(one, "Saved the mail \"Ata\".\n- D:\\m\\1.eml (10 bytes, 1 attachment inside), from Ana, Ter, 22/12/2026 16:52");
        let part = told(&Row { unread: true, ..row("a", "Ata") }, &[saved(0), saved(2)], 5, None);
        assert!(part.starts_with("Saved 2 of the 5") && part.contains("#<n>") && part.contains("marks a mail as read"), "{part}");
        let stopped = told(&row("a", "Ata"), &[], 2, Some("the page did not answer"));
        assert_eq!(stopped, "No mail was saved.\nIt stopped there: the page did not answer.");
    }

    #[test]
    fn a_script_carries_the_row_as_text_and_closes() {
        let script = of_row("a'\"</script>\\", OPEN);
        assert!(script.starts_with("(()=>{") && script.ends_with("return one(R(id))})()"), "{script}");
        assert!(script.contains(r#"const id="a'\"</script>\\";"#), "{script}");
    }
}
