//! Test targets for scheduled re-runs of a routine: a page a routine visits, a page whose content changes on a clock, and the
//! verdict source that says whether the routine ran.
//!
//! - `GET /__lab/scheduler/ping?name=<label>` is a page a routine visits; every visit is a hit.
//! - `GET /__lab/scheduler/changing?name=<label>&every=<minutes>` is a page whose content changes once every `every` minutes (a
//!   deterministic bucket of the clock), so a routine's change detection has something to see.
//! - `GET /__lab/scheduler/hits?name=<label>` is the verdict source: every hit for `label` from the request log, the intervals
//!   between them, and how many distinct `changing` buckets were served.
//!
//! The hits come from the lab's own request ring (`request_log`), so a restart forgets them, like every other diagnostic here.
//!
//! Ported from a host application's calibration lab. Deviations, named: the source's product-prefixed path prefix is `/__lab/`; the code is
//! otherwise unchanged.

use axum::extract::{Query, State};
use axum::response::{Html, IntoResponse, Json};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::json;

use super::request_log::now_unix_ms;
use super::AppState;

const PING: &str = "/__lab/scheduler/ping";
const CHANGING: &str = "/__lab/scheduler/changing";

#[derive(Debug, Deserialize, Default)]
struct Params {
    name: Option<String>,
    every: Option<u64>,
}

/// A label is short and plain so it can be read back out of a logged query string.
fn label(p: &Params) -> String {
    p.name
        .as_deref()
        .unwrap_or("default")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect::<String>()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The bucket a `changing` page shows: the same for `every` minutes, then the next.
pub fn bucket(now_ms: u64, every_minutes: u64) -> u64 {
    now_ms / (every_minutes.max(1) * 60_000)
}

async fn ping(Query(p): Query<Params>) -> impl IntoResponse {
    let name = escape(&label(&p));
    Html(format!(
        "<!doctype html><title>scheduler ping {name}</title><h1>pong {name}</h1><p id=\"at\">{}</p>",
        now_unix_ms()
    ))
}

async fn changing(Query(p): Query<Params>) -> impl IntoResponse {
    let name = escape(&label(&p));
    let every = p.every.unwrap_or(5).clamp(1, 1440);
    let b = bucket(now_unix_ms(), every);
    Html(format!(
        "<!doctype html><title>scheduler changing {name}</title><h1 id=\"value\">value {b}</h1>\
         <p>This page changes once every {every} minutes.</p>"
    ))
}

/// The label a logged request carried, if it was a scheduler page.
fn logged_label(query: Option<&str>) -> String {
    query
        .unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("name="))
        .unwrap_or("default")
        .to_string()
}

async fn hits(State(state): State<AppState>, Query(p): Query<Params>) -> impl IntoResponse {
    let want = label(&p);
    let mut times = Vec::new();
    let mut buckets = std::collections::BTreeSet::new();
    for r in state.log().since(None) {
        if (r.path == PING || r.path == CHANGING) && r.method == "GET" && logged_label(r.query.as_deref()) == want {
            times.push(r.ts_unix_ms);
            if r.path == CHANGING {
                let every = r
                    .query
                    .as_deref()
                    .unwrap_or("")
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("every="))
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(5)
                    .clamp(1, 1440);
                buckets.insert(bucket(r.ts_unix_ms, every));
            }
        }
    }
    times.sort_unstable();
    let intervals: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    Json(json!({
        "name": want,
        "count": times.len(),
        "hits_ms": times,
        "intervals_ms": intervals,
        "distinct_values": buckets.len(),
        "now_ms": now_unix_ms(),
    }))
}

pub fn router() -> Router<AppState> {
    Router::new().route(PING, get(ping)).route(CHANGING, get(changing)).route("/__lab/scheduler/hits", get(hits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_change_once_per_period() {
        assert_eq!(bucket(0, 5), bucket(299_999, 5));
        assert_ne!(bucket(299_999, 5), bucket(300_000, 5));
        assert_eq!(bucket(10, 0), 0, "a zero period is treated as one minute");
    }

    #[test]
    fn labels_are_plain_and_read_back_from_a_query() {
        assert_eq!(label(&Params { name: Some("a<b>c d".into()), every: None }), "abcd");
        assert_eq!(label(&Params::default()), "default");
        assert_eq!(logged_label(Some("every=5&name=gh-1")), "gh-1");
        assert_eq!(logged_label(None), "default");
    }
}
