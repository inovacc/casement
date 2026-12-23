//! `/tab file [@<app>] <path>`: a file from this computer's disk given to the page's file input, as a person does with the
//! page's own "attach" control (BUGS B-no-way-to-give-a-page-a-file: two files had been carried into a page as base64 text, in
//! pieces, through `/tab run`).
//!
//! Proven first in the live page (ChatGPT's chat, 2026-12-22, through `/tab run @chatgpt`): the form holds four file inputs,
//! three of them for images or video and one with no `accept` and `multiple`; a `File` put on that one with a `change` event
//! drew its name in the form. Here the engine itself puts the file on the input (`DOM.setFileInputFiles`), so the bytes never
//! pass through a line of text and the page sees the name, type and size of the real file.
//!
//! Nothing is sent: the file only waits in the page's form, as after a person chose it. What the page does with it is the page's.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::{AppHandle, Webview};

pub(crate) const USAGE: &str =
    "Use /tab file [@<app>] <path of a file on this computer>: it is given to the page's file input and nothing is sent.";

/// The input a file goes to: the one that takes any file and several at once, else the first one.
const INPUT: &str = "(() => { const all = [...document.querySelectorAll('input[type=file]')]; \
                     return all.find((i) => i.multiple && !i.accept) || all[0] || null; })()";

/// The longest the engine is waited for.
const WAIT: Duration = Duration::from_secs(20);

/// The target word (what follows `@`), when there is one, and the rest of the line.
pub(crate) fn split_target(args: &str) -> (Option<&str>, &str) {
    let args = args.trim();
    match args.strip_prefix('@') {
        Some(after) => {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            (Some(&after[..end]), after[end..].trim())
        }
        None => (None, args),
    }
}

/// A path as typed, without the quotes around it. A quoted path is the whole text: with words after its closing quote, or a quote
/// that never closes, it is a wrong use and is said as one, not as a file that cannot be found (Codex review, 2026-12-22).
pub(crate) fn unquoted(text: &str) -> Option<&str> {
    let Some(inner) = text.strip_prefix('"') else { return Some(text.trim()) };
    let end = inner.find('"')?;
    inner[end + 1..].trim().is_empty().then(|| inner[..end].trim())
}

/// The target, when there is one, and the path.
fn parse(args: &str) -> Result<(Option<&str>, PathBuf), String> {
    let (target, rest) = split_target(args);
    let path = unquoted(rest).ok_or_else(|| USAGE.to_owned())?;
    if path.is_empty() || target == Some("") {
        return Err(USAGE.to_owned());
    }
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err(format!("The path must be whole, from its drive: {}", path.display()));
    }
    Ok((target, path))
}

/// The file's size, when the path is a file that can be read.
pub(crate) fn size_of(path: &Path) -> Result<u64, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    Ok(meta.len())
}

#[tauri::command]
pub(crate) async fn tab_file(args: String, app: AppHandle) -> Result<String, String> {
    let (target, path) = parse(&args)?;
    let bytes = size_of(&path)?;
    let view = crate::tabs::page_for(&app, target).await?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let given = path.clone();
    tauri::async_runtime::spawn_blocking(move || give(&view, &given)).await.map_err(|e| e.to_string())??;
    Ok(format!("Gave {name} ({bytes} bytes) to the page's file input. Nothing was sent."))
}

/// Puts `path` on the page's file input and waits for the engine to say it did.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn give(view: &Webview, path: &Path) -> Result<(), String> {
    use std::sync::mpsc;
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::HSTRING;

    let (done, wait) = mpsc::channel::<Result<(), String>>();
    let file = path.to_string_lossy().into_owned();
    let asked = view.with_webview(move |platform| {
        // SAFETY: runs on the interface thread that owns the controller, which `with_webview` hands out live.
        let Ok(core) = (unsafe { platform.controller().CoreWebView2() }) else {
            let _ = done.send(Err("The tab has no engine object.".to_owned()));
            return;
        };
        let (again, late) = (core.clone(), done.clone());
        let found = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            let object = result
                .map_err(|e| e.message())
                .and_then(|()| serde_json::from_str::<serde_json::Value>(&json).map_err(|e| e.to_string()))
                .and_then(|answer| {
                    answer
                        .pointer("/result/objectId")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| "The page has no file input.".to_owned())
                });
            let object = match object {
                Ok(object) => object,
                Err(e) => {
                    let _ = late.send(Err(e));
                    return Ok(());
                }
            };
            let last = late.clone();
            let set = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _json| {
                let _ = last.send(result.map_err(|e| format!("The engine did not take the file: {}", e.message())));
                Ok(())
            }));
            let params = serde_json::json!({ "files": [file.as_str()], "objectId": object }).to_string();
            // SAFETY: `again` is live on its own thread; the strings outlive the call and the engine keeps its own reference to
            // the handler, which it calls once.
            if let Err(e) =
                unsafe { again.CallDevToolsProtocolMethod(&HSTRING::from("DOM.setFileInputFiles"), &HSTRING::from(params.as_str()), &set) }
            {
                let _ = late.send(Err(e.message()));
            }
            Ok(())
        }));
        let params = serde_json::json!({ "expression": INPUT, "returnByValue": false }).to_string();
        // SAFETY: as above.
        if let Err(e) =
            unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from("Runtime.evaluate"), &HSTRING::from(params.as_str()), &found) }
        {
            let _ = done.send(Err(e.message()));
        }
    });
    asked.map_err(|e| e.to_string())?;
    wait.recv_timeout(WAIT).map_err(|_| format!("The engine did not answer in {} s.", WAIT.as_secs()))?
}

#[cfg(not(windows))]
pub(crate) fn give(_view: &Webview, _path: &Path) -> Result<(), String> {
    Err("Giving a file to a page is written for Windows only.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_a_whole_path_and_maybe_an_application() {
        assert_eq!(parse(r"@chatgpt C:\docs\BUGS.md").unwrap(), (Some("chatgpt"), PathBuf::from(r"C:\docs\BUGS.md")));
        assert_eq!(parse(r#"  "C:\my docs\a b.md"  "#).unwrap(), (None, PathBuf::from(r"C:\my docs\a b.md")));
        assert_eq!(parse(r"@whatsapp:work D:\x.pdf").unwrap().0, Some("whatsapp:work"));
        assert_eq!(parse("").unwrap_err(), USAGE);
        assert_eq!(parse(r#""C:\docs\a.md" extra"#).unwrap_err(), USAGE, "text after the closing quote");
        assert_eq!(parse(r#""C:\docs\a.md"#).unwrap_err(), USAGE, "a quote that never closes");
        assert_eq!(parse(r#""""#).unwrap_err(), USAGE, "nothing between the quotes");
        assert_eq!(parse("@chatgpt").unwrap_err(), USAGE);
        assert_eq!(parse("@ C:\\a.md").unwrap_err(), USAGE);
        assert!(parse("docs/BUGS.md").unwrap_err().starts_with("The path must be whole"));
    }

    #[test]
    fn a_folder_or_a_missing_path_is_refused_before_the_page_is_touched() {
        let folder = std::env::temp_dir();
        assert!(size_of(&folder).unwrap_err().ends_with("is not a file."));
        assert!(size_of(&folder.join("casement-no-such-file-7f3a.bin")).unwrap_err().contains("cannot be read"));
    }
}
