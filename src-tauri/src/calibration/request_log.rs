//! The server side of a calibration run: every request the lab answered, held in a ring of 2000 and exposed at
//! `GET /__lab/requests` (`DELETE` clears it), plus `GET /__lab/health`. The record middleware ([`record_request`]) is the one
//! piece of cross-cutting code in the lab: "both sides" is a property of the whole server, not of one page.
//!
//! Ported from a host application's calibration lab. Deviations, named:
//! - renamed: the source's product-prefixed path prefix is `/__lab/`; its operation-id header is `x-operation-id` and the recorded field
//!   is `x_operation_id`.
//! - the health answer is `{"ok": true}` only: the source also named the commit of the third-party site it mirrored, which this
//!   lab does not mirror.
//! - the middleware lives here (in the source it was in the crate root); `RequestLog::len` is new, for the status command.
//! - a test is new: a cookie header is stored as its byte length and never as its value.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::AppState;

/// Bounded ring size.
const CAPACITY: usize = 2000;
/// Headers whose VALUE never enters the log: only its length does, so a session cookie or an `Authorization` header is
/// still visible as "a credential was sent, this many bytes of one" without exposing it.
const REDACTED_HEADERS: [&str; 2] = ["cookie", "authorization"];

#[derive(Debug, Clone, Serialize)]
pub struct RecordedRequest {
    pub ts_unix_ms: u64,
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub status: u16,
    pub duration_ms: u64,
    /// Every request header, name preserved as sent; `cookie` and `authorization` values are replaced by
    /// [`REDACTED_HEADERS`]'s rule.
    pub headers: Vec<(String, String)>,
    pub user_agent: Option<String>,
    pub x_operation_id: Option<String>,
}

#[derive(Default)]
pub struct RequestLog(Mutex<VecDeque<RecordedRequest>>);

impl RequestLog {
    pub fn new() -> Self {
        Self(Mutex::new(VecDeque::with_capacity(CAPACITY)))
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, VecDeque<RecordedRequest>> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn push(&self, entry: RecordedRequest) {
        let mut log = self.guard();
        if log.len() >= CAPACITY {
            log.pop_front();
        }
        log.push_back(entry);
    }

    pub fn since(&self, since_ms: Option<u64>) -> Vec<RecordedRequest> {
        self.guard().iter().filter(|r| since_ms.is_none_or(|s| r.ts_unix_ms >= s)).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.guard().len()
    }

    pub fn clear(&self) {
        self.guard().clear();
    }
}

/// Redacts `cookie`/`authorization` header values to their byte length, leaving every other header (name and value) as sent.
pub fn redact_headers(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            let name_lower = name.as_str().to_ascii_lowercase();
            let shown = if REDACTED_HEADERS.contains(&name_lower.as_str()) {
                format!("<redacted:{}b>", value.len())
            } else {
                value.to_str().unwrap_or("<non-utf8>").to_string()
            };
            (name.as_str().to_string(), shown)
        })
        .collect()
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        // A clock set before the epoch says nothing useful about "now"; 0 is a visibly wrong sentinel rather than a panic.
        .unwrap_or(0)
}

/// Records one [`RecordedRequest`] per response, with `Cookie`/`Authorization` reduced to their byte length before the entry
/// enters the ring.
pub async fn record_request(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let query = req.uri().query().map(str::to_string);
    let headers = redact_headers(req.headers());
    let user_agent = req.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok()).map(str::to_string);
    let operation_id = req.headers().get("x-operation-id").and_then(|v| v.to_str().ok()).map(str::to_string);

    let response = next.run(req).await;

    state.log().push(RecordedRequest {
        ts_unix_ms: now_unix_ms(),
        method,
        path,
        query,
        status: response.status().as_u16(),
        duration_ms: start.elapsed().as_millis() as u64,
        headers,
        user_agent,
        x_operation_id: operation_id,
    });

    response
}

#[derive(Debug, Deserialize, Default)]
struct SinceQuery {
    since: Option<u64>,
}

async fn list_requests(State(state): State<AppState>, Query(q): Query<SinceQuery>) -> impl IntoResponse {
    Json(state.log().since(q.since))
}

async fn clear_requests(State(state): State<AppState>) -> impl IntoResponse {
    state.log().clear();
    StatusCode::NO_CONTENT
}

async fn health() -> impl IntoResponse {
    Json(serde_json::json!({ "ok": true }))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/__lab/requests", get(list_requests).delete(clear_requests)).route("/__lab/health", get(health))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::testutil;

    fn sample(ts_unix_ms: u64, path: &str) -> RecordedRequest {
        RecordedRequest {
            ts_unix_ms,
            method: "GET".to_string(),
            path: path.to_string(),
            query: None,
            status: 200,
            duration_ms: 1,
            headers: Vec::new(),
            user_agent: None,
            x_operation_id: None,
        }
    }

    #[test]
    fn ring_drops_the_oldest_entry_once_full() {
        let log = RequestLog::new();
        for i in 0..CAPACITY + 5 {
            log.push(sample(i as u64, "/x"));
        }
        let all = log.since(None);
        assert_eq!(all.len(), CAPACITY);
        assert_eq!(all.first().unwrap().ts_unix_ms, 5);
        assert_eq!(log.len(), CAPACITY);
    }

    #[test]
    fn since_filters_by_timestamp() {
        let log = RequestLog::new();
        log.push(sample(10, "/a"));
        log.push(sample(20, "/b"));
        log.push(sample(30, "/c"));
        let recent = log.since(Some(20));
        assert_eq!(recent.len(), 2);
        assert!(recent.iter().all(|r| r.ts_unix_ms >= 20));
    }

    #[test]
    fn clear_empties_the_ring() {
        let log = RequestLog::new();
        log.push(sample(1, "/a"));
        log.clear();
        assert!(log.since(None).is_empty());
    }

    #[test]
    fn redact_headers_hides_cookie_and_authorization_values_only() {
        let cookie_value = "visitor=abc";
        let mut headers = HeaderMap::new();
        headers.insert("cookie", cookie_value.parse().unwrap());
        headers.insert("authorization", "Custom one-two".parse().unwrap());
        headers.insert("user-agent", "test-agent".parse().unwrap());

        let redacted = redact_headers(&headers);
        let get = |name: &str| redacted.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());

        // The redacted form names a LENGTH, derived from the input rather than hardcoded.
        assert_eq!(get("cookie"), Some(format!("<redacted:{}b>", cookie_value.len())));
        assert!(get("authorization").unwrap().starts_with("<redacted:"));
        assert_eq!(get("user-agent"), Some("test-agent".to_string()));
    }

    /// Through the real server: a request carrying a cookie header comes back from `GET /__lab/requests` with the cookie's
    /// byte length and none of its value.
    #[tokio::test]
    async fn a_cookie_header_sent_to_the_lab_is_logged_as_its_length_only() {
        let (addr, _state) = testutil::serve().await;
        let cookie_value = "visitor=value-that-must-not-be-logged";
        testutil::send(addr, "GET", "/__lab/health", &[("Cookie", cookie_value)], b"").await;
        let listed = testutil::send(addr, "GET", "/__lab/requests", &[], b"").await;
        let text = listed.text();
        assert!(!text.contains("value-that-must-not-be-logged"), "the cookie value leaked into the log: {text}");
        let rows: serde_json::Value = serde_json::from_str(&text).expect("the log is JSON");
        let health = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["path"] == "/__lab/health")
            .expect("the health request was recorded");
        let cookie = health["headers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h[0].as_str().is_some_and(|n| n.eq_ignore_ascii_case("cookie")))
            .expect("the cookie header was recorded");
        assert_eq!(cookie[1], format!("<redacted:{}b>", cookie_value.len()));
    }
}
