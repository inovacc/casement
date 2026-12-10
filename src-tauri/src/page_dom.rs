//! `/tab dom`: the whole DOM of the live page, encoded and kept as a file, so the page can be analysed later when nobody can look
//! at it live (another machine, a page behind a company sign-in). The expression was proven twice by hand in the live page
//! through `/tab run` on 2026-12-09 (raw 1753631 chars, 418206 bytes kept, 48 scripts emptied, 2 fields cleared, 47730 bytes
//! gzip, 263 ms then 60 ms), and its clearing steps twice on 2026-12-10 in a real page of 808225 characters (20 and 21 ms: 1
//! editable area emptied, 0 attributes, 0 meta tags, 0 editable text left; the live page was not changed).
//! Removed on purpose, because they are where tokens and typed secrets live: script text, field values, the text of editable
//! (`contenteditable`) areas, and the values of attributes and `<meta>` tags whose name looks like a secret (`token`, `secret`,
//! `passw`, `auth`, `session`, `csrf`, `nonce`, `api-key`, `credential`). The page title is no longer returned.
//! The attribute step covers the root element too (proven twice on 2026-12-10 on a detached sample: without the root, a
//! secret-named attribute of `<html>` survived; with it, root and `<meta>` were both cleared and `data-x` was kept).
//! NOT removed: ordinary page text, attribute values whose name does not look secret (a token in `data-x` survives), and text
//! made editable without a `contenteditable` attribute (`document.designMode`).
//! Not captured: pages inside iframes and shadow roots (the expression reads the top document only).
//! Size: the page refuses before cloning when its markup is over [`MAX_RAW_CHARS`]; under that, a capture whose gzip is over
//! [`MAX_KEPT`] is still compressed and encoded in the page before Rust refuses it, so the page's work is bounded by the first
//! limit, not by the second.

use base64::Engine as _;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// The most bytes of compressed markup a capture may hold.
const MAX_KEPT: usize = 64 * 1024 * 1024;

/// The most characters of markup the page may hold before it is cloned. The same number is written inside [`EXPRESSION`]
/// (`134217728`); both must change together (a test checks it).
const MAX_RAW_CHARS: u64 = 128 * 1024 * 1024;

/// The line run in the page, as proven by hand. Its value: counts, `host` and `data` (the gzip, in base64), or
/// `too_large` and `raw_chars` when the markup is over the limit (measured before anything is cloned).
const EXPRESSION: &str = r#"(async()=>{const t0=performance.now();const raw=document.documentElement.outerHTML.length;if(raw>134217728)return {too_large:true,raw_chars:raw};const d=document.documentElement.cloneNode(true);let scripts=0,fields=0,hidden=0;d.querySelectorAll("script").forEach(s=>{if(s.textContent){scripts++;s.textContent="";}});d.querySelectorAll("input,textarea,select").forEach(f=>{fields++;if(f.type==="hidden")hidden++;f.removeAttribute("value");if(f.tagName==="TEXTAREA")f.textContent="";});const S=/token|secret|passw|auth|session|csrf|nonce|api[-_]?key|credential/i;let edits=0,attrs=0,metas=0;d.querySelectorAll("[contenteditable]:not([contenteditable=false])").forEach(e=>{edits++;e.textContent="";});[d,...d.querySelectorAll("*")].forEach(e=>{for(const a of [...e.attributes]){if(S.test(a.name)&&a.value){attrs++;e.setAttribute(a.name,"");}}});d.querySelectorAll("meta").forEach(m=>{const n=(m.getAttribute("name")||"")+(m.getAttribute("property")||"");if(S.test(n)&&m.getAttribute("content")){metas++;m.setAttribute("content","");}});const html="<!doctype html>"+d.outerHTML;const bytes=new TextEncoder().encode(html);const gz=new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new CompressionStream("gzip"))).arrayBuffer());let b="";for(let i=0;i<gz.length;i+=32768)b+=String.fromCharCode.apply(null,gz.subarray(i,i+32768));const b64=btoa(b);return {raw_chars:raw,clean_bytes:bytes.length,scripts_emptied:scripts,fields_cleared:fields,hidden_fields:hidden,editable_cleared:edits,attributes_cleared:attrs+metas,gzip_bytes:gz.length,base64_chars:b64.length,ms:Math.round(performance.now()-t0),host:location.host,data:b64}})()"#;

/// What the page counted, without the data.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    raw_chars: u64,
    clean_bytes: u64,
    scripts_emptied: u64,
    fields_cleared: u64,
    editable_cleared: u64,
    attributes_cleared: u64,
    gzip_bytes: u64,
}

/// Refuses the page's answer when it says the markup was over [`MAX_RAW_CHARS`] (so nothing was cloned or captured).
fn refuse_if_too_large(value: &serde_json::Value) -> Result<(), String> {
    if value.get("too_large").and_then(serde_json::Value::as_bool) == Some(true) {
        let raw =
            value.get("raw_chars").and_then(serde_json::Value::as_u64).map_or_else(|| "an unknown number of".to_owned(), |n| n.to_string());
        return Err(format!("The page holds {raw} characters of markup, over the limit of {MAX_RAW_CHARS}; nothing was kept."));
    }
    Ok(())
}

/// The file name of a capture: the host reduced to `[a-z0-9.-]` (anything else `_`, empty gives `page`), a dash, the UTC time as
/// `yyyyMMddTHHmmssZ`, and `.html.gz`.
fn file_name(host: &str, at: DateTime<Utc>) -> String {
    let mut clean: String = host
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    if clean.is_empty() {
        clean = "page".to_owned();
    }
    format!("{clean}-{}.html.gz", at.format("%Y%m%dT%H%M%SZ"))
}

/// The bytes the page sent, checked: base64, at most [`MAX_KEPT`], starting with the gzip magic `1f 8b`, as long as the page said.
fn decode_checked(data: &str, declared: u64) -> Result<Vec<u8>, String> {
    // 4 characters of base64 are at most 3 bytes: refuse before decoding what could only be over the limit.
    if data.len() / 4 * 3 > MAX_KEPT + 3 {
        return Err(format!("The capture is over {} MiB; nothing was kept.", MAX_KEPT / 1024 / 1024));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| "The page's capture is not base64; nothing was kept.".to_owned())?;
    if bytes.len() > MAX_KEPT {
        return Err(format!("The capture is over {} MiB; nothing was kept.", MAX_KEPT / 1024 / 1024));
    }
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Err("The page's capture is not gzip (its first bytes are not 1f 8b); nothing was kept.".to_owned());
    }
    if bytes.len() as u64 != declared {
        return Err(format!("The page's capture is {} bytes but the page counted {declared}; nothing was kept.", bytes.len()));
    }
    Ok(bytes)
}

/// The answer: the file, then the counts and the digest.
fn sentence(path: &Path, host: &str, c: &Counts, sha256: &str) -> String {
    format!(
        "Kept the DOM of {host} in {}. {} characters of markup in the page; {} bytes kept after emptying {} scripts, clearing {} fields, {} editable areas and {} attributes with secret-looking names; {} bytes compressed; SHA-256 {sha256}.",
        path.display(),
        c.raw_chars,
        c.clean_bytes,
        c.scripts_emptied,
        c.fields_cleared,
        c.editable_cleared,
        c.attributes_cleared,
        c.gzip_bytes
    )
}

fn count(value: &serde_json::Value, key: &str) -> Result<u64, String> {
    value.get(key).and_then(serde_json::Value::as_u64).ok_or_else(|| format!("The page's answer has no {key}; nothing was kept."))
}

/// Writes `bytes` to `dir/name` through a temporary name, then renames it.
pub(crate) fn write_kept(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("The file could not be written in {}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(fail)?;
    let target = dir.join(name);
    let temporary = dir.join(format!("{name}.part"));
    std::fs::write(&temporary, bytes).map_err(fail)?;
    std::fs::rename(&temporary, &target).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        fail(e)
    })?;
    Ok(target)
}

/// Captures the page `target` names (`None`: the active tab; else `<app>` or `<app>:<account>`, as `/tab run`).
#[tauri::command]
pub(crate) async fn tab_dom(target: String, app: AppHandle) -> Result<String, String> {
    let word = target.trim().strip_prefix('@').unwrap_or(target.trim()).to_owned();
    let view = crate::tabs::page_for(&app, if word.is_empty() { None } else { Some(word.as_str()) }).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let answer = crate::tabs::run_in(&view, EXPRESSION).map_err(|_| "The page did not answer; nothing was kept.".to_owned())?;
        if answer.get("error").is_some() {
            return Err("The page did not answer; nothing was kept.".to_owned());
        }
        let value = answer.get("value").ok_or("The page did not answer; nothing was kept.")?;
        refuse_if_too_large(value)?;
        let counts = Counts {
            raw_chars: count(value, "raw_chars")?,
            clean_bytes: count(value, "clean_bytes")?,
            scripts_emptied: count(value, "scripts_emptied")?,
            fields_cleared: count(value, "fields_cleared")?,
            editable_cleared: count(value, "editable_cleared")?,
            attributes_cleared: count(value, "attributes_cleared")?,
            gzip_bytes: count(value, "gzip_bytes")?,
        };
        let data = value.get("data").and_then(serde_json::Value::as_str).ok_or("The page sent no capture; nothing was kept.")?;
        let bytes = decode_checked(data, counts.gzip_bytes)?;
        let host = value.get("host").and_then(serde_json::Value::as_str).unwrap_or("");
        let sha256: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        let path = write_kept(&crate::paths::data(&["pages", "dom"]), &file_name(host, Utc::now()), &bytes)?;
        Ok(sentence(&path, host, &counts, &sha256))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    /// A real gzip member: header, one stored deflate block, CRC-32 and length (no compressor needed).
    fn gzip(content: &[u8]) -> Vec<u8> {
        let mut crc = 0xffff_ffffu32;
        for byte in content {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        let n = content.len() as u16;
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff, 1];
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(!n).to_le_bytes());
        out.extend_from_slice(content);
        out.extend_from_slice(&(!crc).to_le_bytes());
        out.extend_from_slice(&u32::from(n).to_le_bytes());
        out
    }
    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn names_a_file_from_the_host_and_the_time() {
        let at = Utc.with_ymd_and_hms(2026, 12, 9, 7, 5, 3).unwrap();
        assert_eq!(file_name("www.instagram.com", at), "www.instagram.com-20261209T070503Z.html.gz");
        assert_eq!(file_name("Localhost:8080", at), "localhost_8080-20261209T070503Z.html.gz");
        assert_eq!(file_name("", at), "page-20261209T070503Z.html.gz");
        assert_eq!(file_name("a/b\\c d..\u{e9}", at), "a_b_c_d.._-20261209T070503Z.html.gz");
    }

    #[test]
    fn accepts_a_real_gzip() {
        let gz = gzip(b"<!doctype html><p>hi</p>");
        assert_eq!(decode_checked(&b64(&gz), gz.len() as u64).unwrap(), gz);
    }

    #[test]
    fn refuses_wrong_magic_length_and_text() {
        let gz = gzip(b"x");
        assert!(decode_checked(&b64(b"PK\x03\x04 not gzip"), 13).unwrap_err().contains("not gzip"));
        assert!(decode_checked(&b64(&gz), gz.len() as u64 + 1).unwrap_err().contains("page counted"));
        assert!(decode_checked("***not base64***", 3).unwrap_err().contains("not base64"));
    }

    #[test]
    fn the_size_limit_is_exact() {
        let mut at_limit = vec![0u8; MAX_KEPT];
        at_limit[0] = 0x1f;
        at_limit[1] = 0x8b;
        assert_eq!(decode_checked(&b64(&at_limit), MAX_KEPT as u64).unwrap().len(), MAX_KEPT);
        at_limit.push(0);
        assert!(decode_checked(&b64(&at_limit), MAX_KEPT as u64 + 1).unwrap_err().contains("over 64 MiB"));
    }

    #[test]
    fn says_the_counts_and_the_digest() {
        let c = Counts {
            raw_chars: 1753631,
            clean_bytes: 418206,
            scripts_emptied: 48,
            fields_cleared: 2,
            editable_cleared: 1,
            attributes_cleared: 3,
            gzip_bytes: 47730,
        };
        let s = sentence(Path::new("C:\\d\\a.html.gz"), "www.instagram.com", &c, "ab12");
        assert_eq!(
            s,
            "Kept the DOM of www.instagram.com in C:\\d\\a.html.gz. 1753631 characters of markup in the page; 418206 bytes kept after emptying 48 scripts, clearing 2 fields, 1 editable areas and 3 attributes with secret-looking names; 47730 bytes compressed; SHA-256 ab12."
        );
    }

    #[test]
    fn the_sentence_holds_no_title_and_names_both_new_counts() {
        let c = Counts {
            raw_chars: 10,
            clean_bytes: 9,
            scripts_emptied: 1,
            fields_cleared: 2,
            editable_cleared: 7,
            attributes_cleared: 5,
            gzip_bytes: 4,
        };
        let s = sentence(Path::new("a.html.gz"), "example.com", &c, "ff");
        assert!(!s.contains('(') && !s.contains("title"));
        assert!(s.contains("7 editable areas") && s.contains("5 attributes with secret-looking names"));
    }

    #[test]
    fn the_raw_limit_is_written_in_the_expression() {
        assert!(EXPRESSION.contains(&MAX_RAW_CHARS.to_string()));
    }

    #[test]
    fn refuses_a_page_over_the_raw_limit() {
        let over = serde_json::json!({"too_large": true, "raw_chars": 200_000_000u64});
        let message = refuse_if_too_large(&over).unwrap_err();
        assert!(message.contains("200000000") && message.contains(&MAX_RAW_CHARS.to_string()) && message.contains("nothing was kept"));
        assert!(refuse_if_too_large(&serde_json::json!({"raw_chars": 5})).is_ok());
        assert!(refuse_if_too_large(&serde_json::json!({"too_large": false, "raw_chars": 5})).is_ok());
        assert!(refuse_if_too_large(&serde_json::json!({"too_large": true})).unwrap_err().contains(&MAX_RAW_CHARS.to_string()));
    }

    #[test]
    fn writes_through_a_temporary_name() {
        let dir = std::env::temp_dir().join(format!("casement-dom-{}", std::process::id()));
        let path = write_kept(&dir.join("sub"), "a.html.gz", b"abc").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        assert!(!dir.join("sub").join("a.html.gz.part").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
