//! The sources of the copy into this application's vault: KDBX vaults of saved sign-ins and keys that a person configured
//! (`transfers.json`, `transfer.rs`). A run COPIES every entry of a source vault into this application's own (`vault.rs`), so the sign-ins
//! are here too. A source's file, folder and Credential Manager entry are never changed.
//!
//! # How a source is read without touching it
//!
//! - The source's file is opened with `safe`'s READ-ONLY mode (`OpenMode::ReadOnly`): every mutating call of the session fails, and the
//!   open does not run the recovery that a writable open runs (which deletes a leftover temp file beside the vault; a read-only open only
//!   lists it). So no copy of the file is needed, and none is made.
//! - The source's master is read from its envelope (`CredReadW`) and opened as the source's own vault opens it, with the source's
//!   application name (the label is `inovacc.<app>.vault.v1`, so it differs per source): wrap 0 opens by itself.
//! - Which wrap an envelope is, is known WITHOUT a prompt: `envelope::parse` reads the header only. A wrap 1 (Windows Hello) envelope is
//!   not opened at start-up: the source is reported `needs-hello`, and the command `vault_import_with_hello` opens it later, when the
//!   person asks.
//!
//! # The entry model, and the one this application keeps
//!
//! Every entry of a source is one KDBX secret in the group `sites`, its title is the resource (`site:<domain>` for a form, `ref:<id>` for an
//! intercepted value), and everything it holds is in the secret's CUSTOM FIELDS, always stored protected. The native slots of a KDBX secret
//! (user name, URL, notes, password, tags, expiry) are not written by those vaults. A site-logins file goes through the same `Vault` type:
//! `site:<domain>` with the fields `username` and `password`, or an item waiting for its login with the field `site` only.
//!
//! This application's model is `safe`'s own secret, so the import copies the whole record, not only the custom fields: title, user name,
//! URL, notes, password, every custom field with its protection, tags and expiry, so that an entry a source writes with a native slot is
//! not silently thinned. It reads EVERY secret of the source (`SecretQuery::new()` matches all), not only the group `sites`, and keeps the
//! source's group path under the group named after the source: `<name>/sites/site:<domain>`. Where the source's file holds two entries of
//! one title (what an older build left, which the source's own `open` merges before it reads), they are merged the same way
//! (`Vault::merge_duplicates`): the fields are the union and the newest value of a field wins.
//!
//! What is NOT carried, because `safe`'s `NewSecret` cannot set it: the source entry's creation and modification times (the copy is dated
//! the day it is made), the history of old values, and attachments (a source entry that has any is counted and reported, never dropped
//! silently, see `Read::attachments`).
//!
//! # Idempotence
//!
//! Each source gets one marker entry in the group `imports` of this application's vault: `import:<source>` with plain fields `source`,
//! `modified` (the source file's last-modified time, Unix seconds) and `entries` (how many were copied): no secret. The entries and the
//! marker are committed in ONE commit, so a marker exists only when its entries do. With a marker the answer is `already`, the source is
//! not even opened (so a Hello source is not prompted again) and nothing is added. An entry whose path and title already exist in this
//! vault is never overwritten or duplicated.

use super::error::VaultError;
use super::hello;
use super::secret::Secret;
use super::store::{CredentialManager, EnvelopeStore};
use super::transfer::{KeySpec, Row, VaultTransfer};
use super::vault::{Sealing, SubkeyProvider, Vault};
use masterkey::chain;
use masterkey::envelope::{self, Envelope, Signer, Store};
use safe::storage::vault::KeyProvider;
use safe::storage::{FieldValue, NewSecret, OpenMode, OpenOptions, SafeError, SafeVault, SecretQuery, SecretString};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use zeroize::Zeroizing;

// A password-keyed store opened with DPAPI (`/vault import <path-to-folder>`), not one of the key-chain sources.
pub(crate) mod dpapi_vault;

/// The group of this application's vault that holds one marker per source.
const META: &str = "imports";
/// The prefix of a marker's title.
const MARKER: &str = "import:";

// The donors are no longer a list in this file: each one is a row of `transfer.rs` (`default_transfers`, `transfers.json`), with the facts and
// the file:line citations it held here (labels, Credential Manager targets, Hello keys). A transfer copies the source's entries into one
// group of the destination vault, `VaultTransfer::dest_group`.

/// What happened to one donor vault. Counts and words only: no title, no user name, no value (K-62).
#[derive(Clone, Debug, Serialize)]
pub(crate) struct VaultImport {
    /// The source's id.
    pub source: String,
    /// `imported`, `already`, `no-donor`, `needs-hello` or `failed`.
    pub outcome: &'static str,
    /// How many entries were copied (`imported`) or had been (`already`); 0 otherwise.
    pub entries: usize,
    /// For `failed` (and a note on `imported`): an error kind and the last two components of a path, never a value, a title or a user name.
    pub detail: Option<String>,
}

/// Whether an import may raise the Windows Hello prompt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    /// Start-up: a Hello donor is reported `needs-hello`, nothing is asked.
    Quiet,
    /// The person asked (`vault_import_with_hello`): the Hello signer of the donor is used and may prompt.
    WithHello,
}

/// How a wrap 1 envelope may be opened in one call.
enum Asking<'a> {
    /// Never: `can` is whether the donor has a signer at all (a later `WithHello` could open it).
    Never { can: bool },
    /// With this signer.
    Prompt(&'a dyn Signer),
}

// ---- reading a donor ------------------------------------------------------------------------------------------------------------------

/// One custom field of a donor entry.
enum Field {
    Plain(Secret),
    Protected(Secret),
}

/// One donor entry in memory: wipe-on-drop values, no `Debug` over them.
pub(crate) struct Imported {
    /// The donor's group path (for the donors, `["sites"]`).
    group: Vec<String>,
    title: String,
    username: Secret,
    url: Secret,
    notes: Secret,
    password: Secret,
    fields: BTreeMap<String, Field>,
    tags: Vec<String>,
    expires: Option<i64>,
    /// The donor's creation time: used to merge same-title entries, not carried over.
    created: i64,
}

impl fmt::Debug for Imported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Imported(<redacted>)")
    }
}

impl Imported {
    /// Folds a newer entry of the same group and title into this one: the union of the fields (the newer value wins), the newer native slot
    /// where it is not empty, the union of the tags. The oldest creation time stays.
    fn absorb(&mut self, newer: Imported) {
        let Imported { username, url, notes, password, fields, tags, expires, .. } = newer;
        for (slot, value) in
            [(&mut self.username, username), (&mut self.url, url), (&mut self.notes, notes), (&mut self.password, password)]
        {
            if !value.is_empty() {
                *slot = value;
            }
        }
        self.fields.extend(fields);
        for tag in tags {
            if !self.tags.contains(&tag) {
                self.tags.push(tag);
            }
        }
        self.expires = expires.or(self.expires);
    }
}

/// What reading a donor gave: its entries, merged, and how many carried an attachment that is not copied.
pub(crate) struct Read {
    pub entries: Vec<Imported>,
    pub attachments: usize,
}

fn field_of(value: &FieldValue) -> Option<Field> {
    match value {
        FieldValue::Plain(text) => Some(Field::Plain(Secret::new(text.clone()))),
        FieldValue::Protected(text) => Some(Field::Protected(Secret::new(text.expose().to_owned()))),
        // `FieldValue` is non-exhaustive: a kind `safe` adds later is not copied rather than guessed at.
        _ => None,
    }
}

/// Which wrap the donor's envelope is, without a prompt (see the module's note). `NotSetUp` when the donor has a file but no envelope.
pub(crate) fn wrap_of(store: &dyn EnvelopeStore) -> Result<Sealing, VaultError> {
    let bytes = store.read()?.ok_or(VaultError::NotSetUp)?;
    match envelope::parse(bytes, Store::CredentialManager)? {
        Envelope::None(_) => Ok(Sealing::CurrentUser),
        Envelope::Hello(_) => Ok(Sealing::Hello),
        _ => Err(VaultError::Corrupted),
    }
}

/// The donor's master, opened the way the donor's own `Vault::master_with` opens it (K-30, K-33), with `app` as the label's name.
fn open_master(store: &dyn EnvelopeStore, app: &str, signer: Option<&dyn Signer>) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let bytes = store.read()?.ok_or(VaultError::NotSetUp)?;
    match envelope::parse(bytes, Store::CredentialManager)? {
        Envelope::None(plain) => Ok(plain.open(app)?),
        Envelope::Hello(sealed) => {
            let signer = signer.ok_or(VaultError::WrongKey)?;
            Ok(sealed.open(app, store.target(), signer)?)
        }
        _ => Err(VaultError::Corrupted),
    }
}

/// Every secret of the donor's file, read-only, merged by title.
pub(crate) fn read_all(file: &Path, master: &[u8; 32], spec: &KeySpec) -> Result<Read, VaultError> {
    let key = chain::subkey(master, &spec.app, &spec.purpose, spec.version)?;
    read_with(file, Box::new(SubkeyProvider(key)))
}

/// Every secret of the donor's file, read-only, merged by title, opened with `provider` (the key of a key-chain source, or a password for
/// a DPAPI-sealed store, `donor/dpapi_vault.rs`).
fn read_with(file: &Path, provider: Box<dyn KeyProvider>) -> Result<Read, VaultError> {
    // A read-only session: it cannot mutate, and it does not run the recovery of a writable open (which may delete a leftover temp file
    // beside the donor's vault).
    let options = OpenOptions { mode: OpenMode::ReadOnly, ..OpenOptions::default() };
    let mut vault: SafeVault = SafeVault::open(file, provider, options)?.vault;
    let secrets = vault.secrets()?;
    let mut all = Vec::new();
    let mut attachments = 0usize;
    for id in secrets.search(&SecretQuery::new())? {
        let record = secrets.get(id)?;
        if !record.attachment_names.is_empty() {
            attachments += 1;
        }
        all.push(Imported {
            group: record.group_path.clone(),
            title: record.title.clone(),
            username: Secret::new(record.username.clone()),
            url: Secret::new(record.url.clone()),
            notes: Secret::new(record.notes.clone()),
            password: Secret::new(record.password.expose().to_owned()),
            fields: record.fields.iter().filter_map(|(k, v)| field_of(v).map(|f| (k.clone(), f))).collect(),
            tags: record.tags.clone(),
            expires: record.expires,
            created: record.created,
        });
    }
    Ok(Read { entries: merge(all), attachments })
}

/// Entries of one group and title become one (the donor's own `open` does the same before it reads).
fn merge(mut list: Vec<Imported>) -> Vec<Imported> {
    list.sort_by(|a, b| (&a.group, &a.title, a.created).cmp(&(&b.group, &b.title, b.created)));
    let mut merged: Vec<Imported> = Vec::with_capacity(list.len());
    for entry in list {
        match merged.last_mut() {
            Some(last) if last.group == entry.group && last.title == entry.title => last.absorb(entry),
            _ => merged.push(entry),
        }
    }
    merged
}

// ---- this application's vault: markers, counts and the one write ------------------------------------------------------------------------

/// What a marker says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Marker {
    /// How many entries the import copied.
    pub entries: usize,
    /// The donor file's last-modified time then, Unix seconds (0 when unknown).
    pub modified: i64,
}

impl Vault {
    /// The markers of the sources already imported, and how many entries the vault holds outside the marker group, in one open.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub(crate) fn imports_state(&self) -> Result<(BTreeMap<String, Marker>, usize), VaultError> {
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        let mut markers = BTreeMap::new();
        let mut total = 0usize;
        for id in secrets.search(&SecretQuery::new())? {
            let record = secrets.get(id)?;
            if record.group_path.first().map(String::as_str) != Some(META) {
                total += 1;
                continue;
            }
            let Some(source) = record.title.strip_prefix(MARKER) else { continue };
            let number = |field: &str| match record.fields.get(field) {
                Some(FieldValue::Plain(text)) => text.parse::<i64>().ok(),
                _ => None,
            };
            let entries = number("entries").and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
            markers.insert(source.to_owned(), Marker { entries, modified: number("modified").unwrap_or(0) });
        }
        Ok((markers, total))
    }

    /// Writes `entries` under the group `dest_group` (`/` nests) and the marker `import:<source>` for it, in ONE commit. An entry whose
    /// path and title already exist is left alone. Returns how many were added.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, `Invalid` for a title or value `safe` refuses, or a file failure; nothing is committed then.
    pub(crate) fn adopt(&self, dest_group: &str, source: &str, entries: &[Imported], modified: i64) -> Result<usize, VaultError> {
        let mut vault = self.open()?;
        let mut added = 0usize;
        {
            let mut secrets = vault.secrets()?;
            for entry in entries {
                let mut path: Vec<&str> = Vec::with_capacity(2 + entry.group.len());
                path.extend(dest_group.split('/'));
                path.extend(entry.group.iter().map(String::as_str));
                match secrets.find_by_path(&path, &entry.title) {
                    Ok(_) => continue,
                    Err(SafeError::NotFound(_)) => {}
                    Err(e) => return Err(e.into()),
                }
                let mut new = NewSecret::new(&entry.title);
                if !entry.username.is_empty() {
                    new = new.with_username(entry.username.expose());
                }
                if !entry.url.is_empty() {
                    new = new.with_url(entry.url.expose());
                }
                if !entry.notes.is_empty() {
                    new = new.with_notes(entry.notes.expose());
                }
                if !entry.password.is_empty() {
                    new = new.with_password(SecretString::new(entry.password.expose()));
                }
                for (name, field) in &entry.fields {
                    let value = match field {
                        Field::Plain(text) => FieldValue::Plain(text.expose().to_owned()),
                        Field::Protected(text) => FieldValue::Protected(SecretString::new(text.expose())),
                    };
                    new = new.with_field(name, value);
                }
                if !entry.tags.is_empty() {
                    let tags: Vec<&str> = entry.tags.iter().map(String::as_str).collect();
                    new = new.with_tags(&tags);
                }
                if let Some(expires) = entry.expires {
                    new = new.with_expires(expires);
                }
                secrets.create(&path, new, true)?;
                added += 1;
            }
            let title = format!("{MARKER}{source}");
            match secrets.find_by_path(&[META], &title) {
                Ok(_) => {}
                Err(SafeError::NotFound(_)) => {
                    let marker = NewSecret::new(&title)
                        .with_field("source", FieldValue::Plain(source.to_owned()))
                        .with_field("modified", FieldValue::Plain(modified.to_string()))
                        .with_field("entries", FieldValue::Plain(entries.len().to_string()));
                    secrets.create(&[META], marker, true)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Self::commit(&mut vault)?;
        Ok(added)
    }
}

// ---- the import -------------------------------------------------------------------------------------------------------------------------

/// The last two components of a path (`vault/gamma.kdbx`), so that a detail names the file and nothing of where the person's profile is.
fn tail(path: &Path) -> String {
    let mut parts: Vec<String> = path.components().rev().take(2).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    parts.reverse();
    parts.join("/")
}

/// An error as a kind word, never a value.
pub(crate) fn kind(e: &VaultError) -> String {
    match e {
        VaultError::NotSetUp => "no-envelope".to_owned(),
        VaultError::OrphanedVault => "orphaned-vault".to_owned(),
        VaultError::WrongKey => "wrong-key".to_owned(),
        VaultError::Corrupted => "damaged-envelope".to_owned(),
        VaultError::TooLarge => "too-large".to_owned(),
        VaultError::Invalid(what) => format!("invalid-{what}"),
        VaultError::Cancelled => "cancelled".to_owned(),
        VaultError::Unreadable => "unreadable".to_owned(),
        VaultError::Os(code) => format!("windows-error-{code}"),
        VaultError::Storage(k) => format!("vault-file-{k:?}"),
        VaultError::Check(_) => "vault-file-check".to_owned(),
        _ => "error".to_owned(),
    }
}

/// `kind` and the file it happened on, as a `failed` detail.
pub(crate) fn describe(e: &VaultError, file: &Path) -> String {
    format!("{} ({})", kind(e), tail(file))
}

/// The donor file's last-modified time, Unix seconds; 0 when the platform does not say.
fn modified_of(file: &Path) -> i64 {
    std::fs::metadata(file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// A `failed` outcome with no entries.
fn failed_row(name: &str, detail: String) -> VaultImport {
    VaultImport { source: name.to_owned(), outcome: "failed", entries: 0, detail: Some(detail) }
}

/// The outcome of a row that did not parse: its name and one word, nothing of what was in it.
pub(crate) fn unreadable(name: &str) -> VaultImport {
    failed_row(name, "transfer.unreadable".to_owned())
}

/// Runs every row at start-up, quietly: never a prompt. A row that did not parse is `failed` with `transfer.unreadable`; the others run.
pub(crate) fn import_all(vault: &Vault, rows: &[Row]) -> Vec<VaultImport> {
    let markers = match vault.imports_state() {
        Ok((markers, _)) => markers,
        Err(e) => return rows.iter().map(|r| failed_row(r.name(), format!("{} (own vault)", kind(&e)))).collect(),
    };
    rows.iter()
        .map(|row| match row {
            Row::Ready(t) => import_one(vault, t, Mode::Quiet, &markers),
            Row::Unreadable(name) => unreadable(name),
        })
        .collect()
}

/// Whether `a` and `b` name the same file: Windows paths compare without case and with either separator.
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// Whether the transfer's destination IS the vault in hand: this application's own key (label, envelope) and this vault's file.
///
/// Writing into another product's vault is out of this slice: `vault` is always this application's own, opened from its own key and path,
/// so a row whose destination is anything else is refused rather than silently redirected into the own vault.
fn destination_is_own(vault: &Vault, t: &VaultTransfer) -> bool {
    t.dest_key.same_vault_key(&super::transfer::own_key()) && same_path(&t.dest_path, &vault.file())
}

/// One transfer, against the real Credential Manager envelope of its source.
pub(crate) fn import_one(vault: &Vault, t: &VaultTransfer, mode: Mode, markers: &BTreeMap<String, Marker>) -> VaultImport {
    let store = CredentialManager::new(&t.source_key.envelope_target);
    // The signer exists only for the call that may prompt, and is a handle: no prompt is raised until the envelope is opened.
    let signer = match (mode, t.source_key.hello_key.as_deref()) {
        (Mode::WithHello, Some(key)) => Some(hello::windows_hello_named(key)),
        _ => None,
    };
    let asking = match &signer {
        Some(signer) => Asking::Prompt(signer.as_ref()),
        None => Asking::Never { can: t.source_key.hello_key.is_some() },
    };
    import_with(vault, t, &store, asking, markers)
}

/// The whole of one transfer over a given envelope store (a test gives an in-memory one).
fn import_with(
    vault: &Vault,
    t: &VaultTransfer,
    store: &dyn EnvelopeStore,
    asking: Asking<'_>,
    markers: &BTreeMap<String, Marker>,
) -> VaultImport {
    let id = t.name.as_str();
    let file = t.source_path.as_path();
    let out =
        |outcome: &'static str, entries: usize, detail: Option<String>| VaultImport { source: id.to_owned(), outcome, entries, detail };
    if !destination_is_own(vault, t) {
        return out("failed", 0, Some("transfer.foreign_destination".to_owned()));
    }
    if !valid_group(&t.dest_group) {
        return out("failed", 0, Some("transfer.invalid_group".to_owned()));
    }
    if !file.is_absolute() {
        // `%LOCALAPPDATA%` was not set, or the row holds a relative path: never resolved against the working directory.
        return out("no-donor", 0, Some("source path is not absolute".to_owned()));
    }
    if !file.is_file() {
        return out("no-donor", 0, None);
    }
    if let Some(marker) = markers.get(id) {
        return out("already", marker.entries, None);
    }
    let failed = |e: &VaultError| out("failed", 0, Some(describe(e, file)));
    // Which wrap, with no prompt.
    let wrap = match wrap_of(store) {
        Ok(wrap) => wrap,
        Err(e) => return failed(&e),
    };
    let signer: Option<&dyn Signer> = match (&wrap, &asking) {
        (Sealing::Hello, Asking::Never { can: true }) => return out("needs-hello", 0, None),
        (Sealing::Hello, Asking::Never { can: false }) => {
            return out("failed", 0, Some(format!("hello-wrap-without-signer ({})", tail(file))));
        }
        (Sealing::Hello, Asking::Prompt(signer)) => Some(*signer),
        _ => None,
    };
    let master = match open_master(store, &t.source_key.app, signer) {
        Ok(master) => master,
        Err(e) => return failed(&e),
    };
    let read = match read_all(file, &master, &t.source_key) {
        Ok(read) => read,
        Err(e) => return failed(&e),
    };
    drop(master);
    match vault.adopt(&t.dest_group, id, &read.entries, modified_of(file)) {
        Ok(_) => {
            let note = (read.attachments > 0).then(|| format!("attachments not copied on {} entries", read.attachments));
            out("imported", read.entries.len(), note)
        }
        Err(e) => failed(&e),
    }
}

/// A destination group is one or more non-empty names joined by `/`, and is never the marker group.
fn valid_group(group: &str) -> bool {
    let parts: Vec<&str> = group.split('/').collect();
    !parts.is_empty() && parts.iter().all(|p| !p.is_empty()) && parts[0] != META
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::store::MemoryStore;
    use crate::vault::testdir::{tempdir, TempDir};
    use crate::vault::transfer::own_key;
    use crate::vault::vault::{Hello, State};
    use masterkey::chain::Phrase;
    use safe::storage::vault::{CipherChoice, Compression, CreateOptions, KdfChoice};
    use safe::storage::Limits;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// The source's key as a donor of the application name `app` keeps it (label `inovacc.<app>.vault.v1`; the envelope is a memory store).
    fn spec(app: &str) -> KeySpec {
        KeySpec { app: app.to_owned(), purpose: "vault".to_owned(), version: 1, envelope_target: "test.target".to_owned(), hello_key: None }
    }

    /// A transfer named `name` from `file` (a donor of the application name `app`) into the group `name` of `vault`, this application's own.
    fn tr(vault: &Vault, name: &str, app: &str, file: &Path) -> VaultTransfer {
        VaultTransfer {
            name: name.to_owned(),
            display: name.to_owned(),
            source_key: spec(app),
            source_path: file.to_path_buf(),
            dest_key: own_key(),
            dest_path: vault.file(),
            dest_group: name.to_owned(),
        }
    }

    /// A value built at run time: never a credential-shaped literal.
    fn made_up(tag: &str) -> String {
        ["probe", tag, &std::process::id().to_string(), "x7"].join("-")
    }

    /// A stand-in for Windows Hello: a deterministic signature over the challenge.
    struct FakeHello;

    impl Signer for FakeHello {
        fn sign(&self, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, masterkey::Error> {
            Ok(Zeroizing::new((0..40).map(|i| challenge[i % challenge.len()] ^ (i as u8).wrapping_mul(7)).collect()))
        }
    }

    impl Hello for FakeHello {
        fn available(&self) -> bool {
            true
        }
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

    /// One entry a test puts in a donor's file.
    struct Seed {
        group: &'static [&'static str],
        title: &'static str,
        fields: Vec<(&'static str, String, bool)>,
        username: &'static str,
        notes: &'static str,
    }

    fn seed(title: &'static str, fields: Vec<(&'static str, String, bool)>) -> Seed {
        Seed { group: &["sites"], title, fields, username: "", notes: "" }
    }

    /// A donor of the application name `app`: its file in `dir`, its envelope in a memory store (wrap 1 when `hello`).
    fn donor(dir: &TempDir, app: &str, seeds: &[Seed], hello: bool) -> (PathBuf, Arc<MemoryStore>) {
        let phrase = Phrase::generate().expect("phrase");
        let master = phrase.master(app).expect("master");
        let store = Arc::new(MemoryStore::default());
        let sealed = if hello {
            envelope::seal_hello(&master, app, store.target(), &FakeHello).expect("seal hello").to_vec()
        } else {
            envelope::seal_none(&master, app).expect("seal none").to_vec()
        };
        store.write(&sealed).expect("write");
        let file = dir.path().join(format!("{app}.kdbx"));
        let key = chain::subkey(&master, app, "vault", 1).expect("key");
        let options = CreateOptions {
            kdf: KdfChoice::AesKdf { rounds: 1 },
            cipher: CipherChoice::ChaCha20,
            compression: Compression::Gzip,
            initialize_vfs: false,
            limits: Limits::default(),
        };
        let mut raw = SafeVault::create(&file, Box::new(SubkeyProvider(key)), options).expect("create");
        {
            let mut secrets = raw.secrets().expect("secrets");
            for s in seeds {
                let mut new = NewSecret::new(s.title);
                if !s.username.is_empty() {
                    new = new.with_username(s.username);
                }
                if !s.notes.is_empty() {
                    new = new.with_notes(s.notes);
                }
                for (name, value, protected) in &s.fields {
                    let v = if *protected { FieldValue::Protected(SecretString::new(value)) } else { FieldValue::Plain(value.clone()) };
                    new = new.with_field(name, v);
                }
                secrets.create(s.group, new, true).expect("create");
            }
        }
        Vault::commit(&mut raw).expect("commit");
        (file, store)
    }

    /// Whether a group path is exactly `want`.
    fn path_is(group: &[String], want: &[&str]) -> bool {
        group.len() == want.len() && group.iter().zip(want).all(|(a, b)| a == b)
    }

    fn quiet() -> Asking<'static> {
        Asking::Never { can: true }
    }

    /// Every secret of this application's vault: group path, title, and each field's value.
    fn dump(vault: &Vault) -> Vec<(Vec<String>, String, BTreeMap<String, String>)> {
        let mut raw = vault.open_raw().expect("raw open");
        let secrets = raw.secrets().expect("secrets");
        let mut out = Vec::new();
        for id in secrets.search(&SecretQuery::new()).expect("search") {
            let r = secrets.get(id).expect("get");
            let fields = r
                .fields
                .iter()
                .map(|(k, v)| {
                    let text = match v {
                        FieldValue::Protected(p) => p.expose().to_owned(),
                        FieldValue::Plain(p) => p.clone(),
                        _ => String::new(),
                    };
                    (k.clone(), text)
                })
                .collect();
            out.push((r.group_path.clone(), r.title.clone(), fields));
        }
        out
    }

    #[test]
    fn a_wrap_0_donor_is_read_in_full_and_its_file_is_left_byte_for_byte() {
        let dir = tempdir().expect("temp dir");
        let (email, password) = (made_up("e"), made_up("p"));
        let (file, store) = donor(
            &dir,
            "alpha",
            &[seed("site:linkedin", vec![("email", email.clone(), true), ("password", password.clone(), true)])],
            false,
        );
        let before = std::fs::read(&file).expect("read");
        let listing = || {
            let mut names: Vec<_> = std::fs::read_dir(dir.path()).expect("dir").map(|e| e.expect("entry").file_name()).collect();
            names.sort();
            names
        };
        let names_before = listing();
        assert_eq!(wrap_of(store.as_ref()), Ok(Sealing::CurrentUser));
        let master = open_master(store.as_ref(), "alpha", None).expect("master");
        let read = read_all(&file, &master, &spec("alpha")).expect("read all");
        assert_eq!(read.entries.len(), 1);
        let entry = &read.entries[0];
        assert_eq!((entry.group.as_slice(), entry.title.as_str()), (["sites".to_owned()].as_slice(), "site:linkedin"));
        assert!(matches!(entry.fields.get("password"), Some(Field::Protected(p)) if p.expose() == password));
        assert!(matches!(entry.fields.get("email"), Some(Field::Protected(p)) if p.expose() == email));
        assert_eq!(std::fs::read(&file).expect("read again"), before, "the donor's file changed");
        assert_eq!(listing(), names_before, "a file appeared beside the donor's");
        assert!(!format!("{entry:?}").contains(&password));
    }

    #[test]
    fn every_field_of_a_donor_entry_is_copied_under_a_group_named_after_the_source_and_a_second_start_adds_nothing() {
        let dir = tempdir().expect("temp dir");
        let (secret, plain) = (made_up("s"), made_up("v"));
        let mut rich = seed("ref:r0123abcd", vec![("value", secret.clone(), true), ("kind", plain.clone(), false)]);
        rich.username = "someone";
        rich.notes = "a note";
        let (file, store) = donor(&dir, "beta", &[rich, seed("site:instagram", vec![("password", made_up("q"), true)])], false);
        let vault = own(&dir);
        let first = import_with(&vault, &tr(&vault, "beta", "beta", &file), store.as_ref(), quiet(), &BTreeMap::new());
        assert_eq!((first.outcome, first.entries, first.detail.clone()), ("imported", 2, None));
        let held = dump(&vault);
        let copied = held.iter().find(|(g, t, _)| path_is(g, &["beta", "sites"]) && t == "ref:r0123abcd").expect("the entry is there");
        assert_eq!(copied.2.get("value"), Some(&secret));
        assert_eq!(copied.2.get("kind"), Some(&plain));
        // the native slots came along
        let mut raw = vault.open_raw().expect("raw");
        let secrets = raw.secrets().expect("secrets");
        let id = secrets.find_by_path(&["beta", "sites"], "ref:r0123abcd").expect("find");
        let record = secrets.get(id).expect("get");
        assert_eq!((record.username.as_str(), record.notes.as_str()), ("someone", "a note"));
        drop(raw);
        // the marker holds the source, the donor file's time and the count, and nothing secret
        let (markers, total) = vault.imports_state().expect("state");
        assert_eq!(markers.get("beta").map(|m| m.entries), Some(2));
        assert_eq!(total, 2, "the marker is not counted as an entry");
        let marker_fields = held.iter().find(|(g, t, _)| path_is(g, &[META]) && t == "import:beta").expect("marker").2.clone();
        assert_eq!(marker_fields.keys().map(String::as_str).collect::<Vec<_>>(), ["entries", "modified", "source"]);
        // a second start: `already`, nothing added, the same entries
        let second = import_with(&vault, &tr(&vault, "beta", "beta", &file), store.as_ref(), quiet(), &markers);
        assert_eq!((second.outcome, second.entries), ("already", 2));
        assert_eq!(dump(&vault).len(), held.len());
        // and an entry already there is never duplicated even without a marker (a start that died before its commit left none, but be sure)
        let again = vault
            .adopt(
                "beta",
                "beta",
                &read_all(&file, &open_master(store.as_ref(), "beta", None).expect("m"), &spec("beta")).expect("r").entries,
                0,
            )
            .expect("adopt");
        assert_eq!(again, 0);
        assert_eq!(dump(&vault).len(), held.len());
    }

    #[test]
    fn two_entries_of_one_title_that_an_older_build_left_apart_become_one_with_the_union_of_the_fields() {
        let dir = tempdir().expect("temp dir");
        let (email, password) = (made_up("e2"), made_up("p2"));
        let (file, store) = donor(
            &dir,
            "gamma",
            &[seed("site:example", vec![("email", email.clone(), true)]), seed("site:example", vec![("password", password.clone(), true)])],
            false,
        );
        let vault = own(&dir);
        let r = import_with(&vault, &tr(&vault, "gamma", "gamma", &file), store.as_ref(), quiet(), &BTreeMap::new());
        assert_eq!((r.outcome, r.entries), ("imported", 1));
        let held = dump(&vault);
        let one: Vec<_> = held.iter().filter(|(g, _, _)| g.first().map(String::as_str) == Some("gamma")).collect();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].2.get("email"), Some(&email));
        assert_eq!(one[0].2.get("password"), Some(&password));
    }

    #[test]
    fn a_hello_donor_is_not_opened_at_start_and_opens_when_the_person_asks_without_ever_being_written() {
        let dir = tempdir().expect("temp dir");
        let (file, store) = donor(&dir, "alpha", &[seed("site:linkedin", vec![("password", made_up("h"), true)])], true);
        let envelope_before = store.read().expect("read").expect("stored").to_vec();
        let file_before = std::fs::read(&file).expect("read");
        let vault = own(&dir);
        let quiet_answer = import_with(&vault, &tr(&vault, "alpha", "alpha", &file), store.as_ref(), quiet(), &BTreeMap::new());
        assert_eq!((quiet_answer.outcome, quiet_answer.entries), ("needs-hello", 0));
        assert_eq!(vault.imports_state().expect("state").1, 0, "nothing was written");
        let asked = import_with(&vault, &tr(&vault, "alpha", "alpha", &file), store.as_ref(), Asking::Prompt(&FakeHello), &BTreeMap::new());
        assert_eq!((asked.outcome, asked.entries), ("imported", 1));
        assert_eq!(store.read().expect("read").expect("stored").to_vec(), envelope_before, "the donor's envelope changed");
        assert_eq!(std::fs::read(&file).expect("read"), file_before, "the donor's file changed");
        // a Hello wrap on a donor that has no signer is a failure that says so, not a prompt
        let other_dir = tempdir().expect("t");
        let other = own(&other_dir);
        let none = import_with(&other, &tr(&other, "beta", "alpha", &file), store.as_ref(), Asking::Never { can: false }, &BTreeMap::new());
        assert_eq!(none.outcome, "failed");
        assert!(none.detail.as_deref().is_some_and(|d| d.starts_with("hello-wrap-without-signer")));
    }

    #[test]
    fn a_missing_file_a_missing_envelope_and_a_wrong_key_are_told_apart_and_say_no_value() {
        let dir = tempdir().expect("temp dir");
        let vault = own(&dir);
        let none = import_with(
            &vault,
            &tr(&vault, "alpha", "alpha", &dir.path().join("absent.kdbx")),
            &MemoryStore::default(),
            quiet(),
            &BTreeMap::new(),
        );
        assert_eq!((none.outcome, none.entries), ("no-donor", 0));
        let title = made_up("title");
        let (file, _store) = donor(&dir, "alpha", &[seed("site:linkedin", vec![("password", made_up("w"), true)])], false);
        let lost = import_with(&vault, &tr(&vault, "alpha", "alpha", &file), &MemoryStore::default(), quiet(), &BTreeMap::new());
        assert_eq!(lost.outcome, "failed");
        assert_eq!(
            lost.detail.as_deref(),
            Some(format!("no-envelope ({}/alpha.kdbx)", dir.path().file_name().expect("name").to_string_lossy()).as_str())
        );
        // another master: the file does not open
        let (_other, other_store) = donor(&dir, "beta", &[], false);
        let wrong = import_with(&vault, &tr(&vault, "alpha", "alpha", &file), other_store.as_ref(), quiet(), &BTreeMap::new());
        assert_eq!(wrong.outcome, "failed");
        assert!(
            wrong.detail.as_deref().is_some_and(|d| d.starts_with("wrong-key") || d.starts_with("damaged-envelope")),
            "{:?}",
            wrong.detail
        );
        let shown = serde_json::to_string(&[none, lost, wrong]).expect("json");
        assert!(!shown.contains(&title) && !shown.contains("site:linkedin") && !shown.contains("probe"));
    }

    #[test]
    fn a_detail_names_the_last_two_components_of_a_path_only() {
        assert_eq!(tail(Path::new(r"C:\Users\someone\AppData\Local\Gamma\vault\gamma.kdbx")), "vault/gamma.kdbx");
        assert_eq!(tail(Path::new("gamma.kdbx")), "gamma.kdbx");
    }

    #[test]
    fn a_destination_that_is_not_this_applications_own_vault_is_refused_and_nothing_is_read_or_written() {
        let dir = tempdir().expect("temp dir");
        let (file, store) = donor(&dir, "beta", &[seed("site:instagram", vec![("password", made_up("f"), true)])], false);
        let vault = own(&dir);
        let refused = |t: VaultTransfer| import_with(&vault, &t, store.as_ref(), quiet(), &BTreeMap::new());
        let base = tr(&vault, "beta", "beta", &file);
        // another product's key
        let mut foreign_key = base.clone();
        foreign_key.dest_key.app = "alpha".to_owned();
        let a = refused(foreign_key);
        assert_eq!((a.outcome, a.detail.as_deref()), ("failed", Some("transfer.foreign_destination")));
        // another product's file
        let mut foreign_path = base.clone();
        foreign_path.dest_path = dir.path().join("elsewhere").join("alpha.kdbx");
        let b = refused(foreign_path);
        assert_eq!((b.outcome, b.detail.as_deref()), ("failed", Some("transfer.foreign_destination")));
        assert_eq!(vault.imports_state().expect("state"), (BTreeMap::new(), 0));
        // the own destination goes through, whatever the case and separators of its path
        let mut shouting = base;
        shouting.dest_path = PathBuf::from(vault.file().to_string_lossy().to_uppercase().replace('\\', "/"));
        assert_eq!(refused(shouting).outcome, "imported");
        // the marker group and an empty group are not places to send entries
        let mut marker_group = tr(&vault, "beta2", "beta", &file);
        marker_group.dest_group = META.to_owned();
        assert_eq!(refused(marker_group).detail.as_deref(), Some("transfer.invalid_group"));
    }

    #[test]
    fn a_relative_source_path_is_never_resolved_against_the_working_directory() {
        let dir = tempdir().expect("temp dir");
        let vault = own(&dir);
        let mut t = tr(&vault, "beta", "beta", Path::new("beta.kdbx"));
        t.source_path = PathBuf::from(r"beta\vault\beta.kdbx");
        let out = import_with(&vault, &t, &MemoryStore::default(), quiet(), &BTreeMap::new());
        assert_eq!(out.outcome, "no-donor");
    }

    #[test]
    fn a_row_that_did_not_parse_is_failed_with_one_word() {
        assert_eq!((unreadable("broken").outcome, unreadable("broken").detail.as_deref()), ("failed", Some("transfer.unreadable")));
    }
}
