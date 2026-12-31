//! Page adjustments per site, brought from an earlier application of the same author (its `crates/browser/src/adjust.rs` and
//! `sites/linkedin/adjust.{js,json}` at 6210583; operator, 2026-11-25: "algo que eliminaba esa franja roja de LinkedIn ... traer para acá"): a script injected
//! when a page's document is created that hides what `adjust/<site>/adjust.json` names. Today LinkedIn's red
//! payment-failure banner, matched by its exact sentence in English, Portuguese and Spanish. It hides with CSS and a
//! mutation observer and never clicks, navigates or reads a cookie (`adjust/linkedin/adjust.js`, tested in
//! `packs-tests/linkedin-adjust`).
//!
//! Every tab gets the script; it runs only on a LinkedIn address, so a LinkedIn page opened in a Browser tab is adjusted
//! too. Where the earlier application had a host setting per adjustment (default on), Casement has none yet: the adjustment is on.

const LINKEDIN_JS: &str = include_str!("../../adjust/linkedin/adjust.js");
const COOKIES_JS: &str = include_str!("../../adjust/cookies/accept.js");
const SECRET_FIELDS_JS: &str = include_str!("../../adjust/inject/secret-fields.js");

/// The initialization script of every frame of a page webview: the page's cookie banner accepted at once (operator,
/// 2026-11-25: "algún tipo de script que acepte las cookies inmediatamente de cualquier página"). The person's standing
/// choice for Casement's tabs, not the most private one. Tested in `packs-tests/cookies`.
pub(crate) fn cookies() -> String {
    format!("(function () {{\n{COOKIES_JS}\n;casementCookies(window);\n}})();")
}

/// The script of every frame that tells Casement, without the value, that a field for a password or a code holds something
/// (`calls.rs`, BACKLOG B-157). Tested in `packs-tests/inject`.
pub(crate) fn secret_fields() -> &'static str {
    SECRET_FIELDS_JS
}

const LINKEDIN_JSON: &str = include_str!("../../adjust/linkedin/adjust.json");

/// The earlier application's LinkedIn profile reader (`sites/linkedin/extract/profile.js` and the four libraries its pack
/// delivers in front of it, at 6210583), copied to `adjust/linkedin/profile/`.
const PROFILE_PARTS: [&str; 5] = [
    include_str!("../../adjust/linkedin/profile/dom.js"),
    include_str!("../../adjust/linkedin/profile/sections.js"),
    include_str!("../../adjust/linkedin/profile/entries.js"),
    include_str!("../../adjust/linkedin/profile/state.js"),
    include_str!("../../adjust/linkedin/profile/profile.js"),
];

/// Where the full reading leaves its answer in the page, for the host to collect (`web::read_with`).
pub(crate) const PROFILE_SLOT: &str = "__casementProfile";

fn profile_body(args: &str, pack: &str) -> String {
    let [dom, sections, entries, state, profile] = PROFILE_PARTS;
    format!("var __packArgs = {args};\n{pack}\n{dom}\n;\n{sections}\n;\n{entries}\n;\n{state}\n;\nreturn (\n{profile}\n);")
}

/// The script that reads the LinkedIn profile open in a page as structured data: name, headline, place, about, the
/// current role, experience, education, skills, languages and the rest that reader gives, with `state` saying when
/// the page is not a profile (sign-in wall, not found, not drawn). No `pack` is given, so it reads the page as drawn and
/// never scrolls: the synchronous reading (tested in `packs-tests/linkedin-profile`). On LinkedIn itself the sections
/// below the top card are drawn only when scrolled to (2026-11-25: eight profiles read with `experience: not_visited`),
/// so the hunter uses [`linkedin_profile_full`].
#[allow(dead_code)] // the synchronous reading, kept for a page already scrolled
pub(crate) fn linkedin_profile() -> String {
    format!("(function () {{\n{}\n}})()", profile_body("{}", ""))
}

/// The full reading of that reader (`mode=full`): the page is scrolled in bounded steps with the `pack` this script gives
/// (`scrollStep` scrolls by most of a screen, `sleep` waits), so the lazily drawn sections render, then read. The reading
/// is asynchronous: this script starts it and answers `{"pending": PROFILE_SLOT}`; the answer lands in
/// `window[PROFILE_SLOT]` as `{"done": true, "value": …}` or `{"done": true, "error": …}`.
/// The `pack` a reader of that origin is given here: a scroll by most of a screen, and a wait.
const PACK: &str = "var pack = { scrollStep: function () { window.scrollBy(0, Math.round((window.innerHeight || 800) * 0.85)); return Promise.resolve(); }, sleep: function (ms) { return new Promise(function (r) { setTimeout(r, ms); }); } };";

/// A script that starts `body` (a function body that returns a value or a promise of one), answers
/// `{"pending": slot}`, and leaves the result in `window[slot]` as `{"done": true, "value": …}` or
/// `{"done": true, "error": …}` (collected by `web::run_extra`).
pub(crate) fn pending(slot: &str, body: &str) -> String {
    format!(
        "(function () {{\nwindow.{slot} = null;\nvar run = function () {{\n{body}\n}};\nPromise.resolve().then(run).then(function (v) {{ window.{slot} = {{ done: true, value: v }}; }}, function (e) {{ window.{slot} = {{ done: true, error: String(e && e.message || e) }}; }});\nreturn {{ pending: \"{slot}\" }};\n}})()"
    )
}

pub(crate) fn linkedin_profile_full() -> String {
    pending(PROFILE_SLOT, &profile_body("{ mode: \"full\" }", PACK))
}

const INBOX_JS: &str = include_str!("../../adjust/linkedin/inbox/inbox.js");

/// The earlier application's LinkedIn inbox reader (`adjust/linkedin/inbox/inbox.js`): the conversation list as data, each row's
/// participants, time, last message's preview, unread mark and label (InMail, Sponsored…), read without opening or
/// pressing anything. Asynchronous ([`pending`]).
pub(crate) fn linkedin_inbox() -> String {
    pending("__casementInbox", &format!("{PACK}\nreturn (\n{INBOX_JS}\n);"))
}

const THREAD_JS: &str = include_str!("../../adjust/linkedin/inbox/thread.js");

/// A call on `window.__casementThread` (`adjust/linkedin/inbox/thread.js`), installed first when the page lacks it.
pub(crate) fn linkedin_thread(call: &str) -> String {
    format!("(function () {{\n{THREAD_JS}\nif (!window.__casementThread) window.__casementThread = casementThread(window);\nreturn window.__casementThread.{call};\n}})()")
}

/// The open conversation read whole (`read()` of `thread.js`), asynchronous ([`pending`]).
pub(crate) fn linkedin_thread_read() -> String {
    pending("__casementThreadRead", &format!("{THREAD_JS}\nif (!window.__casementThread) window.__casementThread = casementThread(window);\nreturn window.__casementThread.read();"))
}

/// The initialization script of a page webview: LinkedIn's adjustments, run on a LinkedIn address only.
pub(crate) fn script() -> String {
    let config: serde_json::Value = serde_json::from_str(LINKEDIN_JSON).expect("adjust/linkedin/adjust.json is valid (tested)");
    format!(
        "(function () {{\n  if (!/(^|\\.)linkedin\\.com$/.test(location.hostname)) return;\n{LINKEDIN_JS}\n;casementAdjust({config});\n}})();"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_carries_the_payment_banner_and_runs_on_linkedin_only() {
        let s = script();
        assert!(s.contains("function casementAdjust") && s.contains("payment_banner") && s.contains("hide_payment_banner"));
        assert!(s.contains("linkedin\\.com$/.test(location.hostname)) return;"), "a guard by host");
        let v: serde_json::Value = serde_json::from_str(LINKEDIN_JSON).unwrap();
        let phrases = v["adjustments"][0]["phrases"].as_array().unwrap();
        assert_eq!(phrases.len(), 3, "English, Portuguese, Spanish");
        assert!(s.trim_end().ends_with("})();"));
    }

    #[test]
    fn the_full_reading_starts_with_a_pack_and_answers_where_its_result_lands() {
        let s = linkedin_profile_full();
        assert!(s.contains("var __packArgs = { mode: \"full\" };") && s.contains("scrollStep: function") && s.contains("sleep: function"));
        assert!(s.contains("return { pending: \"__casementProfile\" };") && s.ends_with("})()"));
    }

    #[test]
    fn the_profile_reader_is_one_expression_with_no_pack() {
        let s = linkedin_profile();
        assert!(s.starts_with("(function () {\nvar __packArgs = {};") && s.ends_with("\n);\n})()"));
        assert!(s.contains("function liArgs") && s.contains("var ARGS = liArgs();"));
        assert!(!PROFILE_PARTS[4].trim_end().ends_with(';'), "the reader is one expression the wrapper returns");
    }

    #[test]
    fn the_cookie_script_is_called_on_its_window() {
        let s = cookies();
        assert!(
            s.contains("function casementCookies") && s.contains(";casementCookies(window);") && s.contains("onetrust-accept-btn-handler")
        );
    }
}
