//! Captures the file a page offers for download, inside the page, without the engine's own download (generic: it knows nothing
//! of any application).
//!
//! Observed 2026-12-10 in the live ChatGPT page: pressing "Download file" makes the page fetch the content itself, call
//! `URL.createObjectURL(blob)` (a `text/markdown` Blob of 432 bytes), add `<a download="<name>" href="blob:...">` to the document
//! and click it. A hook typed by hand in the console (wrap `createObjectURL` to remember each Blob by its URL; a capture-phase
//! `click` listener on `document` that, for an `a[download]` whose address is a remembered Blob, prevents the download and reads
//! the Blob) read it back as `{name, type:"text/markdown", size:432, chars:420}` and stopped the native download. A native
//! download without the hook produced a file the first time and none the second, so the native route is not relied on.
//!
//! [`install`] puts the hook in the page (idempotent), [`take`] waits for the first finished record. A Blob over 2 MiB, or one
//! that is not text, is still prevented and recorded, but its content is never read. Nothing here logs a file's content or a
//! page address.

use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::Webview;

use crate::site_map::run::eval;

/// The most characters of a file name kept from a page.
const NAME_MAX: usize = 200;
/// The most characters of a safe file name.
const SAFE_NAME_MAX: usize = 120;
/// The name used when a file name has nothing safe left.
const FALLBACK_NAME: &str = "refine-file.md";
/// How often the page is asked for a finished record.
const POLL: Duration = Duration::from_millis(500);

/// Installs the hook once per document (a window flag guards it). A Blob over 2 MiB (`2097152`), or one whose type does not
/// start with `text/` and whose name does not end in `.md`, `.txt`, `.json`, `.csv`, `.yaml` or `.yml`, is prevented and recorded
/// with `skipped` and without its content.
///
/// The hook is ARMED: it remembers a Blob and captures a click only while `window.__casementArmed === true`, so a download the
/// person starts is never touched. One capture per arming: a capture disarms and forgets the remembered Blobs. The guard flag is
/// `__casementHook2`; an earlier, unarmed build left `__casementHook` (see [`STALE_JS`]).
pub(crate) const HOOK_JS: &str = r#"(()=>{if(window.__casementHook2)return {already:true};window.__casementHook2=true;window.__casementArmed=false;window.__casementDownloads=window.__casementDownloads||[];const blobs=new Map();const orig=URL.createObjectURL.bind(URL);URL.createObjectURL=function(o){const u=orig(o);if(window.__casementArmed===true&&o instanceof Blob)blobs.set(u,o);return u};const MAX=2097152;const ok=/\.(md|txt|json|csv|yaml|yml)$/i;document.addEventListener('click',e=>{if(window.__casementArmed!==true)return;const a=e.target&&e.target.closest?e.target.closest('a[download]'):null;if(!a)return;const blob=blobs.get(a.href);if(!blob)return;e.preventDefault();e.stopImmediatePropagation();window.__casementArmed=false;blobs.clear();const name=a.getAttribute('download')||'';const rec={name:name,type:blob.type,size:blob.size};window.__casementDownloads.push(rec);if(blob.size>MAX){rec.skipped='too large';return}if(!(blob.type.startsWith('text/')||ok.test(name))){rec.skipped='not text';return}blob.text().then(t=>{rec.text=t},()=>{rec.skipped='unreadable'})},true);return {hooked:true}})()"#;

/// Arms the hook for one capture; the list of records is emptied, so a stale record is never taken.
pub(crate) const ARM_JS: &str = "(()=>{window.__casementDownloads=[];window.__casementArmed=true;return {armed:true}})()";
/// Disarms the hook and empties the list.
pub(crate) const DISARM_JS: &str = "(()=>{window.__casementArmed=false;window.__casementDownloads=[];return {armed:false}})()";
/// Whether the document carries the earlier, unarmed hook (which would capture first): `__casementHook` without `__casementHook2`.
pub(crate) const STALE_JS: &str = "({stale:window.__casementHook===true&&window.__casementHook2!==true})";
/// The most bytes of a captured text kept (the hook's own 2 MiB limit, checked again here).
const TEXT_MAX: usize = 2 * 1024 * 1024;

/// Returns and removes the first finished record (one with `text` or `skipped` set), or `{pending: <records not finished>}`.
pub(crate) const TAKE_JS: &str = r#"(()=>{const l=window.__casementDownloads||[];const i=l.findIndex(r=>('text' in r)||('skipped' in r));if(i<0)return {pending:l.length};return l.splice(i,1)[0]})()"#;

/// What the page captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Captured {
    Text { name: String, mime: String, bytes: u64, text: String },
    Skipped { name: String, mime: String, bytes: u64, why: String },
    Nothing,
}

fn clean(raw: &str, max: usize) -> String {
    raw.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A count as the bridge delivers it: a whole number, the same value as a float, or text (the bridge once gave `0` for
/// `as_u64` on a large integer, see `refine::hash_of`). Anything else is None.
pub(crate) fn number_of(value: &Value) -> Option<u64> {
    if let Some(text) = value.as_str() {
        return text.trim().parse::<u64>().ok();
    }
    if let Some(whole) = value.as_u64() {
        return Some(whole);
    }
    match value.as_f64() {
        // 2^53: every whole float below it is exact.
        Some(f) if f.fract() == 0.0 && (0.0..9_007_199_254_740_992.0).contains(&f) => format!("{f:.0}").parse().ok(),
        _ => None,
    }
}

/// One answer of [`TAKE_JS`]: `Ok(None)` while records are pending (or none exist), `Ok(Some(..))` for a finished one, an error
/// for a value that is none of those.
pub(crate) fn parse_record(value: &Value) -> Result<Option<Captured>, String> {
    let bad = || "the page's download record is malformed".to_owned();
    let Some(object) = value.as_object() else { return Err(bad()) };
    if object.contains_key("pending") && !object.contains_key("text") && !object.contains_key("skipped") {
        return Ok(None);
    }
    let name = clean(object.get("name").and_then(Value::as_str).ok_or_else(bad)?, NAME_MAX);
    let mime = clean(object.get("type").and_then(Value::as_str).unwrap_or_default(), 100);
    let bytes = object.get("size").and_then(number_of).ok_or_else(bad)?;
    if let Some(why) = object.get("skipped").and_then(Value::as_str) {
        return Ok(Some(Captured::Skipped { name, mime, bytes, why: clean(why, 40) }));
    }
    let text = object.get("text").and_then(Value::as_str).ok_or_else(bad)?;
    if text.len() > TEXT_MAX {
        return Ok(Some(Captured::Skipped { name, mime, bytes, why: "too large".into() }));
    }
    Ok(Some(Captured::Text { name, mime, bytes, text: text.to_owned() }))
}

/// Whether the document still carries the earlier, unarmed capture script.
pub(crate) fn stale(page: &Webview) -> Result<bool, String> {
    let v = eval(page, STALE_JS).map_err(|e| format!("the page could not be checked for an earlier capture script ({e})"))?;
    Ok(v["stale"] == Value::Bool(true))
}

/// Arms the hook for one capture (installed first with [`install`]).
pub(crate) fn arm(page: &Webview) -> Result<(), String> {
    let v = eval(page, ARM_JS).map_err(|e| format!("the page could not arm the download hook ({e})"))?;
    if v["armed"] == Value::Bool(true) {
        Ok(())
    } else {
        Err("the page did not confirm the armed download hook".into())
    }
}

/// Disarms the hook; always called after a capture, whatever it ended in.
pub(crate) fn disarm(page: &Webview) -> Result<(), String> {
    eval(page, DISARM_JS).map(|_| ()).map_err(|e| format!("the page could not disarm the download hook ({e})"))
}

/// Puts the hook in the page's current document.
pub(crate) fn install(page: &Webview) -> Result<(), String> {
    let v = eval(page, HOOK_JS).map_err(|e| format!("the page could not take the download hook ({e})"))?;
    if v["hooked"] == Value::Bool(true) || v["already"] == Value::Bool(true) {
        Ok(())
    } else {
        Err("the page did not confirm the download hook".into())
    }
}

/// Waits up to `wait` for the first finished record of the hook; [`Captured::Nothing`] when none came.
pub(crate) fn take(page: &Webview, wait: Duration) -> Result<Captured, String> {
    let until = Instant::now() + wait;
    loop {
        let v = eval(page, TAKE_JS).map_err(|e| format!("the page could not be asked for the download ({e})"))?;
        if let Some(captured) = parse_record(&v)? {
            return Ok(captured);
        }
        if Instant::now() >= until {
            return Ok(Captured::Nothing);
        }
        std::thread::sleep(POLL);
    }
}

/// The device names Windows reserves (a file called so, with any extension, is the device).
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"]
            .iter()
            .any(|p| upper.strip_prefix(p).is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")))
}

/// A file name that is safe to create inside a folder of ours. In order: letters, digits, `-`, `_`, `.` and space kept, anything
/// else (separators included) `_`; leading dots and spaces removed; cut to 120 characters; trailing dots and spaces removed; the
/// fallback when nothing is left; a Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`..`COM9`, `LPT1`..`LPT9`, before the
/// first dot, any case) prefixed with `_`. Never empty, never ends in `.` or space.
pub(crate) fn safe_name(name: &str) -> String {
    let mapped: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' }).collect();
    let cut: String = mapped.trim_start_matches(['.', ' ']).chars().take(SAFE_NAME_MAX).collect();
    // A name ending in a dot or a space is not a file name on Windows.
    let cut = cut.trim_end_matches(['.', ' ']);
    let name = if cut.is_empty() { FALLBACK_NAME.to_owned() } else { cut.to_owned() };
    if reserved(&name) {
        format!("_{name}")
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_finished_text_record_is_a_text_capture() {
        let v = json!({"name":"casement-prueba-tecnica-3.md","type":"text/markdown","size":432,"text":"hola"});
        assert_eq!(
            parse_record(&v).unwrap(),
            Some(Captured::Text {
                name: "casement-prueba-tecnica-3.md".into(),
                mime: "text/markdown".into(),
                bytes: 432,
                text: "hola".into()
            })
        );
        let empty = json!({"name":"a.txt","type":"","size":0,"text":""});
        assert!(matches!(parse_record(&empty).unwrap(), Some(Captured::Text { .. })), "an empty file is finished");
    }

    #[test]
    fn a_skipped_record_carries_why_and_never_a_text() {
        let v = json!({"name":"big.bin","type":"application/zip","size":3_000_000,"skipped":"not text"});
        assert_eq!(
            parse_record(&v).unwrap(),
            Some(Captured::Skipped { name: "big.bin".into(), mime: "application/zip".into(), bytes: 3_000_000, why: "not text".into() })
        );
    }

    #[test]
    fn pending_records_are_not_finished_and_a_malformed_value_is_an_error() {
        assert_eq!(parse_record(&json!({"pending":0})).unwrap(), None);
        assert_eq!(parse_record(&json!({"pending":2})).unwrap(), None);
        for bad in [
            json!(null),
            json!("x"),
            json!([1]),
            json!({}),
            json!({"name":"a"}),
            json!({"name":"a","size":1}),
            json!({"size":1,"text":"t"}),
        ] {
            assert!(parse_record(&bad).is_err(), "{bad}");
        }
        assert!(parse_record(&json!({"name":"a","size":"x","text":"t"})).is_err(), "a size that is no number");
        assert!(parse_record(&json!({"name":"a","size":-1,"text":"t"})).is_err(), "a negative size");
    }

    #[test]
    fn a_size_is_read_as_a_whole_number_a_float_or_text() {
        assert_eq!(number_of(&json!(432)), Some(432));
        assert_eq!(number_of(&json!(432.0)), Some(432));
        assert_eq!(number_of(&json!("432")), Some(432));
        assert_eq!(number_of(&json!(4_022_772_959.0_f64)), Some(4_022_772_959));
        assert_eq!(number_of(&json!(1.5)), None);
        assert_eq!(number_of(&json!(-1.0)), None);
        assert_eq!(number_of(&json!(1e300)), None);
        assert_eq!(number_of(&json!("1.5")), None);
        assert_eq!(number_of(&Value::Null), None);
        let float_size = json!({"name":"a.md","type":"text/markdown","size":432.0,"text":"t"});
        assert!(matches!(parse_record(&float_size).unwrap(), Some(Captured::Text { bytes: 432, .. })));
    }

    #[test]
    fn a_name_from_the_page_loses_control_characters_and_is_bounded() {
        let v = json!({"name":format!("a\u{7}b{}", "x".repeat(300)),"type":"text/plain","size":1,"text":"t"});
        let Some(Captured::Text { name, .. }) = parse_record(&v).unwrap() else { panic!("not a text capture") };
        assert!(!name.contains('\u{7}') && name.chars().count() == NAME_MAX);
    }

    #[test]
    fn the_page_expressions_name_what_the_hook_stands_on() {
        assert!(HOOK_JS.contains("createObjectURL") && HOOK_JS.contains("a[download]") && HOOK_JS.contains("2097152"));
        assert!(HOOK_JS.contains("stopImmediatePropagation") && HOOK_JS.contains("window.__casementHook2"));
        assert!(TAKE_JS.contains("__casementDownloads") && TAKE_JS.contains("pending"));
    }

    #[test]
    fn the_hook_acts_only_while_armed_in_the_wrapper_and_in_the_listener() {
        let wrapper = HOOK_JS.split("document.addEventListener").next().unwrap();
        let listener = HOOK_JS.split("document.addEventListener").nth(1).unwrap();
        assert!(wrapper.contains("window.__casementArmed===true&&o instanceof Blob"), "the wrapper remembers only while armed");
        assert!(listener.starts_with("('click',e=>{if(window.__casementArmed!==true)return;"), "the listener does nothing unless armed");
        assert!(listener.contains("window.__casementArmed=false;blobs.clear();"), "one capture per arming");
        assert!(ARM_JS.contains("__casementArmed=true") && DISARM_JS.contains("__casementArmed=false"));
        assert!(DISARM_JS.contains("__casementDownloads=[]") && ARM_JS.contains("__casementDownloads=[]"));
        assert!(STALE_JS.contains("__casementHook===true") && STALE_JS.contains("__casementHook2!==true"));
    }

    #[test]
    fn a_text_over_two_mebibytes_is_skipped_and_its_content_dropped() {
        let record = |len: usize| json!({"name":"a.md","type":"text/markdown","size":len,"text":"a".repeat(len)});
        assert!(matches!(parse_record(&record(TEXT_MAX)).unwrap(), Some(Captured::Text { .. })), "exactly the cap");
        assert_eq!(
            parse_record(&record(TEXT_MAX + 1)).unwrap(),
            Some(Captured::Skipped {
                name: "a.md".into(),
                mime: "text/markdown".into(),
                bytes: (TEXT_MAX + 1) as u64,
                why: "too large".into()
            })
        );
    }

    #[test]
    fn windows_device_names_are_prefixed_and_other_names_are_left_alone() {
        for (given, kept) in [
            ("CON", "_CON"),
            ("nul.md", "_nul.md"),
            ("com1.txt", "_com1.txt"),
            ("LPT9", "_LPT9"),
            ("Aux.tar.gz", "_Aux.tar.gz"),
            ("console.md", "console.md"),
            ("com10.txt", "com10.txt"),
            ("com0", "com0"),
            ("lpt", "lpt"),
        ] {
            assert_eq!(safe_name(given), kept, "{given:?}");
        }
    }

    #[test]
    fn a_safe_name_never_ends_in_a_dot_or_a_space_and_is_never_empty() {
        assert_eq!(safe_name("report. . ."), "report");
        assert_eq!(safe_name("a  "), "a");
        assert_eq!(safe_name(&format!("{}x", " ".repeat(120))), "x", "the leading spaces are stripped before the cut");
        assert_eq!(safe_name(&" ".repeat(130)), FALLBACK_NAME);
        let cut_in_dots = format!("{}{}", "a".repeat(119), ". . .");
        assert_eq!(safe_name(&cut_in_dots), "a".repeat(119), "the cut may leave dots at the end: removed after it");
        for input in ["", "...", " . ", "..\\..\\x", "/etc/passwd", "name.", &"a".repeat(121), "\u{7}", "a/b:c"] {
            let out = safe_name(input);
            assert!(!out.is_empty() && !out.ends_with('.') && !out.ends_with(' ') && out.chars().count() <= 121, "{input:?} -> {out:?}");
        }
    }

    #[test]
    fn a_safe_name_keeps_the_plain_characters_and_replaces_the_rest() {
        assert_eq!(safe_name("casement-prueba-tecnica-3.md"), "casement-prueba-tecnica-3.md");
        assert_eq!(safe_name("a b_c-d.e"), "a b_c-d.e");
        assert_eq!(safe_name("a/b:c"), "a_b_c");
        assert_eq!(safe_name("diseño-ñandú.md"), "diseño-ñandú.md");
    }

    #[test]
    fn a_safe_name_is_never_empty_and_never_starts_with_a_dot_or_a_separator() {
        assert_eq!(safe_name(""), FALLBACK_NAME);
        assert_eq!(safe_name("..."), FALLBACK_NAME);
        assert_eq!(safe_name(" . "), FALLBACK_NAME);
        let up = safe_name("..\\..\\x");
        assert!(!up.contains('\\') && !up.contains('/') && !up.starts_with('.'), "{up}");
        assert_eq!(up, "_.._x");
        assert_eq!(safe_name("/etc/passwd"), "_etc_passwd");
        assert_eq!(safe_name("name."), "name");
    }

    #[test]
    fn a_safe_name_is_at_most_120_characters_cut_on_a_character() {
        assert_eq!(safe_name(&"a".repeat(120)).chars().count(), 120);
        assert_eq!(safe_name(&"a".repeat(121)).chars().count(), 120);
        assert_eq!(safe_name(&"ñ".repeat(200)), "ñ".repeat(120));
    }
}
