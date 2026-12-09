//! The cookie banner, identified and accepted by the platform's decision model (operator, 2026-11-25: "el modelo de decisión
//! que se encargue de identificar y aceptar"; the path chosen: "Como the reference shell, directo", the reference shell's `decisions.rs`).
//!
//! The page script (`adjust/cookies/accept.js`, every frame) clicks a known consent manager's accept control by itself.
//! Anything else is decided here, for the top frame: when a page has loaded, Casement asks the script for a candidate (a
//! block that speaks of cookies or consent: its text and its controls' labels), screens each text with Lumi's secret
//! filter (a finding is redacted before it leaves), and asks the decision model (`POST /v1/run`, the `decide` route of
//! `platform.json`, else [`ROUTE`]) two questions: is it a cookie banner, and which control accepts all cookies. A
//! banner with a chosen control, both at [`CONFIDENCE`] or more, gets that control pressed. When the model cannot be asked
//! (no credential, no answer), the script's own phrase rule is the fallback.
//!
//! What leaves: the page's host, the banner's text (at most 600 characters) and its controls' labels; the platform keeps a
//! decision's answer 24 hours. Nothing of the person's. Each decision is logged in [`RECENT`] (no page text in it).

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Url, Webview};

/// The decision route when `platform.json` names none: the reference shell's.
pub(crate) const ROUTE: &str = "decision-fast";
/// The least confidence an answer needs to be acted on.
pub(crate) const CONFIDENCE: f64 = 0.6;
/// When the page is asked for a candidate after it loaded: a banner often appears a moment later.
const ASK_AT: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];
const KEPT: usize = 50;

/// What the script offered.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct Candidate {
    pub text: String,
    pub buttons: Vec<String>,
}

/// What the model answered, as read.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Verdict {
    pub banner: bool,
    pub banner_confidence: Option<f64>,
    /// The control's index, `None` for "none".
    pub control: Option<usize>,
    pub control_confidence: Option<f64>,
}

impl Verdict {
    /// The control to press: a banner and a control, each confident enough (a missing confidence counts as enough).
    pub(crate) fn press(&self) -> Option<usize> {
        let sure = |c: Option<f64>| c.is_none_or(|c| c >= CONFIDENCE);
        (self.banner && sure(self.banner_confidence) && sure(self.control_confidence)).then_some(self.control).flatten()
    }
}

/// One decision, for the log.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Decision {
    pub at: String,
    pub host: String,
    pub outcome: String,
    pub verdict: Option<Verdict>,
    pub pressed: Option<String>,
}

pub(crate) static RECENT: Mutex<Vec<Decision>> = Mutex::new(Vec::new());

fn keep(d: Decision) {
    let mut recent = RECENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    recent.push(d);
    let over = recent.len().saturating_sub(KEPT);
    recent.drain(..over);
}

/// A text as it may leave: the secret filter's redaction of it.
fn screened(text: &str) -> Result<String, String> {
    let filter = lumi::host::secret_filter::Filter::default();
    filter.redact_outbound(text).map(|r| r.text).map_err(|_| "the secret filter could not run, so nothing was sent".to_owned())
}

/// The decision model's input for a candidate on `host` (the reference shell's shape: `state`, and `questions` whose `criteria` is an
/// object option -> when to pick it).
pub(crate) fn input_of(host: &str, c: &Candidate) -> Result<Value, String> {
    let text = screened(&c.text)?;
    let buttons: Vec<String> = c.buttons.iter().map(|b| screened(b)).collect::<Result<_, _>>()?;
    let mut options = serde_json::Map::new();
    for (i, b) in buttons.iter().enumerate() {
        options.insert(i.to_string(), Value::from(format!("the control labelled \"{b}\"")));
    }
    options.insert("none".into(), Value::from("no control accepts all cookies"));
    Ok(json!({
        "state": { "site": host, "text": text, "controls": buttons },
        "questions": {
            "banner": {
                "type": "choice",
                "instructions": "Is this block of a web page a cookie or consent banner that asks the visitor to accept cookies?",
                "criteria": {
                    "cookie_banner": "it asks to accept, reject or configure cookies or tracking",
                    "other": "anything else: a newsletter, a login, an article, an offer, a notice",
                },
            },
            "control": {
                "type": "choice",
                "instructions": "Which control accepts all cookies? Never one that rejects, configures or only allows necessary cookies.",
                "criteria": Value::Object(options),
            },
        },
    }))
}

fn choice(answer: &Value) -> Option<&str> {
    ["choice", "answer", "value", "label"].iter().find_map(|k| answer[*k].as_str())
}

/// Reads the platform's answer to [`input_of`].
pub(crate) fn verdict_of(value: &Value) -> Option<Verdict> {
    let answers = &value["result"]["answers"];
    let banner = choice(&answers["banner"])?;
    let control = choice(&answers["control"]);
    Some(Verdict {
        banner: banner == "cookie_banner",
        banner_confidence: answers["banner"]["confidence"].as_f64(),
        control: control.and_then(|c| c.parse::<usize>().ok()),
        control_confidence: answers["control"]["confidence"].as_f64(),
    })
}

fn eval(page: &Webview, script: &str) -> Option<Value> {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    page.eval_with_callback(script, move |json| {
        let _ = tx.send(json);
    })
    .ok()?;
    serde_json::from_str(&rx.recv_timeout(Duration::from_secs(5)).ok()?).ok()
}

/// Asks the platform's decision model.
fn ask(app: &AppHandle, input: &Value) -> Result<Value, String> {
    let secret = crate::credential::PlatformCredential::new().secret().ok_or("no platform credential")?;
    let credential = platformknowledge::Credential::new(&secret).ok_or("the platform credential is not usable")?;
    let cfg = crate::platform_config::path(app).ok().map(|p| crate::platform_config::read(&p)).unwrap_or_default();
    let base = cfg.base_address.filter(|a| !a.is_empty()).unwrap_or_else(|| platformknowledge::DEFAULT_BASE_URL.to_owned());
    let route = cfg.routes.decide.filter(|r| !r.is_empty()).unwrap_or_else(|| ROUTE.to_owned());
    let inner = platformknowledge::http::ReqwestTransport::new().map_err(|e| e.to_string())?;
    // Recorded whole by the outbound collector (`outbound.rs`).
    let transport = crate::outbound::Recording { inner, purpose: "decide.consent" };
    let client = platformknowledge::Client::new(transport, &base, credential);
    let operation = platformknowledge::fresh_operation_id("consent").map_err(|e| e.to_string())?;
    client.run(&operation, &route, input, true).map_err(|e| e.to_string())
}

/// A page of tab `page` finished loading `url`: its cookie banner is looked for and decided, on a thread of its own.
pub(crate) fn loaded(app: &AppHandle, page: &Webview, url: &Url) {
    if !matches!(url.scheme(), "https" | "http") {
        return;
    }
    let (app, page, host) = (app.clone(), page.clone(), url.host_str().unwrap_or_default().to_owned());
    let _ = std::thread::Builder::new().name("consent".into()).spawn(move || decide(&app, &page, &host));
}

fn decide(app: &AppHandle, page: &Webview, host: &str) {
    let mut found = None;
    for wait in ASK_AT {
        std::thread::sleep(wait);
        let offered = eval(page, "window.__casementCookies ? window.__casementCookies.candidate() : null");
        if let Some(c) = offered.and_then(|v| serde_json::from_value::<Candidate>(v).ok()) {
            found = Some(c);
            break;
        }
    }
    let Some(candidate) = found else { return };
    let now = || chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let answer = input_of(host, &candidate).and_then(|input| ask(app, &input));
    let decision = match answer.map(|v| verdict_of(&v)) {
        Ok(Some(verdict)) => {
            let pressed = verdict.press().and_then(|i| {
                let ok = eval(page, &format!("window.__casementCookies.press({i})")).and_then(|v| v.as_bool()).unwrap_or(false);
                ok.then(|| candidate.buttons.get(i).cloned().unwrap_or_default())
            });
            let outcome = if pressed.is_some() {
                "pressed"
            } else if verdict.banner {
                "banner, nothing pressed"
            } else {
                "not a banner"
            };
            Decision { at: now(), host: host.to_owned(), outcome: outcome.to_owned(), verdict: Some(verdict), pressed }
        }
        Ok(None) => Decision { at: now(), host: host.to_owned(), outcome: "the model gave no choice".into(), verdict: None, pressed: None },
        Err(why) => {
            // The model could not be asked: the script's phrase rule decides.
            let fell = eval(page, "window.__casementCookies.pressPhrase()").and_then(|v| v.as_bool()).unwrap_or(false);
            let outcome = format!("model not asked ({why}); phrase rule {}", if fell { "pressed" } else { "found nothing" });
            Decision { at: now(), host: host.to_owned(), outcome, verdict: None, pressed: None }
        }
    };
    keep(decision);
}

/// The last decisions, newest last (`/consent` in the panel).
#[tauri::command]
pub(crate) fn consent_recent() -> Vec<Decision> {
    RECENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate() -> Candidate {
        Candidate { text: "wir verwenden cookies. ablehnen alles klar".into(), buttons: vec!["ablehnen".into(), "alles klar".into()] }
    }

    #[test]
    fn the_input_holds_the_site_the_text_and_one_option_per_control() {
        let input = input_of("www.example.de", &candidate()).unwrap();
        assert_eq!(input["state"]["site"], "www.example.de");
        assert_eq!(input["state"]["controls"], json!(["ablehnen", "alles klar"]));
        let options = input["questions"]["control"]["criteria"].as_object().unwrap();
        assert_eq!(options.keys().collect::<Vec<_>>(), ["0", "1", "none"]);
        assert_eq!(options["1"], "the control labelled \"alles klar\"");
        let card = format!("4{}", "1".repeat(15));
        let leaked = input_of("x", &Candidate { text: format!("pay with {card}"), buttons: vec![] }).unwrap();
        assert!(!leaked["state"]["text"].as_str().unwrap().contains(&card), "a secret is redacted before it leaves");
    }

    #[test]
    fn a_confident_banner_answer_presses_its_control_and_a_doubtful_one_presses_nothing() {
        let answer = |banner: &str, bc: f64, control: &str, cc: f64| json!({"result": {"answers": {"banner": {"choice": banner, "confidence": bc}, "control": {"choice": control, "confidence": cc}}}});
        assert_eq!(verdict_of(&answer("cookie_banner", 0.9, "1", 0.8)).unwrap().press(), Some(1));
        assert_eq!(verdict_of(&answer("cookie_banner", 0.9, "none", 0.8)).unwrap().press(), None);
        assert_eq!(verdict_of(&answer("cookie_banner", 0.4, "1", 0.8)).unwrap().press(), None, "not sure it is a banner");
        assert_eq!(verdict_of(&answer("other", 0.9, "1", 0.9)).unwrap().press(), None);
        assert_eq!(verdict_of(&json!({"result": {"answers": {}}})), None);
    }
}
