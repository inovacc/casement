//! `/vault import <folder>`: the entries of a password-keyed credential store are copied into this application's vault.
//!
//! # What the store is
//!
//! - A folder with `credentials.kdbx`, a KDBX4 file (Argon2id), and beside it `master.dpapi`.
//! - `master.dpapi` is the RAW output of `CryptProtectData` (current user) over the UTF-8 bytes of the KDBX password, with a public
//!   entropy the writer chose: no header, no encoding. The password is used as given, whatever it holds.
//! - The entries are in the ROOT group: Title, UserName, Password, URL, Notes and custom fields (protected).
//!
//! # What is not in the code
//!
//! The entropy, the name of the group the entries go to and the custom fields that mean nothing here are local configuration, read from
//! `dpapi-vault.json` beside `transfers.json` ([`Settings`]). Without that file the entropy is empty, the group is `dpapi-vault` and no
//! field is dropped. The folder is the command's argument: `/vault import <path-to-folder>`.
//!
//! # What is carried, what is not
//!
//! Carried (the same copy the key-chain sources get, `donor.rs` `adopt`): title, user name, URL, notes, password, every custom field with
//! its protection, tags and expiry; each under `<group>/<the source's sub-group, none for the root>`. Not carried, because `safe`'s
//! `NewSecret` cannot set it: creation and modification times, the history of old values, attachments (counted and reported in `detail`).
//!
//! # Safety of the read
//!
//! The file is opened read-only (`donor::read_with`), like every source. The store and its `master.dpapi` are never written. The program
//! that owns the store should be closed while this runs: a save of its own in the middle of the read could leave the read with a
//! half-written file (the likely effect is only that the read sees the older file). No process scan is made.
//!
//! Errors are words with no value: the password, the master bytes, titles and user names never reach a message, a log or a `Debug`.

use super::{describe, failed_row, kind, modified_of, read_with, Marker, VaultImport};
use crate::vault::vault::Vault;
use safe::storage::vault::{KeyMaterial, KeyProvider, KeyRequest};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The group, and the marker's source id, when the settings name none.
pub(crate) const DEFAULT_GROUP: &str = "dpapi-vault";

/// The file beside `transfers.json` that holds the [`Settings`].
pub(crate) const SETTINGS_FILE: &str = "dpapi-vault.json";

/// What the person tells about the store, as local configuration. Every field is optional.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Settings {
    /// The public entropy `master.dpapi` was protected with (text, used as its UTF-8 bytes). Not a secret.
    pub entropy: String,
    /// The group of this vault the entries go to, and the marker's source id. Empty: [`DEFAULT_GROUP`].
    pub group: String,
    /// Custom fields of the source's entries that mean nothing here and are not copied.
    pub drop_fields: Vec<String>,
}

impl Settings {
    /// Reads `file`; an absent or unreadable one is the defaults.
    pub(crate) fn load(file: &Path) -> Settings {
        std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    fn group(&self) -> &str {
        if self.group.is_empty() {
            DEFAULT_GROUP
        } else {
            &self.group
        }
    }
}

/// The store's two files inside `folder`: the KDBX and `master.dpapi`.
pub(crate) fn dpapi_files(folder: &Path) -> (PathBuf, PathBuf) {
    (folder.join("credentials.kdbx"), folder.join("master.dpapi"))
}

/// What opens a sealed blob: `(sealed, entropy)` to the plain bytes, or one word (never a value). The real one is DPAPI.
type Unprotect<'a> = &'a dyn Fn(&[u8], &[u8]) -> Result<Vec<u8>, String>;

/// Windows `CryptUnprotectData`, current user, through the `dpapi` crate; elsewhere it answers `Unsupported` (Windows first).
fn dpapi_unprotect(sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
    dpapi::unprotect(sealed, entropy).map(|plain| plain.to_vec()).map_err(|_| "dpapi-refused".to_owned())
}

/// The KDBX password, from the bytes of `master.dpapi`: unprotect with the entropy, take the bytes as UTF-8 text, use the text as it is.
/// An empty result or non-text is an error word, never a value.
pub(crate) fn dpapi_master(sealed: &[u8], entropy: &[u8], unprotect: Unprotect<'_>) -> Result<Zeroizing<String>, String> {
    const WORD: &str = "master-unreadable";
    if sealed.is_empty() {
        return Err(WORD.to_owned());
    }
    let plain = Zeroizing::new(unprotect(sealed, entropy).map_err(|_| WORD.to_owned())?);
    if plain.is_empty() {
        return Err(WORD.to_owned());
    }
    let text = std::str::from_utf8(plain.as_slice()).map_err(|_| WORD.to_owned())?;
    Ok(Zeroizing::new(text.to_owned()))
}

/// The password of the store, offered to `safe` as the KDBX password.
struct PasswordProvider(Zeroizing<String>);

impl KeyProvider for PasswordProvider {
    fn provide(&mut self, _request: &KeyRequest<'_>) -> Result<KeyMaterial, Box<dyn std::error::Error + Send + Sync>> {
        Ok(KeyMaterial { password: Some(self.0.clone()), ..KeyMaterial::default() })
    }
}

/// Copies the entries of the store in `folder` (opened with DPAPI) into `vault`, under the settings' group.
pub(crate) fn run(vault: &Vault, folder: &Path, settings: &Settings) -> VaultImport {
    import_dpapi(vault, folder, settings, &dpapi_unprotect)
}

fn store_not_found(group: &str) -> VaultImport {
    VaultImport { source: group.to_owned(), outcome: "no-donor", entries: 0, detail: Some("store-not-found".to_owned()) }
}

/// The whole import over a given folder and unprotect function (a test gives a temp folder and a fake).
///
/// Outcomes: `no-donor` (no `credentials.kdbx` in the folder), `already` (the marker `import:<group>` exists; the store is not even
/// read), `failed` with one word (`master-unreadable`, `kdbx-did-not-open` plus the error's kind word, or the vault's own), `imported`
/// with the count.
pub(crate) fn import_dpapi(vault: &Vault, folder: &Path, settings: &Settings, unprotect: Unprotect<'_>) -> VaultImport {
    let group = settings.group();
    let (kdbx, master_file) = dpapi_files(folder);
    let out =
        |outcome: &'static str, entries: usize, detail: Option<String>| VaultImport { source: group.to_owned(), outcome, entries, detail };
    if !kdbx.is_file() {
        return store_not_found(group);
    }
    let markers: BTreeMap<String, Marker> = match vault.imports_state() {
        Ok((markers, _)) => markers,
        Err(e) => return failed_row(group, format!("{} (own vault)", kind(&e))),
    };
    if let Some(marker) = markers.get(group) {
        return out("already", marker.entries, None);
    }
    let Ok(sealed) = std::fs::read(&master_file) else {
        return out("failed", 0, Some("master-unreadable".to_owned()));
    };
    let password = match dpapi_master(&sealed, settings.entropy.as_bytes(), unprotect) {
        Ok(password) => password,
        Err(word) => return out("failed", 0, Some(word)),
    };
    drop(sealed);
    let mut read = match read_with(&kdbx, Box::new(PasswordProvider(password))) {
        Ok(read) => read,
        Err(e) => return out("failed", 0, Some(format!("kdbx-did-not-open: {}", describe(&e, &kdbx)))),
    };
    for entry in &mut read.entries {
        for field in &settings.drop_fields {
            entry.fields.remove(field);
        }
    }
    match vault.adopt(group, group, &read.entries, modified_of(&kdbx)) {
        Ok(_) => {
            let note = (read.attachments > 0).then(|| format!("attachments not copied on {} entries", read.attachments));
            out("imported", read.entries.len(), note)
        }
        Err(e) => out("failed", 0, Some(describe(&e, &kdbx))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::store::MemoryStore;
    use crate::vault::testdir::{tempdir, TempDir};
    use crate::vault::vault::State;
    use safe::storage::vault::{CipherChoice, Compression, CreateOptions, KdfChoice};
    use safe::storage::{FieldValue, Limits, NewSecret, SafeVault, SecretQuery, SecretString};
    use std::sync::Arc;

    const TEST_ENTROPY: &[u8] = b"test entropy";
    const DROPPED_FIELD: &str = "dropped-flag";

    fn settings() -> Settings {
        Settings { entropy: "test entropy".to_owned(), group: "kept".to_owned(), drop_fields: vec![DROPPED_FIELD.to_owned()] }
    }

    #[test]
    fn the_settings_are_optional_and_an_absent_file_is_the_defaults() {
        assert_eq!(Settings::load(Path::new("no-such-file.json")), Settings::default());
        assert_eq!(Settings::default().group(), DEFAULT_GROUP);
        let read: Settings = serde_json::from_str(r#"{"group":"g"}"#).expect("parse");
        assert_eq!((read.group(), read.entropy.as_str(), read.drop_fields.len()), ("g", "", 0));
    }

    /// A value built at run time: never a credential-shaped literal.
    fn made_up(tag: &str) -> String {
        ["probe", tag, &std::process::id().to_string(), "x7"].join("-")
    }

    /// This application's own vault, over an in-memory envelope, set up without a person.
    fn own(dir: &TempDir) -> Vault {
        let vault = Vault::with_kdf(
            Arc::new(MemoryStore::default()),
            &dir.path().join("own").join("casement.kdbx"),
            KdfChoice::AesKdf { rounds: 1 },
        );
        let setup = vault.begin_setup().expect("begin");
        vault.finish_setup_unattended(&setup).expect("finish");
        assert_eq!(vault.state(), Ok(State::Ready));
        vault
    }

    /// The fake unprotect: "sealed" is the plain text with a reversible marker the test controls; it also records the entropy it was given.
    fn fake(password: String) -> impl Fn(&[u8], &[u8]) -> Result<Vec<u8>, String> {
        move |sealed, entropy| {
            assert_eq!(entropy, TEST_ENTROPY, "the entropy is the settings' text");
            if sealed == b"sealed" {
                Ok(password.clone().into_bytes())
            } else {
                Err("refused".to_owned())
            }
        }
    }

    /// A store as a fixture: `folder/credentials.kdbx` keyed by `password`, entries in the ROOT group, and `folder/master.dpapi`
    /// holding the fake's `sealed` bytes. Written by `safe` itself, so it proves nothing about a file the store's own writer wrote.
    fn store(folder: &Path, password: &str) {
        std::fs::create_dir_all(folder).expect("folder");
        let (kdbx, master) = dpapi_files(folder);
        std::fs::write(master, b"sealed").expect("master");
        let options = CreateOptions {
            kdf: KdfChoice::AesKdf { rounds: 1 },
            cipher: CipherChoice::ChaCha20,
            compression: Compression::Gzip,
            initialize_vfs: false,
            limits: Limits::default(),
        };
        let mut raw = SafeVault::create(&kdbx, Box::new(PasswordProvider(Zeroizing::new(password.to_owned()))), options).expect("create");
        {
            let mut secrets = raw.secrets().expect("secrets");
            let first = NewSecret::new("first entry")
                .with_username("someone")
                .with_url("https://example.invalid/")
                .with_notes("a note")
                .with_password(SecretString::new(&made_up("pw")))
                .with_field("recovery", FieldValue::Protected(SecretString::new(&made_up("rc"))))
                .with_field("label", FieldValue::Plain(made_up("lb")))
                .with_field(DROPPED_FIELD, FieldValue::Plain("true".to_owned()));
            secrets.create(&[], first, true).expect("first");
            secrets.create(&[], NewSecret::new("plain entry").with_password(SecretString::new(&made_up("p2"))), true).expect("second");
        }
        Vault::commit(&mut raw).expect("commit");
    }

    #[test]
    fn the_two_files_are_the_ones_the_store_names() {
        let (kdbx, master) = dpapi_files(Path::new("folder"));
        assert_eq!((kdbx, master), (Path::new("folder").join("credentials.kdbx"), Path::new("folder").join("master.dpapi")));
    }

    #[test]
    fn the_master_is_the_unprotected_bytes_as_text_and_an_empty_or_refused_one_is_an_error_word() {
        let password = made_up("m");
        let ok = dpapi_master(b"sealed", TEST_ENTROPY, &fake(password.clone())).expect("master");
        assert_eq!(ok.as_str(), password);
        assert_eq!(dpapi_master(b"other", TEST_ENTROPY, &fake(password.clone())).err().as_deref(), Some("master-unreadable"));
        assert_eq!(dpapi_master(b"sealed", TEST_ENTROPY, &fake(String::new())).err().as_deref(), Some("master-unreadable"));
        assert_eq!(dpapi_master(b"", TEST_ENTROPY, &fake(password.clone())).err().as_deref(), Some("master-unreadable"));
        let not_text = |_: &[u8], _: &[u8]| Ok(vec![0xff, 0xfe, 0xfd]);
        assert_eq!(dpapi_master(b"sealed", TEST_ENTROPY, &not_text).err().as_deref(), Some("master-unreadable"));
        let words = dpapi_master(b"other", TEST_ENTROPY, &fake(password.clone())).err().unwrap_or_default();
        assert!(!words.contains(&password));
    }

    #[test]
    fn root_group_entries_land_in_the_settings_group_once_without_the_dropped_field_and_the_protection_stays() {
        let dir = tempdir().expect("temp dir");
        let password = made_up("kdbx");
        let folder = dir.path().join("store").join("credentials");
        store(&folder, &password);
        let vault = own(&dir);
        let unprotect = fake(password.clone());
        let first = import_dpapi(&vault, &folder, &settings(), &unprotect);
        assert_eq!((first.outcome, first.entries, first.detail.clone()), ("imported", 2, None));
        {
            let mut raw = vault.open_raw().expect("raw");
            let secrets = raw.secrets().expect("secrets");
            let id = secrets.find_by_path(&["kept"], "first entry").expect("the entry is in the settings group");
            let record = secrets.get(id).expect("get");
            assert_eq!((record.username.as_str(), record.notes.as_str()), ("someone", "a note"));
            assert!(matches!(record.fields.get("recovery"), Some(FieldValue::Protected(_))), "a protected field stays protected");
            assert!(matches!(record.fields.get("label"), Some(FieldValue::Plain(_))));
            assert!(!record.fields.contains_key(DROPPED_FIELD), "the dropped field is gone");
            assert!(secrets.find_by_path(&["kept"], "plain entry").is_ok());
            assert_eq!(secrets.search(&SecretQuery::new()).expect("search").len(), 3, "two entries and the marker");
        }
        let second = import_dpapi(&vault, &folder, &settings(), &unprotect);
        assert_eq!((second.outcome, second.entries), ("already", 2));
        // without the marker (a start that died before its commit left none) nothing is duplicated either
        let (kdbx, _) = dpapi_files(&folder);
        let read = read_with(&kdbx, Box::new(PasswordProvider(Zeroizing::new(password)))).expect("read");
        assert_eq!(vault.adopt("kept", "kept", &read.entries, 0).expect("adopt"), 0);
    }

    #[test]
    fn an_absent_store_a_wrong_password_and_an_unreadable_master_are_told_apart_and_say_no_value() {
        let dir = tempdir().expect("temp dir");
        let vault = own(&dir);
        let absent = import_dpapi(&vault, &dir.path().join("nowhere"), &settings(), &fake(made_up("x")));
        assert_eq!((absent.outcome, absent.entries, absent.detail.as_deref()), ("no-donor", 0, Some("store-not-found")));
        let folder = dir.path().join("store").join("credentials");
        let password = made_up("right");
        store(&folder, &password);
        let wrong = import_dpapi(&vault, &folder, &settings(), &fake(made_up("wrong")));
        assert_eq!(wrong.outcome, "failed");
        assert!(wrong.detail.as_deref().is_some_and(|d| d.starts_with("kdbx-did-not-open")), "{:?}", wrong.detail);
        let refused = import_dpapi(&vault, &folder, &settings(), &|_: &[u8], _: &[u8]| Err("no".to_owned()));
        assert_eq!((refused.outcome, refused.detail.as_deref()), ("failed", Some("master-unreadable")));
        std::fs::remove_file(dpapi_files(&folder).1).expect("remove master");
        let missing = import_dpapi(&vault, &folder, &settings(), &fake(password.clone()));
        assert_eq!((missing.outcome, missing.detail.as_deref()), ("failed", Some("master-unreadable")));
        let shown = serde_json::to_string(&[absent, wrong, refused, missing]).expect("json");
        assert!(!shown.contains("probe") && !shown.contains("first entry") && !shown.contains(&password));
        assert_eq!(vault.imports_state().expect("state").1, 0, "nothing was written");
    }
}
