//! The platform key of a new installation, taken in Lumi's panel (`spec/20` §4.1.1, R-20.43 to R-20.53; BUGS
//! B-no-way-to-enter-the-platform-key). Everything before the key is deterministic: there is no AI until the key is stored.
//!
//! The person pastes the key into the setup card's masked field (`src/setup-form.tsx`), never into the chat. [`configure`]
//! checks its shape locally, then sends one `GET /v1/models` with it: no model runs, nothing is charged, nothing changes on the
//! platform. A 200 stores the key in the Windows Credential Manager ([`PlatformCredential::store`], read back to confirm) and
//! keeps the routes the answer lists; 401 or 403 is `rejected`; anything else is `unreachable`, and nothing is stored.
//!
//! Why `/v1/models` and not the library's `Pending::check` (`GET /v1/capabilities`): observed 2026-12-11 with this machine's key
//! (`/platform discover`), `/v1/capabilities` answers `{"capabilities": …}` and `/v1/models` answers `{"object", "data": [{"id",
//! "object", "created", "owned_by", "endpoint"}]}`; the library's `DiscoverAnswer::parse` reads neither (it wants `operations`),
//! so its check would call a valid key unreachable. The route is the first `id` of `data`, kept in memory and asked again with the
//! stored key at start ([`refresh`]); a route the person wrote in `platform.json` still wins ([`route`]).
//!
//! The same [`configure`] serves `casement --platform-key-import` (`credential.rs`), so the pipe and the card take one path.

use crate::{credential::PlatformCredential, platform_config};
use lumi::platform::{Binding, InovaCc};
use lumi::transport::wire::{CredentialHandle, Method, Post, PostRequest, Wire};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use zeroize::Zeroizing;

/// The longest key taken, in bytes (Sounding's limit, `crates/app/src/lumi.rs` `validate_platform_credential`).
const KEY_MAX: usize = 512;
/// The binding's list of the routes this key may name.
const MODELS_PATH: &str = "/v1/models";

/// The routes the last `/v1/models` answer listed for the stored key; `None` until one was read.
static ROUTES: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// What a submission of the card ended in. No variant carries any part of the key.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SetupResult {
    /// The platform accepted the key; it is in the Credential Manager and reads back the same.
    Stored,
    /// The platform refused the key (401 or 403).
    Rejected,
    /// Empty, longer than [`KEY_MAX`], or holding a space or a control character: nothing was sent.
    Malformed,
    /// No usable answer: the platform could not be reached, or its answer could not be read. Nothing was stored.
    Unreachable,
    /// Accepted by the platform, but the Credential Manager refused it or did not give it back the same.
    StoreFailed,
}

/// The pasted value, trimmed of the white space a paste adds; `None` when it cannot be a key.
pub(crate) fn validate(raw: &str) -> Option<Zeroizing<String>> {
    let value = raw.trim();
    let bad = value.is_empty() || value.len() > KEY_MAX || value.chars().any(|c| c.is_whitespace() || c.is_control());
    (!bad).then(|| Zeroizing::new(value.to_owned()))
}

/// The route names of a `/v1/models` answer: each `id` of `data`, in order, without empty or repeated ones.
pub(crate) fn routes_of(body: &[u8]) -> Option<Vec<String>> {
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut out: Vec<String> = Vec::new();
    for id in json.get("data")?.as_array()?.iter().filter_map(|r| r.get("id")?.as_str()) {
        if !id.is_empty() && !out.iter().any(|r| r == id) {
            out.push(id.to_owned());
        }
    }
    Some(out)
}

/// The endpoint a listing gives a route that takes infer's native path (ai-api contract 2.52.0, told by the platform session
/// on 2026-12-24 with `src/models.rs:118-120`; the listing this installation read that day still had none).
const NATIVE_ENDPOINT: &str = "/v1/native";

/// The routes `infer` may choose from: when the listing marks any row with [`NATIVE_ENDPOINT`], only those rows, since a
/// route without the native path answers `route_forbidden` by design (BUGS `B-first-listed-route-forbidden`); a listing
/// that marks none (the earlier form) gives every id, as before.
pub(crate) fn infer_routes_of(body: &[u8]) -> Option<Vec<String>> {
    let all = routes_of(body)?;
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    let native: Vec<&str> = json
        .get("data")?
        .as_array()?
        .iter()
        .filter(|r| r.get("endpoint").and_then(|e| e.as_str()) == Some(NATIVE_ENDPOINT))
        .filter_map(|r| r.get("id")?.as_str())
        .collect();
    if native.is_empty() {
        return Some(all);
    }
    Some(all.into_iter().filter(|id| native.contains(&id.as_str())).collect())
}

enum Models {
    Routes(Vec<String>),
    Rejected,
    Unreachable,
}

fn models(base: &str, key: &[u8]) -> Models {
    let mut wire = Wire::new(base.trim_end_matches('/'), MODELS_PATH);
    wire.method = Method::Get;
    wire.headers.push(("accept".into(), "application/json".into()));
    let (name, prefix) = InovaCc.credential_header();
    wire.credential_header = Some((name.to_owned(), prefix.to_owned()));
    let req = PostRequest {
        wire: &wire,
        credential: CredentialHandle::new(key),
        operation_id: "platform-key-check",
        body: b"",
        timeout: Duration::from_secs(15),
        row: None,
    };
    match crate::https::HttpsPost.post(&req) {
        Ok(reply) if reply.status == 200 => infer_routes_of(&reply.body).map(Models::Routes).unwrap_or(Models::Unreachable),
        Ok(reply) if matches!(reply.status, 401 | 403) => Models::Rejected,
        _ => Models::Unreachable,
    }
}

/// The platform's base address: the one in `platform.json` when it is a secure one, else the binding's.
fn base(app: Option<&AppHandle>) -> String {
    app.and_then(|a| platform_config::path(a).ok())
        .map(|f| platform_config::read(&f))
        .and_then(|c| c.base_address)
        .filter(|a| a.to_ascii_lowercase().starts_with("https://"))
        .unwrap_or_else(|| InovaCc.default_base().to_owned())
}

/// Checks `raw` with the platform and stores it only when the platform accepts it.
pub(crate) fn configure(app: Option<&AppHandle>, raw: &str) -> SetupResult {
    let Some(key) = validate(raw) else {
        return SetupResult::Malformed;
    };
    let routes = match models(&base(app), key.as_bytes()) {
        Models::Routes(r) => r,
        Models::Rejected => return SetupResult::Rejected,
        Models::Unreachable => return SetupResult::Unreachable,
    };
    let store = PlatformCredential::new();
    if store.store(&key).is_err() || !store.secret().is_some_and(|s| *s == *key) {
        return SetupResult::StoreFailed;
    }
    *ROUTES.lock().unwrap_or_else(|e| e.into_inner()) = Some(routes);
    // A new key starts with no refused route: what the platform refused was refused for the old one (Codex review, PR 32).
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    SetupResult::Stored
}

/// Asks `/v1/models` again with the stored key and keeps its routes; nothing happens without a stored key or an answer.
pub(crate) fn refresh(app: &AppHandle) {
    let Some(key) = PlatformCredential::new().secret() else {
        return;
    };
    if let Models::Routes(r) = models(&base(Some(app)), key.as_bytes()) {
        *ROUTES.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
    }
}

/// How long a route read that got no answer waits before the next one, so an unreachable platform does not hold every turn
/// for the request's timeout (Codex review, PR 31).
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// When the platform was last asked for the routes without a stored answer.
static LAST_ASKED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Whether a route read may be sent at `now`: the first one, or one [`RETRY_AFTER`] after the last; it marks the try.
fn may_ask(now: std::time::Instant) -> bool {
    let mut last = LAST_ASKED.lock().unwrap_or_else(|e| e.into_inner());
    let allowed = last.is_none_or(|t| now.saturating_duration_since(t) >= RETRY_AFTER);
    if allowed {
        *last = Some(now);
    }
    allowed
}

/// Held while the routes are read, so concurrent callers share one read.
static READING: Mutex<()> = Mutex::new(());

/// The route of `infer`: the one the person wrote in `platform.json`, else the first `/v1/models` listed for the stored key
/// (asked now when it was never read).
pub(crate) fn route(app: &AppHandle) -> Option<String> {
    let written = platform_config::path(app).ok().map(|f| platform_config::read(&f)).and_then(|c| c.routes.infer).filter(|r| !r.is_empty());
    if written.is_some() {
        return written;
    }
    // One read at a time, and a caller that finds one in flight waits for it instead of answering "no route". Seen on
    // 2026-12-11 on another machine: at start the panel and the setup card both ask (src/lumi.tsx, src/setup-form.tsx);
    // the second found the list unread inside `may_ask`'s window, answered no route, and the card asked again for a key
    // that was stored and answering.
    if ROUTES.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        let _reading = READING.lock().unwrap_or_else(|e| e.into_inner());
        if ROUTES.lock().unwrap_or_else(|e| e.into_inner()).is_none() && may_ask(std::time::Instant::now()) {
            refresh(app);
        }
    }
    let refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    ROUTES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|r| first_not_refused(r, &refused))
}

/// The routes the platform refused for this key on a turn (`platform.route_forbidden`), so they are not chosen again
/// (spec/20 section 4.1.1 step 9). Seen on 2026-12-11 on a new installation: the first listed route was refused on every turn.
static REFUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The failure code a turn ends in when the platform refuses its route for this key.
pub(crate) const ROUTE_FORBIDDEN: &str = "platform.route_forbidden";

/// Whether a turn that failed with `code` on a route Casement chose goes on to the next listed route. `route_forbidden` is the
/// platform refusing the route for this key (spec/20 section 4.1.1 step 9). `internal_error` is taken the same way, a distance
/// from the spec recorded in docs/BUGS.md B-route-answers-internal-error: observed on 2026-12-11 with `/platform discover`, every
/// listed chat route declares `endpoint /v1/chat/completions` while the binding sends infer to the native path
/// (`binding.rs:111`), and on this operator's key `chat-5` answered `internal_error` on every turn while `kb-media` answers.
pub(crate) fn passes_over(code: &str) -> bool {
    code == ROUTE_FORBIDDEN || code == "platform.internal_error"
}

/// The first of `routes` that is not in `refused`.
fn first_not_refused(routes: &[String], refused: &[String]) -> Option<String> {
    routes.iter().find(|r| !refused.contains(r)).cloned()
}

/// Records that the platform refused `route` for this key. A route written in `platform.json` is the person's choice and
/// is never marked; the caller passes only a route this module chose.
pub(crate) fn refuse(route: &str) {
    let mut refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    if !refused.iter().any(|r| r == route) {
        refused.push(route.to_owned());
    }
}

/// `lumi_platform_setup`: the card's submission. The network call runs off the UI thread.
#[tauri::command]
pub(crate) async fn lumi_platform_setup(app: AppHandle, key: String) -> SetupResult {
    let key = Zeroizing::new(key);
    tauri::async_runtime::spawn_blocking(move || configure(Some(&app), &key)).await.unwrap_or(SetupResult::Unreachable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_trims_a_paste_and_refuses_what_cannot_be_a_key() {
        assert_eq!(validate("  abc-123\r\n").as_deref().map(String::as_str), Some("abc-123"));
        assert!(validate("").is_none());
        assert!(validate("   ").is_none());
        assert!(validate("ab c").is_none());
        assert!(validate("ab\tc").is_none());
        assert!(validate("ab\u{7}c").is_none());
        assert!(validate(&"k".repeat(KEY_MAX)).is_some());
        assert!(validate(&"k".repeat(KEY_MAX + 1)).is_none());
    }

    #[test]
    fn a_route_read_without_answer_is_tried_again_only_after_the_wait() {
        let t0 = std::time::Instant::now();
        assert!(may_ask(t0));
        assert!(!may_ask(t0 + Duration::from_secs(1)));
        assert!(!may_ask(t0 + RETRY_AFTER - Duration::from_millis(1)));
        assert!(may_ask(t0 + RETRY_AFTER));
    }

    #[test]
    fn only_a_refusal_or_an_internal_error_passes_over_a_route() {
        assert!(passes_over("platform.route_forbidden"));
        assert!(passes_over("platform.internal_error"));
        for other in ["platform.invalid_credentials", "platform.unreachable", "turn.cancelled", "", "route_forbidden"] {
            assert!(!passes_over(other), "{other}");
        }
    }

    #[test]
    fn a_refused_route_is_skipped_and_none_is_left_when_all_are() {
        let routes: Vec<String> = ["chat-5", "chat-6", "decision"].map(String::from).to_vec();
        assert_eq!(first_not_refused(&routes, &[]).as_deref(), Some("chat-5"));
        assert_eq!(first_not_refused(&routes, &["chat-5".into()]).as_deref(), Some("chat-6"));
        assert_eq!(first_not_refused(&routes, &["chat-5".into(), "chat-6".into()]).as_deref(), Some("decision"));
        assert_eq!(first_not_refused(&routes, &routes), None);
        assert_eq!(first_not_refused(&[], &[]), None);
    }

    #[test]
    fn routes_of_reads_each_data_id_in_order_once() {
        let body = br#"{"object":"list","data":[{"id":"a","object":"model"},{"id":""},{"id":"b"},{"id":"a"},{"object":"x"}]}"#;
        assert_eq!(routes_of(body), Some(vec!["a".to_owned(), "b".to_owned()]));
        assert_eq!(routes_of(br#"{"data":[]}"#), Some(vec![]));
        assert_eq!(routes_of(br#"{"capabilities":{}}"#), None);
        assert_eq!(routes_of(b"not json"), None);
    }

    #[test]
    fn infer_takes_only_native_rows_when_the_listing_marks_any() {
        let marked = br#"{"data":[{"id":"chat-5","endpoint":"/v1/chat/completions"},{"id":"chat-6","endpoint":"/v1/native"},{"id":"embed","endpoint":"/v1/embeddings"},{"id":"kb-media","endpoint":"/v1/native"}]}"#;
        assert_eq!(infer_routes_of(marked), Some(vec!["chat-6".to_owned(), "kb-media".to_owned()]));
        // The earlier listing marks none: every id, in order, as before.
        let unmarked = br#"{"data":[{"id":"chat-5","endpoint":"/v1/chat/completions"},{"id":"decision","endpoint":"/v1/run"}]}"#;
        assert_eq!(infer_routes_of(unmarked), Some(vec!["chat-5".to_owned(), "decision".to_owned()]));
        assert_eq!(infer_routes_of(br#"{"data":[]}"#), Some(vec![]));
        assert_eq!(infer_routes_of(b"not json"), None);
    }
}
