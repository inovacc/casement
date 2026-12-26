//! A project of ChatGPT, or a chat of it, opened by its name: `/chatgpt open <project> [<chat>]` (asked by Dyam on 2026-12-25; BUGS
//! `B-chatgpt-cannot-open-a-named-chat-of-a-project`).
//!
//! Only the page is read and pressed, and nothing is written in it. Proven in the live page before this was written (2026-12-26):
//!
//! - Each project of the sidebar has a button labelled `New chat in <project>`, folded or not. It opens the project's own page,
//!   `/g/g-p-<id>/project`, titled `ChatGPT - <project>`; no chat is made until something is sent.
//! - That page links every chat of the project in `main`, with its title as the first line. The sidebar shows five at most.
//! - The page before it can stay in `main` for a while, so a link counts only when it is of the project shown.

use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::{AppHandle, Webview};

use crate::chatgpt_save::{ask, chat_id};
use crate::hunter::fold;

pub(crate) const USAGE: &str = "/chatgpt open <project> [<chat>]: opens that project, or its chat with that title.";

const GAP: Duration = Duration::from_millis(700);
/// The longest the page is waited for: to draw its sidebar, a project or a chat.
const OPENS_IN: Duration = Duration::from_secs(40);
/// The longest an empty list of chats is waited on: a project may have none.
const LISTS_IN: Duration = Duration::from_secs(8);
/// Chats named in one answer.
const MOST_NAMED: usize = 30;

const PROJECTS: &str = r"[...document.querySelectorAll('nav button')].map(b=>b.getAttribute('aria-label')||'').filter(x=>x.startsWith('New chat in ')).map(x=>x.slice(12))";
const PRESS_PROJECT: &str = r"(()=>{const a=[...document.querySelectorAll('nav button')].filter(b=>b.getAttribute('aria-label')==='New chat in '+@N@);
if(a.length===1)a[0].click();return{found:a.length}})()";
/// The page shown, and the chats it links of the project it shows.
const SHOWN: &str = r"(()=>{const k=p=>(/^\/g\/(g-p-[0-9a-f]+)/.exec(p)||[])[1];const id=k(location.pathname);
const seen=new Set();const chats=[];if(id)for(const a of document.querySelectorAll('main a[href]')){const h=a.getAttribute('href');
if(k(h)!==id||!h.includes('/c/')||seen.has(h))continue;seen.add(h);chats.push([h,(a.innerText||'').trim().split('\n')[0].trim()])}
return{path:location.pathname,title:document.title,chats}})()";
const PRESS_CHAT: &str = r"(()=>{const a=[...document.querySelectorAll('main a[href]')].filter(a=>a.getAttribute('href')===@N@);
if(a.length)a[0].click();return{found:a.length}})()";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Chat {
    href: String,
    title: String,
}

/// A name as it is compared: no accent, no case, no quote, one space between words.
fn plain(text: &str) -> String {
    fold(&text.replace('"', " ")).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The project a line begins with, the longest of `names` that fits, and the words after it.
fn split<'a>(names: &'a [String], typed: &str) -> Option<(&'a str, String)> {
    let typed = plain(typed);
    names
        .iter()
        .filter_map(|name| {
            let project = plain(name);
            let rest = typed.strip_prefix(&project).filter(|rest| rest.is_empty() || rest.starts_with(' '))?;
            (!project.is_empty()).then(|| (project.len(), name.as_str(), rest.trim().to_owned()))
        })
        .max_by_key(|(length, ..)| *length)
        .map(|(_, name, rest)| (name, rest))
}

/// The chats a title fits: the ones that have it whole, or else the ones that hold it.
fn fitting<'a>(chats: &'a [Chat], title: &str) -> Vec<&'a Chat> {
    let title = plain(title);
    let whole: Vec<&Chat> = chats.iter().filter(|c| plain(&c.title) == title).collect();
    if whole.is_empty() {
        chats.iter().filter(|c| plain(&c.title).contains(&title)).collect()
    } else {
        whole
    }
}

/// `chats` by title, one a line, with the address when `addressed`.
fn named<'a>(chats: impl ExactSizeIterator<Item = &'a Chat>, addressed: bool) -> String {
    let more = chats.len().saturating_sub(MOST_NAMED);
    let mut lines: Vec<String> = chats
        .take(MOST_NAMED)
        .map(|c| if addressed { format!("- {} | https://chatgpt.com{}", c.title, c.href) } else { format!("- {}", c.title) })
        .collect();
    if more > 0 {
        lines.push(format!("and {more} more."));
    }
    lines.join("\n")
}

fn chats_of(shown: &Value) -> Vec<Chat> {
    let pairs = shown["chats"].as_array().map(Vec::as_slice).unwrap_or_default();
    pairs.iter().filter_map(|c| Some(Chat { href: c[0].as_str()?.to_owned(), title: c[1].as_str()?.to_owned() })).collect()
}

/// Asks the page the same until `ready` takes the answer. A page that is loading may not answer: that is waited out.
fn until(page: &Webview, script: &str, most: Duration, ready: impl Fn(&Value) -> bool) -> Option<Value> {
    let began = Instant::now();
    loop {
        if let Some(now) = ask(page, script).ok().filter(|now| ready(now)) {
            return Some(now);
        }
        if began.elapsed() >= most {
            return None;
        }
        std::thread::sleep(GAP);
    }
}

/// `script` with `name` in it as text of the page.
fn with(script: &str, name: &str) -> String {
    script.replace("@N@", &Value::from(name).to_string())
}

fn open(page: &Webview, typed: &str) -> Result<String, String> {
    let drawn = until(page, PROJECTS, OPENS_IN, |now| now.as_array().is_some_and(|a| !a.is_empty()))
        .ok_or("ChatGPT shows no project in its sidebar: it is signed out, the sidebar is closed, or it is not in English")?;
    let names: Vec<String> = drawn.as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)).collect();
    let Some((project, title)) = split(&names, typed) else {
        return Ok(format!(
            "No project of ChatGPT has the name that line begins with. Nothing was opened. They are: {}.",
            names.join(", ")
        ));
    };
    match ask(page, &with(PRESS_PROJECT, project))?["found"].as_u64() {
        Some(1) => {}
        Some(0) | None => return Err(format!("the project \"{project}\" is not in the sidebar any more")),
        Some(n) => return Ok(format!("ChatGPT has {n} projects named \"{project}\"; none was opened.")),
    }
    let there = |now: &Value| {
        now["path"].as_str().is_some_and(|p| p.starts_with("/g/g-p-") && p.ends_with("/project"))
            && now["title"].as_str().is_some_and(|t| t.ends_with(project))
    };
    until(page, SHOWN, OPENS_IN, there).ok_or_else(|| format!("the project \"{project}\" did not open in {} s", OPENS_IN.as_secs()))?;
    if title.is_empty() {
        return Ok(format!("Opened the project \"{project}\" of ChatGPT."));
    }
    let listed = until(page, SHOWN, LISTS_IN, |now| there(now) && !fitting(&chats_of(now), &title).is_empty());
    let chats = chats_of(&match listed {
        Some(listed) => listed,
        None => ask(page, SHOWN)?,
    });
    let fits = fitting(&chats, &title);
    let one = match fits.as_slice() {
        [] if chats.is_empty() => return Ok(format!("Opened the project \"{project}\", which shows no chat.")),
        [] => {
            let all = named(chats.iter(), false);
            return Ok(format!("The project \"{project}\" is open and shows no chat with that title. It shows:\n{all}"));
        }
        [one] => *one,
        several => {
            let all = named(several.iter().copied(), true);
            return Ok(format!("{} chats of \"{project}\" have that title; none was opened:\n{all}", several.len()));
        }
    };
    let id = chat_id(&one.href).ok_or("the link of that chat has no chat in it")?;
    if ask(page, &with(PRESS_CHAT, &one.href))?["found"] == 0 {
        return Err(format!("the chat \"{}\" is not in the page any more", one.title));
    }
    until(page, SHOWN, OPENS_IN, |now| now["path"].as_str().and_then(chat_id) == Some(id))
        .ok_or_else(|| format!("the chat \"{}\" did not open in {} s", one.title, OPENS_IN.as_secs()))?;
    Ok(format!("Opened the chat \"{}\" of the project \"{project}\" in ChatGPT.", one.title))
}

/// `/chatgpt open <project> [<chat>]`: brings the ChatGPT tab to the front, opening it when there is none, and answers what it shows.
pub(crate) async fn run(app: &AppHandle, typed: &str) -> String {
    if plain(typed).is_empty() {
        return format!("Use {USAGE}");
    }
    if !crate::chatgpt_export::can_read(app) {
        return "Turn on `/preference chatgpt.page-read on` first: the projects are read through the ChatGPT tab.".into();
    }
    let Some(turn) = crate::chatgpt_export::TabTurn::take() else {
        return "An export or a save is reading the ChatGPT tab; ask again when it ends.".into();
    };
    if let Err(why) = crate::tabs::app_open("chatgpt".into(), None, None, app.clone()).await {
        return why;
    }
    let Some(page) = crate::tabs::page_of(app, &["chatgpt"]) else {
        return "The ChatGPT tab did not open.".into();
    };
    let typed = typed.to_owned();
    let work = tauri::async_runtime::spawn_blocking(move || {
        let _turn = turn;
        open(&page, &typed)
    });
    match work.await {
        Ok(Ok(answer)) => answer,
        Ok(Err(why)) => format!("Not opened: {why}."),
        Err(why) => format!("Not opened: {why}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chats(titles: &[&str]) -> Vec<Chat> {
        titles.iter().enumerate().map(|(i, t)| Chat { href: format!("/g/g-p-6b/c/{i}"), title: (*t).to_owned() }).collect()
    }

    #[test]
    fn a_line_begins_with_the_longest_project_that_fits_and_ends_with_the_chat() {
        let names = ["Lumi", "Lumi Extra", "Estúdios", "Yo Carrera"].map(str::to_owned);
        assert_eq!(split(&names, "Lumi Sin título"), Some(("Lumi", "sin titulo".to_owned())));
        assert_eq!(split(&names, "lumi extra plan"), Some(("Lumi Extra", "plan".to_owned())));
        assert_eq!(split(&names, r#""yo carrera" "Mi chat""#), Some(("Yo Carrera", "mi chat".to_owned())));
        assert_eq!(split(&names, "estudios"), Some(("Estúdios", String::new())));
        assert_eq!(split(&names, "Lumière"), None, "a word is not cut");
        assert_eq!(split(&names, "Otro"), None);
        assert_eq!(split(&[], "Lumi"), None);
    }

    #[test]
    fn a_whole_title_wins_over_one_that_holds_it() {
        let all = chats(&["Refinar Lumi", "Refinar Lumi y Motus", "Sin título", "Sin título"]);
        let titles = |t: &str| fitting(&all, t).iter().map(|c| c.href.as_str()).collect::<Vec<_>>();
        assert_eq!(titles("refinar lumi"), ["/g/g-p-6b/c/0"]);
        assert_eq!(titles("motus"), ["/g/g-p-6b/c/1"]);
        assert_eq!(titles("sin titulo").len(), 2);
        assert!(titles("no existe").is_empty());
    }

    #[test]
    fn a_long_list_is_cut_and_says_how_many_are_left() {
        let many = chats(&vec!["x"; MOST_NAMED + 1]);
        assert!(named(many.iter(), false).ends_with("\n- x\nand 1 more."));
        assert_eq!(named(many[..1].iter(), true), "- x | https://chatgpt.com/g/g-p-6b/c/0");
    }

    #[test]
    fn a_name_goes_into_the_page_as_text() {
        assert!(with(PRESS_PROJECT, "a'\"b").contains(r#"'New chat in '+"a'\"b")"#));
    }
}
