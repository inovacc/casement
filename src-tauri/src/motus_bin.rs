//! The desktop hand as a separate program: Casement downloads the latest release of Motus from GitHub into its own
//! data folder, checks the file against the release's `.sha256`, and drives it through `motus tool <name> <json>`.
//! Motus is not compiled into Casement (operator, 2026-12-11): a newer Motus is picked up without rebuilding Casement,
//! and Casement's release carries no part of it.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const LATEST_RELEASE: &str = "https://api.github.com/repos/inovacc/motus/releases/latest";
const EXE: &str = "motus.exe";
/// The largest `motus.exe` accepted (v0.2.1 weighs 22.6 MB).
const MAX_EXE: u64 = 256 * 1024 * 1024;
const MAX_JSON: u64 = 1024 * 1024;
/// How long a started `motus run` has to answer `motus status`.
const START_WAIT: Duration = Duration::from_secs(20);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One `motus.exe` on disk, ready to call.
#[derive(Clone, Debug)]
pub(crate) struct Motus {
    pub(crate) exe: PathBuf,
    pub(crate) version: String,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(300))).https_only(true).max_redirects(5).build().into()
}

fn get(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut reply = agent.get(url).header("User-Agent", "casement").call().map_err(|e| format!("{url}: {e}"))?;
    reply.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| format!("{url}: {e}"))
}

/// The hex digest a `.sha256` file names: its first word, as `sha256sum` writes it.
pub(crate) fn digest_of(sums: &str) -> Option<String> {
    let word = sums.split_whitespace().next()?.trim_start_matches('*').to_ascii_lowercase();
    (word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit())).then_some(word)
}

/// The `.sha256` kept beside a downloaded `motus.exe`, so a kept file is checked again before it runs.
const SUMS: &str = "motus.exe.sha256";

/// Whether the file at `exe` hashes to `want`.
fn matches(exe: &Path, want: &str) -> bool {
    std::fs::read(exe).map(|bytes| format!("{:x}", Sha256::digest(&bytes)) == want).unwrap_or(false)
}

/// Whether `dir` holds a `motus.exe` that matches the `.sha256` kept beside it.
fn intact(dir: &Path) -> bool {
    let want = std::fs::read_to_string(dir.join(SUMS)).ok().and_then(|s| digest_of(&s));
    want.is_some_and(|want| matches(&dir.join(EXE), &want))
}

/// The newest `<version>/motus.exe` already in `root` that still matches its kept `.sha256`, used when GitHub cannot be
/// reached. Versions compare as text: enough to prefer one of several kept copies, not an order of releases.
fn kept(root: &Path) -> Option<Motus> {
    let mut found: Vec<Motus> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| intact(&e.path()))
        .map(|e| Motus { exe: e.path().join(EXE), version: e.file_name().to_string_lossy().into_owned() })
        .collect();
    found.sort_by(|a, b| a.version.cmp(&b.version));
    found.pop()
}

/// The latest Motus release in `root/<tag>/motus.exe`, downloaded and checked when it is not there yet.
pub(crate) fn ensure(root: &Path) -> Result<Motus, String> {
    let agent = agent();
    let release = match get(&agent, LATEST_RELEASE, MAX_JSON) {
        Ok(body) => serde_json::from_slice::<Value>(&body).map_err(|e| format!("Motus's latest release is unreadable: {e}"))?,
        Err(e) => return kept(root).ok_or_else(|| format!("Motus could not be downloaded and none is kept: {e}")),
    };
    let tag =
        release["tag_name"].as_str().filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'));
    let tag = tag.ok_or("Motus's latest release has no usable tag")?.to_owned();
    let dir = root.join(&tag);
    let exe = dir.join(EXE);
    let asset = |name: &str| {
        release["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"] == name))
            .and_then(|x| x["browser_download_url"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("Motus {tag} publishes no {name}"))
    };
    let sums = get(&agent, &asset(SUMS)?, 4096)?;
    let want = digest_of(&String::from_utf8_lossy(&sums)).ok_or_else(|| format!("Motus {tag}'s {SUMS} names no digest"))?;
    // A copy already kept runs only when it still matches the release's digest; otherwise it is downloaded again.
    if matches(&exe, &want) {
        return Ok(Motus { exe, version: tag });
    }
    let bytes = get(&agent, &asset(EXE)?, MAX_EXE)?;
    let got = format!("{:x}", Sha256::digest(&bytes));
    if got != want {
        return Err(format!("Motus {tag}: motus.exe does not match its .sha256; it was not kept"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = dir.join("motus.exe.part");
    std::fs::write(&part, &bytes).map_err(|e| format!("{}: {e}", part.display()))?;
    std::fs::rename(&part, &exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    std::fs::write(dir.join(SUMS), format!("{want} *{EXE}\n")).map_err(|e| format!("{}: {e}", dir.join(SUMS).display()))?;
    Ok(Motus { exe, version: tag })
}

impl Motus {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.exe);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        command
    }

    /// Whether a server answers on Motus's port; when none does, what `motus status` wrote about it.
    fn listening(&self) -> Result<(), String> {
        let output = self.command().arg("status").output().map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }

    /// A Motus server answering on its port: the one already running, or `motus run` started here.
    pub(crate) fn serve(&self) -> Result<(), String> {
        if self.listening().is_ok() {
            return Ok(());
        }
        let mut child = self.command().arg("run").spawn().map_err(|e| format!("Motus {} could not start: {e}", self.version))?;
        let start = Instant::now();
        while start.elapsed() < START_WAIT {
            std::thread::sleep(Duration::from_millis(500));
            let Err(said) = self.listening() else { return Ok(()) };
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("Motus {} ended before it answered ({status}){}", self.version, why(&said)));
            }
        }
        // The server this call started is not left behind: a later `/debug on` would start another one.
        let _ = child.kill();
        let _ = child.wait();
        Err(format!("Motus {} did not answer within {} seconds and was stopped", self.version, START_WAIT.as_secs()))
    }

    /// One Motus tool, as `motus tool <name> <arguments>`: its JSON report.
    pub(crate) fn tool(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        let output = self.command().args(["tool", name, &arguments.to_string()]).output().map_err(|e| format!("Motus did not run: {e}"))?;
        report(name, &output)
    }
}

/// Why a Motus does not answer, from what its `status` wrote: nothing when it wrote nothing. A published Motus refuses the settings file
/// that a newer one on the same computer wrote (seen 2026-12-23: v0.3.5 and `grid`). Its own text is not repeated, since it names folders.
fn why(said: &str) -> &'static str {
    match said {
        "" => "",
        s if s.contains("config.toml") => ": this version cannot read Motus's settings file on this computer (config.toml)",
        _ => ": its own `motus status` says why",
    }
}

/// A tool's report: an error when Motus exited unsuccessfully or its report says `is_error`.
fn report(name: &str, output: &Output) -> Result<Value, String> {
    let parsed = serde_json::from_slice::<Value>(&output.stdout);
    match parsed {
        Ok(v) if output.status.success() && v["is_error"] != Value::Bool(true) => Ok(v),
        Ok(v) => Err(format!("Motus's {name} failed ({}): {}", output.status, v["report"])),
        Err(_) => {
            let said = String::from_utf8_lossy(&output.stderr);
            Err(format!("Motus's {name} gave no report ({}): {}", output.status, said.trim().chars().take(400).collect::<String>()))
        }
    }
}

/// The Motus tool and arguments for one action of Lumi's debug console.
pub(crate) fn action(action: &str, arguments: &Value) -> Result<(&'static str, Value), String> {
    let int =
        |key: &str| arguments[key].as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(|| "Invalid command arguments.".to_owned());
    match action {
        "state" => Ok(("status", json!({}))),
        "click" => Ok(("mouse_click", json!({"x": int("x")?, "y": int("y")?}))),
        "key" => {
            let combo = arguments["combo"].as_str().filter(|v| !v.is_empty() && v.len() <= 64).ok_or("Invalid command arguments.")?;
            Ok(("keyboard_press_keys", json!({"keys": combo})))
        }
        "type" => {
            let text = arguments["text"].as_str().filter(|v| !v.is_empty() && v.len() <= 1024).ok_or("Invalid command arguments.")?;
            Ok(("keyboard_type_text", json!({"text": text})))
        }
        "scroll" => {
            let (dx, dy) = (int("dx")?, int("dy")?);
            if dx.unsigned_abs() > 40 || dy.unsigned_abs() > 40 {
                return Err("Scroll is limited to 40 notches per axis.".into());
            }
            Ok(("mouse_scroll", json!({"x": int("x")?, "y": int("y")?, "dx": dx, "dy": dy})))
        }
        "wait" => {
            let ms = arguments["milliseconds"].as_u64().filter(|n| *n <= 10_000).ok_or("Wait is limited to 10000 milliseconds.")?;
            Ok(("wait", json!({"ms": ms})))
        }
        _ => Err("Use state, click, key, type, scroll or wait.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_of_reads_sha256sum_lines() {
        let hex = "a".repeat(64);
        assert_eq!(digest_of(&format!("{hex} *motus.exe\n")).as_deref(), Some(hex.as_str()));
        assert_eq!(digest_of(&format!("*{}", hex.to_uppercase())).as_deref(), Some(hex.as_str()));
        assert_eq!(digest_of(""), None);
        assert_eq!(digest_of(&"a".repeat(63)), None);
        assert_eq!(digest_of(&"a".repeat(65)), None);
        assert_eq!(digest_of(&"g".repeat(64)), None);
    }

    #[test]
    fn a_motus_that_does_not_answer_says_why() {
        let refused = "motus: C:\\Users\\x\\AppData\\Local\\Motus\\config.toml: TOML parse error at line 13, column 1\n   |\n13 | grid = false\nunknown field `grid`";
        assert_eq!(why(refused), ": this version cannot read Motus's settings file on this computer (config.toml)");
        assert_eq!(why("motus: C:\\Users\\x\\key.txt is not there"), ": its own `motus status` says why", "its text is not repeated");
        assert_eq!(why(""), "");
    }

    /// `where.exe` stands for a Motus that does not serve: asked for `status` or `run`, it finds no such file, says so and ends with 1.
    #[cfg(windows)]
    #[test]
    fn a_motus_that_ends_at_once_is_told_with_the_reason() {
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("where.exe");
        let told = Motus { exe, version: "v0.0.0".into() }.serve().unwrap_err();
        assert!(told.starts_with("Motus v0.0.0 ended before it answered ("), "{told}");
        assert!(told.ends_with("): its own `motus status` says why"), "{told}");
    }

    #[test]
    fn actions_map_to_motus_tools_with_its_argument_names() {
        assert_eq!(action("click", &json!({"x": 10, "y": -2})).unwrap(), ("mouse_click", json!({"x": 10, "y": -2})));
        assert_eq!(action("key", &json!({"combo": "ctrl+l"})).unwrap(), ("keyboard_press_keys", json!({"keys": "ctrl+l"})));
        assert_eq!(action("wait", &json!({"milliseconds": 10_000})).unwrap(), ("wait", json!({"ms": 10_000})));
        assert!(action("wait", &json!({"milliseconds": 10_001})).is_err());
        assert!(action("scroll", &json!({"x": 0, "y": 0, "dx": 0, "dy": 40})).is_ok());
        assert!(action("scroll", &json!({"x": 0, "y": 0, "dx": 0, "dy": -41})).is_err());
        assert!(action("click", &json!({"x": 2_147_483_648_i64, "y": 0})).is_err());
        assert!(action("type", &json!({"text": ""})).is_err());
        assert!(action("drag", &json!({})).is_err());
    }

    #[test]
    fn kept_picks_the_newest_intact_copy_and_skips_a_changed_one() {
        let root = std::env::temp_dir().join(format!("casement-motus-kept-{}", std::process::id()));
        let digest = format!("{:x}", Sha256::digest(b"x"));
        // v0.2.0 intact, v0.2.1 intact, v0.2.2 changed after it was kept, v0.3.0 has no exe.
        for (v, exe, sums) in
            [("v0.2.0", Some(&b"x"[..]), true), ("v0.2.1", Some(b"x"), true), ("v0.2.2", Some(b"y"), true), ("v0.3.0", None, true)]
        {
            std::fs::create_dir_all(root.join(v)).unwrap();
            if let Some(bytes) = exe {
                std::fs::write(root.join(v).join(EXE), bytes).unwrap();
            }
            if sums {
                std::fs::write(root.join(v).join(SUMS), format!("{digest} *{EXE}\n")).unwrap();
            }
        }
        assert_eq!(kept(&root).map(|m| m.version).as_deref(), Some("v0.2.1"));
        std::fs::remove_file(root.join("v0.2.1").join(SUMS)).unwrap();
        assert_eq!(kept(&root).map(|m| m.version).as_deref(), Some("v0.2.0"), "a copy without its .sha256 is not run");
        std::fs::remove_dir_all(&root).unwrap();
        assert!(kept(&root).is_none());
    }

    #[cfg(windows)]
    fn output(code: u32, stdout: &str) -> Output {
        use std::os::windows::process::ExitStatusExt;
        Output { status: std::process::ExitStatus::from_raw(code), stdout: stdout.as_bytes().to_vec(), stderr: Vec::new() }
    }

    #[cfg(windows)]
    #[test]
    fn report_is_an_error_on_a_failed_exit_or_is_error() {
        assert!(report("wait", &output(0, r#"{"is_error": false, "report": {"code": "ok"}}"#)).is_ok());
        assert!(report("wait", &output(1, r#"{"is_error": false, "report": {}}"#)).is_err());
        assert!(report("wait", &output(0, r#"{"is_error": true, "report": {"code": "refused"}}"#)).is_err());
        assert!(report("wait", &output(0, "not json")).is_err());
    }
}
