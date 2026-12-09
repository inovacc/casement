//! Lumi's explicit, one-message round trip with the active ChatGPT site app.
//!
//! `/chat2chat <message>` is a local Lumi command. Its argument is the exact text the person
//! asks Casement to send; it is not model-authored JavaScript. The command requires separate
//! page-read and page-actions grants for ChatGPT, and returns page text as untrusted content.

use serde_json::Value;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Webview};

const MAX_MESSAGE_CHARS: usize = 1_000;
const MAX_REPLY_CHARS: usize = 4_000;
const WAIT_FOR_SCRIPT: Duration = Duration::from_secs(4);
const WAIT_FOR_REPLY: Duration = Duration::from_secs(90);
const POLL_EVERY: Duration = Duration::from_millis(700);

#[tauri::command]
pub(crate) async fn chatgpt_chat2chat(message: String, app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || run(&app, &message))
        .await
        .map_err(|_| "Lumi could not finish the ChatGPT exchange. Try again.".to_owned())?
}

fn run(app: &AppHandle, message: &str) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("Add the message after `/chat2chat`; nothing was sent.".to_owned());
    }
    if message.chars().count() > MAX_MESSAGE_CHARS {
        return Err(format!("Keep the message under {MAX_MESSAGE_CHARS} characters; nothing was sent."));
    }
    crate::composer_screen(message)?;

    let page = crate::tabs::active_page(app).ok_or_else(|| "Open the ChatGPT app tab first; no page message was sent.".to_owned())?;
    let app_id =
        crate::tabs::app_for_page_label(app, page.label()).ok_or_else(|| "The active page is not a registered site app.".to_owned())?;
    if app_id != "chatgpt" {
        return Err("Select the ChatGPT app tab, then run `/chat2chat` again. Nothing was sent.".to_owned());
    }
    let site = crate::apps::find(&app_id).ok_or_else(|| "The ChatGPT app is not in Casement's app list.".to_owned())?;
    let expected = site.start.and_then(|url| tauri::Url::parse(url).ok()).map(|url| url.origin());
    let current = page.url().ok().map(|url| url.origin());
    if expected.is_none() || current != expected {
        return Err("The active page is outside ChatGPT's registered address. Return to ChatGPT; nothing was sent.".to_owned());
    }
    let store = app.try_state::<crate::theme::Store>().ok_or_else(|| "Casement preferences are not ready; nothing was sent.".to_owned())?;
    let permissions = store.0.lock().map_err(|_| "Casement preferences are unavailable; nothing was sent.".to_owned())?;
    let can_read = permissions.site_capability("chatgpt", "page_read");
    let can_act = permissions.site_capability("chatgpt", "page_actions");
    drop(permissions);
    if !can_read {
        return Err("Turn on `/preference chatgpt.page-read on` before Lumi reads the ChatGPT page. Nothing was sent.".to_owned());
    }
    if message.eq_ignore_ascii_case("inspect") {
        return inspect_composers(&page);
    }
    if !can_act {
        return Err("Turn on both `/preference chatgpt.page-read on` and `/preference chatgpt.page-actions on` before using `/chat2chat`. Nothing was sent.".to_owned());
    }

    let before = send_exact_message(&page, message)?;
    let deadline = Instant::now() + WAIT_FOR_REPLY;
    let mut prior = String::new();
    let mut stable = 0u8;
    while Instant::now() < deadline {
        std::thread::sleep(POLL_EVERY);
        let state = read_latest_reply(&page, before)?;
        let reply = state.get("reply").and_then(Value::as_str).unwrap_or_default().trim();
        if reply.is_empty() {
            continue;
        }
        if reply == prior {
            stable = stable.saturating_add(1);
        } else {
            prior.clear();
            prior.push_str(reply);
            stable = 0;
        }
        let finished = state.get("finished").and_then(Value::as_bool).unwrap_or(false);
        if finished && stable >= 1 {
            let reply: String = reply.chars().take(MAX_REPLY_CHARS).collect();
            let cut = state.get("reply").and_then(Value::as_str).is_some_and(|full| full.chars().count() > MAX_REPLY_CHARS);
            return Ok(format!("ChatGPT replied (untrusted page text):\n{}{}", reply, if cut { "\n[Reply shortened.]" } else { "" }));
        }
    }
    Err("ChatGPT did not finish a reply within 90 seconds. The message was sent; check the ChatGPT tab before retrying.".to_owned())
}

fn script_value(page: &Webview, script: String) -> Result<Value, String> {
    let (reply, answer) = mpsc::channel::<String>();
    page.eval_with_callback(script, move |raw| {
        let _ = reply.send(raw);
    })
    .map_err(|_| "Casement could not read the ChatGPT page. Nothing further was done.".to_owned())?;
    let raw = answer.recv_timeout(WAIT_FOR_SCRIPT).map_err(|_| "ChatGPT did not answer the page check in time.".to_owned())?;
    serde_json::from_str(&raw).map_err(|_| "ChatGPT returned an unreadable page result.".to_owned())
}

fn send_exact_message(page: &Webview, message: &str) -> Result<usize, String> {
    let text = serde_json::to_string(message).map_err(|_| "The message could not be prepared.".to_owned())?;
    let script = format!(
        r#"(() => {{
      const message = {text};
      const selector = '#prompt-textarea, textarea, [contenteditable="true"][role="textbox"], [contenteditable="true"]';
      const composer = document.querySelector(selector);
      if (!composer) return {{ ok: false, reason: 'composer' }};
      // Each answer's text is a `[data-response-body]` element; `[data-message-author-role]` matched nothing on 2026-11-27 (console
      // probe in the ChatGPT tab, see chatgpt_consult.rs).
      const before = document.querySelectorAll('[data-response-body]').length;
      composer.focus();
      if (composer instanceof HTMLTextAreaElement || composer instanceof HTMLInputElement) {{
        const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(composer), 'value')?.set;
        if (!setter) return {{ ok: false, reason: 'composer' }};
        setter.call(composer, message);
        composer.dispatchEvent(new InputEvent('input', {{ bubbles: true, inputType: 'insertText', data: message }}));
      }} else {{
        composer.textContent = '';
        if (!document.execCommand('insertText', false, message)) return {{ ok: false, reason: 'composer' }};
        composer.dispatchEvent(new InputEvent('input', {{ bubbles: true, inputType: 'insertText', data: message }}));
      }}
      const send = document.querySelector('button[data-testid="send-button"], button[aria-label="Send"]');
      if (!(send instanceof HTMLButtonElement) || send.disabled) return {{ ok: false, reason: 'send' }};
      send.click();
      return {{ ok: true, before }};
    }})()"#
    );
    let result = script_value(page, script)?;
    if result.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(match result.get("reason").and_then(Value::as_str) {
            Some("composer") => {
                "Casement could not find ChatGPT's message box. Refresh ChatGPT and try again; no message was sent.".to_owned()
            }
            Some("send") => "ChatGPT's send control is unavailable. Check the page before trying again.".to_owned(),
            _ => "ChatGPT's page could not accept the message. Check the page before trying again.".to_owned(),
        });
    }
    result
        .get("before")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| "Casement could not identify the new ChatGPT reply.".to_owned())
}

fn inspect_composers(page: &Webview) -> Result<String, String> {
    let script = r#"(() => ({
      inputs: [...document.querySelectorAll('textarea,input,[contenteditable],[role="textbox"]')]
        .filter(el => el.getClientRects().length > 0).slice(0, 12)
        .map(el => ({ tag: el.tagName.toLowerCase(), role: el.getAttribute('role'), testid: el.getAttribute('data-testid'), label: el.getAttribute('aria-label'), placeholder: el.getAttribute('placeholder') || el.getAttribute('data-placeholder'), editable: el.getAttribute('contenteditable'), className: String(el.className || '').slice(0, 80), length: el.isContentEditable ? (el.innerText || '').length : (el.value || '').length })),
      buttons: [...document.querySelectorAll('button')].filter(el => el.getClientRects().length > 0).slice(-30)
        .map(el => ({ testid: el.getAttribute('data-testid'), label: el.getAttribute('aria-label'), title: el.getAttribute('title'), disabled: el.disabled, type: el.type }))
    }))()"#;
    let found = script_value(page, script.to_owned())?;
    let items = found.get("inputs").and_then(Value::as_array).cloned().unwrap_or_default();
    if items.is_empty() {
        return Ok("ChatGPT has no visible message field right now. Refresh the ChatGPT tab and inspect it again.".to_owned());
    }
    let details = items
        .iter()
        .map(|item| {
            let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or("-");
            let length = item.get("length").and_then(Value::as_u64).unwrap_or_default();
            format!(
                "input {} role={} testid={} label={} placeholder={} editable={} class={} current-length={}",
                text("tag"),
                text("role"),
                text("testid"),
                text("label"),
                text("placeholder"),
                text("editable"),
                text("className"),
                length
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let buttons = found.get("buttons").and_then(Value::as_array).cloned().unwrap_or_default();
    let buttons = buttons
        .iter()
        .map(|item| {
            let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or("-");
            let disabled = item.get("disabled").and_then(Value::as_bool).unwrap_or(false);
            format!(
                "button testid={} label={} title={} type={} disabled={}",
                text("testid"),
                text("label"),
                text("title"),
                text("type"),
                disabled
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!("Visible ChatGPT input controls (metadata only):\n{details}\nVisible buttons:\n{buttons}"))
}

fn read_latest_reply(page: &Webview, before: usize) -> Result<Value, String> {
    let script = format!(
        r#"(() => {{
      const messages = [...document.querySelectorAll('[data-response-body]')];
      if (messages.length <= {before}) return {{ reply: '', finished: false }};
      const reply = messages[messages.length - 1].innerText || '';
      // While ChatGPT writes, a button labelled "Stop" stands where "Send" was (console probe, 2026-11-27).
      const busy = !!document.querySelector('button[aria-label="Stop"], button[data-testid="stop-button"], button[aria-label*="Stop generating"]');
      return {{ reply: reply.slice(0, {}), finished: !busy }};
    }})()"#,
        MAX_REPLY_CHARS + 1
    );
    script_value(page, script)
}
