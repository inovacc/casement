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
pub(crate) const HOOK_JS: &str = r#"(()=>{if(window.__casementHook)return {already:true};window.__casementHook=true;window.__casementDownloads=window.__casementDownloads||[];const blobs=new Map();const orig=URL.createObjectURL.bind(URL);URL.createObjectURL=function(o){const u=orig(o);if(o instanceof Blob)blobs.set(u,o);return u};const MAX=2097152;const ok=/\.(md|txt|json|csv|yaml|yml)$/i;document.addEventListener('click',e=>{const a=e.target&&e.target.closest?e.target.closest('a[download]'):null;if(!a)return;const blob=blobs.get(a.href);if(!blob)return;e.preventDefault();e.stopImmediatePropagation();const name=a.getAttribute('download')||'';const rec={name:name,type:blob.type,size:blob.size};window.__casementDownloads.push(rec);if(blob.size>MAX){rec.skipped='too large';return}if(!(blob.type.startsWith('text/')||ok.test(name))){rec.skipped='not text';return}blob.text().then(t=>{rec.text=t},()=>{rec.skipped='unreadable'})},true);return {hooked:true}})()"#;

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
    let text = object.get("text").and_then(Value::as_str).ok_or_else(bad)?.to_owned();
    Ok(Some(Captured::Text { name, mime, bytes, text }))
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

/// A file name that is safe to create inside a folder of ours: letters, digits, `-`, `_`, `.` and space kept, anything else
/// `_`; leading dots and spaces removed, trailing dots and spaces too; at most 120 characters; never empty.
pub(crate) fn safe_name(name: &str) -> String {
    let mapped: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' }).collect();
    let cut: String = mapped.trim_start_matches(['.', ' ']).chars().take(SAFE_NAME_MAX).collect();
    // A name ending in a dot or a space is not a file name on Windows.
    let cut = cut.trim_end_matches(['.', ' ']);
    if cut.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        cut.to_owned()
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
        assert!(HOOK_JS.contains("stopImmediatePropagation") && HOOK_JS.contains("window.__casementHook"));
        assert!(TAKE_JS.contains("__casementDownloads") && TAKE_JS.contains("pending"));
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
