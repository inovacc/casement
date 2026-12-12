//! The bench pages: test pages served on the loopback interface, each declaring its own truth (PROPOSED, `spec/26` section 27.2,
//! Q-26.51, decision H-168). A page puts `data-truth-key` on each element a person can press, type into or choose, and serves
//! the list of those elements, with their roles and names, at `/__lab/bench/<n>/truth` as JSON. A bench run (`../bench.rs`) maps the
//! page with the host's own map, which carries the attribute's value through, and scores the map against that list.
//!
//! The html and the truth of a page are written once, in one [`Page`] builder, so they cannot drift; elements the truth must not
//! list (disabled, hidden) are added with [`Page::other`] and carry no key. The pages are the hard cases of a map: plain
//! controls, a `div` that is clickable only by its `cursor: pointer` and an `onclick`, `role` spans, elements inside open shadow
//! roots (declarative, so no script builds them), a same-origin frame, elements that are disabled or hidden, and a long list
//! whose second half is below the first screen.
//!
//! The pages run no script and report nothing. Made-up text only.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;
use axum::Router;
use lumi::measure::{Truth, TruthElement};
use serde_json::json;

use super::AppState;

/// How many bench pages there are, numbered from 1.
pub const BENCH_PAGES: usize = 7;

/// One bench page: its title, its html body and the truth that goes with it.
pub struct Page {
    pub title: &'static str,
    pub body: String,
    pub truth: Truth,
}

impl Page {
    fn new(title: &'static str) -> Self {
        Self { title, body: String::new(), truth: Truth::default() }
    }

    /// An element the truth lists: `html` must carry `data-truth-key="<key>"`.
    fn element(&mut self, key: &str, kind: &str, name: &str, html: String) {
        debug_assert!(html.contains(&format!("data-truth-key=\"{key}\"")) || html.contains(&format!("data-truth-key='{key}'")));
        self.truth.elements.push(TruthElement { key: key.to_owned(), kind: kind.to_owned(), name: name.to_owned() });
        self.body.push_str(&html);
        self.body.push('\n');
    }

    /// An element or text the truth does not list (no key).
    fn other(&mut self, html: &str) {
        self.body.push_str(html);
        self.body.push('\n');
    }

    fn button(&mut self, key: &str, name: &str) {
        self.element(key, "button", name, format!("<button data-truth-key=\"{key}\">{name}</button>"));
    }

    fn link(&mut self, key: &str, name: &str) {
        self.element(key, "link", name, format!("<a href=\"#{key}\" data-truth-key=\"{key}\">{name}</a>"));
    }

    /// The whole document.
    pub fn html(&self) -> String {
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Bench: {t}</title>\
             <style>body{{font:15px system-ui;margin:16px}}button,input,select,textarea{{margin:4px}}</style></head>\
             <body><h1>{t}</h1>\n{b}</body></html>",
            t = self.title,
            b = self.body
        )
    }
}

const POINTER: &str = "cursor:pointer;display:inline-block;padding:6px 10px;margin:4px;border:1px solid #888";

/// The page `n` (1 to [`BENCH_PAGES`]), or none.
pub fn build(n: usize) -> Option<Page> {
    let mut p;
    match n {
        1 => {
            p = Page::new("Plain controls");
            p.button("b1-save", "Save");
            p.button("b1-send", "Send");
            p.button("b1-cancel", "Cancel");
            p.link("b1-home", "Home");
            p.link("b1-help", "Help");
            p.link("b1-about", "About us");
            p.other("<p>");
            p.element(
                "b1-name",
                "textbox",
                "Your name",
                "<label for=\"b1-name\">Your name</label><input id=\"b1-name\" type=\"text\" data-truth-key=\"b1-name\">".into(),
            );
            p.element(
                "b1-email",
                "textbox",
                "Email address",
                "<input type=\"email\" aria-label=\"Email address\" data-truth-key=\"b1-email\">".into(),
            );
            p.element(
                "b1-agree",
                "checkbox",
                "I agree",
                "<label><input type=\"checkbox\" data-truth-key=\"b1-agree\"> I agree</label>".into(),
            );
            p.element(
                "b1-colour",
                "combobox",
                "Colour",
                "<label for=\"b1-colour\">Colour</label><select id=\"b1-colour\" data-truth-key=\"b1-colour\"><option>Red</option><option>Blue</option></select>".into(),
            );
            p.element(
                "b1-note",
                "textbox",
                "Note",
                "<label for=\"b1-note\">Note</label><textarea id=\"b1-note\" data-truth-key=\"b1-note\"></textarea>".into(),
            );
            p.other("</p>");
        }
        2 => {
            p = Page::new("Pressable only by pointer");
            p.other("<p>Each box below is a <code>div</code> with a pointer cursor and a click handler, and no role.</p>");
            for (key, name) in [("b2-menu", "Open menu"), ("b2-more", "Show more"), ("b2-like", "Like this"), ("b2-share", "Share it")] {
                p.element(
                    key,
                    "button",
                    name,
                    format!("<div style=\"{POINTER}\" onclick=\"void 0\" data-truth-key=\"{key}\">{name}</div>"),
                );
            }
            p.button("b2-real", "A real button");
            p.link("b2-link", "A real link");
        }
        3 => {
            p = Page::new("Roles on plain elements");
            for (key, role, name) in [
                ("b3-press", "button", "Press span"),
                ("b3-tab", "tab", "Overview tab"),
                ("b3-switch", "switch", "Dark mode"),
                ("b3-item", "menuitem", "Rename item"),
                ("b3-link", "link", "Span link"),
            ] {
                p.element(
                    key,
                    role,
                    name,
                    format!("<span role=\"{role}\" tabindex=\"0\" style=\"{POINTER}\" data-truth-key=\"{key}\">{name}</span>"),
                );
            }
            p.element(
                "b3-check",
                "checkbox",
                "Remember me",
                "<span role=\"checkbox\" aria-checked=\"false\" tabindex=\"0\" style=\"display:inline-block;margin:4px\" data-truth-key=\"b3-check\">Remember me</span>".into(),
            );
        }
        4 => {
            p = Page::new("Open shadow roots");
            p.button("b4-light", "Outside button");
            p.other("<div><template shadowrootmode=\"open\"><button data-truth-key=\"b4-in1\">Inside one</button> <a href=\"#s\" data-truth-key=\"b4-in2\">Inside link</a><div><template shadowrootmode=\"open\"><button data-truth-key=\"b4-nested\">Nested inside</button></template></div></template></div>");
            // The keys above sit in a string the builder does not see, so they are declared here with their kinds and names.
            for (key, kind, name) in
                [("b4-in1", "button", "Inside one"), ("b4-in2", "link", "Inside link"), ("b4-nested", "button", "Nested inside")]
            {
                p.truth.elements.push(TruthElement { key: key.into(), kind: kind.into(), name: name.into() });
            }
        }
        5 => {
            p = Page::new("A same-origin frame");
            p.button("b5-outer1", "Outer one");
            p.button("b5-outer2", "Outer two");
            p.other("<iframe width=\"420\" height=\"90\" srcdoc=\"<button data-truth-key='b5-f1'>Frame one</button> <input type='text' aria-label='Frame field' data-truth-key='b5-f2'>\"></iframe>");
            for (key, kind, name) in [("b5-f1", "button", "Frame one"), ("b5-f2", "textbox", "Frame field")] {
                p.truth.elements.push(TruthElement { key: key.into(), kind: kind.into(), name: name.into() });
            }
        }
        6 => {
            p = Page::new("Disabled and hidden");
            p.button("b6-live1", "Live one");
            p.button("b6-live2", "Live two");
            p.link("b6-live3", "Live link");
            p.element(
                "b6-field",
                "textbox",
                "Open field",
                "<input type=\"text\" aria-label=\"Open field\" data-truth-key=\"b6-field\">".into(),
            );
            // Not pressable by a person: the truth lists none of these and none carries a key.
            p.other("<button disabled>Disabled save</button>");
            p.other("<button hidden>Hidden button</button>");
            p.other("<a href=\"#x\" style=\"display:none\">Hidden link</a>");
            p.other("<button style=\"visibility:hidden\">Invisible button</button>");
            p.other("<input type=\"text\" aria-label=\"Locked field\" disabled>");
            p.other("<input type=\"hidden\" name=\"token\" value=\"made-up\">");
        }
        7 => {
            p = Page::new("A long list");
            p.button("b7-top1", "Top one");
            p.button("b7-top2", "Top two");
            p.button("b7-top3", "Top three");
            p.other("<ul style=\"margin:0;padding-left:20px;line-height:20px\">");
            for i in 1..=60 {
                let (key, name) = (format!("b7-item-{i:02}"), format!("Item {i:02}"));
                p.element(&key, "link", &name, format!("<li><a href=\"#{key}\" data-truth-key=\"{key}\">{name}</a></li>"));
            }
            p.other("</ul>");
        }
        _ => return None,
    }
    Some(p)
}

async fn index() -> Html<String> {
    let items: String = (1..=BENCH_PAGES)
        .filter_map(build)
        .enumerate()
        .map(|(i, p)| {
            let n = i + 1;
            format!(
                "<li><a href=\"/__lab/bench/{n}\">{t}</a> ({k} elements in its truth: <a href=\"/__lab/bench/{n}/truth\">truth</a>)</li>",
                t = p.title,
                k = p.truth.elements.len()
            )
        })
        .collect();
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Bench pages</title></head><body>\
         <h1>Bench pages</h1><p>Each page declares the elements a person can press, type into or choose: \
         <code>data-truth-key</code> on the element, the list at <code>/truth</code>. A bench run maps each page and scores the map against it.</p><ul>{items}</ul></body></html>"
    ))
}

async fn page(Path(n): Path<usize>) -> Response {
    match build(n) {
        Some(p) => Html(p.html()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn truth(Path(n): Path<usize>) -> Response {
    match build(n) {
        Some(p) => Json(json!({"page": n, "title": p.title, "elements": p.truth.elements})).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub fn router() -> Router<AppState> {
    Router::new().route("/__lab/bench", get(index)).route("/__lab/bench/{n}", get(page)).route("/__lab/bench/{n}/truth", get(truth))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::testutil::{self, send};
    use std::collections::BTreeSet;

    /// The value of every `data-truth-key` attribute in a document: a plain scan, with either quote.
    fn attribute_keys(html: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = html;
        while let Some(at) = rest.find("data-truth-key=") {
            rest = &rest[at + "data-truth-key=".len()..];
            let quote = rest.chars().next().expect("a quote after the attribute");
            assert!(quote == '"' || quote == '\'', "the attribute value is quoted");
            let value = &rest[1..];
            let end = value.find(quote).expect("a closing quote");
            out.push(value[..end].to_owned());
            rest = &value[end..];
        }
        out
    }

    #[test]
    fn every_page_truth_lists_exactly_the_keys_its_html_carries() {
        for n in 1..=BENCH_PAGES {
            let page = build(n).expect("a page");
            let mut attributes = attribute_keys(&page.html());
            let mut declared: Vec<String> = page.truth.elements.iter().map(|e| e.key.clone()).collect();
            let unique: BTreeSet<&String> = attributes.iter().collect();
            assert_eq!(unique.len(), attributes.len(), "page {n} repeats a key in its html");
            attributes.sort();
            declared.sort();
            assert_eq!(attributes, declared, "page {n}: the html and the truth disagree");
            assert!(!declared.is_empty(), "page {n} declares nothing");
        }
        assert!(build(0).is_none() && build(BENCH_PAGES + 1).is_none());
    }

    #[test]
    fn the_hard_cases_are_present_and_the_unpressable_carry_no_key() {
        let html = |n| build(n).expect("a page").html();
        assert!(html(2).contains("cursor:pointer") && html(2).contains("onclick"));
        assert!(html(3).contains("role=\"tab\"") && html(3).contains("role=\"switch\""));
        assert!(html(4).contains("shadowrootmode=\"open\""));
        assert!(html(5).contains("<iframe") && html(5).contains("srcdoc="));
        let six = build(6).expect("a page");
        assert!(six.html().contains("disabled") && six.html().contains("display:none") && six.html().contains("type=\"hidden\""));
        assert_eq!(six.truth.elements.len(), 4);
        assert!(build(7).expect("a page").truth.elements.len() >= 60);
    }

    #[tokio::test]
    async fn the_truth_endpoint_parses_and_its_keys_match_the_page_it_serves() {
        let (addr, _) = testutil::serve().await;
        for n in 1..=BENCH_PAGES {
            let page = send(addr, "GET", &format!("/__lab/bench/{n}"), &[], b"").await;
            assert_eq!(page.status, 200);
            let truth = send(addr, "GET", &format!("/__lab/bench/{n}/truth"), &[], b"").await;
            assert_eq!(truth.status, 200);
            let parsed: Truth = serde_json::from_value(truth.json()).expect("the truth parses as lumi::measure::Truth");
            let mut served: Vec<String> = attribute_keys(&page.text());
            let mut declared: Vec<String> = parsed.elements.iter().map(|e| e.key.clone()).collect();
            served.sort();
            declared.sort();
            assert_eq!(served, declared, "page {n}");
        }
        assert_eq!(send(addr, "GET", "/__lab/bench/99", &[], b"").await.status, 404);
        assert_eq!(send(addr, "GET", "/__lab/bench/99/truth", &[], b"").await.status, 404);
    }

    #[tokio::test]
    async fn the_permissions_page_has_one_button_per_kind_of_request() {
        let (addr, _) = testutil::serve().await;
        let reply = send(addr, "GET", "/__lab/permissions", &[], b"").await;
        assert_eq!(reply.status, 200);
        let html = reply.text();
        for id in ["camera", "microphone", "position", "notifications", "clipboard", "window", "downloads"] {
            assert!(html.contains(&format!("<button id=\"{id}\"")), "no button for {id}");
        }
    }

    #[tokio::test]
    async fn the_index_links_every_page_and_its_truth() {
        let (addr, _) = testutil::serve().await;
        let html = send(addr, "GET", "/__lab/bench", &[], b"").await.text();
        for n in 1..=BENCH_PAGES {
            assert!(html.contains(&format!("/__lab/bench/{n}\"")) && html.contains(&format!("/__lab/bench/{n}/truth")), "page {n}");
        }
    }
}
