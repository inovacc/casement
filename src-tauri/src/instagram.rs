//! `/instagram saved`: the posts the person saved on Instagram, kept in [`folder`] (operator, 2026-11-25: "entres en
//! Instagram y hagas lo mismo que LinkedIn … save post, save o collect").
//!
//! the earlier application's way (`src-tauri/src/feed_commands.rs` of that application, e4bf1ec): one read-only same-origin
//! `GET /api/v1/feed/saved/posts/[?max_id=<cursor>]` per page, made by a script in Casement's signed-in Instagram tab (the
//! page's own session; the only header is `X-IG-App-ID`, which instagram.com's pages send on every API call), pages at
//! least [`PAGE_PACE`] apart. Nothing else is asked of Instagram: no like, save, unsave or follow.
//!
//! One store of posts, the earlier application's (operator, 2026-11-25: "ya tenemos muchas informaciones … no vamos a descargar
//! nuevamente esa información"): the earlier application's 3351 posts with their media were moved from `B:\the earlier application\media\posts` to
//! [`posts_folder`] (the old path is a junction to it), and a post's folder is named as the earlier application names it, the SHA-256 of
//! `https://www.instagram.com/p/<code>/` ([`folder_of`]). A post whose folder exists is never written again, so nothing
//! the earlier application kept is read or downloaded twice. A new post gets `raw.json` (Instagram's item as the API gave it) and
//! `post.json` (the earlier application's fields, the media's addresses instead of its files, `media_files: false`). The media files of
//! the new ones are not downloaded yet (BACKLOG B-70). The cursor is kept in [`folder`]`\saved.json`, so a run that stops
//! continues where it was. Large files live in the media root, the small records in the data root (`paths.rs`; on the operator's
//! machine B: and D:).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Webview};

/// The small records: the feed's cursor. `instagram` under the data root (`paths.rs`; `B:\casement\instagram` on the operator's
/// machine). [`saved_run`] creates it.
pub(crate) fn folder() -> PathBuf {
    crate::paths::data(&["instagram"])
}
const START_URL: &str = "https://www.instagram.com/";
/// The pause between two pages of the feed (the earlier application's).
const PAGE_PACE: Duration = Duration::from_millis(1600);
/// Pages one run reads at most (the earlier application's history had about 150).
const MAX_PAGES: usize = 600;
/// How the reading of the saved feed ends when it reached its end, how it begins to say that it met [`MAX_PAGES`], and how the unsave
/// step ends when it left no post untried.
const WHOLE_FEED: &str = "the whole saved feed was read";
const PAGE_LIMIT: &str = "stopped at ";
const EVERY_POST: &str = "every post asked for was tried";
const SLOT: &str = "__casementSaved";

/// The posts, one folder each, with their media: the earlier application's store, now Casement's. `instagram\posts` under the media root
/// (`paths::media_root`): `B:\casement` on the operator's machine, where they are, else the data root. [`saved_run`] creates it.
pub(crate) fn posts_folder() -> PathBuf {
    crate::paths::under(&crate::paths::media_root(), &["instagram", "posts"])
}

/// A post's folder name, the earlier application's: the SHA-256 (hex) of the post's address.
pub(crate) fn folder_of(code: &str) -> String {
    Sha256::digest(format!("https://www.instagram.com/p/{code}/").as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The script that reads one page of the saved feed, asynchronous (`adjust::pending`). The cursor is a JSON string: data
/// in the script, never code.
pub(crate) fn page_script(cursor: Option<&str>) -> String {
    let max_id = serde_json::to_string(&cursor).unwrap_or_else(|_| "null".to_owned());
    crate::adjust::pending(
        SLOT,
        &format!(
            r#"var m = {max_id};
var u = "/api/v1/feed/saved/posts/" + (m ? "?max_id=" + encodeURIComponent(m) : "");
return fetch(u, {{ method: "GET", credentials: "include", headers: {{ "X-IG-App-ID": "936619743392459" }} }}).then(function (r) {{
  return r.text().then(function (t) {{
    var o = {{ status: r.status }};
    try {{ var j = JSON.parse(t); o.items = (j.items || []).map(function (i) {{ return i.media || i; }}); o.next_max_id = j.next_max_id || null; o.more_available = !!j.more_available; }}
    catch (e) {{ o.parse = "not json"; }}
    return o;
  }});
}});"#
        ),
    )
}

/// A finished read, or the refusal its status or body names.
pub(crate) fn page_or_refusal(answer: &Value) -> Result<&Value, String> {
    if let Some(e) = answer["error"].as_str() {
        return Err(format!("the page's reading failed ({e})"));
    }
    match answer["status"].as_u64() {
        Some(200) if answer["parse"].is_null() => Ok(answer),
        Some(200) => Err("Instagram did not answer with data: sign in to Instagram in its tab and run it again".to_owned()),
        Some(401 | 403) => Err("Instagram refused the reading: sign in to Instagram in its tab and run it again".to_owned()),
        Some(429) => Err("Instagram asked to wait; /instagram saved continues later where it stopped".to_owned()),
        Some(n) => Err(format!("Instagram answered HTTP {n}")),
        None => Err("the page gave no answer".to_owned()),
    }
}

fn url_of(v: &Value) -> Value {
    v.as_array().and_then(|a| a.first()).map(|c| c["url"].clone()).unwrap_or(Value::Null)
}

/// One media of a post: kind, size, and the addresses of its image and video (Instagram's CDN; they expire).
fn media_of(m: &Value) -> Value {
    let video = url_of(&m["video_versions"]);
    json!({
        "kind": if video.is_null() { "image" } else { "video" },
        "width": m["original_width"], "height": m["original_height"],
        "image_url": url_of(&m["image_versions2"]["candidates"]),
        "video_url": video,
        "duration": m["video_duration"],
    })
}

/// What `post.json` keeps of an item of the saved feed: the earlier application's fields, the media's addresses instead of its files.
pub(crate) fn post_of(item: &Value) -> Value {
    let media: Vec<Value> = match item["carousel_media"].as_array() {
        Some(list) => list.iter().map(media_of).collect(),
        None => vec![media_of(item)],
    };
    json!({
        "code": item["code"], "pk": item["pk"].as_str().map(str::to_owned).or_else(|| item["pk"].as_u64().map(|n| n.to_string())),
        "url": item["code"].as_str().map(|c| format!("https://www.instagram.com/p/{c}/")),
        "media_type": item["media_type"], "product_type": item["product_type"], "taken_at": item["taken_at"],
        "caption": item["caption"]["text"], "accessibility_caption": item["accessibility_caption"],
        "like_count": item["like_count"], "comment_count": item["comment_count"], "play_count": item["play_count"],
        "location": item["location"]["name"],
        "music": item["clips_metadata"]["music_info"]["music_asset_info"]["title"],
        "user": { "username": item["user"]["username"], "full_name": item["user"]["full_name"], "pk": item["user"]["pk"], "is_verified": item["user"]["is_verified"], "is_private": item["user"]["is_private"] },
        "usertags": item["usertags"]["in"].as_array().map(|a| a.iter().map(|t| t["user"]["username"].clone()).collect::<Vec<_>>()).unwrap_or_default(),
        "media": media,
    })
}

/// The `post.json` of every post kept in `posts`.
pub(crate) fn kept_posts(posts: &Path) -> Vec<Value> {
    std::fs::read_dir(posts)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| std::fs::read(e.path().join("post.json")).ok())
        .filter_map(|b| serde_json::from_slice::<Value>(&b).ok())
        .collect()
}

/// A kept post holds its media files: the earlier application's name each file (`media[].file`); a post read here and not downloaded
/// says `media_files: false`.
pub(crate) fn has_media(p: &Value) -> bool {
    p["media_files"] != false && p["media"].as_array().is_some_and(|m| !m.is_empty() && m.iter().all(|x| x["file"].is_string()))
}

/// A code as a folder name: Instagram's codes are letters, digits, `_` and `-`; anything else is refused.
fn safe_code(code: &str) -> Option<&str> {
    (!code.is_empty() && code.len() <= 64 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(code)
}

/// Writes one item of the feed; `false` when it was kept already (or has no usable code).
fn keep(posts: &Path, item: &Value, read_at: &str) -> std::io::Result<bool> {
    let Some(code) = item["code"].as_str().and_then(safe_code) else { return Ok(false) };
    let dir = posts.join(folder_of(code));
    if dir.join("post.json").is_file() {
        // On the saved list again (saved anew, or a release recorded it off and the page kept it): it is not taken off.
        if let Ok(Ok(mut p)) = std::fs::read(dir.join("post.json")).map(|b| serde_json::from_slice::<Value>(&b)) {
            if p.get("unsaved_at").is_some_and(|v| !v.is_null()) {
                if let Some(o) = p.as_object_mut() {
                    o.remove("unsaved_at");
                }
                std::fs::write(dir.join("post.json"), serde_json::to_vec_pretty(&p).map_err(std::io::Error::other)?)?;
            }
        }
        return Ok(false);
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("raw.json"), serde_json::to_vec(item).map_err(std::io::Error::other)?)?;
    let mut post = post_of(item);
    post["saved_read_at"] = Value::from(read_at);
    post["media_files"] = Value::from(false);
    std::fs::write(dir.join("post.json"), serde_json::to_vec_pretty(&post).map_err(std::io::Error::other)?)?;
    Ok(true)
}

fn state_path() -> PathBuf {
    folder().join("saved.json")
}

fn read_state() -> Value {
    std::fs::read(state_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| json!({}))
}

fn write_state(v: &Value) {
    if let Err(e) = std::fs::write(state_path(), serde_json::to_vec_pretty(v).unwrap_or_default()) {
        eprintln!("casement: instagram saved state: {e}");
    }
}

/// The Instagram tab, opened by Casement in a tab of its own when none shows it, on Instagram and loaded. The tab the
/// person has selected stays selected (BUGS `B-instagram-collect-takes-the-selected-tab`). Proven in the live page on
/// 2026-12-09 02:10Z with an empty tab selected (`/tab new`, then `/tab run @instagram …`): the Instagram page answered
/// `visibilityState` "hidden" with a 1504 by 973 viewport, a post page (`/p/<code>/`) drew its bookmark control
/// (`svg[aria-label]` "Remove", one match), and the saved feed answered 200 with 21 items.
///
/// The tab is held for the job by the returned [`crate::tabs::Lease`] and is never the selected one: with the Instagram tab
/// selected the collection ran in it and the person lost the page they were on (the case `ensure_app` did not cover; changed
/// 2026-12-22). The caller keeps the lease for as long as it works in the page.
pub(crate) fn instagram_page(app: &AppHandle) -> Result<(Webview, crate::tabs::Lease), String> {
    crate::progress::step(app, "instagram", "Opening Instagram in its tab");
    let start: tauri::Url = START_URL.parse().map_err(|e| format!("{e}"))?;
    let (page, lease, _) = crate::tabs::take_page(app, "instagram", "instagram", Some(start.clone()))?;
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let state = crate::web::eval(&page, "location.origin + '|' + document.readyState");
        if state
            .as_ref()
            .and_then(Value::as_str)
            .is_some_and(|s| s == "https://www.instagram.com|complete" || s == "https://www.instagram.com|interactive")
        {
            return Ok((page, lease));
        }
        if Instant::now() >= end {
            let _ = page.navigate(start);
            std::thread::sleep(Duration::from_secs(8));
            return Ok((page, lease));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// `/instagram saved [again]`: reads the saved feed page after page and keeps every post not kept yet. `again` starts from
/// the first page instead of the kept cursor.
pub(crate) fn saved_run(app: &AppHandle, again: bool) -> String {
    let posts = posts_folder();
    for dir in [posts.clone(), folder()] {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return format!("{} could not be made ({e}).", dir.display());
        }
    }
    let mut state = read_state();
    let mut cursor: Option<String> = if again || state["finished"] == true { None } else { state["cursor"].as_str().map(str::to_owned) };
    let resumed = cursor.is_some();
    let (page, _held) = match instagram_page(app) {
        Ok(p) => p,
        Err(e) => return format!("Instagram could not be read: {e}."),
    };
    let read_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (mut pages, mut read, mut new) = (0usize, 0usize, 0usize);
    let mut seen_codes: Vec<String> = Vec::new();
    let mut failures = Vec::new();
    let ending = loop {
        if pages >= MAX_PAGES {
            break format!("{PAGE_LIMIT}{MAX_PAGES} pages; /instagram saved continues");
        }
        if pages > 0 {
            std::thread::sleep(PAGE_PACE);
        }
        if job_halted(app) {
            break crate::team::HALTED.to_owned();
        }
        let Some(answer) = crate::web::run_extra_for(&page, &page_script(cursor.as_deref()), Duration::from_secs(40)) else {
            break "the Instagram tab did not answer".to_owned();
        };
        let answer = match page_or_refusal(&answer) {
            Ok(a) => a.clone(),
            Err(why) => break why,
        };
        if pages == 0 {
            // The first page answered with data: the tab is signed in. Written once per run.
            crate::app_state::note_signed_in(app, "instagram");
        }
        pages += 1;
        for item in answer["items"].as_array().into_iter().flatten() {
            read += 1;
            if let Some(code) = item["code"].as_str().and_then(safe_code) {
                seen_codes.push(code.to_owned());
            }
            match keep(&posts, item, &read_at) {
                Ok(true) => new += 1,
                Ok(false) => {}
                Err(e) => failures.push(format!("{}: {e}", item["code"])),
            }
        }
        let next = answer["next_max_id"].as_str().filter(|_| answer["more_available"] == true).map(str::to_owned);
        state["cursor"] = next.clone().map_or(Value::Null, Value::from);
        state["finished"] = Value::from(next.is_none());
        state["read_at"] = Value::from(read_at.clone());
        write_state(&state);
        crate::progress::step(app, "instagram", format!("Reading the saved posts: page {pages}, {read} read, {new} new"));
        match next {
            Some(n) => cursor = Some(n),
            None => break WHOLE_FEED.to_owned(),
        }
    };
    // What the feed met is Instagram's saved list: the whole of it after a reading from the first page to the end, added to
    // the list known before after a run that continued one.
    if resumed {
        let mut all = on_instagram();
        all.extend(seen_codes);
        all.sort();
        all.dedup();
        write_on_instagram(&all);
    } else if state["finished"] == true {
        write_on_instagram(&seen_codes);
    }
    let kept = kept_posts(&posts);
    let with_media = kept.iter().filter(|p| has_media(p)).count();
    let mut out = format!(
        "Instagram saved posts: {pages} pages, {read} posts read, {new} new{} (the {} already kept were not written again); {} kept in {} ({ending}), {with_media} with their media files.",
        if resumed { ", continuing the last run" } else { "" },
        read.saturating_sub(new + failures.len()),
        kept.len(),
        posts.display(),
    );
    if !failures.is_empty() {
        out.push_str(&format!("\nNot written: {}", failures.join("; ")));
    }
    out
}

/// `/instagram saved status`: what is kept, counted by Casement.
pub(crate) fn status_run() -> String {
    let posts = posts_folder();
    let kept = kept_posts(&posts);
    let state = read_state();
    let (mut videos, mut carousels, mut authors) = (0, 0, std::collections::BTreeSet::new());
    for p in &kept {
        match p["media_type"].as_u64() {
            Some(2) => videos += 1,
            Some(8) => carousels += 1,
            _ => {}
        }
        if let Some(u) = p["user"]["username"].as_str() {
            authors.insert(u.to_owned());
        }
    }
    let with_media = kept.iter().filter(|p| has_media(p)).count();
    let listed = on_instagram();
    let whole = release_candidates().len();
    let unsaved = kept.iter().filter(|p| !p["unsaved_at"].is_null()).count();
    format!(
        "Instagram saved posts kept in {}: {} ({videos} videos, {carousels} carousels, {} authors); {with_media} with their media files, {} without. The saved feed {} (last read {}).\nOn Instagram's saved list now: {}; whole on this machine and still saved there: {whole}; taken off by Casement: {unsaved}.",
        posts.display(),
        kept.len(),
        authors.len(),
        kept.len() - with_media,
        if state["finished"] == true { "was read to its end" } else if state["cursor"].is_string() { "was not read to its end; /instagram saved continues" } else { "was not read by Casement yet" },
        state["read_at"].as_str().unwrap_or("never"),
        if listed.is_empty() { "not known (/instagram saved again reads it)".to_owned() } else { listed.len().to_string() },
    )
}

// ---- what is on Instagram's saved list, and taking a kept post off it -------------------------------------------------------------

fn on_instagram_path() -> PathBuf {
    folder().join("on_instagram.json")
}

/// The codes the last full reading of the saved feed met: the posts on Instagram's saved list, as far as Casement knows.
pub(crate) fn on_instagram() -> Vec<String> {
    std::fs::read(on_instagram_path()).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok()).unwrap_or_default()
}

fn write_on_instagram(codes: &[String]) {
    if let Err(e) = std::fs::write(on_instagram_path(), serde_json::to_vec_pretty(codes).unwrap_or_default()) {
        eprintln!("casement: instagram on_instagram.json: {e}");
    }
}

fn file_len(dir: &Path, name: &str) -> u64 {
    std::fs::metadata(dir.join(name)).ok().filter(std::fs::Metadata::is_file).map_or(0, |m| m.len())
}

/// The proof that a post is whole on this machine (the earlier application's rule, `release_commands.rs::disk_proof`, without its knowledge
/// entry): `raw.json` and `post.json` are there and not empty, and every media file `post.json` names (a video's cover too)
/// is there and not empty. Answers the post when it holds.
pub(crate) fn proven(dir: &Path) -> Option<Value> {
    if file_len(dir, "raw.json") == 0 {
        return None;
    }
    let post: Value = std::fs::read(dir.join("post.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())?;
    if !has_media(&post) {
        return None;
    }
    let files_ok = post["media"]
        .as_array()?
        .iter()
        .all(|m| m["file"].as_str().is_some_and(|f| file_len(dir, f) > 0) && m["cover"].as_str().is_none_or(|c| file_len(dir, c) > 0));
    files_ok.then_some(post)
}

/// What the post's page shows of its own bookmark: `saved` (its label is Remove), `not_saved` (Save) or `unknown`, and
/// whether the page went to the login. Reads only (the earlier application's `STATE_SCRIPT`).
const STATE_SCRIPT: &str = r#"(function(){
var l=[].slice.call(document.querySelectorAll("svg[aria-label]")).map(function(s){return s.getAttribute("aria-label")||"";});
var saved=l.some(function(x){return /^(remove|remover|quitar|eliminar)$/i.test(x);});
var unsaved=l.some(function(x){return /^(save|salvar|guardar)$/i.test(x);});
var t=((document.body&&document.body.innerText)||"").slice(0,2000);
var limited=!saved&&!unsaved&&/(HTTP ERROR 429|isn.t working right now|Please wait a few minutes|Tente novamente mais tarde|Try again later)/i.test(t);
return {state:saved?"saved":unsaved?"not_saved":"unknown",path:location.pathname,login:location.pathname.indexOf("/accounts/login")===0,limited:limited};
})()"#;

/// Presses the post page's own bookmark (the button of the svg labelled Remove). Run at most once per post: a second press
/// would save it back (the earlier application's `UNSAVE_SCRIPT`).
const UNSAVE_SCRIPT: &str = r#"(function(){
var s=[].slice.call(document.querySelectorAll("svg[aria-label]")).filter(function(x){return /^(remove|remover|quitar|eliminar)$/i.test(x.getAttribute("aria-label")||"");})[0];
if(!s)return {clicked:false};
var b=s.closest("[role='button'], button")||s.parentElement;
if(!b)return {clicked:false};
b.click();
return {clicked:true};
})()"#;

/// The bookmark's state on post `code`'s page; `unknown` while the tab still shows another page.
pub(crate) fn seen_on(answer: &Value, code: &str) -> &'static str {
    let on_post = answer["path"].as_str().is_some_and(|p| p.contains(code));
    match answer["state"].as_str() {
        Some("saved") if on_post => "saved",
        Some("not_saved") if on_post => "not_saved",
        _ => "unknown",
    }
}

/// The least time between two presses on Instagram (the earlier application's).
/// 2026-11-26: at 2.5 s Instagram answered HTTP 429 after 461 posts in about 35 minutes; 10 s and [`RUN_CAP`] keep a run
/// under that.
const WRITE_PACE: Duration = Duration::from_secs(10);
/// Most posts one run takes off; the next run continues.
const RUN_CAP: usize = 150;

/// The words of the stop text that say Instagram is limiting the account. A macro, so that the stop text of [`stop_of`] (through
/// `concat!`) and [`LIMIT_WORDS`] are the same words, written once.
macro_rules! limit_words {
    () => {
        "Instagram is limiting the requests"
    };
}

/// What [`may_run_again`] looks for in a last result to know Instagram was limiting the account.
const LIMIT_WORDS: &str = limit_words!();

/// Why a release stops: the page went to the login, or Instagram is limiting the account (HTTP 429, "try again later").
fn stop_of(answer: &Value) -> Option<&'static str> {
    if answer["login"] == true {
        Some("Instagram asked to sign in; sign in in its tab and run it again")
    } else if answer["limited"] == true {
        Some(concat!(limit_words!(), " (HTTP 429 or \"try again later\"); run it again in a few hours"))
    } else {
        None
    }
}
/// Failures in a row that end a run.
const FAILURES_IN_A_ROW: usize = 3;

fn wait_for(page: &Webview, code: &str, want: &[&str], within: Duration) -> (&'static str, Option<&'static str>) {
    let end = Instant::now() + within;
    loop {
        let answer = crate::web::eval(page, STATE_SCRIPT).unwrap_or(Value::Null);
        let seen = seen_on(&answer, code);
        let stop = stop_of(&answer);
        if stop.is_some() || want.contains(&seen) || Instant::now() >= end {
            return (seen, stop);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The kept posts on Instagram's saved list that are whole here, and not taken off it yet: `(folder, code)`.
fn release_candidates() -> Vec<(PathBuf, String)> {
    let posts = posts_folder();
    on_instagram()
        .into_iter()
        .filter_map(|code| {
            let dir = posts.join(folder_of(&code));
            proven(&dir).filter(|p| p["unsaved_at"].is_null()).map(|_| (dir, code))
        })
        .collect()
}

/// `/instagram saved release [confirm] [n]`: without `confirm`, says how many posts would be taken off Instagram's saved
/// list and touches nothing; with it, takes off up to `n` of them, each only after its proof on disk ([`proven`]) and only
/// when its page shows it saved, pressed once and confirmed not saved. The time of each is written in its `post.json`
/// (`unsaved_at`), so the post stays here and can be saved again from its address.
pub(crate) fn release_run(app: &AppHandle, confirm: bool, limit: usize) -> String {
    if confirm {
        // One release at a time: two runs on the one tab press the same bookmark twice and save the post back
        // (2026-11-26: a reload of the panel left two runs going, 32 posts recorded for a run of 20).
        if RELEASING.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return "A release of saved posts is already running; it answers when it ends.".to_owned();
        }
        let out = release_inner(app, true, limit);
        RELEASING.store(false, std::sync::atomic::Ordering::SeqCst);
        return out;
    }
    release_inner(app, false, limit)
}

static RELEASING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn release_inner(app: &AppHandle, confirm: bool, limit: usize) -> String {
    let listed = on_instagram();
    if listed.is_empty() {
        return "Casement does not know Instagram's saved list yet: /instagram saved reads it first.".to_owned();
    }
    let todo = release_candidates();
    if !confirm {
        return format!(
            "On Instagram's saved list (last reading): {}. Whole on this machine (raw.json, post.json and every media file there and not empty) and not taken off yet: {}. Not whole here: {}.\n/instagram saved release confirm takes those {} off Instagram's saved list, one post at a time, at most {RUN_CAP} a run (about 14 s each, about {} min a run); /instagram saved release confirm <n> takes off n. Nothing is deleted here, and a post taken off can be saved again from its address.",
            listed.len(),
            todo.len(),
            listed.len() - todo.len(),
            todo.len(),
            todo.len().min(RUN_CAP) * 14 / 60,
        );
    }
    let (page, _held) = match instagram_page(app) {
        Ok(p) => p,
        Err(e) => return format!("Instagram could not be opened: {e}."),
    };
    let total = todo.len().min(limit).min(RUN_CAP);
    let (mut released, mut already, mut failed, mut in_a_row) = (0usize, 0usize, Vec::new(), 0usize);
    let mut ending = EVERY_POST.to_owned();
    let mut off: Vec<String> = Vec::new();
    for (k, (dir, code)) in todo.into_iter().take(total).enumerate() {
        if job_halted(app) {
            ending = crate::team::HALTED.to_owned();
            break;
        }
        crate::progress::step(
            app,
            "instagram",
            format!("Taking post {} of {total} off the saved list ({released} taken off so far)", k + 1),
        );
        let Ok(url) = format!("https://www.instagram.com/p/{code}/").parse() else { continue };
        if page.navigate(url).is_err() {
            ending = "the Instagram tab could not be navigated".to_owned();
            break;
        }
        let (before, stop) = wait_for(&page, &code, &["saved", "not_saved"], Duration::from_secs(20));
        if let Some(why) = stop {
            ending = why.to_owned();
            break;
        }
        let verdict = match before {
            "not_saved" => "already",
            "saved" => {
                let clicked = crate::web::eval(&page, UNSAVE_SCRIPT).is_some_and(|v| v["clicked"] == true);
                let (after, _) = if clicked { wait_for(&page, &code, &["not_saved"], Duration::from_secs(10)) } else { ("unknown", None) };
                if after == "not_saved" {
                    "done"
                } else {
                    "not confirmed"
                }
            }
            _ => "no bookmark",
        };
        match verdict {
            "done" | "already" => {
                if verdict == "done" {
                    released += 1
                } else {
                    already += 1
                }
                in_a_row = 0;
                off.push(code.clone());
                if let Ok(Ok(mut p)) = std::fs::read(dir.join("post.json")).map(|b| serde_json::from_slice::<Value>(&b)) {
                    p["unsaved_at"] = Value::from(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
                    let _ = std::fs::write(dir.join("post.json"), serde_json::to_vec_pretty(&p).unwrap_or_default());
                }
            }
            why => {
                failed.push(format!("{code}: {why}"));
                in_a_row += 1;
                if in_a_row >= FAILURES_IN_A_ROW {
                    ending = format!("{FAILURES_IN_A_ROW} posts failed in a row");
                    break;
                }
            }
        }
        std::thread::sleep(WRITE_PACE);
    }
    let left: Vec<String> = listed.into_iter().filter(|c| !off.contains(c)).collect();
    write_on_instagram(&left);
    let mut out = format!(
        "Taken off Instagram's saved list: {released} (and {already} that were no longer on it), of {total} asked for ({ending}). Still on the saved list as Casement knows it: {}.",
        left.len()
    );
    if !failed.is_empty() {
        out.push_str(&format!("\nNot taken off ({}): {}", failed.len(), failed.iter().take(5).cloned().collect::<Vec<_>>().join("; ")));
    }
    out
}

/// The largest media file kept (a long video).
const MAX_FILE: u64 = 400 * 1024 * 1024;
/// The pause between two downloads.
const FILE_PACE: Duration = Duration::from_millis(300);

/// The files a post without its media needs, as the earlier application names them: `NN.jpg` for an image, `NN.mp4` and `NN.cover.jpg`
/// for a video, `profile.jpg` for the author's picture (from `raw`). Each is `(address, file, media index or None)`.
pub(crate) fn media_plan(post: &Value, raw: &Value) -> Vec<(String, String, Option<usize>)> {
    let mut out = Vec::new();
    for (i, m) in post["media"].as_array().into_iter().flatten().enumerate() {
        let n = format!("{:02}", i + 1);
        if let Some(v) = m["video_url"].as_str() {
            out.push((v.to_owned(), format!("{n}.mp4"), Some(i)));
            if let Some(c) = m["image_url"].as_str() {
                out.push((c.to_owned(), format!("{n}.cover.jpg"), Some(i)));
            }
        } else if let Some(img) = m["image_url"].as_str() {
            out.push((img.to_owned(), format!("{n}.jpg"), Some(i)));
        }
    }
    if let Some(p) = raw["user"]["profile_pic_url"].as_str() {
        out.push((p.to_owned(), "profile.jpg".to_owned(), None));
    }
    out
}

pub(crate) fn download(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut resp = agent.get(url).call().map_err(|e| e.to_string())?;
    let kind = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    if !(kind.starts_with("image/") || kind.starts_with("video/")) {
        return Err(format!("not an image or a video ({kind})"));
    }
    let bytes = resp.body_mut().with_config().limit(MAX_FILE).read_to_vec().map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Err("empty".to_owned());
    }
    Ok(bytes)
}

/// `post.json` once its files are kept: each media names its file (and a video its cover), the author their picture.
pub(crate) fn with_files(mut post: Value, kept: &[(String, Option<usize>)]) -> Value {
    for (file, i) in kept {
        match i {
            Some(i) if file.ends_with(".cover.jpg") => post["media"][*i]["cover"] = Value::from(file.clone()),
            Some(i) => post["media"][*i]["file"] = Value::from(file.clone()),
            None => post["user"]["file"] = Value::from(file.clone()),
        }
    }
    post["media_files"] = Value::from(has_media(&json!({"media": post["media"]})));
    post
}

/// `/instagram saved media`: downloads the files of every kept post that has none, from the addresses its reading gave.
pub(crate) fn media_run(app: &AppHandle) -> String {
    let posts = posts_folder();
    let todo: Vec<(PathBuf, Value)> = std::fs::read_dir(&posts)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            std::fs::read(e.path().join("post.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|p| (e.path(), p))
        })
        .filter(|(_, p)| p["media_files"] == false)
        .collect();
    if todo.is_empty() {
        return "Every kept Instagram post has its media files.".to_owned();
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).max_redirects(3).build().into();
    let (total, mut done, mut files, mut bytes) = (todo.len(), 0usize, 0usize, 0u64);
    let mut failed: Vec<String> = Vec::new();
    let mut left = None;
    for (k, (dir, post)) in todo.into_iter().enumerate() {
        if job_halted(app) {
            left = Some(total - k);
            break;
        }
        let author = post["user"]["username"].as_str().unwrap_or("?").to_owned();
        crate::progress::step(app, "instagram", format!("Post {} of {total}: {author} ({done} with their files so far)", k + 1));
        let raw = std::fs::read(dir.join("raw.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
        let mut kept = Vec::new();
        let mut post_failed = None;
        for (url, file, i) in media_plan(&post, &raw) {
            match download(&agent, &url).and_then(|b| std::fs::write(dir.join(&file), &b).map(|()| b.len()).map_err(|e| e.to_string())) {
                Ok(n) => {
                    files += 1;
                    bytes += n as u64;
                    kept.push((file, i));
                }
                Err(e) if i.is_none() => eprintln!("casement: instagram profile picture of {author}: {e}"),
                Err(e) => post_failed = Some(format!("{author} {file}: {e}")),
            }
            std::thread::sleep(FILE_PACE);
        }
        let updated = with_files(post, &kept);
        if updated["media_files"] == true {
            done += 1;
        }
        if let Err(e) = std::fs::write(dir.join("post.json"), serde_json::to_vec_pretty(&updated).unwrap_or_default()) {
            failed.push(format!("{author}: post.json {e}"));
        }
        failed.extend(post_failed);
    }
    let mut out = format!(
        "Instagram media downloaded: {done} of {total} posts now hold their files ({files} files, {} MB) in {}.",
        bytes / (1024 * 1024),
        posts.display()
    );
    if let Some(left) = left {
        out.push_str(&format!("\n{left} posts were left for another run: {}.", crate::team::HALTED));
    }
    if !failed.is_empty() {
        out.push_str(&format!(
            "\n{} files could not be downloaded (an address Instagram no longer serves is read again by /instagram saved again, then /instagram saved media): {}",
            failed.len(),
            failed.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    out
}

/// One account as the kept posts show it.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Account {
    pub username: String,
    pub full_name: String,
    pub posts: usize,
    /// When its posts were published (Instagram's `taken_at`, UNIX seconds), oldest first.
    pub taken: Vec<i64>,
    /// The categories the earlier application's knowledge entries (`kb.json`) gave its posts, with how many.
    pub categories: Vec<(String, usize)>,
}

impl Account {
    /// The median of the days between two of its kept posts; `None` with fewer than two.
    pub(crate) fn median_gap_days(&self) -> Option<f64> {
        let mut gaps: Vec<i64> = self.taken.windows(2).map(|w| w[1] - w[0]).collect();
        if gaps.is_empty() {
            return None;
        }
        gaps.sort_unstable();
        Some(gaps[gaps.len() / 2] as f64 / 86_400.0)
    }
}

/// The kept posts grouped by their author (operator, 2026-11-25: "que Lumi agrupe por cuenta"), most posts first.
pub(crate) fn accounts(posts: &Path) -> Vec<Account> {
    let mut by: std::collections::BTreeMap<String, Account> = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(posts).into_iter().flatten().filter_map(Result::ok) {
        let Some(p) = std::fs::read(e.path().join("post.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
            continue;
        };
        let Some(user) = p["user"]["username"].as_str() else { continue };
        let a = by.entry(user.to_owned()).or_insert_with(|| Account { username: user.to_owned(), ..Account::default() });
        a.posts += 1;
        if a.full_name.is_empty() {
            a.full_name = p["user"]["full_name"].as_str().unwrap_or_default().to_owned();
        }
        if let Some(t) = p["taken_at"].as_i64() {
            a.taken.push(t);
        }
        if let Some(kb) = std::fs::read(e.path().join("kb.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            for c in kb["categories"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                match a.categories.iter_mut().find(|(n, _)| n == c) {
                    Some((_, k)) => *k += 1,
                    None => a.categories.push((c.to_owned(), 1)),
                }
            }
        }
    }
    let mut out: Vec<Account> = by
        .into_values()
        .map(|mut a| {
            a.taken.sort_unstable();
            a.categories.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
            a
        })
        .collect();
    out.sort_by(|a, b| b.posts.cmp(&a.posts).then(a.username.cmp(&b.username)));
    out
}

fn day_of(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// `/instagram accounts [n | <name>]`: the kept posts by account, `n` accounts (20 by default), or the accounts whose name
/// holds `<name>`.
pub(crate) fn accounts_run(filter: Option<&str>, limit: usize) -> String {
    let all = accounts(&posts_folder());
    if all.is_empty() {
        return "No Instagram post is kept yet: /instagram collect brings the saved ones.".to_owned();
    }
    let shown: Vec<&Account> = match filter {
        Some(f) => all.iter().filter(|a| a.username.to_lowercase().contains(f) || a.full_name.to_lowercase().contains(f)).collect(),
        None => all.iter().take(limit).collect(),
    };
    let single = all.iter().filter(|a| a.posts == 1).count();
    let mut out = format!(
        "Instagram accounts of the kept posts: {} accounts, {} posts; {} accounts have one post only. Shown: {}.",
        all.len(),
        all.iter().map(|a| a.posts).sum::<usize>(),
        single,
        shown.len()
    );
    for a in shown {
        let span = match (a.taken.first(), a.taken.last()) {
            (Some(f), Some(l)) if f != l => format!("{} to {}", day_of(*f), day_of(*l)),
            (Some(f), _) => day_of(*f),
            _ => "no dates".to_owned(),
        };
        let gap = a.median_gap_days().map_or(String::new(), |d| format!(", one kept post every {d:.0} days (median)"));
        let topics = if a.categories.is_empty() {
            String::new()
        } else {
            format!(", about {}", a.categories.iter().take(3).map(|(c, n)| format!("{c} {n}")).collect::<Vec<_>>().join(", "))
        };
        out.push_str(&format!("\n{} ({}): {} posts, {span}{gap}{topics}", a.username, a.full_name, a.posts));
    }
    out
}

/// `/instagram collect`: the saved list as the operator's inbox for Casement (operator, 2026-11-25: "Salvar post, yo lo hago
/// para que Casement detecte el post, lo baje a la máquina y lo desmarque en mi cuenta de Instagram"). One flow: the saved
/// feed read from its first page ([`saved_run`]), the media of every post kept without them downloaded ([`media_run`]),
/// then every post on the saved list whose proof on disk holds taken off it ([`release_run`]). A post whose files are not
/// all here stays saved, and the next collect tries it again.
pub(crate) fn collect_run(app: &AppHandle) -> String {
    if COLLECTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return "Instagram's saved list is already being read; it answers when it ends.".to_owned();
    }
    let started = crate::app_state::stamp_now();
    let read = saved_run(app, true);
    let media = media_run(app);
    let release = release_run(app, true, usize::MAX);
    COLLECTING.store(false, std::sync::atomic::Ordering::SeqCst);
    let result = format!("1. {read}\n2. {media}\n3. {release}");
    crate::app_state::note_ran(app, "instagram", "collect", &started, &result);
    result
}

/// One read-and-download of the saved list at a time, whether it is `/instagram collect` or the one at start.
static COLLECTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long the scheduler waits at start before it runs [`collect_job`]: the shell, the vault's sign-in and the tabs settle first.
pub(crate) const START_DELAY: Duration = Duration::from_secs(90);

/// How long [`collect_job`] waits after the last run of `collect-at-start` before it runs again (`docs/BUGS.md`
/// `B-instagram-start-job-ignores-the-limit`: a start every few minutes kept Instagram limiting the account).
const WAIT_AFTER_RUN: chrono::Duration = chrono::Duration::hours(WAIT_AFTER_RUN_HOURS);

/// [`WAIT_AFTER_RUN`] in hours: the scheduler refuses an interval shorter than this for the job (`schedule::own_wait`).
pub(crate) const WAIT_AFTER_RUN_HOURS: i64 = 6;

/// The wait when that last run's result says Instagram was limiting the account ([`LIMIT_WORDS`]).
const WAIT_AFTER_LIMIT: chrono::Duration = chrono::Duration::hours(12);

/// Whether the start-up job may run at `now`, given its last run as (ended at, result): `Ok`, or the sentence that says when it
/// last ran and when it may run again. No last run, an end that is not an RFC 3339 time, and one in the future, all allow it.
fn may_run_again(last: Option<(&str, &str)>, now: chrono::DateTime<chrono::Utc>) -> Result<(), String> {
    let Some((ended_at, result)) = last else { return Ok(()) };
    let Ok(ended) = chrono::DateTime::parse_from_rfc3339(ended_at) else { return Ok(()) };
    let ended = ended.with_timezone(&chrono::Utc);
    let wait = if result.contains(LIMIT_WORDS) { WAIT_AFTER_LIMIT } else { WAIT_AFTER_RUN };
    // Two valid times are at most ~524,000 years apart, far inside a duration's range: this subtraction cannot overflow.
    let since = now.signed_duration_since(ended);
    if since < chrono::Duration::zero() || since >= wait {
        return Ok(());
    }
    let reason = if result.contains(LIMIT_WORDS) { ", and Instagram was limiting the requests" } else { "" };
    let again = ended.checked_add_signed(wait).map_or_else(|| "later".to_owned(), crate::history::stamp);
    Err(format!("it last ran and ended at {ended_at}{reason}; it may run again from {again}"))
}

/// At start, when Instagram is set up ("set up" means the database holds a sign-in time for Instagram, written by a run
/// that read the saved list, [`crate::app_state::was_signed_in`]), reads the saved list and downloads the new posts, once
/// per start, on its own thread (operator, 2026-12-08: "una acción persistente que automáticamente cuando Casement abra y
/// esté configurado Instagram, hacer ese download"; then, the same day: "Que también libere solo, anota la excepción"). It
/// runs the whole flow: after the download, every post whose proof on disk holds is taken off the saved list
/// ([`release_run`], at most [`RUN_CAP`] a start). That write is started by the application with nobody asking in that
/// moment: the exception to the specification's L27 the operator ordered, recorded in
/// `docs/lumi/conformance/2026-12-08-casement-instagram-at-start.md`. The run does not select the Instagram tab
/// (`instagram_page` stopped selecting on 2026-12-09). It waits between runs: when the last `collect-at-start` run ended less
/// than [`WAIT_AFTER_RUN`] ago, or [`WAIT_AFTER_LIMIT`] when that run's result says Instagram was limiting the account
/// ([`may_run_again`]), it opens nothing, writes nothing to the database and prints one line (`docs/BUGS.md`
/// `B-instagram-start-job-ignores-the-limit`). The run's result is told to Lumi's panel as a note and kept in the
/// database until the panel showed it (`app_state::note_ran_unattended`).
///
/// The job is a row of the `schedule` table (`schedule.rs`): the row says whether it runs at start and how often, and the
/// scheduler calls this function for both, after [`START_DELAY`] at start.
pub(crate) fn collect_job(app: &AppHandle) {
    if !crate::app_state::was_signed_in(app, "instagram") {
        crate::schedule::log(app, "instagram collect: not run, Instagram was never signed in on this machine");
        return;
    }
    if let Err(why) = crate::app_state::start_job_may_run(app, "instagram", "collect-at-start", may_run_again) {
        crate::schedule::log(app, &format!("instagram collect: not run, {why}"));
        return;
    }
    if COLLECTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        crate::schedule::log(app, "instagram collect: not run, a collect is already going");
        return;
    }
    if RELEASING.load(std::sync::atomic::Ordering::SeqCst) {
        crate::schedule::log(app, "instagram collect: not run, a release of saved posts is going");
    } else {
        let started = crate::app_state::stamp_now();
        let read = saved_run(app, true);
        let halted = || job_halted(app).then(|| format!("not begun: {}", crate::team::HALTED));
        let media = halted().unwrap_or_else(|| media_run(app));
        let release = halted().unwrap_or_else(|| release_run(app, true, usize::MAX));
        let result = format!("1. {read}\n2. {media}\n3. {release}");
        crate::app_state::note_ran_unattended(app, "instagram", "collect-at-start", &started, &result);
        crate::schedule::log(app, &format!("instagram collect: {}", result.replace('\n', " | ")));
    }
    COLLECTING.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// How a run of [`collect_job`] ended, by its result. It is `done` only when the feed was read to its end and every post was tried: any
/// other ending is a failure, a file that did not come down is not (the result counts it and the next run asks for it again).
pub(crate) fn collect_ending(result: &str) -> &'static str {
    if result.contains(crate::team::HALTED) || result.contains(PAGE_LIMIT) {
        "stopped"
    } else if result.contains(WHOLE_FEED) && result.contains(EVERY_POST) {
        "done"
    } else {
        "failed"
    }
}

/// Whether the scheduled collect is running and its agent was archived since (`team.rs`): each loop ends before its next step.
fn job_halted(app: &AppHandle) -> bool {
    crate::team::halted(app, "instagram")
}

/// Whether the lowercased words of an `/instagram` line ask for the unsave step: `saved` (or `salvos`, `guardados`)
/// then `release` (or `unsave`). Any other first word is not a release, so a typo before `release confirm` never
/// takes posts out of the saved list (B-instagram-release-without-saved).
fn asks_release(words: &[String]) -> bool {
    words.first().is_some_and(|w| w == "saved" || w == "salvos" || w == "guardados")
        && words.get(1).is_some_and(|w| w == "release" || w == "unsave")
}

/// `/instagram saved [again | media | status | release [confirm] [n]]`, `/instagram collect`.
#[tauri::command]
pub(crate) async fn instagram_run(app: AppHandle, args: Option<String>) -> String {
    let original = args.unwrap_or_default();
    let words: Vec<String> = original.split_whitespace().map(str::to_lowercase).collect();
    let usage = "Usage: /instagram collect | /instagram accounts [n | <name>] | /instagram meaning | /instagram similar <code | words> | /instagram watch <account> [list] | /instagram verification | /instagram saved [again] | /instagram saved media | /instagram saved status | /instagram saved release [confirm] [n]".to_owned();
    if words.first().is_some_and(|w| w == "watch" || w == "vigiar" || w == "vigilar") {
        let Some(user) = original.split_whitespace().nth(1).map(|u| u.trim_start_matches('@').to_owned()) else {
            return "Usage: /instagram watch <account> [list]".to_owned();
        };
        let keep = !words.iter().any(|w| w == "list");
        return tauri::async_runtime::spawn_blocking(move || crate::instagram_watch::watch_run(&app, &user, keep))
            .await
            .unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "verification" || w == "verificação" || w == "verificación") {
        return tauri::async_runtime::spawn_blocking(crate::instagram_watch::verification_run).await.unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "meaning") {
        return tauri::async_runtime::spawn_blocking(move || crate::instagram_meaning::meaning_run(&app, &posts_folder()))
            .await
            .unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "similar" || w == "parecidos") {
        // The code of a post keeps its case; the words are read as written.
        let raw: Vec<String> = original.split_whitespace().skip(1).map(str::to_owned).collect();
        if raw.is_empty() {
            return "Usage: /instagram similar <post code | words>".to_owned();
        }
        let arg = raw.join(" ");
        return tauri::async_runtime::spawn_blocking(move || crate::instagram_meaning::similar_run(&posts_folder(), &arg))
            .await
            .unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "accounts" || w == "contas" || w == "cuentas") {
        let limit = words.get(1).and_then(|w| w.parse::<usize>().ok()).unwrap_or(20);
        let filter = words.get(1).filter(|w| w.parse::<usize>().is_err()).cloned();
        return tauri::async_runtime::spawn_blocking(move || accounts_run(filter.as_deref(), limit))
            .await
            .unwrap_or_else(|e| e.to_string());
    }
    if words.first().is_some_and(|w| w == "collect" || w == "coletar" || w == "recoger") {
        return tauri::async_runtime::spawn_blocking(move || collect_run(&app)).await.unwrap_or_else(|e| e.to_string());
    }
    if asks_release(&words) {
        let confirm = words.iter().any(|w| w == "confirm");
        let limit = words.iter().find_map(|w| w.parse::<usize>().ok()).unwrap_or(usize::MAX);
        return tauri::async_runtime::spawn_blocking(move || release_run(&app, confirm, limit)).await.unwrap_or_else(|e| e.to_string());
    }
    if !words.first().is_some_and(|w| w == "saved" || w == "salvos" || w == "guardados") {
        return usage;
    }
    if words.get(1).is_some_and(|w| w == "status") {
        return tauri::async_runtime::spawn_blocking(status_run).await.unwrap_or_else(|e| e.to_string());
    }
    if words.get(1).is_some_and(|w| w == "media") {
        return tauri::async_runtime::spawn_blocking(move || media_run(&app)).await.unwrap_or_else(|e| e.to_string());
    }
    let again = words.iter().any(|w| w == "again" || w == "otra");
    tauri::async_runtime::spawn_blocking(move || saved_run(&app, again)).await.unwrap_or_else(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_saved_then_release_asks_the_unsave_step() {
        let w = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        for yes in ["saved release", "saved release confirm 3", "salvos unsave", "guardados release confirm"] {
            assert!(asks_release(&w(yes)), "{yes}");
        }
        // A typo or another verb before `release` is not a release: these unsaved posts before the fix.
        for no in
            ["foo release confirm", "accounts release confirm", "media release confirm", "release confirm", "saved", "saved media", ""]
        {
            assert!(!asks_release(&w(no)), "{no}");
        }
    }

    fn at(s: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc)
    }

    #[test]
    fn the_start_job_waits_six_hours_after_a_run_and_twelve_after_the_limit() {
        let now = at("2026-12-10T12:00:00Z");
        let plain = "1. read\n2. media\n3. released";
        let limited = format!("1. read\n3. {}", stop_of(&json!({"limited": true})).unwrap());
        assert!(limited.contains(LIMIT_WORDS));
        assert!(may_run_again(None, now).is_ok(), "never ran");
        let ago = |h: i64, m: i64| crate::history::stamp(now - chrono::Duration::hours(h) - chrono::Duration::minutes(m));
        let why = may_run_again(Some((ago(5, 59).as_str(), plain)), now).unwrap_err();
        assert!(why.contains(&ago(5, 59)) && why.contains("2026-12-10T12:01:00"), "{why}");
        assert!(may_run_again(Some((ago(6, 0).as_str(), plain)), now).is_ok(), "exactly six hours is allowed");
        assert!(may_run_again(Some((ago(11, 59).as_str(), limited.as_str())), now).unwrap_err().contains("limiting"));
        assert!(may_run_again(Some((ago(12, 0).as_str(), limited.as_str())), now).is_ok());
        assert!(may_run_again(Some(("yesterday", plain)), now).is_ok(), "an unparseable stamp allows");
        assert!(
            may_run_again(Some((crate::history::stamp(now + chrono::Duration::hours(1)).as_str(), plain)), now).is_ok(),
            "the future allows"
        );
    }

    #[test]
    fn the_script_reads_the_saved_feed_with_get_and_the_apps_own_header_only() {
        let first = page_script(None);
        assert!(first.contains("var m = null;") && first.contains("/api/v1/feed/saved/posts/") && first.contains("method: \"GET\""));
        assert!(first.contains("X-IG-App-ID") && !first.contains("POST") && first.contains("pending: \"__casementSaved\""));
        let next = page_script(Some("cur\"; alert(1); //"));
        assert!(next.contains(r#"var m = "cur\"; alert(1); //";"#), "the cursor is a JSON string, never code");
    }

    #[test]
    fn accounts_group_the_kept_posts_by_author() {
        let folder = std::env::temp_dir().join(format!("casement-ig-accounts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for (code, user, at) in
            [("A1", "ana", 1_700_000_000), ("A2", "ana", 1_700_864_000), ("A3", "ana", 1_701_728_000), ("B1", "bia", 1_700_000_000)]
        {
            let dir = folder.join(folder_of(code));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("post.json"),
                serde_json::to_vec(&json!({"code": code, "user": {"username": user, "full_name": user.to_uppercase()}, "taken_at": at}))
                    .unwrap(),
            )
            .unwrap();
        }
        std::fs::write(folder.join(folder_of("A1")).join("kb.json"), br#"{"categories": ["cooking", "travel"]}"#).unwrap();
        let all = accounts(&folder);
        assert_eq!(all.iter().map(|a| (a.username.as_str(), a.posts)).collect::<Vec<_>>(), [("ana", 3), ("bia", 1)]);
        assert_eq!(all[0].median_gap_days(), Some(10.0));
        assert_eq!(all[1].median_gap_days(), None);
        assert_eq!(all[0].categories[0], ("cooking".to_owned(), 1));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_post_met_on_the_saved_list_again_is_not_taken_off() {
        let folder = std::env::temp_dir().join(format!("casement-ig-resaved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let item = json!({"code": "RESAVED1", "pk": "1", "user": {"username": "x"}});
        assert!(keep(&folder, &item, "now").unwrap());
        let path = folder.join(folder_of("RESAVED1")).join("post.json");
        let mut p: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        p["unsaved_at"] = json!("2026-11-26T01:15:11Z");
        std::fs::write(&path, serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(!keep(&folder, &item, "later").unwrap(), "not written as new");
        let p: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(p.get("unsaved_at").is_none(), "the release mark is taken away");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_bookmark_counts_only_on_the_post_s_own_page() {
        assert_eq!(seen_on(&json!({"state": "saved", "path": "/p/ABC/"}), "ABC"), "saved");
        assert_eq!(seen_on(&json!({"state": "saved", "path": "/p/OTHER/"}), "ABC"), "unknown", "the tab still on the page before");
        assert_eq!(seen_on(&json!({"state": "not_saved", "path": "/p/ABC/"}), "ABC"), "not_saved");
        assert!(
            UNSAVE_SCRIPT.contains("remove|remover|quitar|eliminar") && !UNSAVE_SCRIPT.contains("save|salvar"),
            "only the Remove bookmark is pressed"
        );
        assert!(stop_of(&json!({"limited": true})).is_some_and(|w| w.contains("429")), "a limited page ends the run");
        assert!(stop_of(&json!({"login": true})).is_some_and(|w| w.contains("sign in")));
        assert!(stop_of(&json!({"state": "saved"})).is_none());
        assert!(STATE_SCRIPT.contains("HTTP ERROR 429"));
    }

    #[test]
    fn a_status_becomes_a_page_or_a_refusal() {
        assert!(page_or_refusal(&json!({"status": 200, "items": []})).is_ok());
        assert!(page_or_refusal(&json!({"status": 200, "parse": "not json"})).unwrap_err().contains("sign in"));
        assert!(page_or_refusal(&json!({"status": 401})).unwrap_err().contains("sign in"));
        assert!(page_or_refusal(&json!({"status": 429})).unwrap_err().contains("wait"));
        assert!(page_or_refusal(&json!({"error": "x"})).is_err());
    }

    #[test]
    fn an_item_is_kept_once_with_its_media_addresses() {
        let item = json!({
            "code": "DbyEI3tJcBH", "pk": "3959245224167194695", "media_type": 8, "taken_at": 1786198930,
            "caption": {"text": "Topic: S3 multipart"}, "user": {"username": "thatcodergirlie", "is_verified": true},
            "carousel_media": [
                {"image_versions2": {"candidates": [{"url": "https://cdn/a.jpg"}]}, "original_width": 1080},
                {"image_versions2": {"candidates": [{"url": "https://cdn/b.jpg"}]}, "video_versions": [{"url": "https://cdn/b.mp4"}], "video_duration": 12.5},
            ],
        });
        let p = post_of(&item);
        assert_eq!(
            (p["url"].as_str(), p["caption"].as_str(), p["user"]["username"].as_str()),
            (Some("https://www.instagram.com/p/DbyEI3tJcBH/"), Some("Topic: S3 multipart"), Some("thatcodergirlie"))
        );
        assert_eq!(
            (p["media"][0]["kind"].as_str(), p["media"][1]["kind"].as_str(), p["media"][1]["video_url"].as_str()),
            (Some("image"), Some("video"), Some("https://cdn/b.mp4"))
        );
        let folder = std::env::temp_dir().join(format!("casement-instagram-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        assert!(keep(&folder, &item, "now").unwrap());
        assert!(!keep(&folder, &item, "now").unwrap(), "a kept post is not written again");
        assert!(!keep(&folder, &json!({"code": "../x"}), "now").unwrap(), "a code that is not one is refused");
        assert_eq!(
            folder_of("DbyEI3tJcBH"),
            "000555fe1b296159b7cf872526f978e0b7d9b69f7409821f69695a478f8e2a90",
            "the earlier application's folder of that post"
        );
        assert!(folder.join(folder_of("DbyEI3tJcBH")).join("raw.json").is_file());
        let kept = kept_posts(&folder);
        assert_eq!((kept.len(), has_media(&kept[0])), (1, false), "a post read here has no media files yet");
        assert!(has_media(&json!({"media": [{"file": "01.mp4"}]})), "the earlier application's post names its files");
        let raw = json!({"user": {"profile_pic_url": "https://cdn/p.jpg"}});
        let plan = media_plan(&kept[0], &raw);
        let names: Vec<&str> = plan.iter().map(|(_, f, _)| f.as_str()).collect();
        assert_eq!(names, ["01.jpg", "02.mp4", "02.cover.jpg", "profile.jpg"], "the earlier application's names");
        let all: Vec<(String, Option<usize>)> = plan.iter().map(|(_, f, i)| (f.clone(), *i)).collect();
        let done = with_files(kept[0].clone(), &all);
        assert_eq!(
            (
                done["media"][1]["file"].as_str(),
                done["media"][1]["cover"].as_str(),
                done["user"]["file"].as_str(),
                done["media_files"].as_bool()
            ),
            (Some("02.mp4"), Some("02.cover.jpg"), Some("profile.jpg"), Some(true))
        );
        let half = with_files(kept[0].clone(), &all[..1]);
        assert_eq!(half["media_files"], false, "a post with a file missing is not done");
        let dir = folder.join(folder_of("DbyEI3tJcBH"));
        assert!(proven(&dir).is_none(), "no media files: not whole");
        std::fs::write(dir.join("post.json"), serde_json::to_vec(&done).unwrap()).unwrap();
        assert!(proven(&dir).is_none(), "post.json names files that are not there");
        for f in ["01.jpg", "02.mp4", "02.cover.jpg"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        assert!(proven(&dir).is_some(), "every named file there and not empty");
        std::fs::write(dir.join("02.cover.jpg"), b"").unwrap();
        assert!(proven(&dir).is_none(), "an empty cover breaks the proof");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
