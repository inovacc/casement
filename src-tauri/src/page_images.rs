//! `/tab images` and `/images`: collect the images of the live page of a tab, each kept as its own file at its original size,
//! one row per image in the application database (`page_image`, with its tags in `page_image_tag`), and find them again by tag or
//! application and hand one over as a file path. It answers `docs/BUGS.md` B-no-way-to-take-an-image-out-of-a-page.
//!
//! Proven by hand in the live page through `/tab run` on 2026-12-10 (ChatGPT conversation page):
//! * The conversation virtualizes its turns: images exist in the DOM only near the viewport. The scroller is found with
//!   `[...document.querySelectorAll("main *")].find(e=>e.scrollHeight>e.clientHeight+400&&/(auto|scroll)/.test(getComputedStyle(e).overflowY))`.
//!   Its `scrollHeight` grew between runs (27330, 31388, 34251, 37761) as content loaded, so the walk re-reads the height at every
//!   step. A full top-to-bottom walk at 600-700 px per step with 300-350 ms waits does not fit one 20 s expression (40 steps took
//!   15 s for part of it), so the walk is many short expressions driven from Rust ([`SCAN`] once per step, [`TAKE`] once per image).
//! * A generated image is an `<img>` with a `blob:` source, natural size 1536x1024, drawn 480 px wide. `fetch(img.currentSrc||img.src)`
//!   then `blob()` then `arrayBuffer()` gave the original file twice with the same result: `image/png`, 1806444 bytes, the same
//!   SHA-256 prefix, in 11 and 20 ms. The other `<img>` found there had http sources (1024x1024 icons drawn at 20 px, 300x140).
//! * Why the walk is repeated (observed 2026-12-10, the same conversation, three runs of the first version, one walk each): run 1
//!   "Collected 4 images (4 new, 0 already kept, 2 refused)", run 2 "Collected 6 (2 new, 4 already kept, 5 refused)", run 3
//!   "Collected 9 (1 new, 8 already kept, 5 refused)"; 7 distinct files were kept in all. The page loads more as it is walked and an
//!   image may not have finished loading when it was scanned, so one walk misses some. A run therefore waits for the images in
//!   view to finish loading ([`SCAN`]) and repeats the whole walk until a pass takes no picture new to the run, at most
//!   [`MAX_PASSES`] passes, [`MAX_STEPS`] scans per pass and [`MAX_TOTAL_STEPS`] in all. If the last allowed pass still took a new
//!   picture the reply says the collection may be incomplete. A source refused in one pass is tried again in the next.
//! * The same picture appeared under several sources, and "Collected 9" counted it once per source. Counts are of distinct hashes;
//!   sources that pointed to a picture already taken in the run are counted apart. Refusals are grouped by a fixed set of words
//!   ([`Why`]); the page's own error text is never echoed.
//!
//! Where it keeps things: files under `pages/images/<first 2 hex of the SHA-256>/<sha256>.<ext>` in the data root, written through
//! a temporary name; rows in the `apps` store of the shell's broker (`app_state.rs`, migration 8), written in one transaction per
//! run. The file column holds the path relative to `pages/images`. The `position` column is the image's order of discovery in the
//! walk (0 is the first one met). An image already kept (same hash) keeps its first row; a repeat only adds tags.
//!
//! NOT collected yet: CSS background images, `<canvas>`, inline `<svg>`, SVG files (an SVG document can carry script, so
//! `image/svg+xml` is not a kept type), images inside iframes or shadow roots, images smaller than 256 px on a side, and images
//! whose cross-origin `fetch` the page refuses (each of those that is met counts as refused).
//! Also refused: a type outside the table in [`ext_for`], bytes that do not start as their declared type, and more than 32 MiB.
//!
//! Bounds, and the one that is missing: a scan reads at most [`MAX_LISTED`] entries of the page's list and refuses a scroll height
//! over [`MAX_HEIGHT`]. The size of a page's answer itself is NOT bounded by this module: the page is trusted not to return
//! gigabytes, and `crate::tabs::run_in` receives the whole answer before Rust looks at it.
//!
//! What the page says about itself is cleaned before it is shown or stored: the host ([`clean_host`]), the path ([`clean_path`])
//! and the `alt` ([`clean_alt`]).
//!
//! Files and the database: a file newly written in a run is removed again when the rows cannot be written (the database or the
//! broker is unavailable); a file that existed before the run is never removed ([`to_remove`]).

use base64::Engine as _;
use broker::Broker;
use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::{params, params_from_iter, Connection};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Manager};

/// The most bytes of one image.
const MAX_BYTES: u64 = 32 * 1024 * 1024;
/// The smallest side, in pixels, of an image that is collected. Written inside [`SCAN`] too (a test checks it).
#[cfg(test)]
const MIN_SIDE: u64 = 256;
/// How far the walk moves down the page between two scans, in pixels.
const STEP: u64 = 700;
/// The most scans of one pass (one walk from the top to the bottom).
const MAX_STEPS: u32 = 400;
/// The most scans of one run, all its passes together.
const MAX_TOTAL_STEPS: u32 = 1500;
/// The most passes of one run: a run repeats the walk until a pass takes no picture new to the run, up to this many.
const MAX_PASSES: u32 = 5;
/// The most distinct sources one run goes through.
const MAX_IMAGES: usize = 200;
/// The most entries of the page's image list one scan reads. Written inside [`SCAN`] too (a test checks it).
const MAX_LISTED: usize = 400;
/// The largest scroll height, in pixels, a scan accepts; a page that reports more is refused.
const MAX_HEIGHT: u64 = 50_000_000;
/// The longest cleaned host.
const MAX_HOST: usize = 100;
/// The longest cleaned path.
const MAX_PATH: usize = 200;
/// The longest cleaned `alt`. Written inside [`SCAN`] and [`TAKE`] too.
const MAX_ALT: usize = 120;
/// What a page that reports no host is called.
const UNKNOWN_HOST: &str = "unknown-host";
/// How many rows `/images` lists.
const LIST_LIMIT: u32 = 20;
/// How many images the collect reply lists.
const SHOWN: usize = 6;
/// The fewest hex characters of a hash `/images file` and `/images tag` take.
const MIN_PREFIX: usize = 6;
/// The longest tag.
const MAX_TAG: usize = 40;
/// The longest source tail the page gives and Rust sends back.
const SRC_TAIL_MAX: usize = 48;
/// The audit name of the write.
const KEPT: &str = "page_image.kept";
const TAGGED: &str = "page_image.tagged";

const COLLECT_USAGE: &str = "Usage: /tab images [@<app>[:<account>]] [#tag ...]";
const IMAGES_USAGE: &str = "Usage: /images [#tag ...] [@<app>] | /images file <hash-prefix> | /images tag <hash-prefix> #tag [#tag ...]";

/// Run in the page for one step of the walk. `__Y__` is replaced by an integer. Moves the scroller (or the window) to `y`, waits
/// 350 ms, then waits (polling every 150 ms, at most 1500 ms) until every `<img>` whose rectangle meets the viewport is `complete`,
/// and answers the scroll height, the host, the path, `pending` (how many `<img>` in view still have `naturalWidth` 0; a count
/// only) and, for every `<img>` of at least 256x256 natural pixels, the last 48 characters of its source, the kind of the source,
/// its natural size, its drawn width and the start of its `alt`.
const SCAN: &str = r#"(async()=>{const y=__Y__;const sc=[...document.querySelectorAll("main *")].find(e=>e.scrollHeight>e.clientHeight+400&&/(auto|scroll)/.test(getComputedStyle(e).overflowY));if(sc){sc.scrollTop=y;}else{window.scrollTo(0,y);}await new Promise(r=>setTimeout(r,350));const inView=i=>{const q=i.getBoundingClientRect();return q.bottom>0&&q.top<innerHeight&&q.right>0&&q.left<innerWidth;};const t0=performance.now();while(performance.now()-t0<1500&&[...document.images].some(i=>inView(i)&&!i.complete))await new Promise(r=>setTimeout(r,150));const pending=[...document.images].filter(i=>inView(i)&&i.naturalWidth===0).length;const el=sc||document.documentElement;const kindOf=u=>u.startsWith("blob:")?"blob":u.startsWith("data:")?"data":"http";const images=[...document.images].filter(i=>i.naturalWidth>=256&&i.naturalHeight>=256).slice(0,400).map(i=>{const u=i.currentSrc||i.src||"";return {src_tail:u.slice(-48),kind:kindOf(u),w:i.naturalWidth,h:i.naturalHeight,drawn:i.clientWidth,alt:(i.alt||"").slice(0,120)};});return {height:el.scrollHeight,top:el.scrollTop,host:location.host,path:location.pathname,pending,images};})()"#;

/// Run in the page for one image. `__TAIL__` is replaced by a JSON string Rust checked first ([`valid_src_tail`]). Finds the
/// `<img>` whose source ends with it, fetches its bytes as the page holds them, refuses over 32 MiB (33554432) before encoding,
/// and answers the type, the byte count, the natural size, the start of the `alt` and the bytes in base64 (32768 at a time), or
/// `{error}`.
const TAKE: &str = r#"(async()=>{const tail=__TAIL__;const img=[...document.images].find(i=>(i.currentSrc||i.src||"").endsWith(tail));if(!img)return {error:"not found"};try{const r=await fetch(img.currentSrc||img.src);if(!r.ok)return {error:"fetch "+r.status};const b=await r.blob();if(b.size>33554432)return {error:"too large",bytes:b.size};const u=new Uint8Array(await b.arrayBuffer());let s="";for(let i=0;i<u.length;i+=32768)s+=String.fromCharCode.apply(null,u.subarray(i,i+32768));return {type:b.type,bytes:u.length,w:img.naturalWidth,h:img.naturalHeight,alt:(img.alt||"").slice(0,120),data:btoa(s)};}catch(e){return {error:"fetch failed"};}})()"#;

/// [`SCAN`] for the scroll offset `y`.
fn scan_expression(y: u64) -> String {
    SCAN.replacen("__Y__", &y.to_string(), 1)
}

/// Whether `tail` may be put in [`TAKE`]: 1 to 48 characters of `[A-Za-z0-9._~:/?#\[\]@!$&'()*+,;=%-]`.
pub(crate) fn valid_src_tail(tail: &str) -> bool {
    !tail.is_empty()
        && tail.len() <= SRC_TAIL_MAX
        && tail.bytes().all(|b| b.is_ascii_alphanumeric() || b"._~:/?#[]@!$&'()*+,;=%-".contains(&b))
}

/// [`TAKE`] for `tail`, which must pass [`valid_src_tail`]; it is put in as a JSON string.
fn take_expression(tail: &str) -> Result<String, String> {
    if !valid_src_tail(tail) {
        return Err("the image's source cannot be asked for".to_owned());
    }
    let quoted = serde_json::to_string(tail).map_err(|e| e.to_string())?;
    Ok(TAKE.replacen("__TAIL__", &quoted, 1))
}

/// `raw` as a tag: one optional leading `#`, lower case, 1 to 40 characters of `[a-z0-9-]`.
pub(crate) fn valid_tag(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    let text = text.strip_prefix('#').unwrap_or(text).to_ascii_lowercase();
    if text.is_empty() || text.len() > MAX_TAG || !text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err(format!(
            "A tag has 1 to {MAX_TAG} characters of a-z, 0-9 and -; \"{}\" is not one.",
            raw.trim().chars().take(MAX_TAG + 1).collect::<String>()
        ));
    }
    Ok(text)
}

/// The automatic tag of a host: `host-` and the host in lower case with every character outside `[a-z0-9-]` as `-`, at most 40
/// characters. Nothing for an empty host.
fn host_tag(host: &str) -> Option<String> {
    if host.is_empty() {
        return None;
    }
    let clean: String =
        host.to_lowercase().chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' { c } else { '-' }).collect();
    Some(format!("host-{clean}").chars().take(MAX_TAG).collect())
}

/// The tags every image of a run gets: the ones typed, the application word when a target was named, and the host's.
pub(crate) fn all_tags(typed: &[String], app_word: &str, host: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in typed.iter().cloned().chain((!app_word.is_empty()).then(|| app_word.to_owned())).chain(host_tag(host)) {
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

/// The file extension of a declared type, from a fixed table; `None` for any other type, `image/svg+xml` included.
pub(crate) fn ext_for(mime: &str) -> Option<&'static str> {
    match base_mime(mime).as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/avif" => Some("avif"),
        _ => None,
    }
}

/// A declared type without its parameters, in lower case.
fn base_mime(mime: &str) -> String {
    mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Whether `bytes` start as the type of `ext` does. Checked for png, jpg, gif and webp; avif is not checked. (SVG is not a kept
/// type: an SVG document can carry script.)
fn magic_ok(ext: &str, bytes: &[u8]) -> bool {
    match ext {
        "png" => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]),
        "jpg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => true,
    }
}

fn max_usize() -> usize {
    usize::try_from(MAX_BYTES).unwrap_or(usize::MAX)
}

/// The bytes the page sent, checked: a type of the table, base64, at most 32 MiB, as many as the page said, starting as the type
/// does. Answers them with the extension.
fn decode_image(data: &str, declared: u64, mime: &str) -> Result<(Vec<u8>, &'static str), Why> {
    let ext = ext_for(mime).ok_or(Why::TypeNotKept)?;
    if declared > MAX_BYTES {
        return Err(Why::TooLarge);
    }
    // 4 characters of base64 are at most 3 bytes: refuse before decoding what could only be over the limit.
    if (data.len() / 4).checked_mul(3).is_none_or(|n| n > max_usize().saturating_add(3)) {
        return Err(Why::TooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|_| Why::BadBytes)?;
    if bytes.len() > max_usize() {
        return Err(Why::TooLarge);
    }
    if u64::try_from(bytes.len()).ok() != Some(declared) {
        return Err(Why::BadBytes);
    }
    if !magic_ok(ext, &bytes) {
        return Err(Why::BadBytes);
    }
    Ok((bytes, ext))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Where an image's file is, relative to the images folder: `<first 2 hex>/<hash>.<ext>`.
pub(crate) fn file_rel(hash: &str, ext: &str) -> String {
    format!("{}/{hash}.{ext}", hash.get(..2).unwrap_or("00"))
}

/// The path of the stored relative name `rel` under `root`: `rel` is split on `/` and each component joined, so the path holds only
/// the platform's separators.
fn file_path(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').filter(|part| !part.is_empty()).fold(root.to_path_buf(), |path, part| path.join(part))
}

/// The folder of the kept images.
fn images_dir() -> PathBuf {
    crate::paths::data(&["pages", "images"])
}

/// Writes `bytes` at `rel` under `root` through a temporary name; nothing is written when a file of that name already has the
/// same length. Answers the path and whether this call created the file: `false` for a file that was there before, even one that
/// had to be rewritten because its length differed.
fn keep_file(root: &Path, rel: &str, bytes: &[u8]) -> Result<(PathBuf, bool), String> {
    let (sub, name) = rel.split_once('/').ok_or("the file name has no folder")?;
    let target = file_path(root, rel);
    let before = std::fs::metadata(&target).ok();
    if before.as_ref().map(std::fs::Metadata::len) == u64::try_from(bytes.len()).ok() {
        return Ok((target, false));
    }
    let path = crate::page_dom::write_kept(&root.join(sub), name, bytes)?;
    Ok((path, before.is_none()))
}

/// What to remove when a run's rows cannot be written: the files this run created (`true`), each once. A file that was there
/// before (`false`) is never in the list; a path this run created and later met again (`false`) is still in it.
fn to_remove(outcomes: &[(PathBuf, bool)]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (path, created) in outcomes {
        if *created && !out.contains(path) {
            out.push(path.clone());
        }
    }
    out
}

/// Removes `paths`; answers how many are gone and how many could not be removed. A file already gone counts as gone.
fn remove_files(paths: &[PathBuf]) -> (usize, usize) {
    let (mut gone, mut stuck) = (0usize, 0usize);
    for path in paths {
        match std::fs::remove_file(path) {
            Ok(()) => gone += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => gone += 1,
            Err(_) => stuck += 1,
        }
    }
    (gone, stuck)
}

/// `base` and what happened to the files this run wrote.
fn removal_sentence(base: &str, gone: usize, stuck: usize) -> String {
    let files = |n: usize| if n == 1 { "file".to_owned() } else { "files".to_owned() };
    match (gone, stuck) {
        (0, 0) => format!("{base} No file had been written in this run."),
        (_, 0) => format!("{base} The {gone} {} written in this run {} removed.", files(gone), if gone == 1 { "was" } else { "were" }),
        _ => format!(
            "{base} Of the {} written in this run, {gone} {} removed and {stuck} could not be removed.",
            gone + stuck,
            if gone == 1 { "was" } else { "were" }
        ),
    }
}

/// The host a page reports, cleaned: lower case, only `[a-z0-9.:-]` (anything else becomes `-`), at most 100 characters, and
/// `unknown-host` when nothing is left.
pub(crate) fn clean_host(host: &str) -> String {
    let clean: String = host
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == ':' || c == '-' { c } else { '-' })
        .take(MAX_HOST)
        .collect();
    if clean.is_empty() {
        UNKNOWN_HOST.to_owned()
    } else {
        clean
    }
}

/// The path a page reports, cleaned: printable ASCII only (no control characters), at most 200 characters.
fn clean_path(path: &str) -> String {
    path.chars().filter(|c| (' '..='~').contains(c)).take(MAX_PATH).collect()
}

/// The `alt` a page reports, cleaned: no control characters, at most 120 characters.
fn clean_alt(alt: &str) -> String {
    alt.chars().filter(|c| !c.is_control()).take(MAX_ALT).collect()
}

/// Whether a run's reply must say the collection may be incomplete: the last allowed pass ran to its end and still took a picture
/// new to the run. A pass before the last one, a last pass that took nothing new, and a run cut short by a limit or an error
/// (which says so in its own note) do not.
fn may_be_incomplete(pass: u32, stopped: bool, new_in_pass: bool) -> bool {
    pass == MAX_PASSES && !stopped && new_in_pass
}

/// One image of the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImageRow {
    pub(crate) hash: String,
    pub(crate) app: String,
    pub(crate) host: String,
    pub(crate) path: String,
    pub(crate) position: i64,
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) mime: String,
    pub(crate) bytes: i64,
    pub(crate) alt: String,
    pub(crate) file: String,
    pub(crate) taken_at: i64,
}

/// A row of the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) hash: String,
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) bytes: i64,
    pub(crate) mime: String,
    pub(crate) taken_at: i64,
    pub(crate) tags: Vec<String>,
}

/// What a hash prefix found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) hash: String,
    pub(crate) file: String,
}

/// Adds `row` unless its hash is already there (the first row is kept). Answers whether it was added.
pub(crate) fn insert_image(conn: &Connection, row: &ImageRow) -> Result<bool, String> {
    let changed = conn
        .execute(
            "INSERT OR IGNORE INTO page_image(hash, app, host, path, position, width, height, mime, bytes, alt, file, taken_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                row.hash,
                row.app,
                row.host,
                row.path,
                row.position,
                row.width,
                row.height,
                row.mime,
                row.bytes,
                row.alt,
                row.file,
                row.taken_at
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(changed == 1)
}

/// Adds `tags` to the image `hash` when it exists; a tag it already has is left as it is.
pub(crate) fn add_tags(conn: &Connection, hash: &str, tags: &[String]) -> Result<(), String> {
    for tag in tags {
        conn.execute("INSERT OR IGNORE INTO page_image_tag(hash, tag) SELECT hash, ?2 FROM page_image WHERE hash = ?1", params![hash, tag])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The newest `limit` images that have application `app` (when given) and every tag of `tags`.
pub(crate) fn list_images(conn: &Connection, app: Option<&str>, tags: &[String], limit: u32) -> Result<Vec<Listed>, String> {
    let mut sql = "SELECT hash, width, height, bytes, mime, taken_at FROM page_image WHERE 1 = 1".to_owned();
    let mut values: Vec<String> = Vec::new();
    if let Some(app) = app {
        sql.push_str(" AND app = ?");
        values.push(app.to_owned());
    }
    for tag in tags {
        sql.push_str(" AND hash IN (SELECT hash FROM page_image_tag WHERE tag = ?)");
        values.push(tag.clone());
    }
    sql.push_str(&format!(" ORDER BY taken_at DESC, rowid DESC LIMIT {limit}"));
    let mut statement = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), |r| {
            Ok(Listed {
                hash: r.get(0)?,
                width: r.get(1)?,
                height: r.get(2)?,
                bytes: r.get(3)?,
                mime: r.get(4)?,
                taken_at: r.get(5)?,
                tags: Vec::new(),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut tag_statement = conn.prepare("SELECT tag FROM page_image_tag WHERE hash = ?1 ORDER BY tag").map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        row.tags = tag_statement
            .query_map(params![row.hash], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        out.push(row);
    }
    Ok(out)
}

/// The images whose hash starts with `prefix` (lower-case hex, checked by [`valid_prefix`]), at most 100.
pub(crate) fn find_prefix(conn: &Connection, prefix: &str) -> Result<Vec<Found>, String> {
    let mut statement =
        conn.prepare("SELECT hash, file FROM page_image WHERE hash LIKE ?1 || '%' ORDER BY hash LIMIT 100").map_err(|e| e.to_string())?;
    let found = statement
        .query_map(params![prefix], |r| Ok(Found { hash: r.get(0)?, file: r.get(1)? }))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string());
    found
}

/// `text` as a hash prefix: at least 6 and at most 64 hex characters, lower-cased.
pub(crate) fn valid_prefix(text: &str) -> Result<String, String> {
    let prefix = text.trim().to_ascii_lowercase();
    if prefix.len() < MIN_PREFIX || prefix.len() > 64 || !prefix.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(format!("Give at least {MIN_PREFIX} hexadecimal characters of the image's hash (as /images lists them)."));
    }
    Ok(prefix)
}

/// What one scan of the page gave.
#[derive(Debug, PartialEq, Eq)]
struct Scan {
    height: u64,
    host: String,
    path: String,
    tails: Vec<String>,
    /// Entries of the page's list that were not what was asked for.
    malformed: usize,
    /// How many `<img>` in view had no size yet after the page's wait (a count only).
    pending: usize,
}

/// The `value` of a page's answer, or why there is none.
pub(crate) fn answer_value(answer: &Value) -> Result<&Value, String> {
    if answer.get("error").is_some() {
        return Err("the page did not answer".to_owned());
    }
    answer.get("value").ok_or_else(|| "the page did not answer".to_owned())
}

fn parse_scan(value: &Value) -> Result<Scan, String> {
    let height = value.get("height").and_then(Value::as_u64).ok_or("the page reported no usable height")?;
    if height > MAX_HEIGHT {
        return Err(format!("the page reported a height over the limit of {MAX_HEIGHT} px"));
    }
    let list = value.get("images").and_then(Value::as_array).ok_or("the page sent no list of images")?;
    let mut tails = Vec::new();
    let mut malformed = 0usize;
    for entry in list.iter().take(MAX_LISTED) {
        match entry.get("src_tail").and_then(Value::as_str) {
            Some(tail) if valid_src_tail(tail) => tails.push(tail.to_owned()),
            _ => malformed = malformed.saturating_add(1),
        }
    }
    Ok(Scan {
        height,
        host: clean_host(value.get("host").and_then(Value::as_str).unwrap_or("")),
        path: clean_path(value.get("path").and_then(Value::as_str).unwrap_or("")),
        tails,
        malformed,
        pending: value.get("pending").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
    })
}

/// What [`TAKE`] answered, decoded and checked.
#[derive(Debug)]
struct Taken {
    bytes: Vec<u8>,
    ext: &'static str,
    mime: String,
    width: i64,
    height: i64,
    alt: String,
}

fn positive(value: &Value, key: &str) -> Result<i64, Why> {
    let n = value.get(key).and_then(Value::as_u64).filter(|n| *n > 0).ok_or(Why::BadBytes)?;
    i64::try_from(n).map_err(|_| Why::BadBytes)
}

/// [`TAKE`]'s answer as a [`Taken`]. The page's `error` text is only matched against the words [`TAKE`] itself writes, never kept.
fn parse_taken(value: &Value) -> Result<Taken, Why> {
    if let Some(error) = value.get("error") {
        return Err(match error.as_str() {
            Some("not found") => Why::NotFound,
            Some("too large") => Why::TooLarge,
            _ => Why::FetchFailed,
        });
    }
    let mime = value.get("type").and_then(Value::as_str).unwrap_or("");
    let declared = value.get("bytes").and_then(Value::as_u64).ok_or(Why::BadBytes)?;
    let data = value.get("data").and_then(Value::as_str).ok_or(Why::BadBytes)?;
    let (bytes, ext) = decode_image(data, declared, mime)?;
    Ok(Taken {
        bytes,
        ext,
        mime: base_mime(mime),
        width: positive(value, "w")?,
        height: positive(value, "h")?,
        alt: clean_alt(value.get("alt").and_then(Value::as_str).unwrap_or("")),
    })
}

/// What `/tab images` was asked: the target word (an application, with its account when given) and the tags typed.
fn parse_collect(args: &str) -> Result<(Option<String>, Vec<String>), String> {
    let mut target: Option<String> = None;
    let mut tags: Vec<String> = Vec::new();
    for word in args.split_whitespace() {
        if let Some(app) = word.strip_prefix('@') {
            if target.is_some() {
                return Err(COLLECT_USAGE.to_owned());
            }
            valid_tag(app.split(':').next().unwrap_or(""))?;
            target = Some(app.to_owned());
        } else if word.starts_with('#') {
            let tag = valid_tag(word)?;
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        } else {
            return Err(COLLECT_USAGE.to_owned());
        }
    }
    Ok((target, tags))
}

/// What `/images` was asked.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    List { app: Option<String>, tags: Vec<String> },
    File(String),
    Tag(String, Vec<String>),
}

fn parse_images(args: &str) -> Result<Action, String> {
    let words: Vec<&str> = args.split_whitespace().collect();
    match words.first().map(|w| w.to_ascii_lowercase()).as_deref() {
        Some("file") => match words.as_slice() {
            [_, prefix] => Ok(Action::File(valid_prefix(prefix)?)),
            _ => Err(IMAGES_USAGE.to_owned()),
        },
        Some("tag") => {
            if words.len() < 3 {
                return Err(IMAGES_USAGE.to_owned());
            }
            let prefix = valid_prefix(words[1])?;
            let mut tags = Vec::new();
            for word in &words[2..] {
                let tag = valid_tag(word)?;
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
            Ok(Action::Tag(prefix, tags))
        }
        _ => {
            let mut app: Option<String> = None;
            let mut tags = Vec::new();
            for word in words {
                if let Some(name) = word.strip_prefix('@') {
                    if app.is_some() {
                        return Err(IMAGES_USAGE.to_owned());
                    }
                    app = Some(valid_tag(name)?);
                } else if word.starts_with('#') {
                    let tag = valid_tag(word)?;
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                } else {
                    return Err(IMAGES_USAGE.to_owned());
                }
            }
            Ok(Action::List { app, tags })
        }
    }
}

fn hash8(hash: &str) -> &str {
    hash.get(..8).unwrap_or(hash)
}

#[allow(clippy::cast_precision_loss)]
fn human_size(bytes: i64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / 1_048_576.0)
    }
}

fn day(taken_at: i64, offset: FixedOffset) -> String {
    DateTime::<Utc>::from_timestamp(taken_at, 0)
        .map_or_else(|| "?".to_owned(), |at| at.with_timezone(&offset).format("%Y-%m-%d").to_string())
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        "image"
    } else {
        "images"
    }
}

/// Why one image was not kept: a fixed set of words decided here; the page's own text is never echoed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    PageDidNotAnswer,
    NotFound,
    FetchFailed,
    TypeNotKept,
    TooLarge,
    BadBytes,
    FileNotKept,
    Malformed,
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Self::PageDidNotAnswer => "page did not answer",
            Self::NotFound => "image gone from the page",
            Self::FetchFailed => "fetch failed",
            Self::TypeNotKept => "type not kept",
            Self::TooLarge => "over 32 MiB",
            Self::BadBytes => "bytes not as declared",
            Self::FileNotKept => "file not written",
            Self::Malformed => "unusable source",
        }
    }
}

/// `0 refused`, or `refused 5: 3 fetch failed, 2 type not kept`.
fn refused_text(refused: &[(Why, usize)]) -> String {
    let total: usize = refused.iter().map(|(_, n)| *n).sum();
    if total == 0 {
        return "0 refused".to_owned();
    }
    let parts: Vec<String> = refused.iter().map(|(why, n)| format!("{n} {}", why.words())).collect();
    format!("refused {total}: {}", parts.join(", "))
}

/// The counts of one run. `new` and `already` count distinct pictures (hashes); `repeated` counts the sources that pointed to a
/// picture already taken in this run.
struct Outcome<'a> {
    host: &'a str,
    new: usize,
    already: usize,
    repeated: usize,
    refused: &'a [(Why, usize)],
    passes: u32,
    incomplete: bool,
    pending: usize,
    tags: &'a [String],
    note: Option<&'a str>,
}

/// The collect reply: the counts, the folder and the tags, then up to 6 lines `hash8  WxH  size  mime`, one per picture. No alt
/// text, no page path.
fn sentence(o: &Outcome<'_>, folder: &Path, rows: &[ImageRow]) -> String {
    let kept = o.new.saturating_add(o.already);
    let host = if o.host.is_empty() { "the page" } else { o.host };
    let mut first = format!(
        "Collected {kept} {} from {host} ({} new, {} already kept, {}) in {}. Tags: {}. Passes made: {}.",
        plural(kept),
        o.new,
        o.already,
        refused_text(o.refused),
        folder.display(),
        if o.tags.is_empty() { "none".to_owned() } else { o.tags.join(", ") },
        o.passes
    );
    if o.repeated > 0 {
        let (noun, verb) = if o.repeated == 1 { ("source", "pointed") } else { ("sources", "pointed") };
        first.push_str(&format!(" {} {noun} {verb} to a picture already taken in this run.", o.repeated));
    }
    if o.incomplete {
        first.push_str(" The last allowed pass still found a new image, so the collection may be incomplete.");
    }
    if o.pending > 0 {
        first.push_str(&format!(" {} {} were still loading when last scanned.", o.pending, plural(o.pending)));
    }
    if let Some(note) = o.note {
        first.push(' ');
        first.push_str(note);
    }
    let mut lines = vec![first];
    for row in rows.iter().take(SHOWN) {
        lines.push(format!("{}  {}x{}  {}  {}", hash8(&row.hash), row.width, row.height, human_size(row.bytes), row.mime));
    }
    lines.join("\n")
}

/// The `/images` listing.
fn list_text(rows: &[Listed], offset: FixedOffset) -> String {
    if rows.is_empty() {
        return "No kept image matches. /tab images collects the images of a page.".to_owned();
    }
    let mut lines = vec![format!("Kept images, newest first ({}):", rows.len())];
    for r in rows {
        let tags = if r.tags.is_empty() { "-".to_owned() } else { r.tags.join(",") };
        lines.push(format!(
            "{}  {}x{}  {}  {}  {}  {tags}",
            hash8(&r.hash),
            r.width,
            r.height,
            human_size(r.bytes),
            r.mime,
            day(r.taken_at, offset)
        ));
    }
    lines.join("\n")
}

/// One image of the page: asks the page for it, checks it, keeps its file and answers its row. Every file it kept or found is
/// added to `written` with whether this call created it.
#[allow(clippy::too_many_arguments)]
fn take_one(
    view: &tauri::Webview,
    tail: &str,
    root: &Path,
    app_word: &str,
    host: &str,
    path: &str,
    position: usize,
    written: &mut Vec<(PathBuf, bool)>,
) -> Result<ImageRow, Why> {
    let expression = take_expression(tail).map_err(|_| Why::Malformed)?;
    let answer = crate::tabs::run_in(view, &expression).map_err(|_| Why::PageDidNotAnswer)?;
    let taken = parse_taken(answer_value(&answer).map_err(|_| Why::PageDidNotAnswer)?)?;
    let hash = sha256_hex(&taken.bytes);
    let file = file_rel(&hash, taken.ext);
    written.push(keep_file(root, &file, &taken.bytes).map_err(|_| Why::FileNotKept)?);
    Ok(ImageRow {
        hash,
        app: app_word.to_owned(),
        host: host.to_owned(),
        path: path.to_owned(),
        position: i64::try_from(position).map_err(|_| Why::BadBytes)?,
        width: taken.width,
        height: taken.height,
        mime: taken.mime,
        bytes: i64::try_from(taken.bytes.len()).map_err(|_| Why::BadBytes)?,
        alt: taken.alt,
        file,
        taken_at: Utc::now().timestamp(),
    })
}

/// Writes the rows and their tags in one transaction of the shell's broker. Answers how many rows were new.
fn record(broker: &Broker, rows: &[ImageRow], tags: &[String], at: &str) -> Result<usize, String> {
    broker.shell_write(crate::app_state::DOMAIN, &format!("images-{at}"), KEPT, |conn| {
        let mut new = 0usize;
        for row in rows {
            if insert_image(conn, row)? {
                new += 1;
            }
            add_tags(conn, &row.hash, tags)?;
        }
        Ok((new, u64::try_from(rows.len()).unwrap_or(u64::MAX)))
    })
}

/// The walk: whole passes of scan, take, move down, until a pass takes no picture new to this run; then the database. Blocking.
fn collect(app: &AppHandle, view: &tauri::Webview, app_word: &str, typed: &[String]) -> Result<String, String> {
    let root = images_dir();
    // Sources whose picture is kept in this run (not asked for again), and the order each source was first met in.
    let mut done: HashSet<String> = HashSet::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    // Sources whose last try was refused, with why: a later pass tries them again.
    let mut failed: HashMap<String, Why> = HashMap::new();
    let mut hashes: HashSet<String> = HashSet::new();
    let mut rows: Vec<ImageRow> = Vec::new();
    let mut repeated = 0usize;
    let (mut host, mut path) = (String::new(), String::new());
    let mut notes: Vec<String> = Vec::new();
    let mut written: Vec<(PathBuf, bool)> = Vec::new();
    let (mut passes, mut total_steps, mut incomplete) = (0u32, 0u32, false);
    let (mut malformed, mut pending) = (0usize, 0usize);
    let mut stop = false;
    for pass in 1..=MAX_PASSES {
        passes = pass;
        let mut new_in_pass = false;
        let mut tried_in_pass: HashSet<String> = HashSet::new();
        let (mut pass_malformed, mut pass_pending) = (0usize, 0usize);
        let (mut y, mut steps) = (0u64, 0u32);
        // A pass cut at its own step limit did not reach the end of the page: its note says so, and the sentence about
        // a last pass that ran to its end is not added on top of it.
        let mut pass_cut = false;
        'walk: loop {
            if steps >= MAX_STEPS {
                notes.push(format!(
                    "A pass stopped at its limit of {MAX_STEPS} steps before the end of the page, so the collection may be incomplete."
                ));
                pass_cut = true;
                break;
            }
            if total_steps >= MAX_TOTAL_STEPS {
                notes.push(format!("The run stopped at its limit of {MAX_TOTAL_STEPS} steps."));
                stop = true;
                break;
            }
            steps += 1;
            total_steps += 1;
            let scanned = crate::tabs::run_in(view, &scan_expression(y)).and_then(|a| answer_value(&a).and_then(parse_scan));
            let scan = match scanned {
                Ok(scan) => scan,
                Err(e) => {
                    notes.push(format!("The walk stopped at {y} px: {}.", e.trim_end_matches('.')));
                    stop = true;
                    break;
                }
            };
            if host.is_empty() {
                host = scan.host.clone();
                path = scan.path.clone();
            }
            pass_malformed = pass_malformed.max(scan.malformed);
            pass_pending = pass_pending.max(scan.pending);
            for tail in &scan.tails {
                if done.contains(tail) || !tried_in_pass.insert(tail.clone()) {
                    continue;
                }
                if !positions.contains_key(tail) && positions.len() >= MAX_IMAGES {
                    notes.push(format!("The run stopped at its limit of {MAX_IMAGES} images."));
                    stop = true;
                    break 'walk;
                }
                let next = positions.len();
                let position = *positions.entry(tail.clone()).or_insert(next);
                match take_one(view, tail, &root, app_word, &host, &path, position, &mut written) {
                    Ok(row) => {
                        failed.remove(tail);
                        done.insert(tail.clone());
                        if hashes.insert(row.hash.clone()) {
                            new_in_pass = true;
                            rows.push(row);
                        } else {
                            repeated += 1;
                        }
                    }
                    Err(why) => {
                        failed.insert(tail.clone(), why);
                    }
                }
            }
            y = match y.checked_add(STEP) {
                Some(next) if next <= scan.height => next,
                _ => break,
            };
        }
        malformed = malformed.max(pass_malformed);
        pending = pass_pending;
        if stop || !new_in_pass {
            break;
        }
        incomplete = may_be_incomplete(pass, stop || pass_cut, new_in_pass);
    }
    notes.dedup();
    let mut reasons: BTreeMap<Why, usize> = BTreeMap::new();
    for why in failed.values() {
        *reasons.entry(*why).or_insert(0) += 1;
    }
    if malformed > 0 {
        *reasons.entry(Why::Malformed).or_insert(0) += malformed;
    }
    let mut refused: Vec<(Why, usize)> = reasons.into_iter().collect();
    refused.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let tags = all_tags(typed, app_word, &host);
    let undo = |base: &str| {
        let (gone, stuck) = remove_files(&to_remove(&written));
        removal_sentence(base, gone, stuck)
    };
    let Some(broker) = app.try_state::<Arc<Broker>>() else {
        return Err(undo("The database is not available; no row was made."));
    };
    let new = record(&broker, &rows, &tags, &crate::app_state::stamp_now())
        .map_err(|e| undo(&format!("The database refused the rows: {e}.", e = e.trim_end_matches('.'))))?;
    let already = rows.len().saturating_sub(new);
    let note = notes.join(" ");
    let outcome = Outcome {
        host: &host,
        new,
        already,
        repeated,
        refused: &refused,
        passes,
        incomplete,
        pending,
        tags: &tags,
        note: if note.is_empty() { None } else { Some(&note) },
    };
    Ok(sentence(&outcome, &root, &rows))
}

/// `/tab images [@<app>] [#tag ...]`: collects the images of the live page of the active tab, or of the application's tab.
#[tauri::command]
pub(crate) async fn tab_images(args: String, app: AppHandle) -> Result<String, String> {
    let (target, typed) = parse_collect(&args)?;
    let app_word = match &target {
        Some(word) => valid_tag(word.split(':').next().unwrap_or(""))?,
        None => String::new(),
    };
    let view = crate::tabs::page_for(&app, target.as_deref()).await?;
    tauri::async_runtime::spawn_blocking(move || collect(&app, &view, &app_word, &typed)).await.map_err(|e| e.to_string())?
}

fn run_action(broker: &Broker, action: &Action, offset: FixedOffset) -> Result<String, String> {
    match action {
        Action::List { app, tags } => {
            let rows = broker.shell_read(crate::app_state::DOMAIN, |c| list_images(c, app.as_deref(), tags, LIST_LIMIT))?;
            Ok(list_text(&rows, offset))
        }
        Action::File(prefix) => {
            let found = broker.shell_read(crate::app_state::DOMAIN, |c| find_prefix(c, prefix))?;
            match found.as_slice() {
                [] => Ok(format!("No kept image has a hash starting with {prefix}.")),
                [one] => {
                    let path = file_path(&images_dir(), &one.file);
                    match std::fs::metadata(&path) {
                        Ok(meta) if meta.is_file() => Ok(format!("{} ({} bytes)", path.display(), meta.len())),
                        _ => Ok(format!("The database holds image {} but its file is not at {}.", hash8(&one.hash), path.display())),
                    }
                }
                many => Ok(format!("{} images start with {prefix}; give more characters.", many.len())),
            }
        }
        Action::Tag(prefix, tags) => {
            let found = broker.shell_read(crate::app_state::DOMAIN, |c| find_prefix(c, prefix))?;
            match found.as_slice() {
                [] => Ok(format!("No kept image has a hash starting with {prefix}.")),
                [one] => {
                    let at = crate::app_state::stamp_now();
                    broker.shell_write(crate::app_state::DOMAIN, &format!("images-{at}"), TAGGED, |conn| {
                        add_tags(conn, &one.hash, tags)?;
                        Ok(((), u64::try_from(tags.len()).unwrap_or(u64::MAX)))
                    })?;
                    Ok(format!("Tagged {} with {}.", hash8(&one.hash), tags.join(", ")))
                }
                many => Ok(format!("{} images start with {prefix}; give more characters.", many.len())),
            }
        }
    }
}

/// `/images [#tag ...] [@app]`, `/images file <hash-prefix>`, `/images tag <hash-prefix> #tag [#tag ...]`.
#[tauri::command]
pub(crate) async fn images_run(args: String, app: AppHandle) -> Result<String, String> {
    let action = parse_images(&args)?;
    let offset = *chrono::Local::now().offset();
    crate::app_state::blocking(app, move |broker| run_action(broker, &action, offset)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for batch in crate::app_state::MIGRATIONS {
            conn.execute_batch(batch).unwrap();
        }
        conn
    }

    fn row(hash: &str, app: &str, taken_at: i64) -> ImageRow {
        ImageRow {
            hash: hash.to_owned(),
            app: app.to_owned(),
            host: "chatgpt.com".to_owned(),
            path: "/c/x".to_owned(),
            position: 0,
            width: 1536,
            height: 1024,
            mime: "image/png".to_owned(),
            bytes: 1_806_444,
            alt: String::new(),
            file: file_rel(hash, "png"),
            taken_at,
        }
    }

    fn tags(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn tags_are_folded_and_checked() {
        assert_eq!(valid_tag("#Chatgpt-2").unwrap(), "chatgpt-2");
        assert_eq!(valid_tag("  logo ").unwrap(), "logo");
        assert!(valid_tag(&"a".repeat(40)).is_ok());
        assert!(valid_tag(&"a".repeat(41)).is_err());
        assert!(valid_tag("").is_err());
        assert!(valid_tag("#").is_err());
        for bad in ["a b", "a_b", "a.b", "caf\u{e9}", "#a#b"] {
            assert!(valid_tag(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_source_tail_cannot_break_out_of_the_string() {
        assert!(valid_src_tail("abcd-1234/x.png?x=1&y=2"));
        assert!(valid_src_tail(&"a".repeat(48)));
        assert!(!valid_src_tail(&"a".repeat(49)));
        assert!(!valid_src_tail(""));
        assert!(!valid_src_tail("a\"b"));
        assert!(!valid_src_tail("a\\b"));
        assert!(!valid_src_tail("a b"));
        assert!(!valid_src_tail("a\nb"));
        assert!(take_expression("a\"b").is_err());
        let ok = take_expression("blob:abc-1").unwrap();
        assert!(ok.contains("const tail=\"blob:abc-1\";") && !ok.contains("__TAIL__"));
    }

    #[test]
    fn the_expressions_carry_their_numbers() {
        assert!(scan_expression(1400).contains("const y=1400;") && !scan_expression(0).contains("__Y__"));
        assert!(SCAN.contains(&format!(">={MIN_SIDE}")));
        assert!(TAKE.contains(&MAX_BYTES.to_string()));
        assert!(SCAN.contains(&format!("slice(0,{MAX_LISTED})")));
        assert!(SCAN.contains(&format!("slice(0,{MAX_ALT})")) && TAKE.contains(&format!("slice(0,{MAX_ALT})")));
    }

    #[test]
    fn a_scan_reads_at_most_400_entries_and_refuses_an_absurd_height() {
        let entries: Vec<Value> = (0..401).map(|n| serde_json::json!({"src_tail": format!("a/{n}")})).collect();
        let scan = parse_scan(&serde_json::json!({"height": 10, "images": entries})).unwrap();
        assert_eq!(scan.tails.len() + scan.malformed, 400);
        assert_eq!(scan.tails.last().map(String::as_str), Some("a/399"));
        assert!(parse_scan(&serde_json::json!({"height": MAX_HEIGHT, "images": []})).is_ok());
        let over = parse_scan(&serde_json::json!({"height": MAX_HEIGHT + 1, "images": []})).unwrap_err();
        assert!(over.contains("over the limit"), "{over}");
    }

    #[test]
    fn what_the_page_says_about_itself_is_cleaned() {
        assert_eq!(clean_host("Chat GPT.com\n\"x\":8080"), "chat-gpt.com--x-:8080");
        assert_eq!(clean_host("caf\u{e9}.com"), "caf-.com");
        assert_eq!(clean_host(""), "unknown-host");
        assert_eq!(clean_host(&"A".repeat(300)), "a".repeat(100));
        assert_eq!(clean_path("/c/a b\tc\u{e9}\n/d?x=\"1\""), "/c/a bc/d?x=\"1\"");
        assert_eq!(clean_path(&"x".repeat(300)).len(), 200);
        assert_eq!(clean_alt("a\u{7}b\nc\u{e9}\r"), "abc\u{e9}");
        assert_eq!(clean_alt(&"\u{e9}".repeat(300)).chars().count(), 120);
        let scan = parse_scan(&serde_json::json!({"height": 1, "host": "Evil Host\n", "path": "/a\n", "images": []})).unwrap();
        assert_eq!((scan.host.as_str(), scan.path.as_str()), ("evil-host-", "/a"));
        let taken =
            parse_taken(&serde_json::json!({"type": "image/png", "bytes": PNG.len(), "w": 4, "h": 3, "data": b64(PNG), "alt": "x\ny"}))
                .unwrap();
        assert_eq!(taken.alt, "xy");
    }

    #[test]
    fn only_the_files_this_run_created_are_removed() {
        let outcomes = vec![
            (PathBuf::from("a"), true),
            (PathBuf::from("b"), false),
            (PathBuf::from("a"), false),
            (PathBuf::from("c"), true),
            (PathBuf::from("c"), true),
        ];
        assert_eq!(to_remove(&outcomes), [PathBuf::from("a"), PathBuf::from("c")]);
        assert!(to_remove(&[]).is_empty());
        assert_eq!(removal_sentence("No row.", 3, 0), "No row. The 3 files written in this run were removed.");
        assert_eq!(removal_sentence("No row.", 1, 0), "No row. The 1 file written in this run was removed.");
        assert_eq!(removal_sentence("No row.", 0, 0), "No row. No file had been written in this run.");
        assert_eq!(removal_sentence("No row.", 2, 1), "No row. Of the 3 written in this run, 2 were removed and 1 could not be removed.");
    }

    #[test]
    fn a_file_that_was_there_before_is_not_removed() {
        let dir = std::env::temp_dir().join(format!("casement-images-undo-{}", std::process::id()));
        let old_rel = file_rel(&sha256_hex(b"old"), "png");
        let new_rel = file_rel(&sha256_hex(b"new"), "png");
        let (old_path, old_created) = keep_file(&dir, &old_rel, b"old").unwrap();
        assert!(old_created);
        // A second run: the old file is met again, the new one is created.
        let met = keep_file(&dir, &old_rel, b"old").unwrap();
        let made = keep_file(&dir, &new_rel, b"new").unwrap();
        assert_eq!((met.1, made.1), (false, true));
        let (gone, stuck) = remove_files(&to_remove(&[met, made.clone()]));
        assert_eq!((gone, stuck), (1, 0));
        assert!(old_path.is_file(), "the file from before stays");
        assert!(!made.0.exists());
        assert_eq!(remove_files(&[made.0]), (1, 0), "a file already gone counts as gone");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_incomplete_warning_is_for_a_last_pass_that_took_something_new() {
        assert!(may_be_incomplete(MAX_PASSES, false, true));
        assert!(!may_be_incomplete(MAX_PASSES, false, false), "a fifth pass with nothing new is complete");
        assert!(!may_be_incomplete(MAX_PASSES - 1, false, true), "a pass before the last has another after it");
        assert!(!may_be_incomplete(MAX_PASSES, true, true), "a run cut short says so in its own note");
        assert!(!may_be_incomplete(1, false, false));
    }

    #[test]
    fn the_extension_table_and_the_magic_bytes() {
        for (mime, ext) in [
            ("image/png", "png"),
            ("image/jpeg", "jpg"),
            ("image/webp", "webp"),
            ("image/gif", "gif"),
            ("image/avif", "avif"),
            ("IMAGE/PNG; charset=x", "png"),
        ] {
            assert_eq!(ext_for(mime), Some(ext), "{mime}");
        }
        assert_eq!(ext_for("image/bmp"), None);
        assert_eq!(ext_for("image/svg+xml"), None, "an SVG document can carry script");
        assert_eq!(decode_image(&b64(b"<svg onload=x>"), 14, "image/svg+xml").unwrap_err(), Why::TypeNotKept);
        assert_eq!(ext_for(""), None);
        assert_eq!(decode_image(&b64(PNG), PNG.len() as u64, "image/png").unwrap(), (PNG.to_vec(), "png"));
        assert_eq!(decode_image(&b64(PNG), PNG.len() as u64, "image/jpeg").unwrap_err(), Why::BadBytes);
        assert_eq!(decode_image(&b64(PNG), PNG.len() as u64, "image/bmp").unwrap_err(), Why::TypeNotKept);
        assert_eq!(decode_image(&b64(PNG), PNG.len() as u64 + 1, "image/png").unwrap_err(), Why::BadBytes);
        assert_eq!(decode_image("***", 3, "image/png").unwrap_err(), Why::BadBytes);
        assert!(magic_ok("jpg", &[0xff, 0xd8, 0xff, 0xe0]));
        assert!(magic_ok("gif", b"GIF89a.."));
        assert!(magic_ok("webp", b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!magic_ok("webp", b"RIFF\0\0\0\0WAVEfmt "));
        assert!(magic_ok("avif", b"anything"), "avif is not checked");
    }

    #[test]
    fn the_size_limit_is_exact() {
        let mut at_limit = vec![0u8; usize::try_from(MAX_BYTES).unwrap()];
        at_limit[..PNG.len()].copy_from_slice(PNG);
        assert_eq!(decode_image(&b64(&at_limit), MAX_BYTES, "image/png").unwrap().0.len(), at_limit.len());
        at_limit.push(0);
        assert_eq!(decode_image(&b64(&at_limit), MAX_BYTES + 1, "image/png").unwrap_err(), Why::TooLarge);
        assert_eq!(decode_image(&b64(&at_limit), MAX_BYTES, "image/png").unwrap_err(), Why::TooLarge);
    }

    #[test]
    fn the_path_uses_the_platforms_separators_only() {
        let hash = "ab".to_owned() + &"c".repeat(62);
        let rel = file_rel(&hash, "png");
        let root = Path::new("base").join("pages").join("images");
        let path = file_path(&root, &rel);
        assert_eq!(path, root.join("ab").join(format!("{hash}.png")));
        let shown = path.display().to_string();
        let foreign = if std::path::MAIN_SEPARATOR == '/' { '\\' } else { '/' };
        assert!(!shown.contains(foreign), "{shown}");
        assert_eq!(path.components().count(), root.components().count() + 2);
    }

    #[test]
    fn the_file_of_a_hash() {
        let hash = "ab".to_owned() + &"c".repeat(62);
        assert_eq!(file_rel(&hash, "png"), format!("ab/{hash}.png"));
        assert_eq!(file_rel("", "png"), "00/.png");
    }

    #[test]
    fn a_file_is_written_once_through_a_temporary_name() {
        let dir = std::env::temp_dir().join(format!("casement-images-{}", std::process::id()));
        let rel = file_rel(&sha256_hex(b"abc"), "png");
        let (path, created) = keep_file(&dir, &rel, b"abc").unwrap();
        assert!(created);
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        assert!(!path.with_extension("png.part").exists());
        assert_eq!(keep_file(&dir, &rel, b"abc").unwrap(), (path, false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_automatic_tags() {
        assert_eq!(host_tag("chatgpt.com").unwrap(), "host-chatgpt-com");
        assert_eq!(host_tag("Localhost:8080").unwrap(), "host-localhost-8080");
        assert_eq!(host_tag(""), None);
        assert_eq!(host_tag(&"a".repeat(80)).unwrap().len(), 40);
        assert_eq!(all_tags(&tags(&["logo", "chatgpt"]), "chatgpt", "chatgpt.com"), tags(&["logo", "chatgpt", "host-chatgpt-com"]));
        assert_eq!(all_tags(&[], "", "x.org"), tags(&["host-x-org"]));
    }

    #[test]
    fn the_words_of_the_commands() {
        assert_eq!(parse_collect("").unwrap(), (None, vec![]));
        assert_eq!(parse_collect("@ChatGPT:work #A #a #b").unwrap(), (Some("ChatGPT:work".to_owned()), tags(&["a", "b"])));
        assert!(parse_collect("@a @b").is_err());
        assert!(parse_collect("loose").is_err());
        assert!(parse_collect("@").is_err());
        assert_eq!(parse_images("").unwrap(), Action::List { app: None, tags: vec![] });
        assert_eq!(parse_images("#Logo @chatgpt").unwrap(), Action::List { app: Some("chatgpt".to_owned()), tags: tags(&["logo"]) });
        assert_eq!(parse_images("file ABCDEF").unwrap(), Action::File("abcdef".to_owned()));
        assert!(parse_images("file abc").is_err());
        assert!(parse_images("file").is_err());
        assert_eq!(parse_images("tag abcdef #x y").unwrap(), Action::Tag("abcdef".to_owned(), tags(&["x", "y"])));
        assert!(parse_images("tag abcdef").is_err());
        assert!(parse_images("tag xyzxyz #a").is_err());
        assert!(parse_images("whatever").is_err());
    }

    #[test]
    fn a_nonsense_page_gives_a_sentence_not_a_panic() {
        assert!(parse_scan(&serde_json::json!({"height": -5, "images": []})).is_err());
        assert!(parse_scan(&serde_json::json!({"height": 1.5e30, "images": []})).is_err());
        assert!(parse_scan(&serde_json::json!({"height": 10})).is_err());
        let scan =
            parse_scan(&serde_json::json!({"height": 10, "host": "h", "images": [{"src_tail": "ok/1"}, {"src_tail": "no\"pe"}, {}, 7]}))
                .unwrap();
        assert_eq!((scan.tails, scan.malformed, scan.pending), (tags(&["ok/1"]), 3, 0));
        assert_eq!(parse_scan(&serde_json::json!({"height": 10, "images": [], "pending": 4})).unwrap().pending, 4);
        let good = |extra: Value| {
            let mut v = serde_json::json!({"type": "image/png", "bytes": PNG.len(), "w": 4, "h": 3, "data": b64(PNG)});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };
        assert!(parse_taken(&good(serde_json::json!({}))).is_ok());
        assert_eq!(parse_taken(&good(serde_json::json!({"w": 0}))).unwrap_err(), Why::BadBytes);
        assert_eq!(parse_taken(&good(serde_json::json!({"h": u64::MAX}))).unwrap_err(), Why::BadBytes);
        assert_eq!(parse_taken(&good(serde_json::json!({"bytes": u64::MAX}))).unwrap_err(), Why::TooLarge);
        assert_eq!(parse_taken(&good(serde_json::json!({"bytes": -1}))).unwrap_err(), Why::BadBytes);
        assert_eq!(parse_taken(&serde_json::json!({"error": "fetch 403"})).unwrap_err(), Why::FetchFailed);
        assert_eq!(parse_taken(&serde_json::json!({"error": "fetch failed"})).unwrap_err(), Why::FetchFailed);
        assert_eq!(parse_taken(&serde_json::json!({"error": "not found"})).unwrap_err(), Why::NotFound);
        assert_eq!(parse_taken(&serde_json::json!({"error": "too large", "bytes": 1})).unwrap_err(), Why::TooLarge);
        assert_eq!(parse_taken(&good(serde_json::json!({"type": "image/bmp"}))).unwrap_err(), Why::TypeNotKept);
        for why in [
            Why::PageDidNotAnswer,
            Why::NotFound,
            Why::FetchFailed,
            Why::TypeNotKept,
            Why::TooLarge,
            Why::BadBytes,
            Why::FileNotKept,
            Why::Malformed,
        ] {
            assert!(!why.words().is_empty() && why.words().chars().all(|c| c.is_ascii_alphanumeric() || c == ' '), "{why:?}");
        }
    }

    #[test]
    fn the_same_hash_twice_keeps_one_row_and_the_union_of_the_tags() {
        let conn = memory();
        let a = row(&"a".repeat(64), "chatgpt", 100);
        assert!(insert_image(&conn, &a).unwrap());
        add_tags(&conn, &a.hash, &tags(&["x", "y"])).unwrap();
        let again = ImageRow { app: "other".to_owned(), taken_at: 999, ..a.clone() };
        assert!(!insert_image(&conn, &again).unwrap());
        add_tags(&conn, &a.hash, &tags(&["y", "z"])).unwrap();
        let rows = list_images(&conn, None, &[], 20).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tags, tags(&["x", "y", "z"]));
        let (app, at): (String, i64) = conn.query_row("SELECT app, taken_at FROM page_image", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((app.as_str(), at), ("chatgpt", 100), "the first row is kept");
        add_tags(&conn, &"f".repeat(64), &tags(&["ghost"])).unwrap();
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM page_image_tag", [], |r| r.get::<_, i64>(0)).unwrap(),
            3,
            "no tag for an image that is not there"
        );
    }

    #[test]
    fn the_list_by_tag_by_app_and_both() {
        let conn = memory();
        for (hash, app, at, tag_words) in [
            ("1".repeat(64), "chatgpt", 10, vec!["logo", "chatgpt"]),
            ("2".repeat(64), "chatgpt", 20, vec!["photo", "chatgpt"]),
            ("3".repeat(64), "instagram", 30, vec!["logo", "instagram"]),
        ] {
            insert_image(&conn, &row(&hash, app, at)).unwrap();
            add_tags(&conn, &hash, &tags(&tag_words)).unwrap();
        }
        let hashes = |app: Option<&str>, t: &[&str]| -> Vec<String> {
            list_images(&conn, app, &tags(t), 20).unwrap().into_iter().map(|r| r.hash[..1].to_owned()).collect()
        };
        assert_eq!(hashes(None, &[]), ["3", "2", "1"], "newest first");
        assert_eq!(hashes(None, &["logo"]), ["3", "1"]);
        assert_eq!(hashes(Some("chatgpt"), &[]), ["2", "1"]);
        assert_eq!(hashes(Some("chatgpt"), &["logo"]), ["1"]);
        assert_eq!(hashes(None, &["logo", "photo"]), Vec::<String>::new());
        assert_eq!(hashes(Some("jira"), &[]), Vec::<String>::new());
        assert_eq!(list_images(&conn, None, &[], 2).unwrap().len(), 2);
    }

    #[test]
    fn a_hash_prefix_finds_none_one_or_several() {
        let conn = memory();
        for hash in ["abcdef".to_owned() + &"0".repeat(58), "abcdef".to_owned() + &"1".repeat(58), "123456".to_owned() + &"0".repeat(58)] {
            insert_image(&conn, &row(&hash, "x", 1)).unwrap();
        }
        assert!(find_prefix(&conn, "ffffff").unwrap().is_empty());
        assert_eq!(find_prefix(&conn, "123456").unwrap().len(), 1);
        assert_eq!(find_prefix(&conn, "abcdef").unwrap().len(), 2);
        assert_eq!(find_prefix(&conn, "abcdef1").unwrap().len(), 1);
        assert!(valid_prefix("abcde").is_err() && valid_prefix("abcdeg").is_err() && valid_prefix("a%cdef").is_err());
        assert!(valid_prefix(&"a".repeat(65)).is_err());
        assert_eq!(valid_prefix("ABCDEF").unwrap(), "abcdef");
    }

    #[test]
    fn the_replies() {
        let rows: Vec<ImageRow> = (0..8).map(|n| row(&format!("{n}{}", "a".repeat(63)), "chatgpt", 1)).collect();
        let t = tags(&["logo", "chatgpt", "host-chatgpt-com"]);
        let refused = [(Why::FetchFailed, 3), (Why::TypeNotKept, 2)];
        let outcome = Outcome {
            host: "chatgpt.com",
            new: 6,
            already: 2,
            repeated: 2,
            refused: &refused,
            passes: 3,
            incomplete: false,
            pending: 0,
            tags: &t,
            note: None,
        };
        let text = sentence(&outcome, Path::new("C:\\d\\pages\\images"), &rows);
        let mut lines = text.lines();
        assert_eq!(
            lines.next().unwrap(),
            "Collected 8 images from chatgpt.com (6 new, 2 already kept, refused 5: 3 fetch failed, 2 type not kept) in C:\\d\\pages\\images. Tags: logo, chatgpt, host-chatgpt-com. Passes made: 3. 2 sources pointed to a picture already taken in this run."
        );
        assert_eq!(lines.next().unwrap(), "0aaaaaaa  1536x1024  1.7 MiB  image/png");
        assert_eq!(lines.count(), 5, "six lines at most");
        assert!(!text.contains("/c/x"));
        let one = Outcome {
            host: "",
            new: 1,
            already: 0,
            repeated: 0,
            refused: &[],
            passes: 1,
            incomplete: true,
            pending: 2,
            tags: &[],
            note: Some("The walk stopped."),
        };
        let first = sentence(&one, Path::new("d"), &rows[..1]);
        assert!(
            first.starts_with("Collected 1 image from the page (1 new, 0 already kept, 0 refused) in d. Tags: none. Passes made: 1. The last allowed pass still found a new image, so the collection may be incomplete. 2 images were still loading when last scanned. The walk stopped.\n"),
            "{first}"
        );
        assert!(!first.contains("already taken in this run"), "no sentence for zero repeated sources");
        assert_eq!(refused_text(&[]), "0 refused");
        let utc = FixedOffset::east_opt(0).unwrap();
        assert_eq!(list_text(&[], utc), "No kept image matches. /tab images collects the images of a page.");
        let listed = Listed {
            hash: "b".repeat(64),
            width: 4,
            height: 3,
            bytes: 512,
            mime: "image/gif".to_owned(),
            taken_at: 1_786_000_000,
            tags: tags(&["a", "b"]),
        };
        assert_eq!(list_text(&[listed], utc), "Kept images, newest first (1):\nbbbbbbbb  4x3  512 B  image/gif  2026-08-06  a,b");
        assert_eq!(human_size(2048), "2.0 KiB");
    }
}
