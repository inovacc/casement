//! One ChatGPT chat kept as a markdown file, read from the page as it is drawn (`/chatgpt save [address]`): every turn in
//! order with who speaks, in `chatgpt\saved\<chat id>.md` under the data root. Only the rendered page is read, never
//! ChatGPT's own interfaces (operator, 2026-12-08, `docs/BUGS.md` B-99), and nothing is sent or changed in the chat.
//!
//! Proven in the ChatGPT tab's page before this was written (2026-12-22, through `/tab run @chatgpt`, lengths and keys
//! only; `docs/BUGS.md` B-chatgpt-chat-cannot-be-saved-by-address):
//!
//! - The chat is a virtualized list: `[data-virtualized-turn]` holds one question with its answer, and only the turns near
//!   the view are in the page (1 of 2 at the top of a chat whose first turn is 74498 px tall).
//! - Inside a turn, `[data-turn-transcript]` has one child per part; a part's `[data-conversation-role]` heading says
//!   `user` or `assistant`, and a child with `[data-turn-recap]` and no heading is the "thought for" line, not a message.
//! - The scrolling element is the first ancestor of a turn taller than its view whose vertical overflow is `auto` or `scroll`. Each
//!   turn has a height of its own and `overflow-y: clip`, which hides and does not scroll: taken for the scrolling element, it
//!   never moves (2026-12-23, a chat of four turns: 40 steps at 0; with this rule its end in two).
//! - `scrollTop = 0` holds. A jump past the end of the last drawn turn leaves nothing drawn and the page goes back to
//!   near the top (to 1814 from 85414, three times); a jump to the end of the last drawn turn draws the next one
//!   (18614 to 73615, then 104534, then the end at 104668, both turns in the page).
//! - A turn that comes into view is drawn with its question alone, and its answer about a second later or more (after a
//!   jump: 32 letters of question, then 7313 of answer 1.1 s later, the scroll height from 21038 to 27382). The first
//!   save of a chat of four turns ended in that gap and lost the last answer.
//! - Its last blocks come later still (46 letters at 0.2 s, 7252 at 0.5 s, 7346 at 1.3 s), so the reading moves on only after
//!   a read that found nothing new.
//! - The page shows no time for a turn, so the file has none.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Url, Webview};

/// How long the page is given to draw after a scroll before it is read.
const SETTLE: Duration = Duration::from_millis(1500);
/// How long a chat opened by its address is given to show its first turn.
const OPENS_IN: Duration = Duration::from_secs(40);
/// The most scroll steps of one save: past it the file is written with what was read and the answer says so.
const MOST_STEPS: usize = 3000;

/// How many times a busy page is asked the same.
const ASKED: u8 = 4;
/// Steps in a row that draw no new turn before the reading ends as incomplete: each step reaches at least the end of the
/// last drawn turn, so a page that keeps going back is the only way to get there.
const MOST_IDLE: u8 = 40;

/// Reads in a row, one [`SETTLE`] apart, that find the page at its end and nothing changed before the chat is taken as read.
const QUIET: u8 = 2;
/// The same when the last question has no answer drawn: about 20 s, then it is kept and named as one without an answer.
const QUIET_UNANSWERED: u8 = 14;
/// Reads given to a turn of which the page shows nothing yet, or its question alone, before the reading moves on.
const UNDRAWN: u8 = 3;

/// The turns in the page and the element that scrolls them, for the three scripts below.
macro_rules! page_head {
    () => {
        "(()=>{const t=[...document.querySelectorAll('[data-virtualized-turn]')];let s=t[0];\
         while(s&&!(s.scrollHeight>s.clientHeight+50&&/^(auto|scroll)$/.test(getComputedStyle(s).overflowY)))s=s.parentElement;"
    };
}

/// The turns drawn now (key, and each part's role and text), whether the chat ends in view, and the page's address and
/// title. `ends` is the scroll at its end, or, with nothing that scrolls, every drawn turn inside the window: a page whose
/// scrolling element is not recognised is never taken for a whole chat.
const READ: &str = concat!(
    page_head!(),
    "const turns=t.map(x=>{const k=x.querySelector('[data-turn-key]');const tr=x.querySelector('[data-turn-transcript]');\
     const parts=[];let role='';if(tr)for(const c of tr.children){const h=c.querySelector('[data-conversation-role]');\
     if(h)role=h.getAttribute('data-conversation-role');else if(c.querySelector('[data-turn-recap]'))continue;\
     let text=c.innerText||'';if(h){const ht=h.innerText||'';if(text.startsWith(ht))text=text.slice(ht.length)}\
     text=text.trim();if(text)parts.push([role,text])}return{key:k?k.getAttribute('data-turn-key'):'',parts}});\
     return{turns,\
     ends:t.length>0&&(s?s.scrollTop>=s.scrollHeight-s.clientHeight-2:t[0].getBoundingClientRect().top>=0&&t[t.length-1].getBoundingClientRect().bottom<=innerHeight),path:location.pathname,title:document.title}})()"
);
/// To the first turn.
const TOP: &str = concat!(page_head!(), "if(s)s.scrollTop=0;return{ok:true}})()");
/// One step down: four fifths of a view, or to the end of the last drawn turn when that is further, never past it.
const NEXT: &str = concat!(
    page_head!(),
    "if(s&&t.length){const v=s.clientHeight;const end=s.scrollTop+(t[t.length-1].getBoundingClientRect().bottom-s.getBoundingClientRect().top)-v;\
     s.scrollTop=Math.max(s.scrollTop+Math.round(v*0.8),end)}return{ok:true}})()"
);

/// One question with its answer: the page's key for it and its parts, each a role and its text.
#[derive(Debug, Clone, PartialEq)]
struct Turn {
    key: String,
    parts: Vec<(String, String)>,
}

/// Whether the turn holds an answer.
fn answered(turn: &Turn) -> bool {
    turn.parts.iter().any(|(role, _)| role == "assistant")
}

/// Whether the page holds a turn it has not drawn anything of yet.
fn blank(read: &Value) -> bool {
    read["turns"].as_array().is_some_and(|t| t.iter().any(|turn| turn["parts"].as_array().is_none_or(Vec::is_empty)))
}

/// Whether the chat was read to its end:`quiet` reads in a row found the page at its end with nothing changed. A last
/// turn with only its question is given longer, since the page draws the answer after it.
fn at_the_end(quiet: u8, last: Option<&Turn>) -> bool {
    quiet >= if last.is_some_and(answered) { QUIET } else { QUIET_UNANSWERED }
}

/// What follows a read of the page.
#[derive(Debug, PartialEq)]
enum Next {
    /// Read again without moving: what is in view is still being drawn.
    Read,
    /// One step down.
    Step,
    /// The chat was read to its end.
    Whole,
    /// The page keeps going back: the reading ends and the file says so.
    GiveUp,
}

/// The reads in a row that found nothing new: `idle` anywhere in the chat, `quiet` at its end.
#[derive(Default)]
struct Walk {
    idle: u8,
    quiet: u8,
}

impl Walk {
    /// What follows `read`, which brought `changed` turns that are new or longer than before. The page moves only after a read
    /// with nothing new: a turn is drawn in parts, its blocks last, and one left after its first read lost a block of three lines
    /// (2026-12-23: 46 letters at 0.2 s, 7252 at 0.5 s, 7346 at 1.3 s).
    fn after(&mut self, read: &Value, changed: usize, last: Option<&Turn>) -> Next {
        if changed > 0 {
            *self = Self::default();
            return Next::Read;
        }
        self.quiet = if read["ends"] == true && !blank(read) { self.quiet + 1 } else { 0 };
        if at_the_end(self.quiet, last) {
            return Next::Whole;
        }
        self.idle += 1;
        let undrawn = blank(read) || last.is_some_and(|t| !answered(t));
        if self.idle >= MOST_IDLE {
            Next::GiveUp
        } else if undrawn && self.idle < UNDRAWN {
            Next::Read
        } else {
            Next::Step
        }
    }
}

fn letters(turn: &Turn) -> usize {
    turn.parts.iter().map(|(_, text)| text.len()).sum()
}

/// The chat id in an address or a path: what follows `/c/`, when it is letters, digits and `-` only.
pub(crate) fn chat_id(address: &str) -> Option<&str> {
    let after = address.split("/c/").nth(1)?;
    let id = after.split(['/', '?', '#']).next()?;
    (!id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then_some(id)
}

/// The address of a chat as typed, or why it is not one: `https://chatgpt.com/…/c/<id>`.
fn chat_address(typed: &str) -> Result<Url, String> {
    let not_one = || format!("\"{typed}\" is not the address of a ChatGPT chat (https://chatgpt.com/c/<id>).");
    let url = Url::parse(typed).map_err(|_| not_one())?;
    let ours = url.scheme() == "https" && url.host_str() == Some("chatgpt.com") && chat_id(url.path()).is_some();
    if ours {
        Ok(url)
    } else {
        Err(not_one())
    }
}

/// Adds what one read of the page drew to the turns kept, in the order met; returns how many were new or grew. A turn met
/// again keeps the longer of its two readings, since the page draws a turn in parts.
fn take(kept: &mut Vec<Turn>, read: &Value) -> usize {
    let mut changed = 0;
    for turn in read["turns"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let parts: Vec<(String, String)> = turn["parts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned())))
            .collect();
        if parts.is_empty() {
            continue;
        }
        let turn = Turn { key: turn["key"].as_str().unwrap_or_default().to_owned(), parts };
        let same = |k: &Turn| if turn.key.is_empty() { k.parts == turn.parts } else { k.key == turn.key };
        match kept.iter_mut().find(|k| same(k)) {
            Some(known) => {
                if letters(&turn) > letters(known) {
                    *known = turn;
                    changed += 1;
                }
            }
            None => {
                kept.push(turn);
                changed += 1;
            }
        }
    }
    changed
}

/// The chat as a markdown file: its title, where it was read and when, then each part under who spoke.
fn markdown(title: &str, address: &str, saved_at: &str, turns: &[Turn], whole: bool) -> String {
    let mut s = format!(
        "# {}\n\n- Address: {address}\n- Saved: {saved_at}\n- Turns: {}\n",
        if title.trim().is_empty() { "(untitled)" } else { title.trim() },
        turns.len()
    );
    if !whole {
        s.push_str("- Incomplete: the reading stopped before the end of the chat\n");
    }
    let unanswered = turns.iter().filter(|t| !answered(t)).count();
    if unanswered > 0 {
        s.push_str(&format!("- Turns with no answer in the page: {unanswered}\n"));
    }
    s.push('\n');
    for (role, text) in turns.iter().flat_map(|t| &t.parts) {
        s.push_str(&format!("## {}\n\n{}\n\n", if role.is_empty() { "unknown" } else { role }, text.trim()));
    }
    s
}

/// Runs a script in the page, again when the page is busy: one read of a chat of 100000 letters went past the 5 s the
/// page is given (2026-12-22) and the same page answered the next. All three scripts can run twice without harm.
pub(crate) fn ask(page: &Webview, script: &str) -> Result<Value, String> {
    let mut answer = crate::site_map::run::eval(page, script);
    for _ in 1..ASKED {
        if !matches!(&answer, Err(why) if why == crate::site_map::run::NO_ANSWER) {
            break;
        }
        std::thread::sleep(SETTLE);
        answer = crate::site_map::run::eval(page, script);
    }
    answer
}

fn read(page: &Webview) -> Result<Value, String> {
    ask(page, READ)
}

/// Opens the chat at `address` in the tab and waits for its first turn.
fn open(page: &Webview, address: &Url) -> Result<(), String> {
    let id = chat_id(address.path()).unwrap_or_default().to_owned();
    page.navigate(address.clone()).map_err(|e| e.to_string())?;
    let mut waited = Duration::ZERO;
    while waited < OPENS_IN {
        std::thread::sleep(Duration::from_secs(1));
        waited += Duration::from_secs(1);
        // While the page loads it may not answer: that is waited out, not an error.
        if let Ok(now) = read(page) {
            let there = chat_id(now["path"].as_str().unwrap_or_default()) == Some(id.as_str());
            if there && now["turns"].as_array().is_some_and(|t| !t.is_empty()) {
                return Ok(());
            }
        }
    }
    Err(format!("the chat did not open in {} s (signed out, or not a chat of this account)", OPENS_IN.as_secs()))
}

/// Walks the chat shown in `page` from its first turn to its last and writes it under `root`; the answer for the panel.
fn save(page: &Webview, root: &std::path::Path, address: Option<&Url>, note: &dyn Fn(String)) -> Result<String, String> {
    if let Some(address) = address {
        note("Opening the chat in the ChatGPT tab.".into());
        open(page, address)?;
    }
    let first = read(page)?;
    let path = first["path"].as_str().unwrap_or_default().to_owned();
    let Some(id) = chat_id(&path).map(str::to_owned) else {
        return Err("the ChatGPT tab shows no chat: open one there, or give its address (/chatgpt save <address>)".into());
    };
    ask(page, TOP)?;
    std::thread::sleep(SETTLE);

    let mut kept: Vec<Turn> = Vec::new();
    let (mut title, mut whole, mut walk) = (String::new(), false, Walk::default());
    for step in 0..MOST_STEPS {
        let now = read(page)?;
        if chat_id(now["path"].as_str().unwrap_or_default()) != Some(id.as_str()) {
            return Err("the ChatGPT tab went to another page while the chat was being read".into());
        }
        if let Some(t) = now["title"].as_str() {
            title = t.to_owned();
        }
        let changed = take(&mut kept, &now);
        match walk.after(&now, changed, kept.last()) {
            Next::Read => {}
            Next::Step => {
                ask(page, NEXT)?;
            }
            Next::Whole => {
                whole = true;
                break;
            }
            Next::GiveUp => break,
        }
        if step % 10 == 9 {
            note(format!("Reading the chat: {} turns so far.", kept.len()));
        }
        std::thread::sleep(SETTLE);
    }
    if kept.is_empty() {
        return Err("the chat has no turn the page shows".into());
    }

    let folder = root.join("saved");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let file = folder.join(format!("{id}.md"));
    let shown = format!("https://chatgpt.com{path}");
    let text = markdown(&title, &shown, &crate::history::stamp(chrono::Utc::now()), &kept, whole);
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;

    let count = |role: &str| kept.iter().flat_map(|t| &t.parts).filter(|(r, _)| r == role).count();
    let unanswered = kept.iter().filter(|t| !answered(t)).count();
    Ok(format!(
        "Kept {} turns of this chat ({} parts of yours, {} of ChatGPT's) in {}.{}{}",
        kept.len(),
        count("user"),
        count("assistant"),
        file.display(),
        if unanswered == 0 { String::new() } else { format!(" Turns with no answer in the page: {unanswered}.") },
        if whole { "" } else { " The reading stopped before the end of the chat: the file is incomplete." }
    ))
}

/// Where a saved chat's file goes, for the usage text.
fn folder() -> PathBuf {
    crate::chatgpt_export::root().join("saved")
}

/// `/chatgpt save [address]`: starts the reading in the background and answers at once; the result arrives as a note.
pub(crate) fn start(app: &AppHandle, typed: &str) -> String {
    let address = match typed.trim() {
        "" => None,
        typed => match chat_address(typed) {
            Ok(url) => Some(url),
            Err(why) => return why,
        },
    };
    if !crate::chatgpt_export::can_read(app) {
        return "Turn on `/preference chatgpt.page-read on` first: the chat is read through the ChatGPT tab.".into();
    }
    let Some(page) = crate::tabs::page_of(app, &["chatgpt"]) else {
        return "Open ChatGPT first (/app open chatgpt), signed in; then /chatgpt save.".into();
    };
    let Some(turn) = crate::chatgpt_export::TabTurn::take() else {
        return "An export or a save is already reading the ChatGPT tab; its note shows how far it is.".into();
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let _turn = turn;
        let started = crate::history::stamp(chrono::Utc::now());
        let note = |text: String| {
            crate::progress::step(&app, "chatgpt", text.clone());
            let _ = app.emit_to("lumi", "chatgpt-export", json!({ "text": text }));
        };
        let result = save(&page, &crate::chatgpt_export::root(), address.as_ref(), &note)
            .unwrap_or_else(|why| format!("The chat was not saved: {why}."));
        crate::app_state::note_ran(&app, "chatgpt", "save", &started, &result);
        note(result);
    });
    format!(
        "Saving the chat to {} through the ChatGPT tab, which scrolls from its first turn to its last; the result arrives here as a note. Leave that tab on the chat.",
        folder().display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(key: &str, parts: &[(&str, &str)]) -> Value {
        json!({ "key": key, "parts": parts.iter().map(|(r, t)| json!([r, t])).collect::<Vec<_>>() })
    }

    #[test]
    fn a_chat_id_is_what_follows_c_and_nothing_else() {
        assert_eq!(chat_id("/c/6b29e0ed-56ec-83ad"), Some("6b29e0ed-56ec-83ad"));
        assert_eq!(chat_id("/g/g-p-6b09-casement/c/6b29e0ed?model=x"), Some("6b29e0ed"));
        assert_eq!(chat_id("https://chatgpt.com/c/abc#frag"), Some("abc"));
        assert_eq!(chat_id("/c/"), None);
        assert_eq!(chat_id("/c/..%2Fx"), None);
        assert_eq!(chat_id("/g/g-p-6b09-casement/project"), None);
        assert_eq!(chat_id(""), None);
        assert_eq!(chat_id(&format!("/c/{}", "a".repeat(80))).map(str::len), Some(80));
        assert_eq!(chat_id(&format!("/c/{}", "a".repeat(81))), None);
    }

    #[test]
    fn only_an_https_chatgpt_chat_address_is_opened() {
        assert!(chat_address("https://chatgpt.com/c/6b29e0ed").is_ok());
        assert!(chat_address("https://chatgpt.com/g/g-p-6b09-casement/c/6b29e0ed").is_ok());
        for refused in [
            "http://chatgpt.com/c/6b29e0ed",
            "https://chatgpt.com.evil.example/c/6b29e0ed",
            "https://example.com/c/6b29e0ed",
            "https://chatgpt.com/",
            "6b29e0ed",
            "javascript:alert(1)",
        ] {
            assert!(chat_address(refused).unwrap_err().contains("is not the address of a ChatGPT chat"), "{refused}");
        }
    }

    #[test]
    fn turns_are_kept_once_in_the_order_met_and_a_longer_reading_replaces_a_shorter_one() {
        let mut kept = Vec::new();
        let first = json!({ "turns": [turn("a", &[("user", "Hola"), ("assistant", "Buenas")])] });
        assert_eq!(take(&mut kept, &first), 1);
        // The same turn again, and the next one drawn in part.
        let second = json!({ "turns": [turn("a", &[("user", "Hola"), ("assistant", "Buenas")]), turn("b", &[("user", "Otra")])] });
        assert_eq!(take(&mut kept, &second), 1);
        let third = json!({ "turns": [turn("b", &[("user", "Otra"), ("assistant", "Respuesta larga")]), turn("c", &[])] });
        assert_eq!(take(&mut kept, &third), 1, "an answer drawn after its question is a change");
        assert_eq!(take(&mut kept, &third), 0);
        // A shorter reading of a known turn changes nothing.
        assert_eq!(take(&mut kept, &json!({ "turns": [turn("b", &[("user", "Otra")])] })), 0);
        assert_eq!(kept.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(kept[1].parts.len(), 2);
        // No turns, or a page that answered something else: nothing new, nothing lost.
        assert_eq!(take(&mut kept, &json!({})), 0);
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn the_end_waits_for_the_last_answer_and_then_says_there_is_none() {
        let part = |role: &str| (role.to_owned(), "texto".to_owned());
        let asked = Turn { key: "a".into(), parts: vec![part("user")] };
        let whole = Turn { key: "a".into(), parts: vec![part("user"), part("assistant")] };
        assert!(!at_the_end(QUIET - 1, Some(&whole)));
        assert!(at_the_end(QUIET, Some(&whole)));
        assert!(!at_the_end(QUIET, Some(&asked)), "the answer may still be drawn");
        assert!(!at_the_end(QUIET_UNANSWERED - 1, Some(&asked)));
        assert!(at_the_end(QUIET_UNANSWERED, Some(&asked)));
        assert!(!at_the_end(QUIET, None));
        assert!(blank(&json!({ "turns": [turn("a", &[("user", "Hola")]), turn("b", &[])] })));
        assert!(!blank(&json!({ "turns": [turn("a", &[("user", "Hola")])] })));
        // The longer wait ends before a page that keeps going back does.
        const { assert!(QUIET_UNANSWERED < MOST_IDLE) };

        let named = markdown("x", "https://chatgpt.com/c/abc", "t", &[whole.clone(), asked], true);
        assert!(named.contains("- Turns with no answer in the page: 1\n"), "{named}");
        assert!(!markdown("x", "https://chatgpt.com/c/abc", "t", &[whole], true).contains("no answer"));
    }

    /// The reads of a real turn (2026-12-23), whose last block arrives after most of its text.
    #[test]
    fn the_page_moves_only_when_a_read_brings_nothing_new() {
        let (mut kept, mut walk) = (Vec::new(), Walk::default());
        let mut after = |parts: &[(&str, &str)], ends: bool| {
            let read = json!({ "turns": [turn("a", parts)], "ends": ends });
            let changed = take(&mut kept, &read);
            (walk.after(&read, changed, kept.last()), kept.last().map_or(0, letters))
        };
        assert_eq!(after(&[("user", "que huecos ves")], false), (Next::Read, 14));
        assert_eq!(after(&[("user", "que huecos ves"), ("assistant", "Falta un mapa.")], false), (Next::Read, 28));
        assert_eq!(after(&[("user", "que huecos ves"), ("assistant", "Falta un mapa. Tarjetas")], false), (Next::Read, 37));
        assert_eq!(after(&[("user", "que huecos ves"), ("assistant", "Falta un mapa. Tarjetas")], false), (Next::Step, 37));
        // At the end of the chat, the quiet reads that make it whole.
        for _ in 1..QUIET {
            assert_eq!(after(&[("user", "que huecos ves"), ("assistant", "Falta un mapa. Tarjetas")], true).0, Next::Step);
        }
        assert_eq!(after(&[("user", "que huecos ves"), ("assistant", "Falta un mapa. Tarjetas")], true).0, Next::Whole);
    }

    #[test]
    fn a_question_drawn_alone_is_waited_for_and_then_left() {
        let asked = Turn { key: "a".into(), parts: vec![("user".into(), "Hola".into())] };
        let read = json!({ "turns": [turn("a", &[("user", "Hola")])], "ends": false });
        let mut walk = Walk::default();
        for _ in 1..UNDRAWN {
            assert_eq!(walk.after(&read, 0, Some(&asked)), Next::Read);
        }
        assert_eq!(walk.after(&read, 0, Some(&asked)), Next::Step);
        // A turn with nothing drawn at all is waited for the same way.
        let empty = json!({ "turns": [turn("b", &[])], "ends": false });
        assert_eq!(Walk::default().after(&empty, 0, None), Next::Read);
    }

    #[test]
    fn a_page_that_brings_nothing_new_and_no_end_is_given_up() {
        let read = json!({ "turns": [turn("a", &[("user", "Hola")])], "ends": false });
        let mut walk = Walk::default();
        for _ in 1..MOST_IDLE {
            assert_eq!(walk.after(&read, 0, None), Next::Step);
        }
        assert_eq!(walk.after(&read, 0, None), Next::GiveUp);
    }

    #[test]
    fn turns_without_a_key_are_told_apart_by_their_text() {
        let mut kept = Vec::new();
        let read = json!({ "turns": [turn("", &[("user", "uno")]), turn("", &[("user", "dos")]), turn("", &[("user", "uno")])] });
        assert_eq!(take(&mut kept, &read), 2);
    }

    #[test]
    fn the_file_names_the_chat_and_each_speaker_in_order_and_says_when_it_is_incomplete() {
        let turns = [
            Turn { key: "a".into(), parts: vec![("user".into(), " Hola ".into()), ("assistant".into(), "Buenas".into())] },
            Turn { key: "b".into(), parts: vec![(String::new(), "sin papel".into())] },
        ];
        let md = markdown(" Crónica ", "https://chatgpt.com/c/abc", "2026-12-22T21:00:00Z", &turns, true);
        assert!(md.starts_with("# Crónica\n\n- Address: https://chatgpt.com/c/abc\n- Saved: 2026-12-22T21:00:00Z\n- Turns: 2\n- Turns with no answer in the page: 1\n\n## user\n\nHola\n\n## assistant\n\nBuenas\n\n## unknown\n\nsin papel\n\n"), "{md}");
        assert!(!md.contains("Incomplete"));
        let cut = markdown("", "https://chatgpt.com/c/abc", "t", &turns[..1], false);
        assert!(cut.starts_with("# (untitled)") && cut.contains("- Incomplete: the reading stopped before the end of the chat\n"));
    }
}
