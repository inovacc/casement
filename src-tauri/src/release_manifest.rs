//! `casement release-manifest --version <v> --signature <file.exe.sig> --out <latest.json> [--notes <text>]`: writes the
//! manifest the updater plugin reads from `https://github.com/inovacc/casement/releases/latest/download/latest.json`
//! (`updates.rs`). It runs before the window, as the platform-key mode of `credential.rs` does (`lib.rs`, `run`), and ends the
//! process; `task package:manifest` calls it. The worker binary is not used: it is started by the shell, parses only its own
//! strict flags and carries no JSON library. A release build has no console, so the answer is the exit code and the file.

use serde_json::json;

const MODE: &str = "release-manifest";

/// `a.b.c` with decimal digits only: no leading `v`, no fourth part, no pre-release suffix.
fn valid_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The manifest for `version`, whose installer signature file held `signature`, published at `pub_date`.
fn manifest(version: &str, notes: Option<&str>, signature: &str, pub_date: &str) -> Result<String, String> {
    if !valid_version(version) {
        return Err(format!("the version `{version}` is not N.N.N (no leading v)"));
    }
    let signature = signature.trim();
    if signature.is_empty() {
        return Err("the signature file is empty".to_owned());
    }
    let notes = notes.map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| format!("Casement {version}"), str::to_owned);
    let url = format!("https://github.com/inovacc/casement/releases/download/v{version}/Casement_{version}_x64-setup.exe");
    let doc = json!({
        "version": version,
        "notes": notes,
        "pub_date": pub_date,
        "platforms": { "windows-x86_64": { "signature": signature, "url": url } }
    });
    serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
}

fn flag(args: &[String], name: &str) -> Result<Option<String>, String> {
    let mut found = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            let value = it.next().ok_or_else(|| format!("{name} needs a value"))?;
            if found.replace(value.clone()).is_some() {
                return Err(format!("{name} is given twice"));
            }
        }
    }
    Ok(found)
}

fn build(args: &[String], pub_date: &str) -> Result<(String, std::path::PathBuf), String> {
    let need = |name: &str| flag(args, name)?.ok_or_else(|| format!("{name} is required"));
    let version = need("--version")?;
    let signature_path = need("--signature")?;
    let out = need("--out")?;
    let notes = flag(args, "--notes")?;
    let signature = std::fs::read_to_string(&signature_path)
        .map_err(|e| format!("the signature file {signature_path} cannot be read ({})", e.kind()))?;
    Ok((manifest(&version, notes.as_deref(), &signature, pub_date)?, out.into()))
}

/// `None` unless the first argument is `release-manifest`; else the process's exit code.
pub(crate) fn command_line(mut args: impl Iterator<Item = String>) -> Option<i32> {
    if args.next()? != MODE {
        return None;
    }
    let rest: Vec<String> = args.collect();
    let date = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let result = build(&rest, &date)
        .and_then(|(text, out)| std::fs::write(&out, text).map_err(|e| format!("{} cannot be written ({})", out.display(), e.kind())));
    match result {
        Ok(()) => {
            eprintln!("casement {MODE}: the manifest was written");
            Some(0)
        }
        Err(why) => {
            eprintln!("casement {MODE}: {why}");
            Some(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATE: &str = "2026-12-09T19:00:00Z";

    #[test]
    fn a_good_manifest_parses_back_to_its_fields() {
        let text = manifest("0.2.1", None, "  c2ln\n", DATE).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["version"], "0.2.1");
        assert_eq!(v["notes"], "Casement 0.2.1");
        assert_eq!(v["pub_date"], DATE);
        assert_eq!(v["platforms"]["windows-x86_64"]["signature"], "c2ln");
        assert_eq!(
            v["platforms"]["windows-x86_64"]["url"],
            "https://github.com/inovacc/casement/releases/download/v0.2.1/Casement_0.2.1_x64-setup.exe"
        );
        let with_notes: serde_json::Value = serde_json::from_str(&manifest("0.2.1", Some("Fixes"), "s", DATE).unwrap()).unwrap();
        assert_eq!(with_notes["notes"], "Fixes");
        let blank: serde_json::Value = serde_json::from_str(&manifest("0.2.1", Some("  "), "s", DATE).unwrap()).unwrap();
        assert_eq!(blank["notes"], "Casement 0.2.1");
    }

    #[test]
    fn the_version_is_three_decimal_parts_and_nothing_else() {
        assert!(valid_version("0.2.1"));
        assert!(valid_version("10.20.300"));
        for bad in ["", "v0.2.1", "0.2", "0.2.1.0", "0.2.", "0..1", "0.2.1-rc", "0.2.x", " 0.2.1", "0.2.1\n"] {
            assert!(manifest(bad, None, "s", DATE).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_empty_signature_is_refused() {
        assert!(manifest("0.2.1", None, "", DATE).is_err());
        assert!(manifest("0.2.1", None, " \r\n", DATE).is_err());
    }

    #[test]
    fn arguments_are_required_once_and_the_signature_file_must_read() {
        let a = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(build(&a(&[]), DATE).is_err());
        assert!(build(&a(&["--version", "0.2.1", "--out", "x"]), DATE).is_err(), "no --signature");
        assert!(build(&a(&["--signature", "s", "--out", "x"]), DATE).is_err(), "no --version");
        assert!(build(&a(&["--version", "0.2.1", "--signature", "s"]), DATE).is_err(), "no --out");
        assert!(build(&a(&["--version", "0.2.1", "--version", "0.2.2", "--signature", "s", "--out", "x"]), DATE).is_err());
        assert!(build(&a(&["--version", "0.2.1", "--signature"]), DATE).is_err(), "a flag with no value");
        assert!(build(&a(&["--version", "0.2.1", "--signature", "no-such-file.sig", "--out", "x"]), DATE).is_err());
        let folder = crate::stores::TestFolder::new("manifest");
        std::fs::create_dir_all(&folder.0).unwrap();
        let sig = folder.0.join("a.sig");
        std::fs::write(&sig, "").unwrap();
        let sig_s = sig.to_string_lossy().into_owned();
        assert!(build(&a(&["--version", "0.2.1", "--signature", &sig_s, "--out", "x"]), DATE).is_err(), "empty file");
        std::fs::write(&sig, "c2ln\n").unwrap();
        let (text, out) = build(&a(&["--version", "0.2.1", "--signature", &sig_s, "--out", "o.json"]), DATE).unwrap();
        assert!(text.contains("c2ln"));
        assert_eq!(out, std::path::PathBuf::from("o.json"));
    }

    #[test]
    fn only_the_mode_name_starts_it() {
        assert_eq!(command_line(["--other".to_owned()].into_iter()), None);
        assert_eq!(command_line(std::iter::empty()), None);
        assert_eq!(command_line(["release-manifest".to_owned()].into_iter()), Some(2));
    }
}
