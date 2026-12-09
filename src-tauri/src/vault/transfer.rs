//! What a vault transfer is, as data: five things, none of them a secret (names and paths only).
//!
//! 1. the SOURCE's key derivation ([`KeySpec`]: the label's application, purpose and version, the Credential Manager target of the master,
//!    and the Windows Hello key where the source has a signer),
//! 2. the source's path (the KDBX file),
//! 3. the DESTINATION's key derivation,
//! 4. the destination's path,
//! 5. the place the entries are sent to (`dest_group`, a group of the destination vault).
//!
//! The sources are local configuration, not code: the rows are read from `<app local data>/vault/transfers.json`, which the person
//! writes. [`default_transfers`] has no rows, so a first start imports nothing. A row that does not parse is reported on its own and
//! never stops the others.

use super::labels::{APP, ENVELOPE_TARGET, PURPOSE_VAULT, VERSION_VAULT};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The token a path in `transfers.json` may start with (or hold): the Windows local application data folder.
const LOCAL_TOKEN: &str = "%LOCALAPPDATA%";

/// How one vault's key is derived and where its master rests: everything needed to open it, and none of it secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeySpec {
    /// The application name in the label.
    pub app: String,
    /// The purpose in the label (`vault`).
    pub purpose: String,
    /// The label's version.
    pub version: u32,
    /// The Credential Manager target of the master's envelope.
    pub envelope_target: String,
    /// The Windows Hello key that signs for a wrap 1 envelope; `None` where there is no signer.
    #[serde(default)]
    pub hello_key: Option<String>,
}

impl KeySpec {
    /// The key label, `inovacc.<app>.<purpose>.v<N>` (`labels.rs`).
    pub(crate) fn label(&self) -> String {
        format!("inovacc.{}.{}.v{}", self.app, self.purpose, self.version)
    }

    /// Whether `other` derives the same key from the same envelope: the Hello key is only how an envelope is opened, not which one it is.
    pub(crate) fn same_vault_key(&self, other: &KeySpec) -> bool {
        self.app == other.app
            && self.purpose == other.purpose
            && self.version == other.version
            && self.envelope_target == other.envelope_target
    }
}

/// One vault transfer: copy every entry of the source vault into `dest_group` of the destination vault.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VaultTransfer {
    /// The row's name: the status line's key, `vault_transfer_run`'s argument and the marker's title (`import:<name>`).
    pub name: String,
    /// What the person reads.
    pub display: String,
    pub source_key: KeySpec,
    pub source_path: PathBuf,
    pub dest_key: KeySpec,
    pub dest_path: PathBuf,
    /// Where the entries are sent: a group of the destination vault (`/` nests).
    pub dest_group: String,
}

/// This application's own vault key: label `inovacc.casement.vault.v1`, envelope `InovaCC.Casement.Vault.Master`. Never sealed with
/// Windows Hello (`labels.rs`), so no Hello key.
pub(crate) fn own_key() -> KeySpec {
    KeySpec {
        app: APP.to_owned(),
        purpose: PURPOSE_VAULT.to_owned(),
        version: VERSION_VAULT,
        envelope_target: ENVELOPE_TARGET.to_owned(),
        hello_key: None,
    }
}

/// One row of the file, after reading: a transfer, or the name of a row that did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant, reason = "a handful of rows per file; boxing would be a change for speed with nothing measured")]
pub(crate) enum Row {
    Ready(VaultTransfer),
    Unreadable(String),
}

impl Row {
    pub(crate) fn name(&self) -> &str {
        match self {
            Row::Ready(t) => &t.name,
            Row::Unreadable(name) => name,
        }
    }
}

/// The rows a first start writes into `transfers.json`: none. The person adds the sources (name, display, the source's key spec and
/// file, the destination group) to that file. `local_app_data` is `%LOCALAPPDATA%`; `this_app_vault_path` is this application's own
/// vault file, which a row's `dest_path` names.
pub(crate) fn default_transfers(_local_app_data: &Path, _this_app_vault_path: &Path) -> Vec<VaultTransfer> {
    Vec::new()
}

/// Every `%LOCALAPPDATA%` in `text` (any case) replaced by `local`.
fn expand(text: &str, local: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let token = LOCAL_TOKEN.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut from = 0usize;
    while let Some(at) = lower[from..].find(&token) {
        out.push_str(&text[from..from + at]);
        out.push_str(local);
        from += at + token.len();
    }
    out.push_str(&text[from..]);
    out
}

fn expand_path(path: &Path, local: &Path) -> PathBuf {
    PathBuf::from(expand(&path.to_string_lossy(), &local.to_string_lossy()))
}

/// `path` with its leading `local` written as the token, so the file does not carry this machine's user name.
fn contract_path(path: &Path, local: &Path) -> PathBuf {
    let (p, l) = (path.to_string_lossy(), local.to_string_lossy());
    match p.strip_prefix(&*l) {
        Some(rest) if !l.is_empty() => PathBuf::from(format!("{LOCAL_TOKEN}{rest}")),
        _ => path.to_path_buf(),
    }
}

/// The rows as the text of `transfers.json`: an array, paths under the local folder written with the token.
pub(crate) fn to_json(rows: &[VaultTransfer], local: &Path) -> Result<String, serde_json::Error> {
    let contracted: Vec<VaultTransfer> = rows
        .iter()
        .map(|t| VaultTransfer {
            source_path: contract_path(&t.source_path, local),
            dest_path: contract_path(&t.dest_path, local),
            ..t.clone()
        })
        .collect();
    serde_json::to_string_pretty(&contracted)
}

/// Reads the text of `transfers.json`: one [`Row`] per element, the token expanded. An element that does not parse is
/// `Unreadable(<its name, or row-N>)` and the others still come back. A text that is not an array is one `Unreadable("transfers.json")`.
pub(crate) fn from_json(text: &str, local: &Path) -> Vec<Row> {
    let Ok(values) = serde_json::from_str::<Vec<serde_json::Value>>(text) else {
        return vec![Row::Unreadable("transfers.json".to_owned())];
    };
    values
        .into_iter()
        .enumerate()
        .map(|(n, value)| {
            let name = value
                .get("name")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("row-{}", n + 1), str::to_owned);
            match serde_json::from_value::<VaultTransfer>(value) {
                Ok(t) => Row::Ready(VaultTransfer {
                    source_path: expand_path(&t.source_path, local),
                    dest_path: expand_path(&t.dest_path, local),
                    ..t
                }),
                Err(_) => Row::Unreadable(name),
            }
        })
        .collect()
}

/// The rows to run: when `file` is absent it is written with the default rows, none (a failed write still returns them), when present it
/// is read.
pub(crate) fn load(file: &Path, local: &Path, this_app_vault_path: &Path) -> Vec<Row> {
    match std::fs::read_to_string(file) {
        Ok(text) => from_json(&text, local),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let defaults = default_transfers(local, this_app_vault_path);
            if let Ok(text) = to_json(&defaults, local) {
                if let Some(parent) = file.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(file, text);
            }
            defaults.into_iter().map(Row::Ready).collect()
        }
        Err(_) => vec![Row::Unreadable("transfers.json".to_owned())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::testdir::tempdir;

    fn local() -> PathBuf {
        PathBuf::from(r"C:\Users\someone\AppData\Local")
    }

    fn own_file() -> PathBuf {
        local().join(crate::identity::DEVELOPMENT).join("vault").join("casement.kdbx")
    }

    /// A row as a person would write it into `transfers.json`, for a source named `name`.
    fn sample(name: &str) -> VaultTransfer {
        VaultTransfer {
            name: name.to_owned(),
            display: format!("Source {name}"),
            source_key: KeySpec {
                app: "sample".to_owned(),
                purpose: PURPOSE_VAULT.to_owned(),
                version: VERSION_VAULT,
                envelope_target: "Sample.Vault.Master".to_owned(),
                hello_key: Some("Sample.Vault".to_owned()),
            },
            source_path: local().join(r"Sample\vault\sample.kdbx"),
            dest_key: own_key(),
            dest_path: own_file(),
            dest_group: name.to_owned(),
        }
    }

    #[test]
    fn there_are_no_default_rows_and_the_own_key_is_casement_s() {
        assert!(default_transfers(&local(), &own_file()).is_empty());
        assert_eq!(own_key().label(), "inovacc.casement.vault.v1");
        assert_eq!(sample("a").source_key.label(), "inovacc.sample.vault.v1");
    }

    #[test]
    fn a_table_round_trips_and_the_local_folder_is_written_as_the_token_and_expanded_when_read() {
        let rows = vec![sample("a"), sample("b")];
        let text = to_json(&rows, &local()).expect("json");
        assert!(text.contains("%LOCALAPPDATA%") && !text.contains("someone"), "the user name must not be in the file");
        let back = from_json(&text, &local());
        assert_eq!(back, rows.into_iter().map(Row::Ready).collect::<Vec<_>>());
        // any case, and mid-path
        assert_eq!(expand("%localappdata%\\x;%LocalAppData%", "L"), "L\\x;L");
    }

    #[test]
    fn a_row_that_does_not_parse_fails_alone() {
        let good = serde_json::to_value(sample("good")).expect("value");
        let bad_named = serde_json::json!({ "name": "broken", "display": 5 });
        let bad_unnamed = serde_json::json!({ "display": "x" });
        let text = serde_json::to_string(&[good, bad_named, bad_unnamed]).expect("json");
        let read = from_json(&text, &local());
        assert_eq!(read.len(), 3);
        assert!(matches!(&read[0], Row::Ready(t) if t.name == "good"));
        assert_eq!(read[1], Row::Unreadable("broken".to_owned()));
        assert_eq!(read[2], Row::Unreadable("row-3".to_owned()));
        assert_eq!(from_json("not json", &local()), vec![Row::Unreadable("transfers.json".to_owned())]);
    }

    #[test]
    fn an_absent_file_is_written_with_no_rows_and_a_present_one_is_used_as_it_is() {
        let dir = tempdir().expect("temp dir");
        let file = dir.path().join("vault").join("transfers.json");
        let first = load(&file, &local(), &own_file());
        assert!(first.is_empty());
        assert!(file.is_file());
        // the person writes one row: only it runs
        let one = sample("only");
        std::fs::write(&file, to_json(std::slice::from_ref(&one), &local()).expect("json")).expect("write");
        assert_eq!(load(&file, &local(), &own_file()), vec![Row::Ready(one)]);
    }
}
