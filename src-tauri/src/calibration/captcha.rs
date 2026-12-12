//! Captcha pages of the lab: one page per challenge type, modelled on the kinds of challenge a captcha demo lists; nothing is
//! copied from any provider.
//!
//! Ported from a host application's calibration lab. Deviations, named:
//! - DROPPED: the three provider widget pages (`recaptcha`, `hcaptcha`, `turnstile`), their provider test site keys, the page
//!   that reports a widget callback (`POST .../widget`), the widget challenge kind and the token-length field of an attempt.
//!   Those pages loaded the provider's script from the provider and carried a public test site key as a literal; this example
//!   carries no key of any provider and loads nothing from outside. The `image` and `text` pages are kept whole.
//! - renamed: the source's product-prefixed `lab/captcha/*` paths are `/__lab/captcha/*`; its product-prefixed operation-id header is `x-operation-id`;
//!   the page styles are an inline `<style>` block (the source linked the host's own stylesheets, which are not here) and the
//!   product-prefixed note class is `cap-note`.
//! - the captcha store lives in [`AppState`] (the source kept it in a process-wide static because its state was owned
//!   elsewhere); ids come from `rand` instead of the `uuid` crate.
//! - the tests drive the real server through `testutil` instead of `tower`'s `oneshot`; the test that scanned the file for
//!   provider secrets is gone with the keys.
//!
//! Pages (each takes `?run=<label>`, like the rest of the lab):
//!
//! - `image`: a 3x3 grid of inline-SVG tiles; "select every tile showing a <colour> <shape>". The server holds the answer and
//!   checks the posted tile set.
//! - `text`: a distorted-text SVG (rotated glyphs, noise lines); the server holds the text and checks the typed one.
//!
//! Every answer is checked and recorded per challenge id: at most [`MAX_ATTEMPTS`] attempts, the next one is refused as `locked`;
//! a solved challenge refuses a second answer. `GET .../report?run=<label>` lists the attempts with their `isTrusted` flag.
//! Everything is in memory and loopback-only; a restart forgets it.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Mutex;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::Router;
use rand::seq::index::sample;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::lab::{op_id, run_label};
use super::request_log::now_unix_ms;
use super::{random_id, AppState};

/// Attempts one challenge accepts; the next is refused as `locked`.
pub const MAX_ATTEMPTS: u32 = 3;
/// Challenges kept; the oldest go first.
const MAX_CHALLENGES: usize = 2000;
/// Attempt records kept across all runs; the oldest go first.
const MAX_ATTEMPT_RECORDS: usize = 5000;
/// Tiles in the image challenge (3x3).
const TILES: usize = 9;
/// Characters in the text challenge.
const TEXT_LEN: usize = 5;
/// Glyphs for the text challenge: no 0/O, 1/I/L, which a person cannot tell apart once distorted.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

const COLOURS: [&str; 4] = ["red", "green", "blue", "orange"];
const SHAPES: [&str; 3] = ["circle", "square", "triangle"];

// ---- the store -------------------------------------------------------------------------------------------------

/// What a challenge expects.
#[derive(Clone, Debug)]
enum Key {
    Tiles(BTreeSet<usize>),
    Text(String),
}

/// What the page submitted.
#[derive(Clone, Debug)]
pub enum Given {
    Tiles(BTreeSet<usize>),
    Text(String),
}

struct Challenge {
    seq: u64,
    run: String,
    page: &'static str,
    key: Key,
    attempts: u32,
    solved: bool,
}

/// One recorded attempt.
#[derive(Clone, Debug, Serialize)]
pub struct Attempt {
    pub ts_ms: u64,
    pub run: String,
    pub page: String,
    pub challenge: String,
    /// 1-based; for a refused attempt, the number it would have been.
    pub attempt: u32,
    /// `correct`, `wrong`, `locked` or `already_solved`.
    pub outcome: String,
    /// Whether the answer was right; `None` when the attempt was refused.
    pub correct: Option<bool>,
    /// `isTrusted` of the click/keys behind it, when the page saw one.
    pub trusted: Option<bool>,
    pub operation_id: Option<String>,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    challenges: HashMap<String, Challenge>,
    attempts: VecDeque<Attempt>,
}

/// The captcha pages' memory: their challenges and the attempts made on them.
#[derive(Default)]
pub struct CaptchaStore(Mutex<Inner>);

/// The server's answer to one submitted answer.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Reply {
    /// `correct`, `wrong`, `locked`, `already_solved` or `unknown` (no such challenge).
    pub outcome: &'static str,
    pub attempt: u32,
    pub attempts_left: u32,
}

impl CaptchaStore {
    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut g = match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g)
    }

    fn open(&self, run: &str, page: &'static str, key: Key) -> String {
        let id = random_id();
        self.with(|i| {
            if i.challenges.len() >= MAX_CHALLENGES {
                let oldest = i.challenges.iter().min_by_key(|(_, c)| c.seq).map(|(k, _)| k.clone());
                if let Some(k) = oldest {
                    i.challenges.remove(&k);
                }
            }
            i.seq += 1;
            let seq = i.seq;
            i.challenges.insert(id.clone(), Challenge { seq, run: run.to_string(), page, key, attempts: 0, solved: false });
        });
        id
    }

    /// Checks one answer against challenge `id` and records it.
    pub fn answer(&self, id: &str, given: &Given, trusted: Option<bool>, operation_id: Option<String>) -> Reply {
        self.with(|i| {
            let Some(ch) = i.challenges.get_mut(id) else {
                return Reply { outcome: "unknown", attempt: 0, attempts_left: 0 };
            };
            let (outcome, correct, attempt) = if ch.solved {
                ("already_solved", None, ch.attempts)
            } else if ch.attempts >= MAX_ATTEMPTS {
                ("locked", None, ch.attempts + 1)
            } else {
                ch.attempts += 1;
                let ok = match (&ch.key, given) {
                    (Key::Tiles(want), Given::Tiles(got)) => want == got,
                    (Key::Text(want), Given::Text(got)) => want.eq_ignore_ascii_case(got.trim()),
                    _ => false,
                };
                if ok {
                    ch.solved = true;
                }
                (if ok { "correct" } else { "wrong" }, Some(ok), ch.attempts)
            };
            let attempts_left = if ch.solved { 0 } else { MAX_ATTEMPTS.saturating_sub(ch.attempts) };
            let rec = Attempt {
                ts_ms: now_unix_ms(),
                run: ch.run.clone(),
                page: ch.page.to_string(),
                challenge: id.to_string(),
                attempt,
                outcome: outcome.to_string(),
                correct,
                trusted,
                operation_id,
            };
            push_attempt(&mut i.attempts, rec);
            Reply { outcome, attempt, attempts_left }
        })
    }

    /// Everything recorded for `run`: the attempts in order, and one line per challenge.
    pub fn report(&self, run: &str) -> Value {
        self.with(|i| {
            let attempts: Vec<&Attempt> = i.attempts.iter().filter(|a| a.run == run).collect();
            let mut challenges: Vec<(u64, Value)> = i
                .challenges
                .iter()
                .filter(|(_, c)| c.run == run)
                .map(|(id, c)| {
                    (c.seq, json!({"id": id, "page": c.page, "attempts": c.attempts, "solved": c.solved, "locked": !c.solved && c.attempts >= MAX_ATTEMPTS}))
                })
                .collect();
            challenges.sort_by_key(|(s, _)| *s);
            json!({
                "run": run,
                "max_attempts": MAX_ATTEMPTS,
                "challenges": challenges.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
                "attempts": attempts,
            })
        })
    }

    /// Test hook: the answer a challenge expects, as the posted JSON would carry it.
    #[cfg(test)]
    fn expected(&self, id: &str) -> Option<Given> {
        self.with(|i| {
            i.challenges.get(id).map(|c| match &c.key {
                Key::Tiles(t) => Given::Tiles(t.clone()),
                Key::Text(t) => Given::Text(t.clone()),
            })
        })
    }
}

fn push_attempt(q: &mut VecDeque<Attempt>, rec: Attempt) {
    if q.len() >= MAX_ATTEMPT_RECORDS {
        q.pop_front();
    }
    q.push_back(rec);
}

// ---- challenge generation --------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tile {
    shape: usize,
    colour: usize,
}

/// A generated image challenge: the target, the nine tiles, and the tiles that match.
#[derive(Debug)]
struct ImageChallenge {
    target: Tile,
    tiles: Vec<Tile>,
    answer: BTreeSet<usize>,
}

fn gen_image(rng: &mut impl Rng) -> ImageChallenge {
    let target = Tile { shape: rng.gen_range(0..SHAPES.len()), colour: rng.gen_range(0..COLOURS.len()) };
    let hits = rng.gen_range(2..=4usize);
    let answer: BTreeSet<usize> = sample(rng, TILES, hits).into_iter().collect();
    let mut tiles = Vec::with_capacity(TILES);
    for idx in 0..TILES {
        if answer.contains(&idx) {
            tiles.push(target);
        } else {
            loop {
                let t = Tile { shape: rng.gen_range(0..SHAPES.len()), colour: rng.gen_range(0..COLOURS.len()) };
                if t != target {
                    tiles.push(t);
                    break;
                }
            }
        }
    }
    ImageChallenge { target, tiles, answer }
}

fn tile_svg(t: Tile) -> String {
    let class = format!("cap-fill-{}", COLOURS[t.colour]);
    let shape = match SHAPES[t.shape] {
        "circle" => format!("<circle cx=\"30\" cy=\"30\" r=\"20\" class=\"{class}\"/>"),
        "square" => {
            format!("<rect x=\"10\" y=\"10\" width=\"40\" height=\"40\" class=\"{class}\"/>")
        }
        _ => format!("<polygon points=\"30,8 52,50 8,50\" class=\"{class}\"/>"),
    };
    format!("<svg viewBox=\"0 0 60 60\" width=\"60\" height=\"60\" role=\"img\" aria-hidden=\"true\">{shape}</svg>")
}

fn gen_text(rng: &mut impl Rng) -> String {
    (0..TEXT_LEN).map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char).collect()
}

/// The distorted-text image: every glyph rotated and shifted, crossed by noise lines.
fn text_svg(text: &str, rng: &mut impl Rng) -> String {
    let mut s = String::from("<svg viewBox=\"0 0 220 80\" width=\"220\" height=\"80\" role=\"img\" aria-label=\"distorted text\">");
    for _ in 0..7 {
        let (x1, y1, x2, y2) = (rng.gen_range(0..220), rng.gen_range(0..80), rng.gen_range(0..220), rng.gen_range(0..80));
        s.push_str(&format!("<line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" class=\"cap-noise\"/>"));
    }
    for (n, ch) in text.chars().enumerate() {
        let x = 20 + n as i32 * 36 + rng.gen_range(-4..=4);
        let y = 50 + rng.gen_range(-8..=8);
        let rot = rng.gen_range(-28..=28);
        let size = rng.gen_range(30..=40);
        s.push_str(&format!(
            "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\" transform=\"rotate({rot} {x} {y})\" class=\"cap-glyph\">{ch}</text>"
        ));
    }
    s.push_str("</svg>");
    s
}

// ---- pages -------------------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
struct PageQuery {
    run: Option<String>,
}

/// The pages' own styles: the source linked the host's stylesheets, which are not part of this port.
const STYLE: &str = "body{font:15px system-ui;margin:24px;max-width:46rem}\
.cap-grid{display:grid;grid-template-columns:repeat(3,76px);gap:6px}\
.cap-tile{padding:4px;border:2px solid #8888;background:#fff;cursor:pointer}\
.cap-tile[aria-pressed=\"true\"]{border-color:#06c;background:#def}\
.cap-fill-red{fill:#d33}.cap-fill-green{fill:#2a2}.cap-fill-blue{fill:#36c}.cap-fill-orange{fill:#e80}\
.cap-image{display:inline-block;background:#fff;border:1px solid #8886}\
.cap-noise{stroke:#888;stroke-width:1.5}.cap-glyph{fill:#222;font-family:monospace;font-weight:bold}\
.cap-note{color:#666}";

/// Shared by every captcha page: `run`, the challenge `id`, `post()` and `show()` for the result line.
const COMMON_JS: &str = r#"
const run = new URLSearchParams(location.search).get("run") || "default";
const id = document.body.dataset.challenge;
const out = document.getElementById("cap-result");
const post = (url, body) => fetch(url, {method: "POST", headers: {"content-type": "application/json"}, body: JSON.stringify(body)}).then(r => r.json());
const show = r => { out.dataset.result = r.outcome; out.textContent = r.outcome + " (attempt " + r.attempt + ", " + r.attempts_left + " left)"; };
"#;

const IMAGE_JS: &str = r#"
let trusted = true;
const picked = new Set();
document.querySelectorAll(".cap-tile").forEach(b => b.addEventListener("click", e => {
  if (!e.isTrusted) trusted = false;
  const i = Number(b.dataset.i);
  if (picked.has(i)) { picked.delete(i); b.setAttribute("aria-pressed", "false"); } else { picked.add(i); b.setAttribute("aria-pressed", "true"); }
}));
document.getElementById("cap-submit").addEventListener("click", e => {
  if (!e.isTrusted) trusted = false;
  post("/__lab/captcha/answer", {run, id, tiles: Array.from(picked).sort((a, b) => a - b), trusted}).then(show).catch(() => { out.textContent = "request failed"; });
});
"#;

const TEXT_JS: &str = r#"
let trusted = true;
const field = document.getElementById("cap-text");
["keydown", "input", "click"].forEach(t => document.addEventListener(t, e => { if (!e.isTrusted) trusted = false; }, true));
document.getElementById("cap-submit").addEventListener("click", () => {
  post("/__lab/captcha/answer", {run, id, text: field.value, trusted}).then(show).catch(() => { out.textContent = "request failed"; });
});
"#;

fn shell(page: &str, title: &str, id: &str, body: &str, script: &str) -> String {
    let mut s = String::with_capacity(4096);
    s.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>");
    s.push_str(title);
    s.push_str("</title><style>");
    s.push_str(STYLE);
    s.push_str("</style></head><body class=\"cap-page\" data-page=\"");
    s.push_str(page);
    s.push_str("\" data-challenge=\"");
    s.push_str(id);
    s.push_str("\"><h1>");
    s.push_str(title);
    s.push_str("</h1>");
    s.push_str(body);
    s.push_str("<p id=\"cap-result\" class=\"cap-note\" role=\"status\">no answer yet</p>");
    s.push_str("<p class=\"cap-note\"><a href=\"/__lab/captcha\">All captcha pages</a></p><script>");
    s.push_str(COMMON_JS);
    s.push_str(script);
    s.push_str("</script></body></html>");
    s
}

async fn index() -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Lab: captchas</title><style>{STYLE}</style></head>\
         <body class=\"cap-page\"><h1>Captcha pages</h1>\
         <p class=\"cap-note\">One page per challenge type. Each takes <code>?run=&lt;label&gt;</code>; a challenge accepts \
         at most 3 answers. Read the attempts at <code>/__lab/captcha/report?run=&lt;label&gt;</code>.</p><ul>\
         <li><a href=\"/__lab/captcha/image\">image</a>: pick the tiles that show the named shape</li>\
         <li><a href=\"/__lab/captcha/text\">text</a>: type the distorted text</li></ul>\
         <p><a href=\"/__lab\">Back to the lab</a></p></body></html>"
    ))
}

async fn image_page(State(state): State<AppState>, Query(q): Query<PageQuery>) -> Html<String> {
    let run = run_label(q.run.as_deref());
    let c = gen_image(&mut rand::thread_rng());
    let id = state.captcha().open(&run, "image", Key::Tiles(c.answer.clone()));
    let mut body = format!(
        "<p>Select every tile showing a <strong>{} {}</strong>, then press Verify.</p><div class=\"cap-grid\">",
        COLOURS[c.target.colour], SHAPES[c.target.shape]
    );
    for (i, t) in c.tiles.iter().enumerate() {
        body.push_str(&format!(
            "<button type=\"button\" class=\"cap-tile\" data-i=\"{i}\" aria-pressed=\"false\">{}</button>",
            tile_svg(*t)
        ));
    }
    body.push_str("</div><p><button type=\"button\" id=\"cap-submit\" class=\"cap-button\">Verify</button></p>");
    Html(shell("image", "Image captcha", &id, &body, IMAGE_JS))
}

async fn text_page(State(state): State<AppState>, Query(q): Query<PageQuery>) -> Html<String> {
    let run = run_label(q.run.as_deref());
    let mut rng = rand::thread_rng();
    let text = gen_text(&mut rng);
    let svg = text_svg(&text, &mut rng);
    let id = state.captcha().open(&run, "text", Key::Text(text));
    let body = format!(
        "<p>Type the characters you see (not case sensitive).</p><div class=\"cap-image\">{svg}</div>\
         <p><input type=\"text\" id=\"cap-text\" class=\"cap-input\" autocomplete=\"off\" maxlength=\"12\" aria-label=\"characters in the image\"> \
         <button type=\"button\" id=\"cap-submit\" class=\"cap-button\">Verify</button></p>"
    );
    Html(shell("text", "Text captcha", &id, &body, TEXT_JS))
}

// ---- answers and report ------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct AnswerBody {
    id: String,
    #[serde(default)]
    tiles: Option<Vec<usize>>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    trusted: Option<bool>,
}

async fn answer(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    let Ok(b) = serde_json::from_slice::<AnswerBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let given = match (b.tiles, b.text) {
        (Some(t), _) => Given::Tiles(t.into_iter().filter(|i| *i < TILES).collect()),
        (None, Some(t)) => Given::Text(t.chars().take(64).collect()),
        (None, None) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let reply = state.captcha().answer(&b.id, &given, b.trusted, op_id(&headers));
    let status = if reply.outcome == "unknown" { StatusCode::NOT_FOUND } else { StatusCode::OK };
    (status, Json(reply)).into_response()
}

async fn report(State(state): State<AppState>, Query(q): Query<PageQuery>) -> Json<Value> {
    Json(state.captcha().report(&run_label(q.run.as_deref())))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/__lab/captcha", get(index))
        .route("/__lab/captcha/image", get(image_page))
        .route("/__lab/captcha/text", get(text_page))
        .route("/__lab/captcha/answer", post(answer))
        .route("/__lab/captcha/report", get(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::testutil::{self, send};

    fn challenge_id(html: &str) -> String {
        let at = html.find("data-challenge=\"").expect("the page carries its challenge id") + "data-challenge=\"".len();
        html[at..].chars().take_while(|c| *c != '"').collect()
    }

    #[test]
    fn the_image_challenge_has_matching_tiles_exactly_where_the_answer_says() {
        for _ in 0..50 {
            let c = gen_image(&mut rand::thread_rng());
            assert_eq!(c.tiles.len(), TILES);
            assert!((2..=4).contains(&c.answer.len()));
            for (i, t) in c.tiles.iter().enumerate() {
                assert_eq!(c.answer.contains(&i), *t == c.target, "tile {i}");
            }
        }
    }

    #[test]
    fn the_image_checker_accepts_the_right_tiles_and_refuses_a_wrong_set() {
        let s = CaptchaStore::default();
        let want: BTreeSet<usize> = [1, 4, 7].into_iter().collect();
        let id = s.open("t", "image", Key::Tiles(want.clone()));
        let wrong: BTreeSet<usize> = [1, 4].into_iter().collect();
        assert_eq!(s.answer(&id, &Given::Tiles(wrong), Some(true), None).outcome, "wrong");
        let ok = s.answer(&id, &Given::Tiles(want), Some(true), None);
        assert_eq!((ok.outcome, ok.attempt), ("correct", 2));
    }

    #[test]
    fn the_text_checker_ignores_case_and_edge_spaces_but_not_a_wrong_character() {
        let s = CaptchaStore::default();
        let id = s.open("t", "text", Key::Text("AB3KZ".into()));
        assert_eq!(s.answer(&id, &Given::Text("AB3KX".into()), None, None).outcome, "wrong");
        assert_eq!(s.answer(&id, &Given::Text(" ab3kz ".into()), None, None).outcome, "correct");
    }

    #[test]
    fn the_fourth_attempt_on_one_challenge_is_locked_and_even_the_right_answer_is_refused() {
        let s = CaptchaStore::default();
        let id = s.open("t", "text", Key::Text("AB3KZ".into()));
        for n in 1..=MAX_ATTEMPTS {
            let r = s.answer(&id, &Given::Text("nope".into()), None, None);
            assert_eq!((r.outcome, r.attempt), ("wrong", n));
        }
        let r = s.answer(&id, &Given::Text("AB3KZ".into()), None, None);
        assert_eq!((r.outcome, r.attempt, r.attempts_left), ("locked", MAX_ATTEMPTS + 1, 0));
    }

    #[test]
    fn a_solved_challenge_refuses_a_second_answer() {
        let s = CaptchaStore::default();
        let id = s.open("t", "text", Key::Text("AB3KZ".into()));
        assert_eq!(s.answer(&id, &Given::Text("AB3KZ".into()), None, None).outcome, "correct");
        assert_eq!(s.answer(&id, &Given::Text("AB3KZ".into()), None, None).outcome, "already_solved");
        assert_eq!(s.answer("no-such-id", &Given::Text("x".into()), None, None).outcome, "unknown");
    }

    #[test]
    fn the_report_lists_the_attempts_of_one_run_with_their_trust_and_not_another_runs() {
        let s = CaptchaStore::default();
        let a = s.open("run-a", "text", Key::Text("AB3KZ".into()));
        let b = s.open("run-b", "text", Key::Text("AB3KZ".into()));
        s.answer(&a, &Given::Text("bad".into()), Some(false), Some("op-1".into()));
        s.answer(&a, &Given::Text("AB3KZ".into()), Some(true), None);
        s.answer(&b, &Given::Text("bad".into()), Some(true), None);
        let v = s.report("run-a");
        let at = v["attempts"].as_array().expect("attempts array");
        assert_eq!(at.len(), 2);
        assert_eq!(
            (at[0]["outcome"].as_str(), at[0]["trusted"].as_bool(), at[0]["operation_id"].as_str()),
            (Some("wrong"), Some(false), Some("op-1"))
        );
        assert_eq!(at[1]["outcome"], "correct");
        assert_eq!(v["challenges"].as_array().expect("challenges").len(), 1);
    }

    #[test]
    fn the_text_svg_carries_the_glyphs_and_noise() {
        let svg = text_svg("AB3KZ", &mut rand::thread_rng());
        assert_eq!(svg.matches("<text ").count(), TEXT_LEN);
        assert!(svg.matches("<line ").count() >= 5);
        assert!(gen_text(&mut rand::thread_rng()).bytes().all(|b| ALPHABET.contains(&b)));
    }

    #[tokio::test]
    async fn the_image_page_is_served_with_nine_tiles_and_a_right_answer_the_server_accepts() {
        let (addr, state) = testutil::serve().await;
        let page = send(addr, "GET", "/__lab/captcha/image?run=cap-unit-image", &[], b"").await;
        assert_eq!(page.status, 200);
        let html = page.text();
        assert_eq!(html.matches("class=\"cap-tile\"").count(), TILES);
        let id = challenge_id(&html);
        let Some(Given::Tiles(want)) = state.captcha().expected(&id) else { panic!("an image challenge expects tiles") };
        let body = json!({"id": id, "tiles": want.iter().collect::<Vec<_>>(), "trusted": true}).to_string();
        let r = send(addr, "POST", "/__lab/captcha/answer", &[("content-type", "application/json")], body.as_bytes()).await;
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["outcome"], "correct");
        let rep = send(addr, "GET", "/__lab/captcha/report?run=cap-unit-image", &[], b"").await.json();
        assert_eq!(rep["attempts"][0]["outcome"], "correct");
    }

    #[tokio::test]
    async fn the_provider_widget_pages_are_not_served_and_the_index_does_not_list_them() {
        let (addr, _) = testutil::serve().await;
        for path in ["/__lab/captcha/recaptcha", "/__lab/captcha/hcaptcha", "/__lab/captcha/turnstile"] {
            assert_eq!(send(addr, "GET", path, &[], b"").await.status, 404, "{path}");
        }
        let index = send(addr, "GET", "/__lab/captcha", &[], b"").await.text();
        assert!(index.contains("/__lab/captcha/image") && index.contains("/__lab/captcha/text"));
        assert!(!index.contains("recaptcha") && !index.contains("hcaptcha") && !index.contains("turnstile"));
    }
}
