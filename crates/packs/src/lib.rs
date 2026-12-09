//! Packs (`docs/designs/packs-and-page-scripts.md`, R-1 to R-8, R-17, R-18): a manifest and script files for one
//! site, shipped in the application. This crate holds the manifest's types, the loader, the guard, the address
//! patterns, the composition of the text the shell evaluates and the checks of what a script returned.
//!
//! Only the shell links it. It has no Tauri type and reads no file at run time: the packs are compiled in
//! ([`SOURCES`], R-2), so the text a script has is the text this repository reviewed.
#![forbid(unsafe_code)]

pub mod guard;

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

/// The largest manifest.
pub const MANIFEST_BYTES: usize = 32 * 1024;
/// The largest script file.
pub const FILE_BYTES: usize = 64 * 1024;
/// The largest composed text.
pub const COMPOSED_BYTES: usize = 192 * 1024;
/// The most a script may return, whatever its manifest says (R-17).
pub const OUTPUT_BYTES: u64 = 20_000;
/// The most rows of a result, the most members of a row and the most bytes of one string (R-17).
pub const ROWS: usize = 20;
pub const ROW_MEMBERS: usize = 8;
pub const STRING_BYTES: usize = 160;
/// How deep a result may nest.
pub const DEPTH: usize = 4;
/// The most a count of a result may say.
pub const COUNT: u64 = 10_000;

/// The fixed details of a result the shell dropped (R-13, R-17).
pub const TOO_LARGE: &str = "script.result_too_large";
pub const MALFORMED: &str = "script.result_malformed";
pub const FAILED: &str = "script.failed";
/// The composed text found itself in a document that is not a page of its pack (R-8, R-16): it read nothing.
pub const ELSEWHERE: &str = "script.elsewhere";

/// One pack as it is compiled in: its id, its manifest's text and the text of each file the table holds.
#[derive(Debug, Clone, Copy)]
pub struct Source {
    pub id: &'static str,
    pub manifest: &'static str,
    /// (path inside the pack's folder, text).
    pub files: &'static [(&'static str, &'static str)],
}

/// Every pack of this application (R-2). A new pack is one more entry here and its folder under `packs/`.
pub const SOURCES: &[Source] = &[Source {
    id: "linkedin-jobs",
    manifest: include_str!("../../../packs/linkedin-jobs/pack.json"),
    files: &[
        ("extract/listing.js", include_str!("../../../packs/linkedin-jobs/extract/listing.js")),
        ("lib/cards.js", include_str!("../../../packs/linkedin-jobs/lib/cards.js")),
    ],
}];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u64,
    id: String,
    version: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(rename = "match")]
    patterns: Vec<String>,
    permissions: Value,
    extractors: Vec<Extractor>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Extractor {
    name: String,
    file: String,
    output: String,
    #[serde(default)]
    modules: Vec<String>,
    limits: Limits,
}

/// A script's three limits, in milliseconds and bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_runtime_ms: u64,
    pub max_output_bytes: u64,
    pub min_interval_ms: u64,
}

/// An address pattern (R-4a): `https`, one exact host, a path, and whether the path is a prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    host: String,
    path: String,
    prefix: bool,
}

impl Pattern {
    /// Reads a pattern. It is checked as raw text first, then parsed.
    ///
    /// # Errors
    /// What is wrong with it, in words.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let rest = raw.strip_prefix("https://").ok_or_else(|| format!("`{raw}` does not begin with https://"))?;
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() || !rest.contains('/') {
            return Err(format!("`{raw}` has no host or no path"));
        }
        if authority.contains([':', '@', '*']) {
            return Err(format!("`{raw}` has a port, a user name or a `*` in its host"));
        }
        if raw.contains(['?', '#']) {
            return Err(format!("`{raw}` has a query or a fragment"));
        }
        let parsed = Url::parse(raw).map_err(|_| format!("`{raw}` is not an address"))?;
        if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
            return Err(format!("`{raw}` is not a plain https address"));
        }
        let host = parsed.host_str().ok_or_else(|| format!("`{raw}` has no host"))?.to_owned();
        let path = parsed.path();
        let (path, prefix) = match path.strip_suffix('*') {
            Some(before) => (before, true),
            None => (path, false),
        };
        if !path.starts_with('/') || path.contains('*') {
            return Err(format!("`{raw}` may hold one `*`, as the last character of its path"));
        }
        Ok(Self { host, path: path.to_owned(), prefix })
    }

    /// Whether a page's address matches. Its query and fragment take no part.
    #[must_use]
    pub fn matches(&self, address: &Url) -> bool {
        address.scheme() == "https"
            && address.username().is_empty()
            && address.password().is_none()
            && address.port().is_none()
            && address.host_str() == Some(self.host.as_str())
            && if self.prefix { address.path().starts_with(&self.path) } else { address.path() == self.path }
    }
}

/// One script of a loaded pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub name: String,
    /// The name that binds it to a type of a domain's contract.
    pub output: String,
    /// The composed text (R-8): exactly what the shell evaluates.
    pub text: String,
    /// The SHA-256 of the composed text, in hexadecimal.
    pub hash: String,
    pub limits: Limits,
}

impl Script {
    /// The first twelve characters of the hash: what `/packs` prints and a step keeps.
    #[must_use]
    pub fn short_hash(&self) -> &str {
        &self.hash[..12]
    }
}

/// One loaded pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    pub id: String,
    pub version: String,
    pub title: String,
    pub patterns: Vec<Pattern>,
    pub scripts: Vec<Script>,
}

impl Pack {
    #[must_use]
    pub fn script(&self, name: &str) -> Option<&Script> {
        self.scripts.iter().find(|s| s.name == name)
    }

    /// Whether a page's address matches one of the pack's patterns.
    #[must_use]
    pub fn reads(&self, address: &Url) -> bool {
        self.patterns.iter().any(|p| p.matches(address))
    }
}

/// Why a pack was not loaded (R-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub pack: String,
    /// The file the reason is about: the manifest or a script file.
    pub file: String,
    /// The construct the guard found, or the reason in words.
    pub reason: String,
    /// The 1-based line of a construct; 0 when the reason has none.
    pub line: usize,
}

/// The packs, loaded and guarded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    packs: Vec<Pack>,
    refused: Vec<Refused>,
}

fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn word(text: &str, most: usize, allowed: impl Fn(char) -> bool) -> bool {
    !text.is_empty() && text.chars().count() <= most && text.chars().all(allowed)
}

fn version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The test the composed text makes of its own document before it reads anything (R-8, R-16): the document's
/// origin and path against the pack's patterns, written as literals. The shell wrote every character of it from the
/// manifest; nothing of a page or of a runtime is in it. `o` and `p` are the two locals of the wrapper.
///
/// The page shares this text's world and can replace any global function, constructor or prototype method, so the
/// test calls none: it reads `window.location.origin` and `window.location.pathname` (which a page cannot forge)
/// into locals, asks `typeof` of each, and compares with `===`, `.length` and index access on the two primitive
/// strings only. A prefix is compared character by character in a loop written here.
fn here(patterns: &[Pattern]) -> Vec<String> {
    let quoted = |text: &str| Value::String(text.to_owned()).to_string();
    let mut lines = Vec::new();
    for p in patterns {
        let (origin, path) = (quoted(&format!("https://{}", p.host)), quoted(&p.path));
        if p.prefix {
            let length = p.path.encode_utf16().count();
            lines.push(format!("if (o === {origin} && p.length >= {length}) {{"));
            lines.push(format!("const w = {path};"));
            lines.push("let i = 0;".to_owned());
            lines.push(format!("while (i < {length} && p[i] === w[i]) {{"));
            lines.push("i += 1;".to_owned());
            lines.push("}".to_owned());
            lines.push(format!("if (i === {length}) {{"));
            lines.push("here = true;".to_owned());
            lines.push("}".to_owned());
            lines.push("}".to_owned());
        } else {
            lines.push(format!("if (o === {origin} && p === {path}) {{"));
            lines.push("here = true;".to_owned());
            lines.push("}".to_owned());
        }
    }
    lines
}

/// The shell-written text before a pack's own (R-8): the wrapper's start and the test of the document.
#[must_use]
pub fn opening(patterns: &[Pattern]) -> String {
    let mut parts: Vec<String> = [
        "(function () {",
        "\"use strict\";",
        "try {",
        "{",
        "const o = window.location.origin;",
        "const p = window.location.pathname;",
        "let here = false;",
        "if (typeof o === \"string\" && typeof p === \"string\") {",
    ]
    .iter()
    .map(|line| (*line).to_owned())
    .collect();
    parts.extend(here(patterns));
    parts.extend(["}", "if (!here) {", "return {\"elsewhere\": true};", "}", "}"].iter().map(|line| (*line).to_owned()));
    parts.join("\n")
}

/// The shell-written text around the extractor's expression and after it (R-8).
pub const BEFORE_EXTRACTOR: &str = "return (";
/// See [`BEFORE_EXTRACTOR`].
pub const CLOSING: &str = ");\n} catch (e) {\nreturn {\"failed\": true};\n}\n})()";

/// The composed text of a script (R-8): inside the fixed wrapper, the test of the document against the pack's
/// patterns, then the module, when there is one, and the extractor. Nothing else is ever joined into it. The text
/// depends on the pack and never on the address of one run, so its hash is the pack's.
#[must_use]
pub fn compose(patterns: &[Pattern], module: Option<&str>, extractor: &str) -> String {
    let mut parts = vec![opening(patterns)];
    if let Some(module) = module {
        parts.push(lf(module).trim_end_matches('\n').to_owned());
    }
    parts.push(BEFORE_EXTRACTOR.to_owned());
    parts.push(lf(extractor).trim_end_matches('\n').to_owned());
    parts.push(CLOSING.to_owned());
    parts.join("\n")
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn load_one(source: &Source) -> Result<Pack, Refused> {
    const MANIFEST: &str = "pack.json";
    let no = |file: &str, reason: String, line: usize| Refused { pack: source.id.to_owned(), file: file.to_owned(), reason, line };
    let text = lf(source.manifest);
    if text.len() > MANIFEST_BYTES {
        return Err(no(MANIFEST, "the manifest is larger than 32 KiB".into(), 0));
    }
    let manifest: Manifest =
        serde_json::from_str(&text).map_err(|e| no(MANIFEST, format!("the manifest is not format 1 of this subset: {e}"), e.line()))?;
    let bad = |what: &str| no(MANIFEST, what.to_owned(), 0);
    if manifest.format != 1 {
        return Err(bad("`format` must be 1"));
    }
    if manifest.id != source.id || !word(&manifest.id, 32, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(bad("`id` is not the pack's id: 1 to 32 characters of a-z, 0-9 and -"));
    }
    if !version(&manifest.version) {
        return Err(bad("`version` is not <digits>.<digits>.<digits>"));
    }
    if manifest.title.is_empty() || manifest.title.chars().count() > 80 || manifest.description.chars().count() > 300 {
        return Err(bad("`title` is 1 to 80 characters and `description` at most 300"));
    }
    if manifest.permissions != serde_json::json!({ "read": ["dom"] }) {
        return Err(bad("`permissions` must be exactly {\"read\": [\"dom\"]}"));
    }
    if manifest.patterns.is_empty() || manifest.patterns.len() > 16 {
        return Err(bad("`match` holds 1 to 16 address patterns"));
    }
    let patterns = manifest.patterns.iter().map(|p| Pattern::parse(p)).collect::<Result<Vec<_>, _>>().map_err(|e| bad(&e))?;
    if manifest.extractors.len() != 1 {
        return Err(bad("`extractors` holds exactly one script in this cut"));
    }
    let file_text = |path: &str| source.files.iter().find(|(p, _)| *p == path).map(|(_, text)| lf(text));
    let mut scripts = Vec::new();
    for extractor in &manifest.extractors {
        if !word(&extractor.name, 32, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            return Err(bad("an extractor's `name` is 1 to 32 characters of a-z, 0-9 and _"));
        }
        if extractor.file != format!("extract/{}.js", extractor.name) {
            return Err(bad("an extractor's `file` is extract/<name>.js"));
        }
        if !word(&extractor.output, 64, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_') {
            return Err(bad("an extractor's `output` is 1 to 64 characters of a-z, 0-9, . and _"));
        }
        if extractor.modules.len() > 1 {
            return Err(bad("an extractor names at most one module"));
        }
        let limits = extractor.limits;
        if !(250..=4_000).contains(&limits.max_runtime_ms)
            || !(1..=OUTPUT_BYTES).contains(&limits.max_output_bytes)
            || limits.min_interval_ms < 250
        {
            return Err(bad("an extractor's `limits` are outside what a script may ask"));
        }
        let mut texts = Vec::new();
        for path in extractor.modules.iter().chain([&extractor.file]) {
            let named = path.strip_prefix("lib/").or_else(|| path.strip_prefix("extract/")).and_then(|n| n.strip_suffix(".js"));
            if !named.is_some_and(|n| word(n, 32, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')) {
                return Err(no(path, "a script file is lib/<name>.js or extract/<name>.js".into(), 0));
            }
            let text = file_text(path).ok_or_else(|| no(path, "the manifest names a file the pack does not hold".into(), 0))?;
            if text.len() > FILE_BYTES {
                return Err(no(path, "a script file is larger than 64 KiB".into(), 0));
            }
            if let Some(found) = guard::scan(&text) {
                return Err(no(path, found.construct, found.line));
            }
            texts.push(text);
        }
        let extractor_text = texts.pop().unwrap_or_default();
        let composed = compose(&patterns, texts.first().map(String::as_str), &extractor_text);
        if composed.len() > COMPOSED_BYTES {
            return Err(no(&extractor.file, "the composed text is larger than 192 KiB".into(), 0));
        }
        scripts.push(Script {
            name: extractor.name.clone(),
            output: extractor.output.clone(),
            hash: hash(&composed),
            text: composed,
            limits,
        });
    }
    // A file the table holds that the manifest does not name is a file nobody guarded.
    let named: Vec<&String> = manifest.extractors.iter().flat_map(|e| e.modules.iter().chain([&e.file])).collect();
    if let Some((stray, _)) = source.files.iter().find(|(path, _)| !named.iter().any(|n| n.as_str() == *path)) {
        return Err(no(stray, "the pack holds a file its manifest does not name".into(), 0));
    }
    Ok(Pack { id: manifest.id, version: manifest.version, title: manifest.title, patterns, scripts })
}

impl Table {
    /// Loads and guards `sources`. A pack that fails is not loaded and its reason is kept (R-6).
    #[must_use]
    pub fn load(sources: &[Source]) -> Self {
        let mut table = Self::default();
        for source in sources {
            match load_one(source) {
                Ok(pack) => table.packs.push(pack),
                Err(refused) => table.refused.push(refused),
            }
        }
        table
    }

    /// The packs compiled into this application.
    #[must_use]
    pub fn compiled() -> Self {
        Self::load(SOURCES)
    }

    #[must_use]
    pub fn pack(&self, id: &str) -> Option<&Pack> {
        self.packs.iter().find(|p| p.id == id)
    }

    #[must_use]
    pub fn packs(&self) -> &[Pack] {
        &self.packs
    }

    #[must_use]
    pub fn refused(&self) -> &[Refused] {
        &self.refused
    }

    /// Refuses a loaded pack that no application names (R-7).
    pub fn keep_named(&mut self, named: &[&str]) {
        let (kept, unnamed): (Vec<Pack>, Vec<Pack>) =
            std::mem::take(&mut self.packs).into_iter().partition(|p| named.contains(&p.id.as_str()));
        self.packs = kept;
        self.refused.extend(unnamed.into_iter().map(|p| Refused {
            pack: p.id,
            file: "pack.json".into(),
            reason: "no application names this pack".into(),
            line: 0,
        }));
    }
}

/// What a script returned, checked (R-17) and with its control characters made spaces (R-18).
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// `{"rows", "seen", "hidden"}`.
    pub value: Value,
    pub seen: u64,
    pub rows: u64,
    pub hidden: u64,
    /// The UTF-8 length of the text as the webview wrote it.
    pub bytes: u64,
    /// Why the script saw no link (R-17a), checked and taken out of `value`: it is the shell's to keep, never the
    /// runtime's or the model's. Present only when `seen` is 0 and the script sent one.
    pub probe: Option<Value>,
}

/// The counts a probe holds, each at most [`COUNT`] (R-17a).
pub const PROBE_COUNTS: &[&str] = &["walked", "visited", "anchors", "jobs", "current", "posting", "jobid", "iframes", "shadows", "buttons"];
/// The lists of a probe and the most items and bytes of an item each may hold (R-17a).
pub const PROBE_LISTS: &[(&str, usize, usize)] = &[("shapes", 8, 60), ("current", 8, 60), ("others", 4, 60), ("attrs", 8, 40)];

/// Whether `value` is a probe of R-17a: the counts by name, and lists of short texts made only of the characters a
/// shape may hold. Anything else is not a probe, so nothing a page wrote can ride in one.
fn probed(value: &Value) -> bool {
    let Some(members) = value.as_object() else { return false };
    let Some(counts) = members.get("counts").and_then(Value::as_object) else { return false };
    let shape = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '/' | '_' | '#' | '*' | '?' | '-');
    members.len() == 1 + PROBE_LISTS.len()
        && counts.len() == PROBE_COUNTS.len()
        && PROBE_COUNTS.iter().all(|name| count(counts.get(*name)).is_some())
        && PROBE_LISTS.iter().all(|(name, most, bytes)| {
            members.get(*name).and_then(Value::as_array).is_some_and(|items| {
                items.len() <= *most
                    && items.iter().all(|item| item.as_str().is_some_and(|text| text.len() <= *bytes && text.chars().all(shape)))
            })
        })
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Value::Object(members) => 1 + members.values().map(depth).max().unwrap_or(0),
        _ => 1,
    }
}

/// Makes every C0 and C1 control character of every string of `value` one space (R-18). Invisible characters are
/// left: the library's fence removes and counts them.
pub fn spaced(value: &mut Value) {
    match value {
        Value::String(text) => {
            if text.chars().any(char::is_control) {
                *text = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(spaced),
        Value::Object(members) => members.values_mut().for_each(spaced),
        _ => {}
    }
}

fn count(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|n| *n <= COUNT)
}

/// Checks the text a script's evaluation handed back, in the order of R-17, before anything else reads it.
///
/// # Errors
/// The fixed detail of the check that failed: [`TOO_LARGE`], [`MALFORMED`], [`FAILED`] or [`ELSEWHERE`]. Nothing of
/// the text.
pub fn check(text: &str, max_output_bytes: u64) -> Result<Checked, &'static str> {
    let bytes = text.len() as u64;
    if bytes > max_output_bytes.min(OUTPUT_BYTES) {
        return Err(TOO_LARGE);
    }
    let mut value: Value = serde_json::from_str(text).map_err(|_| MALFORMED)?;
    if depth(&value) > DEPTH {
        return Err(MALFORMED);
    }
    if value == serde_json::json!({ "failed": true }) {
        return Err(FAILED);
    }
    if value == serde_json::json!({ "elsewhere": true }) {
        return Err(ELSEWHERE);
    }
    let members = value.as_object().ok_or(MALFORMED)?;
    let probe = members.get("probe").cloned();
    if members.len() != 3 + usize::from(probe.is_some()) {
        return Err(MALFORMED);
    }
    let (seen, hidden) = (count(members.get("seen")).ok_or(MALFORMED)?, count(members.get("hidden")).ok_or(MALFORMED)?);
    let rows = members.get("rows").and_then(Value::as_array).ok_or(MALFORMED)?;
    if rows.len() > ROWS {
        return Err(MALFORMED);
    }
    for row in rows {
        let row = row.as_object().ok_or(MALFORMED)?;
        let fits = row.len() <= ROW_MEMBERS
            && row.iter().all(|(key, text)| {
                word(key, 32, |c| c.is_ascii_lowercase() || c == '_') && text.as_str().is_some_and(|t| t.len() <= STRING_BYTES)
            });
        if !fits {
            return Err(MALFORMED);
        }
    }
    let rows = rows.len() as u64;
    // R-17a: a probe comes only with a read that saw nothing, and only in its own shape.
    if probe.as_ref().is_some_and(|p| seen != 0 || rows != 0 || !probed(p)) {
        return Err(MALFORMED);
    }
    if let Some(members) = value.as_object_mut() {
        members.remove("probe");
    }
    spaced(&mut value);
    Ok(Checked { value, seen, rows, hidden, bytes, probe })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::path::Path;

    const MANIFEST: &str = r#"{"format":1,"id":"p","version":"0.1.0","title":"P","match":["https://example.test/a/"],"permissions":{"read":["dom"]},"extractors":[{"name":"one","file":"extract/one.js","output":"x.one","limits":{"max_runtime_ms":1000,"max_output_bytes":100,"min_interval_ms":250}}]}"#;

    fn refusal(manifest: &'static str, files: &'static [(&'static str, &'static str)]) -> Refused {
        let table = Table::load(&[Source { id: "p", manifest, files }]);
        assert!(table.packs().is_empty(), "the pack loaded");
        table.refused()[0].clone()
    }

    fn leaked(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    /// A-1: every compiled-in pack loads and passes the guard, and its composed text is the checked-in file.
    #[test]
    fn every_compiled_in_pack_loads_and_its_composed_text_is_the_checked_in_file() {
        let table = Table::compiled();
        assert_eq!(table.refused(), &[] as &[Refused], "a compiled-in pack is refused");
        assert_eq!(table.packs().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), SOURCES.iter().map(|s| s.id).collect::<Vec<_>>());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs-tests");
        for pack in table.packs() {
            for script in &pack.scripts {
                let file = root.join(&pack.id).join("composed").join(format!("{}.js", script.name));
                let kept = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
                assert_eq!(script.text, lf(&kept).trim_end_matches('\n'), "{} is not what the shell evaluates", file.display());
                assert_eq!((script.hash.len(), script.short_hash().len()), (64, 12));
                assert!(script.text.starts_with("(function () {\n\"use strict\";\ntry {\n{\nconst o = window.location.origin;\nconst p = window.location.pathname;\nlet here = false;\nif (typeof o === \"string\" && typeof p === \"string\") {\n") && script.text.ends_with("\n} catch (e) {\nreturn {\"failed\": true};\n}\n})()"));
            }
        }
        let jobs = table.pack("linkedin-jobs").unwrap();
        assert_eq!(
            (jobs.version.as_str(), jobs.scripts.len(), jobs.script("listing").map(|s| s.output.as_str())),
            ("0.2.2", 1, Some("jobs.listing"))
        );
        assert_eq!(
            jobs.script("listing").unwrap().limits,
            Limits { max_runtime_ms: 4_000, max_output_bytes: 20_000, min_interval_ms: 2_000 }
        );
    }

    /// A-1: the same text and the same hash when the source files arrive with CRLF.
    #[test]
    fn a_pack_given_with_crlf_composes_and_hashes_as_with_lf() {
        let source = SOURCES[0];
        let crlf = |text: &str| leaked(lf(text).replace('\n', "\r\n"));
        let files: Vec<(&'static str, &'static str)> = source.files.iter().map(|(path, text)| (*path, crlf(text))).collect();
        let windows = Table::load(&[Source { id: source.id, manifest: crlf(source.manifest), files: Box::leak(files.into_boxed_slice()) }]);
        assert_eq!(windows, Table::compiled());
        assert!(!windows.packs()[0].scripts[0].text.contains('\r'));
    }

    /// A-1, R-2a: `packs/` on disk holds exactly the table's packs and files.
    #[test]
    fn the_packs_folder_holds_exactly_the_table_s_packs_and_files() {
        fn files(folder: &Path, under: &str, into: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())).flatten() {
                let name = format!("{under}{}", entry.file_name().to_string_lossy());
                if entry.path().is_dir() {
                    files(&entry.path(), &format!("{name}/"), into);
                } else {
                    into.insert(name);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs");
        let mut on_disk = BTreeSet::new();
        files(&root, "", &mut on_disk);
        let mut in_table = BTreeSet::new();
        for source in SOURCES {
            in_table.insert(format!("{}/pack.json", source.id));
            in_table.extend(source.files.iter().map(|(path, _)| format!("{}/{path}", source.id)));
            let id: Value = serde_json::from_str(source.manifest).unwrap();
            assert_eq!(id["id"], source.id, "a pack's id is its folder's name and the table's key");
        }
        assert_eq!(on_disk, in_table);
    }

    /// A-2: a script file holding a refused construct refuses its pack, naming file, construct and line.
    #[test]
    fn a_script_file_the_guard_refuses_refuses_its_pack_with_file_construct_and_line() {
        let refused = refusal(MANIFEST, &[("extract/one.js", "(function () {\n  return fetch(\"https://example.test/\");\n})()\n")]);
        assert_eq!(refused, Refused { pack: "p".into(), file: "extract/one.js".into(), reason: "fetch".into(), line: 2 });
        let quiet = Table::load(&[Source {
            id: "p",
            manifest: MANIFEST,
            files: &[("extract/one.js", "({\"rows\": [], \"seen\": 0, \"hidden\": 0})\n")],
        }]);
        assert_eq!((quiet.refused().len(), quiet.packs().len()), (0, 1));
        // A module is guarded as the extractor is.
        let with_module = leaked(MANIFEST.replace("\"output\":\"x.one\"", "\"output\":\"x.one\",\"modules\":[\"lib/m.js\"]"));
        let refused =
            refusal(with_module, &[("extract/one.js", "f()\n"), ("lib/m.js", "function f() {\n\n  return el.innerHTML += 1;\n}\n")]);
        assert_eq!((refused.file.as_str(), refused.reason.as_str(), refused.line), ("lib/m.js", ".innerHTML =", 3));
    }

    /// A-3: a manifest outside the subset is refused whole.
    #[test]
    fn a_manifest_outside_the_subset_is_refused() {
        let files: &'static [(&'static str, &'static str)] = &[("extract/one.js", "1\n")];
        let edits: Vec<(&str, String)> = vec![
            ("an unknown member", MANIFEST.replace("\"title\":\"P\"", "\"title\":\"P\",\"colour\":\"red\"")),
            ("routes", MANIFEST.replace("\"title\":\"P\"", "\"title\":\"P\",\"routes\":[]")),
            ("inject", MANIFEST.replace("\"title\":\"P\"", "\"title\":\"P\",\"inject\":[\"lib/r.js\"]")),
            ("two modules", MANIFEST.replace("\"output\":\"x.one\"", "\"output\":\"x.one\",\"modules\":[\"lib/a.js\",\"lib/b.js\"]")),
            ("a file the table lacks", MANIFEST.replace("\"output\":\"x.one\"", "\"output\":\"x.one\",\"modules\":[\"lib/a.js\"]")),
            ("format 2", MANIFEST.replace("\"format\":1", "\"format\":2")),
            ("another id", MANIFEST.replace("\"id\":\"p\"", "\"id\":\"q\"")),
            ("a version", MANIFEST.replace("0.1.0", "0.1")),
            ("write permission", MANIFEST.replace("{\"read\":[\"dom\"]}", "{\"read\":[\"dom\"],\"write\":[\"dom\"]}")),
            ("a long run", MANIFEST.replace("\"max_runtime_ms\":1000", "\"max_runtime_ms\":4001")),
            ("a large output", MANIFEST.replace("\"max_output_bytes\":100", "\"max_output_bytes\":20001")),
            ("a short interval", MANIFEST.replace("\"min_interval_ms\":250", "\"min_interval_ms\":249")),
            ("a file elsewhere", MANIFEST.replace("extract/one.js", "extract/../one.js")),
            ("no pattern", MANIFEST.replace("[\"https://example.test/a/\"]", "[]")),
        ];
        for (what, manifest) in edits {
            let refused = refusal(leaked(manifest), files);
            assert_eq!(refused.pack, "p", "{what}");
        }
        // A file the table holds that the manifest does not name.
        let stray = refusal(MANIFEST, &[("extract/one.js", "1\n"), ("lib/stray.js", "2\n")]);
        assert_eq!(stray.file, "lib/stray.js");
        // A manifest over 32 KiB.
        let large =
            leaked(MANIFEST.replace("\"title\":\"P\"", &format!("\"title\":\"P\",\"description\":\"{}\"", "d".repeat(MANIFEST_BYTES))));
        assert!(refusal(large, files).reason.contains("32 KiB"));
    }

    /// A-3: an address pattern of another shape refuses the pack.
    #[test]
    fn an_address_pattern_of_another_shape_is_refused() {
        for bad in [
            "https://*.example.test/a/",
            "https://www.example.*/a/",
            "https://user@example.test/a/",
            "https://user:word@example.test/a/",
            "https://example.test:443/a/",
            "https://example.test:8443/a/",
            "https://example.test/a/?q=1",
            "https://example.test/a/#top",
            "http://example.test/a/",
            "https://example.test/*/a/",
            "https://example.test/a/*/b*",
            "https://example.test",
            "example.test/a/",
        ] {
            assert!(Pattern::parse(bad).is_err(), "{bad}");
            let manifest = leaked(MANIFEST.replace("https://example.test/a/", bad));
            assert_eq!(refusal(manifest, &[("extract/one.js", "1\n")]).file, "pack.json", "{bad}");
        }
        for good in ["https://example.test/a/", "https://example.test/a/*", "https://example.test/*"] {
            assert!(Pattern::parse(good).is_ok(), "{good}");
        }
    }

    /// A-6, in the crate that owns the rule: what matches a pattern and what only looks like it.
    #[test]
    fn a_page_s_address_matches_by_exact_host_and_path_and_its_query_takes_no_part() {
        let jobs = Table::compiled().pack("linkedin-jobs").unwrap().clone();
        let reads = |address: &str| jobs.reads(&Url::parse(address).unwrap());
        for yes in [
            "https://www.linkedin.com/jobs/",
            "https://www.linkedin.com/jobs/?currentJobId=1",
            "https://www.linkedin.com/jobs/#x",
            "https://WWW.LINKEDIN.COM/jobs/",
            "https://www.linkedin.com:443/jobs/",
            "https://www.linkedin.com/jobs/search/",
            "https://www.linkedin.com/jobs/search/?keywords=rust",
            "https://www.linkedin.com/jobs/collections/recommended/",
            // Where a card's link of the jobs home leads (seen 2026-11-22).
            "https://www.linkedin.com/jobs/search-results/",
            "https://www.linkedin.com/jobs/search-results/?currentJobId=1&keywords=rust",
            "https://www.linkedin.com/jobs/search-results",
        ] {
            assert!(reads(yes), "{yes}");
        }
        for no in [
            "https://www.linkedin.com.evil.test/jobs/",
            "https://user@www.linkedin.com/jobs/",
            "https://www.linkedin.com:8443/jobs/",
            "https://www.linkedin.com/jobsx/",
            "https://www.linkedin.com/jobs/search-resultsx/",
            "https://www.linkedin.com.evil.test/jobs/search-results/",
            "https://www.linkedin.com./jobs/",
            "https://linkedin.com/jobs/",
            "http://www.linkedin.com/jobs/",
            "https://www.linkedin.com/jobs",
            "https://www.linkedin.com/jobs/view/1/",
            "https://www.linkedin.com/feed/",
            "https://evil.test/?https://www.linkedin.com/jobs/",
        ] {
            assert!(!reads(no), "{no}");
        }
    }

    /// A-7: what a script handed back is checked before anything reads it.
    #[test]
    fn a_result_is_checked_in_order_and_dropped_with_a_fixed_detail() {
        let good = json!({ "rows": [{ "title": "Engineer", "company": "Acme", "place": "", "url": "https://www.linkedin.com/jobs/view/1/" }], "seen": 1, "hidden": 0 });
        let text = good.to_string();
        let checked = check(&text, 20_000).unwrap();
        assert_eq!((checked.seen, checked.rows, checked.hidden, checked.bytes), (1, 1, 0, text.len() as u64));
        assert_eq!(checked.value, good);
        // Over the script's own bound, and over the format's whatever the script says.
        assert_eq!(check(&text, 10), Err(TOO_LARGE));
        let wide = json!({ "rows": (0..20).map(|_| json!({ "a": "x".repeat(160), "b": "x".repeat(160), "c": "x".repeat(160), "d": "x".repeat(160), "e": "x".repeat(160), "f": "x".repeat(160), "g": "x".repeat(160) })).collect::<Vec<_>>(), "seen": 20, "hidden": 0 });
        assert_eq!(check(&wide.to_string(), 1_000_000), Err(TOO_LARGE));
        for bad in [
            String::new(),
            "not json".to_owned(),
            "null".to_owned(),
            "[]".to_owned(),
            json!({ "rows": [], "hidden": 0 }).to_string(),
            json!({ "rows": [], "seen": 0, "hidden": 0, "more": 1 }).to_string(),
            json!({ "rows": {}, "seen": 0, "hidden": 0 }).to_string(),
            json!({ "rows": [], "seen": -1, "hidden": 0 }).to_string(),
            json!({ "rows": [], "seen": 1.5, "hidden": 0 }).to_string(),
            json!({ "rows": [], "seen": 10_001, "hidden": 0 }).to_string(),
            json!({ "rows": (0..21).map(|_| json!({ "a": "b" })).collect::<Vec<_>>(), "seen": 21, "hidden": 0 }).to_string(),
            json!({ "rows": ["a row"], "seen": 1, "hidden": 0 }).to_string(),
            json!({ "rows": [{ "a": 1 }], "seen": 1, "hidden": 0 }).to_string(),
            json!({ "rows": [{ "a": ["deep"] }], "seen": 1, "hidden": 0 }).to_string(),
            json!({ "rows": [{ "Title": "x" }], "seen": 1, "hidden": 0 }).to_string(),
            json!({ "rows": [{ "": "x" }], "seen": 1, "hidden": 0 }).to_string(),
            json!({ "rows": [{ "a": "x".repeat(161) }], "seen": 1, "hidden": 0 }).to_string(),
            json!({ "rows": [{ "a": "1", "b": "2", "c": "3", "d": "4", "e": "5", "f": "6", "g": "7", "h": "8", "i": "9" }], "seen": 1, "hidden": 0 }).to_string(),
            format!("{}1{}", "[".repeat(200), "]".repeat(200)),
        ] {
            assert_eq!(check(&bad, 20_000), Err(MALFORMED), "{bad}");
        }
        assert_eq!(check("{\"failed\":true}", 20_000), Err(FAILED));
        assert_eq!(check("{\"failed\": true}", 20_000), Err(FAILED));
        assert_eq!(check("{\"elsewhere\":true}", 20_000), Err(ELSEWHERE));
        assert_eq!(check("{\"elsewhere\": false}", 20_000), Err(MALFORMED));
        // A 160-byte string of two-byte characters is inside the bound; one more byte is not.
        let edge = json!({ "rows": [{ "a": "é".repeat(80) }], "seen": 1, "hidden": 0 }).to_string();
        assert!(check(&edge, 20_000).is_ok());
    }

    /// R-18: a control character becomes a space; an invisible character is left for the library to count.
    /// R-17a: a probe is kept apart from the value, and only when the read saw nothing and the probe has its shape.
    #[test]
    fn a_probe_is_taken_out_of_the_value_and_refused_in_any_other_shape() {
        let counts = || json!({ "walked": 40, "visited": 900, "anchors": 30, "jobs": 5, "current": 4, "posting": 0, "jobid": 7, "iframes": 1, "shadows": 0, "buttons": 12 });
        let probe = |counts: Value, shapes: Value, attrs: Value| json!({ "counts": counts, "shapes": shapes, "current": ["/jobs/collections/recommended/"], "others": [], "attrs": attrs });
        let with = |seen: u64, probe: Value| json!({ "rows": [], "seen": seen, "hidden": 0, "probe": probe }).to_string();
        let good = probe(counts(), json!(["/jobs/view/#/", "/jobs/*/?"]), json!(["data-job-id"]));
        let checked = check(&with(0, good.clone()), 20_000).unwrap();
        assert_eq!(checked.probe, Some(good.clone()));
        assert_eq!(checked.value, json!({ "rows": [], "seen": 0, "hidden": 0 }), "the probe is not in what the runtime gets");
        assert_eq!(check(&json!({ "rows": [], "seen": 0, "hidden": 0 }).to_string(), 20_000).unwrap().probe, None);

        let mut short = counts();
        short.as_object_mut().unwrap().remove("buttons");
        let mut more = counts();
        more["extra"] = json!(1);
        let mut text = counts();
        text["anchors"] = json!("many");
        let mut huge = counts();
        huge["anchors"] = json!(10_001);
        let bad = [
            with(1, good.clone()),
            json!({ "rows": [{ "a": "b" }], "seen": 0, "hidden": 0, "probe": good.clone() }).to_string(),
            with(0, json!("a sentence")),
            with(0, json!({ "counts": counts() })),
            with(0, probe(short, json!([]), json!([]))),
            with(0, probe(more, json!([]), json!([]))),
            with(0, probe(text, json!([]), json!([]))),
            with(0, probe(huge, json!([]), json!([]))),
            with(0, probe(counts(), json!(["/jobs/Senior Engineer"]), json!([]))),
            with(0, probe(counts(), Value::from(vec!["/jobs/view/1"; 9]), json!([]))),
            with(0, probe(counts(), json!(["/".repeat(61)]), json!([]))),
            with(0, probe(counts(), json!([7]), json!([]))),
            with(0, probe(counts(), json!([]), json!(["a".repeat(41)]))),
            with(0, probe(counts(), json!([]), json!(["data-job=\"x\""]))),
            json!({ "rows": [], "seen": 0, "hidden": 0, "note": good }).to_string(),
        ];
        for bad in bad {
            assert_eq!(check(&bad, 20_000), Err(MALFORMED), "{bad}");
        }
    }

    #[test]
    fn a_control_character_becomes_a_space_and_an_invisible_one_is_left() {
        let text =
            json!({ "rows": [{ "company": "Ac\nme\u{1b}[31m\u{85}", "title": "a\u{202e}b\u{200b}" }], "seen": 1, "hidden": 0 }).to_string();
        let checked = check(&text, 20_000).unwrap();
        assert_eq!(checked.value["rows"][0]["company"], "Ac me [31m ");
        assert_eq!(checked.value["rows"][0]["title"], "a\u{202e}b\u{200b}");
        let mut loose = json!(["a\tb", { "k": "c\u{7f}d" }, 5]);
        spaced(&mut loose);
        assert_eq!(loose, json!(["a b", { "k": "c d" }, 5]));
    }

    /// What is left of a shell-written text when the content of its string literals is taken out.
    fn bare(text: &str) -> String {
        let (mut out, mut inside, mut escaped) = (String::new(), false, false);
        for c in text.chars() {
            match (inside, escaped, c) {
                (true, true, _) => escaped = false,
                (true, false, '\\') => escaped = true,
                (true, false, '"') => inside = false,
                (true, false, _) => {}
                (false, _, '"') => {
                    inside = true;
                    out.push_str("\"\"");
                }
                (false, _, c) => out.push(c),
            }
        }
        out
    }

    /// Whether a shell-written text calls nothing and reads no member but the three it may (R-8): every `(` follows
    /// a keyword or an operator, never a name; every `.` is of `window.location.origin`, `window.location.pathname`
    /// or `.length`; every `[` is of the one comparison `p[i] === w[i]`.
    fn calls_nothing(written: &str) -> bool {
        let text = bare(written);
        let keyword = |before: &str| {
            let word: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            match word.as_str() {
                "if" | "while" | "function" | "catch" | "return" => true,
                "" => before.is_empty() || before.ends_with(['(', '!', '&', '|', '=']),
                _ => false,
            }
        };
        // The one call of the wrapper is its own, at the very end.
        let body = text.strip_suffix("})()").unwrap_or(&text);
        let calls = body.match_indices('(').all(|(at, _)| keyword(body[..at].trim_end()));
        let members = body.replace("window.location.origin", "").replace("window.location.pathname", "").replace(".length", "");
        calls && !members.contains('.') && body.matches('[').count() == 2 * body.matches("p[i] === w[i]").count()
    }

    /// R-8, R-16: the composed text tests its own document against the pack's patterns, written by the shell, and
    /// that test calls no function and no method: a page can replace every one of them (review of 2026-11-22).
    #[test]
    fn the_composed_text_begins_by_testing_its_document_against_the_pack_s_patterns_and_calls_nothing_of_the_page() {
        let patterns = [Pattern::parse("https://example.test/a/").unwrap(), Pattern::parse("https://other.test/b/*").unwrap()];
        let text = compose(&patterns, Some("function f() {}\n"), "f()\n");
        let exact = "if (o === \"https://example.test\" && p === \"/a/\") {\nhere = true;\n}";
        let prefix = "if (o === \"https://other.test\" && p.length >= 3) {\nconst w = \"/b/\";\nlet i = 0;\nwhile (i < 3 && p[i] === w[i]) {\ni += 1;\n}\nif (i === 3) {\nhere = true;\n}\n}";
        let begins = format!("(function () {{\n\"use strict\";\ntry {{\n{{\nconst o = window.location.origin;\nconst p = window.location.pathname;\nlet here = false;\nif (typeof o === \"string\" && typeof p === \"string\") {{\n{exact}\n{prefix}\n}}\nif (!here) {{\nreturn {{\"elsewhere\": true}};\n}}\n}}");
        assert_eq!(opening(&patterns), begins);
        assert_eq!(
            text,
            format!("{begins}\nfunction f() {{}}\nreturn (\nf()\n);\n}} catch (e) {{\nreturn {{\"failed\": true}};\n}}\n}})()")
        );
        // The shell's own text, with the pack's taken out: no call, no method, no member the page can answer for.
        let written = |patterns: &[Pattern]| format!("{}\n{BEFORE_EXTRACTOR}\n{CLOSING}", opening(patterns));
        assert!(calls_nothing(&written(&patterns)));
        for forged in [
            "const o2 = String(window.location.origin);",
            "if (p.startsWith(\"/b/\")) {",
            "if (p.indexOf(\"/b/\") === 0) {",
            "const q = p.slice(0, 3);",
            "if (o === window.origin) {",
            "const d = document.URL;",
            "const c = p[0];",
        ] {
            let with = written(&patterns).replace("let here = false;", &format!("let here = false;\n{forged}"));
            assert!(!calls_nothing(&with), "{forged}");
        }
        // The compiled-in pack: one clause for each of its patterns, and the same text whatever page a run reads.
        let jobs = Table::compiled().pack("linkedin-jobs").unwrap().clone();
        let composed = &jobs.script("listing").unwrap().text;
        assert_eq!(composed.matches("o === \"https://www.linkedin.com\"").count(), jobs.patterns.len());
        assert!(
            composed.contains("if (o === \"https://www.linkedin.com\" && p === \"/jobs/\") {")
                && composed.contains("const w = \"/jobs/search-results/\";")
        );
        assert!(calls_nothing(&written(&jobs.patterns)));
    }

    #[test]
    fn a_pack_no_application_names_is_refused() {
        let mut table = Table::compiled();
        table.keep_named(&["another"]);
        assert!(table.packs().is_empty() && table.pack("linkedin-jobs").is_none());
        assert_eq!(table.refused()[0].reason, "no application names this pack");
        let mut named = Table::compiled();
        named.keep_named(&["linkedin-jobs"]);
        assert_eq!(named, Table::compiled());
    }
}
