//! The vault: a KDBX4 file under the subkey of the master, the master in a Credential Manager envelope. Ported from the earlier application
//! `crates/vault/src/vault.rs` (the diverged siblings are the earlier application's, which has no Hello and no `retarget`/`state_quiet`, and the earlier browser's, which
//! adds the Hello-to-session conversion; the earlier application's is the superset that keeps the quiet reads and `retarget`, so it is the one ported).
//!
//! Deviations, all flagged where they sit: the recovery document and its date are not ported (see `impl Setup`); `finish_setup_unattended`
//! is new (no person at the first start); `open`, `open_raw` and `commit` are `pub(super)` so that `donor.rs` can write the imported
//! entries in one commit; the 2024-edition `let` chains do not occur in this file, so none had to be rewritten. This application's
//! own vault never has a Hello signer, so it is always sealed with wrap 0; the Hello code stays for opening a donor's wrap 1 envelope.
use super::error::VaultError;
use super::labels::{APP, PURPOSE_VAULT, VERSION_VAULT};
use super::secret::Secret;
use super::store::EnvelopeStore;
use masterkey::chain::{self, Phrase};
use masterkey::envelope::{self, Envelope, Signer, Store};
use safe::storage::vault::{
    CancellationToken, CipherChoice, CommitOptions, Compression, CreateOptions, KdfChoice, KeyMaterial, KeyProvider, KeyRequest,
};
use safe::storage::{
    EntryPageRequest, FieldValue, Limits, NewSecret, OpenOptions, PasswordOptions, SafeError, SafeVault, SecretPatch, SecretRemoval,
    SecretString,
};
use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::{Zeroize, Zeroizing};

/// The group of the vault file that holds one entry per site.
const GROUP: &str = "sites";
/// The field of an entry made by [`Vault::draft`] that names, between commas, the fields whose value was made up and that the person has
/// not written yet.
const TO_COMPLETE: &str = "to-complete";
/// Longest site or field id.
const MAX_ID: usize = 48;

/// The KDF of the vault file in production: Argon2id, 64 MiB. The key is already 256 bits, so this adds cost, not strength.
pub fn default_kdf() -> KdfChoice {
    KdfChoice::Argon2id { memory_kib: 65_536, iterations: 3, parallelism: 2 }
}

/// Where the vault stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No envelope and no vault file: setup comes first.
    NotSetUp,
    /// An envelope exists and does not open under this Windows user (K-33), or the vault's file exists and no envelope does (R-10 of
    /// `docs/designs/stored-identity.md`): restoring from the words is a later slice.
    Locked,
    /// The master opens.
    Ready,
}

/// Windows Hello, or a stand-in: the signer of wrap 1 (K-40) and whether this machine has it set up. The Windows implementation is
/// [`super::hello::windows_hello`] (`KeyCredentialManager`); a vault without a signer seals with wrap 0.
pub trait Hello: Signer + Send + Sync {
    /// Whether Hello can sign here now (a TPM-held key and a person who can answer the prompt). Shows nothing.
    fn available(&self) -> bool;

    /// Makes the signing key when there is none, at setup, while the person is present: `sign` never makes one. A stand-in has
    /// nothing to make.
    ///
    /// # Errors
    /// `Cancelled` when the person dismissed the prompt; `Unsupported` when the device cannot make the key.
    fn prepare(&self) -> Result<(), masterkey::Error> {
        Ok(())
    }
}

/// How the master rests, as the status output says it (K-45).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sealing {
    /// Wrap 1: opened only with a Windows Hello signature.
    Hello,
    /// Wrap 0: opened by any process of this Windows user.
    CurrentUser,
}

impl Sealing {
    /// The words K-45 fixes for the status output.
    pub fn status(self) -> &'static str {
        match self {
            Self::Hello => "sealed by Windows Hello",
            Self::CurrentUser => "readable by this Windows user",
        }
    }
}

/// One row of [`Vault::list`]: one entry, with the ids of its fields, never a value (spec/26 section 20 part 1: one resource is one
/// entry with all its fields).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    /// `site:<id>` for a form, `ref:<id>` for an intercepted value.
    pub resource: String,
    /// The ids of the entry's fields, ascending (for an intercepted value, `value`).
    pub fields: Vec<String>,
    /// The name the person gave (for a form's entry, the resource).
    pub name: String,
    /// What the detector called it, for an intercepted value.
    pub kind: Option<String>,
    /// Creation time, Unix seconds UTC.
    pub at: i64,
}

/// The fields of an entry whose value was made up ([`TO_COMPLETE`]).
fn made_up_in(fields: &BTreeMap<String, FieldValue>) -> Vec<String> {
    match fields.get(TO_COMPLETE) {
        Some(FieldValue::Plain(names)) => names.split(',').map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

/// One row of [`Vault::catalogue`]: where it is, what it is called, what it holds and when it changed. No value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The group path, `/` between names (`sites`, `extra-logins/sites`).
    pub group: String,
    /// The entry's title.
    pub name: String,
    /// `login` (has a password), `form` (fields of a site), `value` (an intercepted value), `fields` or `note`.
    pub kind: &'static str,
    /// Modification time, Unix seconds UTC.
    pub modified: i64,
    /// The fields the person has still to write: their value was made up ([`Vault::draft`]) and is never read.
    pub to_complete: Vec<String>,
}

impl Listed {
    /// Whether one of `fields` is still to be written by the person.
    pub fn waits_for(&self, fields: &[&str]) -> bool {
        self.to_complete.iter().any(|f| fields.contains(&f.as_str()))
    }
}

/// A setup begun: the 24 words and the three positions the person must type back (K-4). It holds the words in a wipe-on-drop
/// string until it is finished or dropped; its `Debug` prints `<redacted>`.
pub struct Setup {
    phrase: Phrase,
    positions: [usize; 3],
}

// Deviation from the earlier application: its `Setup::recovery_document` and `save_document` (K-7, the plain-text file of the 24 words that the person
// saves where they choose) and the `utc_date` that dates it are not ported here: this application has no setup screen and its vault is
// made without a person, so `vault/recovery.rs` writes the words itself to `<Documents>\Casement\casement-recovery-words.txt` (operator's
// decision of 2026-11-21, for as long as the application is in development) and verifies that file against the vault with
// `Vault::phrase_matches`. `Setup` still holds the words in memory for the one command `vault_recovery_words_once` (used when the
// document is missing).
impl Setup {
    /// The 24 words in order, for the one surface that shows them once.
    pub fn words(&self) -> Vec<&str> {
        self.phrase.as_str().split(' ').collect()
    }

    /// The three positions to type back, counted from 1, ascending.
    pub fn positions(&self) -> [usize; 3] {
        self.positions
    }
}

/// Whether two 32-byte keys are equal, in constant time: every byte is looked at whatever the first difference is. Hand-written because
/// `subtle` is in the lock file only as a dependency of other crates, not of this one.
fn same_key(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut difference = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        difference |= x ^ y;
    }
    std::hint::black_box(difference) == 0
}

impl fmt::Debug for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Setup(<redacted>)")
    }
}

/// The key of the vault file, offered to `safe` as the password: the subkey in lowercase hex.
pub(super) struct SubkeyProvider(pub(super) Zeroizing<[u8; 32]>);

impl KeyProvider for SubkeyProvider {
    fn provide(&mut self, _request: &KeyRequest<'_>) -> Result<KeyMaterial, Box<dyn std::error::Error + Send + Sync>> {
        let mut hex = Zeroizing::new(String::with_capacity(64));
        for byte in self.0.iter() {
            write!(hex, "{byte:02x}")?;
        }
        Ok(KeyMaterial { password: Some(hex), ..KeyMaterial::default() })
    }
}

fn check_id(id: &str, what: &'static str) -> Result<(), VaultError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_' || b == b':' || b == b'.');
    if ok {
        Ok(())
    } else {
        Err(VaultError::Invalid(what))
    }
}

/// The credentials of the sites. Each operation opens the vault file, acts, commits and drops the session, so no key and no
/// value stays in memory between calls.
pub struct Vault {
    place: std::sync::RwLock<Place>,
    kdf: KdfChoice,
    /// The master of a wrap 1 envelope once Hello has opened it, kept in a wipe-on-drop buffer until the process ends (K-44), so one
    /// prompt serves the session and no poll raises another. Never filled for wrap 0. Wiping it on lock or idle is K-47 (BACKLOG R8-1).
    unsealed: std::sync::Mutex<Option<Zeroizing<[u8; 32]>>>,
    /// How the vault file's presence is asked ([`Vault::present`]): the file system's own answer, which a test replaces to play a path
    /// whose metadata cannot be read (it cannot be made honestly on Windows from a test).
    probe: fn(&Path) -> std::io::Result<bool>,
    /// A test sets where the merge of duplicate entries fails (see [`Fault`]).
    #[cfg(test)]
    fault: std::sync::atomic::AtomicU8,
}

/// Where a vault rests: the store of the master's envelope, the vault file and the Hello signer. There is one per person who uses the
/// installation (`spec/26` section 24.4); [`Vault::retarget`] moves a running vault from one to another.
#[derive(Clone)]
struct Place {
    store: Arc<dyn EnvelopeStore>,
    kdbx: PathBuf,
    hello: Option<Arc<dyn Hello>>,
}

/// Where a test makes the merge fail.
#[cfg(test)]
#[derive(Clone, Copy)]
enum Fault {
    /// The write of the merged entry fails: nothing was changed.
    BeforeWrite = 1,
    /// The merged entry is written and read back, and the removal of the old ones fails.
    BeforeRemove = 2,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault").field("kdbx", &self.place().kdbx).finish_non_exhaustive()
    }
}

impl Vault {
    /// A vault whose master rests in `store` and whose file is `kdbx`, with the production KDF.
    pub fn new(store: Arc<dyn EnvelopeStore>, kdbx: &Path) -> Self {
        Self::with_kdf(store, kdbx, default_kdf())
    }

    /// The same with another KDF for a file created from now on (tests use a cheap one).
    pub fn with_kdf(store: Arc<dyn EnvelopeStore>, kdbx: &Path, kdf: KdfChoice) -> Self {
        Self {
            place: std::sync::RwLock::new(Place { store, kdbx: kdbx.to_path_buf(), hello: None }),
            kdf,
            unsealed: std::sync::Mutex::new(None),
            probe: |path| path.try_exists(),
            #[cfg(test)]
            fault: std::sync::atomic::AtomicU8::new(0),
        }
    }

    /// Gives the vault a Windows Hello signer: a setup then seals with wrap 1 when it reports itself available (K-40), and a
    /// wrap 1 envelope can be opened. Without one the vault seals with wrap 0 and cannot open a wrap 1 envelope.
    #[must_use]
    pub fn with_hello(self, hello: Arc<dyn Hello>) -> Self {
        self.place.write().unwrap_or_else(std::sync::PoisonError::into_inner).hello = Some(hello);
        self
    }

    /// Where the vault rests now (a copy; the stores and the signer are shared).
    fn place(&self) -> Place {
        self.place.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Moves the running vault to another person's: their master's store, their vault file and their Hello signer (`None`: wrap 0 only). The master
    /// of the vault it leaves, which Hello may have opened, is wiped from memory first, so nothing of the one is ever read through the other.
    /// Every holder of the vault (the store's keys, the gate, the watcher) follows, because it is the same vault.
    pub fn retarget(&self, store: Arc<dyn EnvelopeStore>, kdbx: &Path, hello: Option<Arc<dyn Hello>>) {
        let mut kept = self.unsealed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *kept = None;
        *self.place.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Place { store, kdbx: kdbx.to_path_buf(), hello };
    }

    /// The vault file the vault rests in now.
    #[must_use]
    pub fn file(&self) -> PathBuf {
        self.place().kdbx
    }

    /// Whether the vault file is there. A path that cannot be asked (its metadata is unreadable) is an error and never "absent": every
    /// caller that would set a vault up or create the file on "absent" stops instead (independent review of P3b-1).
    ///
    /// # Errors
    /// `Invalid("vault file")` when the file system could not answer.
    pub(super) fn present(&self) -> Result<bool, VaultError> {
        (self.probe)(&self.place().kdbx).map_err(|_| VaultError::Invalid("vault file"))
    }

    /// How the master rests (K-45); `None` before setup.
    ///
    /// # Errors
    /// The store could not be read, or the envelope is damaged.
    pub fn sealing(&self) -> Result<Option<Sealing>, VaultError> {
        let Some(bytes) = self.place().store.read()? else { return Ok(None) };
        match envelope::parse(bytes, Store::CredentialManager)? {
            Envelope::None(_) => Ok(Some(Sealing::CurrentUser)),
            Envelope::Hello(_) => Ok(Some(Sealing::Hello)),
            _ => Err(VaultError::Corrupted),
        }
    }

    /// The master, opened from its envelope (K-30, K-33). The Credential Manager holds wraps 0, 1 and 4 (K-34): wrap 0 opens by
    /// itself, wrap 1 needs the Hello signer, and wrap 4 is not used here.
    fn master(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let place = self.place();
        let bytes = place.store.read()?.ok_or(VaultError::NotSetUp)?;
        match envelope::parse(bytes, Store::CredentialManager)? {
            Envelope::None(plain) => Ok(plain.open(APP)?),
            Envelope::Hello(sealed) => {
                let mut kept = self.unsealed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(master) = kept.as_ref() {
                    return Ok(master.clone());
                }
                let signer = place.hello.as_ref().ok_or(VaultError::WrongKey)?;
                let master = sealed.open(APP, place.store.target(), signer.as_ref())?;
                *kept = Some(master.clone());
                Ok(master)
            }
            _ => Err(VaultError::Corrupted),
        }
    }

    fn provider(&self) -> Result<Box<SubkeyProvider>, VaultError> {
        let master = self.master()?;
        let key = chain::subkey(&master, APP, PURPOSE_VAULT, VERSION_VAULT)?;
        Ok(Box::new(SubkeyProvider(key)))
    }

    /// The key of one purpose, derived from the master (K-11): the vault's own is `PURPOSE_VAULT`. The job store seals its records
    /// under its own purposes this way, so there is one master and no second sealer.
    ///
    /// # Errors
    ///
    /// The vault is not set up, or its master does not open, or the purpose is refused by the key chain.
    pub fn subkey(&self, purpose: &str, version: u32) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        let master = self.master()?;
        Ok(chain::subkey(&master, APP, purpose, version)?)
    }

    /// Whether the vault is set up and its master opens.
    ///
    /// # Errors
    /// The envelope store could not be read.
    pub fn state(&self) -> Result<State, VaultError> {
        match self.master() {
            Ok(_) => Ok(State::Ready),
            // No envelope with the vault's file already here is not "set up comes first": setting up would write a new master over
            // the one this file was sealed under (`docs/designs/stored-identity.md`, R-10). It is locked, and nothing is written.
            Err(VaultError::NotSetUp) => Ok(if self.present()? { State::Locked } else { State::NotSetUp }),
            Err(VaultError::WrongKey | VaultError::Corrupted) => Ok(State::Locked),
            Err(e) => Err(e),
        }
    }

    /// [`Self::state`] for a task that nobody is watching: it never raises a Hello prompt (K-43). A wrap 1 envelope that Hello has not
    /// opened yet in this process reads as `Locked`; once an operation the person started has opened it, as `Ready`.
    ///
    /// # Errors
    /// The envelope store could not be read.
    pub fn state_quiet(&self) -> Result<State, VaultError> {
        if self.would_prompt() {
            return Ok(State::Locked);
        }
        self.state()
    }

    /// [`Self::subkey`] for a task that nobody is watching: it never raises a Hello prompt (K-43). A wrap 1 envelope that no operation of
    /// the person has opened in this process yet gives `WrongKey`, the answer a locked vault gives, so the work waits and says so.
    ///
    /// # Errors
    /// As [`Self::subkey`], and `WrongKey` when only a Hello prompt could open the master.
    pub fn subkey_quiet(&self, purpose: &str, version: u32) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        if self.would_prompt() {
            return Err(VaultError::WrongKey);
        }
        self.subkey(purpose, version)
    }

    /// Whether opening the master now would raise a Hello prompt: a wrap 1 envelope that Hello has not opened in this process.
    fn would_prompt(&self) -> bool {
        let held = self.unsealed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some();
        !held && matches!(self.sealing(), Ok(Some(Sealing::Hello)))
    }

    /// Begins a setup: generates the 24 words and picks the three positions to type back (K-1, K-4). Nothing is written.
    ///
    /// # Errors
    /// `AlreadySetUp` when an envelope exists; `OrphanedVault` when a vault file exists without one (its key is lost and the
    /// file is never overwritten).
    pub fn begin_setup(&self) -> Result<Setup, VaultError> {
        let place = self.place();
        if place.store.read()?.is_some() {
            return Err(VaultError::AlreadySetUp);
        }
        if self.present()? {
            return Err(VaultError::OrphanedVault);
        }
        Ok(Setup { phrase: Phrase::generate()?, positions: chain::verify_positions()? })
    }

    /// Finishes a setup once the three words are typed back (K-4): seals the master into the Credential Manager, reads it
    /// back, and creates the vault file. A wrong word writes nothing and leaves `setup` usable for another try.
    ///
    /// # Errors
    /// `WordsMismatch`, `AlreadySetUp`, or a store or file failure; after a failed read-back the envelope is removed.
    pub fn finish_setup(&self, setup: &Setup, typed: &[String; 3]) -> Result<(), VaultError> {
        for (position, word) in setup.positions.iter().zip(typed) {
            let mut given = Zeroizing::new(word.trim().to_lowercase());
            let right = setup.phrase.word(*position) == Some(given.as_str());
            given.zeroize();
            if !right {
                return Err(VaultError::WordsMismatch);
            }
        }
        self.seal_and_create(setup)
    }

    /// [`Self::finish_setup`] without the three words typed back. DEVIATION from the earlier application: the read-back of K-4 proves that a PERSON kept the
    /// words; this application's vault is made at the first start with nobody present and no screen, so there is nobody to prove it.
    /// Everything else of `finish_setup` is the same (seal, read back the envelope, create the file), and the words stay in `setup` for
    /// the one command that hands them out.
    ///
    /// # Errors
    /// `AlreadySetUp`, or a store or file failure; after a failed read-back the envelope is removed.
    pub fn finish_setup_unattended(&self, setup: &Setup) -> Result<(), VaultError> {
        self.seal_and_create(setup)
    }

    /// Whether `phrase` is this vault's own recovery phrase: the master it derives (`Phrase::master`, K-3, K-10) is compared IN CONSTANT TIME
    /// with the master opened from the envelope. `Ok(None)` when the envelope is a wrap 1 (Windows Hello): opening it would prompt, and this
    /// check never does (K-43); it never reads the Hello master kept in memory either, so its answer does not depend on who asked before.
    /// Both masters are wiped when they drop.
    ///
    /// # Errors
    /// `NotSetUp` (no envelope), a damaged envelope, or a store failure.
    pub(super) fn phrase_matches(&self, phrase: &Phrase) -> Result<Option<bool>, VaultError> {
        let bytes = self.place().store.read()?.ok_or(VaultError::NotSetUp)?;
        let sealed = match envelope::parse(bytes, Store::CredentialManager)? {
            Envelope::None(plain) => plain.open(APP)?,
            Envelope::Hello(_) => return Ok(None),
            _ => return Err(VaultError::Corrupted),
        };
        let derived = phrase.master(APP)?;
        Ok(Some(same_key(&sealed, &derived)))
    }

    /// The part of a setup after the words are accepted: seal the master, read it back (K-32), create the vault file.
    fn seal_and_create(&self, setup: &Setup) -> Result<(), VaultError> {
        let place = self.place();
        if place.store.read()?.is_some() {
            return Err(VaultError::AlreadySetUp);
        }
        // Asked again here, before the envelope is written: a set-up never proceeds over a file that is there or cannot be asked.
        if self.present()? {
            return Err(VaultError::OrphanedVault);
        }
        let master = setup.phrase.master(APP)?;
        // The strongest wrap this machine reports (K-34, K-40): Hello when it is available, else wrap 0. A dismissed prompt is an
        // error, never a silent downgrade; a signer that turns out unusable (K-41) falls back to wrap 0.
        let sealed: Zeroizing<Vec<u8>> = match place.hello.as_ref().filter(|h| h.available()) {
            Some(hello) => match hello.prepare().and_then(|()| envelope::seal_hello(&master, APP, place.store.target(), hello.as_ref())) {
                Ok(bytes) => Zeroizing::new(bytes.to_vec()),
                Err(masterkey::Error::Unsupported) => Zeroizing::new(envelope::seal_none(&master, APP)?.to_vec()),
                Err(e) => return Err(e.into()),
            },
            None => Zeroizing::new(envelope::seal_none(&master, APP)?.to_vec()),
        };
        place.store.write(&sealed[..])?;
        // K-32: read back and compare before anything depends on it.
        let back = self.master();
        if !matches!(&back, Ok(m) if m[..] == master[..]) {
            *self.unsealed.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            place.store.delete()?;
            return Err(VaultError::Corrupted);
        }
        // The envelope above is this call's own (none existed when it began). A vault file that cannot be created or opened under it
        // must not leave it behind: the next start would read "set up" under a master that opens nothing (independent review of P3b-1).
        match self.open() {
            Ok(vault) => {
                drop(vault);
                Ok(())
            }
            Err(e) => {
                *self.unsealed.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                place.store.delete()?;
                Err(e)
            }
        }
    }

    /// Opens the vault file, creating it under the master when it does not exist. Entries of one resource that an older build left
    /// apart are merged into one entry first; a merge that cannot finish changes nothing that was stored and the vault opens as it is.
    pub(super) fn open(&self) -> Result<SafeVault, VaultError> {
        let existed = self.present()?;
        let vault = self.open_raw()?;
        if !existed {
            return Ok(vault);
        }
        match self.merge_duplicates(vault) {
            Ok(vault) => Ok(vault),
            Err(e) => {
                eprintln!("casement: the vault's entries of one resource were not merged: {e}");
                self.open_raw()
            }
        }
    }

    /// Merges the entries that carry one resource's title into the oldest of them: its fields become the union (a field present in
    /// several keeps the newest value), it is written and read back, and only then are the others removed. Returns the vault, merged
    /// or untouched.
    fn merge_duplicates(&self, mut vault: SafeVault) -> Result<SafeVault, VaultError> {
        type Found = (safe::storage::SecretId, i64, BTreeMap<String, FieldValue>);
        let mut by_title: BTreeMap<String, Vec<Found>> = BTreeMap::new();
        {
            let secrets = vault.secrets()?;
            let mut request = EntryPageRequest::first(100);
            loop {
                let page = match secrets.list(&[GROUP], request) {
                    Ok(page) => page,
                    Err(SafeError::NotFound(_)) => return Ok(vault),
                    Err(e) => return Err(e.into()),
                };
                for id in page.items {
                    let record = secrets.get(id)?;
                    by_title.entry(record.title.clone()).or_default().push((id, record.created, record.fields.clone()));
                }
                match page.next {
                    Some(token) => request = EntryPageRequest::after(100, token),
                    None => break,
                }
            }
        }
        by_title.retain(|_, found| found.len() > 1);
        if by_title.is_empty() {
            return Ok(vault);
        }
        for found in by_title.values_mut() {
            found.sort_by_key(|(id, created, _)| (*created, *id));
        }
        #[cfg(test)]
        let fault = self.fault.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(test)]
        if fault == Fault::BeforeWrite as u8 {
            return Err(VaultError::Invalid("file"));
        }
        // write: every group's oldest entry takes the union of the fields
        let mut merged: Vec<(safe::storage::SecretId, BTreeMap<String, FieldValue>, Vec<safe::storage::SecretId>)> = Vec::new();
        for found in by_title.values() {
            let mut union: BTreeMap<String, FieldValue> = BTreeMap::new();
            for (_, _, fields) in found {
                union.extend(fields.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            merged.push((found[0].0, union, found[1..].iter().map(|(id, _, _)| *id).collect()));
        }
        {
            let mut secrets = vault.secrets()?;
            for (keep, union, _) in &merged {
                let mut patch = SecretPatch::new();
                for (field, value) in union {
                    patch = patch.set_field(field, value.clone());
                }
                secrets.update(*keep, patch)?;
            }
        }
        Self::commit(&mut vault)?;
        drop(vault);
        // read back from the file before anything is removed
        let mut vault = self.open_raw()?;
        {
            let secrets = vault.secrets()?;
            for (keep, union, _) in &merged {
                let held = secrets.get(*keep).map_err(|_| VaultError::Corrupted)?;
                for (field, value) in union {
                    let same = match (held.fields.get(field), value) {
                        (Some(FieldValue::Protected(a)), FieldValue::Protected(b)) => a.expose() == b.expose(),
                        (Some(FieldValue::Plain(a)), FieldValue::Plain(b)) => a == b,
                        _ => false,
                    };
                    if !same {
                        return Err(VaultError::Corrupted);
                    }
                }
            }
        }
        #[cfg(test)]
        if fault == Fault::BeforeRemove as u8 {
            return Err(VaultError::Invalid("file"));
        }
        {
            let mut secrets = vault.secrets()?;
            for (_, _, old) in &merged {
                for id in old {
                    secrets.remove(*id, SecretRemoval::Permanent)?;
                }
            }
        }
        Self::commit(&mut vault)?;
        Ok(vault)
    }

    pub(super) fn open_raw(&self) -> Result<SafeVault, VaultError> {
        let provider = self.provider()?;
        let kdbx = self.place().kdbx;
        // Never created on a path that could not be asked: "cannot tell" is not "absent".
        if self.present()? {
            return Ok(SafeVault::open(&kdbx, provider, OpenOptions::default())?.vault);
        }
        if let Some(dir) = kdbx.parent() {
            std::fs::create_dir_all(dir).map_err(|_| VaultError::Invalid("vault folder"))?;
        }
        let options = CreateOptions {
            kdf: self.kdf,
            cipher: CipherChoice::ChaCha20,
            compression: Compression::Gzip,
            initialize_vfs: false,
            limits: Limits::default(),
        };
        Ok(SafeVault::create(&kdbx, provider, options)?)
    }

    pub(super) fn commit(vault: &mut SafeVault) -> Result<(), VaultError> {
        vault.commit(CommitOptions::default(), &CancellationToken::new())?;
        Ok(())
    }

    /// Stores one field of one site (a second call for the same field replaces it).
    ///
    /// # Errors
    /// `Invalid` for an id outside `[a-z0-9_:.-]{1,48}` or an empty value; `NotSetUp`, `WrongKey`, or a file failure.
    pub fn put(&self, site: &str, field: &str, value: &Secret) -> Result<(), VaultError> {
        self.put_entry(site, &[(field, value)])
    }

    /// Stores one resource's fields as one entry, in one write: the entry is created with all of them or, when it exists, each field
    /// is set (a field already there is replaced, the others stay). Either every field is stored or none is.
    ///
    /// # Errors
    /// `Invalid` for an id outside `[a-z0-9_:.-]{1,48}`, an empty or repeated field list, or an empty value; `NotSetUp`, `WrongKey`,
    /// or a file failure.
    pub fn put_entry(&self, resource: &str, fields: &[(&str, &Secret)]) -> Result<(), VaultError> {
        check_id(resource, "site")?;
        if fields.is_empty() {
            return Err(VaultError::Invalid("field"));
        }
        for (i, (field, value)) in fields.iter().enumerate() {
            check_id(field, "field")?;
            if value.is_empty() {
                return Err(VaultError::Invalid("value"));
            }
            if fields[..i].iter().any(|(f, _)| f == field) {
                return Err(VaultError::Invalid("field"));
            }
        }
        let stored = |v: &Secret| FieldValue::Protected(SecretString::new(v.expose()));
        let mut vault = self.open()?;
        {
            let mut secrets = vault.secrets()?;
            match secrets.find_by_path(&[GROUP], resource) {
                Ok(id) => {
                    let made_up = made_up_in(&secrets.get(id)?.fields);
                    let left: Vec<&str> = made_up.iter().map(String::as_str).filter(|m| !fields.iter().any(|(f, _)| f == m)).collect();
                    let mut patch = SecretPatch::new();
                    if left.is_empty() && !made_up.is_empty() {
                        patch = patch.remove_field(TO_COMPLETE);
                    } else if !left.is_empty() {
                        patch = patch.set_field(TO_COMPLETE, FieldValue::Plain(left.join(",")));
                    }
                    for (field, value) in fields {
                        patch = patch.set_field(field, stored(value));
                    }
                    secrets.update(id, patch)
                }
                Err(SafeError::NotFound(_)) => {
                    let mut entry = NewSecret::new(resource);
                    for (field, value) in fields {
                        entry = entry.with_field(field, stored(value));
                    }
                    secrets.create(&[GROUP], entry, true).map(|_| ())
                }
                Err(e) => Err(e),
            }?;
        }
        Self::commit(&mut vault)
    }

    /// Makes the entry `resource` for the person to complete: each of `fields` gets a made-up value, and the entry says which they are. No
    /// made-up value is ever read back ([`Self::get`], [`Self::login_of`]); one leaves the list when its field is written
    /// ([`Self::put_entry`]).
    ///
    /// # Errors
    /// `Invalid` for an id outside the rules, an empty or repeated field list, or an entry that exists; `NotSetUp`, `WrongKey`, or a file
    /// failure.
    pub fn draft(&self, resource: &str, fields: &[&str]) -> Result<(), VaultError> {
        check_id(resource, "site")?;
        for (i, field) in fields.iter().enumerate() {
            check_id(field, "field")?;
            if *field == TO_COMPLETE || fields[..i].contains(field) {
                return Err(VaultError::Invalid("field"));
            }
        }
        if fields.is_empty() {
            return Err(VaultError::Invalid("field"));
        }
        let mut vault = self.open()?;
        {
            let mut secrets = vault.secrets()?;
            match secrets.find_by_path(&[GROUP], resource) {
                Ok(_) => return Err(VaultError::Invalid("site")),
                Err(SafeError::NotFound(_)) => {}
                Err(e) => return Err(e.into()),
            }
            let mut entry = NewSecret::new(resource).with_field(TO_COMPLETE, FieldValue::Plain(fields.join(",")));
            for field in fields {
                entry = entry.with_field(field, FieldValue::Protected(secrets.generate_password(&PasswordOptions::default())?));
            }
            secrets.create(&[GROUP], entry, true)?;
        }
        Self::commit(&mut vault)
    }

    /// The names of the fields stored for `site`, never their values; empty when there are none.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub fn has(&self, site: &str) -> Result<Vec<String>, VaultError> {
        check_id(site, "site")?;
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        match secrets.find_by_path(&[GROUP], site) {
            Ok(id) => Ok(secrets.get(id)?.fields.keys().cloned().collect()),
            Err(SafeError::NotFound(_)) => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    /// Every site with the names of its fields, never their values.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub fn sites(&self) -> Result<BTreeMap<String, Vec<String>>, VaultError> {
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        let mut found = BTreeMap::new();
        let mut request = EntryPageRequest::first(100);
        loop {
            let page = match secrets.list(&[GROUP], request) {
                Ok(page) => page,
                Err(SafeError::NotFound(_)) => return Ok(found),
                Err(e) => return Err(e.into()),
            };
            for id in page.items {
                let record = secrets.get(id)?;
                found.insert(record.title.clone(), record.fields.keys().cloned().collect());
            }
            match page.next {
                Some(token) => request = EntryPageRequest::after(100, token),
                None => return Ok(found),
            }
        }
    }

    /// What the vault holds, one row per stored value: the resource, the field, the name the person gave, the kind and the time
    /// (Unix seconds, UTC) it was created. Never a value (spec/26 section 20 part 1). An intercepted value (`ref:<id>`) is one
    /// row with its name and kind; a form field (`site:<id>`) is a row with the field id as its name and no kind.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub fn list(&self) -> Result<Vec<Entry>, VaultError> {
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        let mut rows = Vec::new();
        let mut request = EntryPageRequest::first(100);
        loop {
            let page = match secrets.list(&[GROUP], request) {
                Ok(page) => page,
                Err(SafeError::NotFound(_)) => return Ok(rows),
                Err(e) => return Err(e.into()),
            };
            for id in page.items {
                let record = secrets.get(id)?;
                let plain = |field: &str| match record.fields.get(field) {
                    Some(FieldValue::Protected(v)) => Some(v.expose().to_owned()),
                    Some(FieldValue::Plain(v)) => Some(v.clone()),
                    _ => None,
                };
                if record.title.starts_with("ref:") {
                    rows.push(Entry {
                        resource: record.title.clone(),
                        fields: vec!["value".to_owned()],
                        name: plain("name").unwrap_or_default(),
                        kind: plain("kind"),
                        at: record.created,
                    });
                } else {
                    rows.push(Entry {
                        resource: record.title.clone(),
                        fields: record.fields.keys().cloned().collect(),
                        name: record.title.clone(),
                        kind: None,
                        at: record.created,
                    });
                }
            }
            match page.next {
                Some(token) => request = EntryPageRequest::after(100, token),
                None => {
                    rows.sort_by(|a, b| a.resource.cmp(&b.resource));
                    return Ok(rows);
                }
            }
        }
    }

    /// Every entry of the vault, in every group (the sites, `ref:` values, and what the transfers brought under `alpha`, `beta`,
    /// `gamma`, `gamma-extra`), for the person's `/vault` (spec/26 R-13.38): group, name, type and modification time. Never a
    /// value, a user name, a URL or a note. The transfers' markers (`imports`) are left out. Ordered by group, then name.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub fn catalogue(&self) -> Result<Vec<Listed>, VaultError> {
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        let mut rows = Vec::new();
        for id in secrets.search(&safe::storage::SecretQuery::new())? {
            let r = secrets.get(id)?;
            if r.group_path.first().is_some_and(|g| g == "imports") {
                continue;
            }
            let kind = if r.title.starts_with("ref:") {
                "value"
            } else if !r.password.expose().is_empty() {
                "login"
            } else if r.group_path.len() == 1 && r.group_path[0] == GROUP {
                "form"
            } else if !r.fields.is_empty() {
                "fields"
            } else {
                "note"
            };
            let to_complete = made_up_in(&r.fields);
            rows.push(Listed { group: r.group_path.join("/"), name: r.title, kind, modified: r.modified, to_complete });
        }
        rows.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
        Ok(rows)
    }

    /// The user name and the password of the one entry `listed` names, for the host's fill of a page (H-197): the `username` and
    /// `password` fields (how the earlier browser's site logins and `put_entry` keep them), else the entry's own user name and password. Each
    /// value is wiped on drop; neither leaves the host.
    ///
    /// # Errors
    /// `NotFound` when the entry is gone or holds no password, or only a made-up one; `NotSetUp`, `WrongKey`, or a file failure.
    pub fn login_of(&self, listed: &Listed) -> Result<(Option<Secret>, Secret), VaultError> {
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        let path: Vec<&str> = if listed.group.is_empty() { Vec::new() } else { listed.group.split('/').collect() };
        let id = match secrets.find_by_path(&path, &listed.name) {
            Ok(id) => id,
            Err(SafeError::NotFound(_)) => return Err(VaultError::NotFound),
            Err(e) => return Err(e.into()),
        };
        let r = secrets.get(id)?;
        let made_up = made_up_in(&r.fields);
        let field = |name: &str| match r.fields.get(name) {
            _ if made_up.iter().any(|m| m == name) => None,
            Some(FieldValue::Protected(v)) => Some(Secret::new(v.expose().to_owned())),
            Some(FieldValue::Plain(v)) => Some(Secret::new(v.clone())),
            _ => None,
        };
        let password = field("password")
            .or_else(|| (!r.password.expose().is_empty()).then(|| Secret::new(r.password.expose().to_owned())))
            .ok_or(VaultError::NotFound)?;
        let username = field("username").or_else(|| (!r.username.is_empty()).then(|| Secret::new(r.username.clone())));
        Ok((username, password))
    }
    /// Deletes the one entry `listed` names (group and name, as [`Vault::catalogue`] gave it); one that is gone is not an error.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub fn remove_listed(&self, listed: &Listed) -> Result<(), VaultError> {
        let mut vault = self.open()?;
        {
            let mut secrets = vault.secrets()?;
            let path: Vec<&str> = if listed.group.is_empty() { Vec::new() } else { listed.group.split('/').collect() };
            match secrets.find_by_path(&path, &listed.name) {
                Ok(id) => secrets.remove(id, SecretRemoval::Permanent)?,
                Err(SafeError::NotFound(_)) => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
        Self::commit(&mut vault)
    }
    /// The reference that names one field of one entry: `[secret:<resource>#<field>]` (spec/26 section 20 part 1).
    #[must_use]
    pub fn reference(resource: &str, field: &str) -> String {
        format!("[secret:{resource}#{field}]")
    }

    /// The value behind a secret reference (`[secret:<id>]` or the bare id for an intercepted value, `[secret:<resource>#<field>]` for one field of a form's entry), for a host operation that runs under its own card.
    /// No command of the panel reaches it.
    ///
    /// # Errors
    /// `ReferenceGone` when the entry was removed or never existed; `Invalid` for text that is not a reference.
    pub fn resolve(&self, reference: &str) -> Result<Secret, VaultError> {
        let id = reference.strip_prefix("[secret:").and_then(|r| r.strip_suffix(']')).unwrap_or(reference);
        if let Some((resource, field)) = id.split_once('#') {
            return self.get(resource, field).map_err(|e| if e == VaultError::NotFound { VaultError::ReferenceGone } else { e });
        }
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
            return Err(VaultError::Invalid("reference"));
        }
        self.get(&format!("ref:{id}"), "value").map_err(|e| if e == VaultError::NotFound { VaultError::ReferenceGone } else { e })
    }

    /// One stored value, wiped on drop.
    ///
    /// # Errors
    /// `NotFound` when the site or the field is not stored, or only with a made-up value; `NotSetUp`, `WrongKey`, or a file failure.
    pub fn get(&self, site: &str, field: &str) -> Result<Secret, VaultError> {
        check_id(site, "site")?;
        check_id(field, "field")?;
        let mut vault = self.open()?;
        let secrets = vault.secrets()?;
        let id = match secrets.find_by_path(&[GROUP], site) {
            Ok(id) => id,
            Err(SafeError::NotFound(_)) => return Err(VaultError::NotFound),
            Err(e) => return Err(e.into()),
        };
        let r = secrets.get(id)?;
        if made_up_in(&r.fields).iter().any(|m| m == field) {
            return Err(VaultError::NotFound);
        }
        match r.fields.get(field) {
            Some(FieldValue::Protected(value)) => Ok(Secret::new(value.expose().to_owned())),
            Some(FieldValue::Plain(value)) => Ok(Secret::new(value.clone())),
            _ => Err(VaultError::NotFound),
        }
    }

    /// Deletes everything stored for `site`; a site that is not there is not an error. The vault file keeps no copy of it
    /// (`Permanent`), though the operating system may keep earlier bytes of the file itself.
    ///
    /// # Errors
    /// `NotSetUp`, `WrongKey`, or a file failure.
    pub fn remove(&self, site: &str) -> Result<(), VaultError> {
        check_id(site, "site")?;
        let mut vault = self.open()?;
        {
            let mut secrets = vault.secrets()?;
            match secrets.find_by_path(&[GROUP], site) {
                Ok(id) => secrets.remove(id, SecretRemoval::Permanent)?,
                Err(SafeError::NotFound(_)) => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
        Self::commit(&mut vault)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::store::{check_size, MemoryStore, MAX_BLOB};

    /// A value built at run time: never a credential-shaped literal.
    fn made_up(tag: &str) -> Secret {
        Secret::new(["probe", tag, &std::process::id().to_string(), "x7"].join("-"))
    }

    fn fixture() -> (crate::vault::testdir::TempDir, Arc<MemoryStore>, Vault) {
        let dir = crate::vault::testdir::tempdir().expect("temp dir");
        let store = Arc::new(MemoryStore::default());
        let vault = Vault::with_kdf(store.clone(), &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 });
        (dir, store, vault)
    }

    fn typed(vault_setup: &Setup) -> [String; 3] {
        let words = vault_setup.words();
        vault_setup.positions().map(|p| words[p - 1].to_owned())
    }

    fn set_up(vault: &Vault) {
        let setup = vault.begin_setup().expect("begin");
        vault.finish_setup(&setup, &typed(&setup)).expect("finish");
    }

    #[test]
    fn the_catalogue_names_every_entry_and_no_value_reaches_the_vault_answer() {
        let (_dir, _store, vault) = fixture();
        set_up(&vault);
        let (user, pass) = (made_up("u"), made_up("p"));
        vault.put_entry("agilize", &[("cnpj", &user), ("password", &pass)]).expect("put");
        let rows = vault.catalogue().expect("catalogue");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!((rows[0].group.as_str(), rows[0].name.as_str(), rows[0].kind), ("sites", "agilize", "form"));
        for args in ["", "find agil", "remove 1"] {
            let text =
                crate::vault::answer(&rows, args, |_| panic!("remove without confirm"), |_, _, _| panic!("no form"), |_| panic!("no use"));
            assert!(text.contains("agilize"), "{args}: {text}");
            assert!(!text.contains(user.expose()) && !text.contains(pass.expose()), "a value left in `/vault {args}`");
        }
        let text = crate::vault::answer(
            &rows,
            "remove 1 confirm",
            |row| vault.remove_listed(row).map_err(|e| e.to_string()),
            |_, _, _| panic!("no form"),
            |_| panic!("no use"),
        );
        assert!(text.starts_with("Deleted: agilize"), "{text}");
        assert!(vault.catalogue().expect("catalogue").is_empty());
        assert_eq!(crate::vault::answer(&[], "", |_| Ok(()), |_, _, _| Ok(()), |_| panic!("no use")), "No entry in the vault. To add one: /vault add <site> (a form opens in the panel; the values are typed there, never in the chat).");
    }
    #[test]
    fn setup_then_put_has_get_remove_round_trips_across_a_reopen() {
        let (dir, store, vault) = fixture();
        assert_eq!(vault.state(), Ok(State::NotSetUp));
        set_up(&vault);
        assert_eq!(vault.state(), Ok(State::Ready));
        let (email, password) = (made_up("e"), made_up("p"));
        vault.put("linkedin", "email", &email).expect("put email");
        vault.put("linkedin", "password", &password).expect("put password");
        assert_eq!(vault.has("linkedin"), Ok(vec!["email".to_owned(), "password".to_owned()]));
        assert_eq!(vault.has("other"), Ok(vec![]));

        // a new Vault over the same envelope and file: nothing is held in memory between operations
        let again = Vault::with_kdf(store, &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 });
        assert_eq!(again.get("linkedin", "email").expect("get").expose(), email.expose());
        assert_eq!(again.get("linkedin", "password").expect("get").expose(), password.expose());
        assert_eq!(again.sites().expect("sites").get("linkedin").map(Vec::len), Some(2));

        let replaced = made_up("r");
        again.put("linkedin", "password", &replaced).expect("replace");
        assert_eq!(again.get("linkedin", "password").expect("get").expose(), replaced.expose());

        again.remove("linkedin").expect("remove");
        assert_eq!(again.has("linkedin"), Ok(vec![]));
        assert_eq!(again.get("linkedin", "email").unwrap_err(), VaultError::NotFound);
        assert_eq!(again.remove("linkedin"), Ok(()), "removing what is not there is not an error");
    }

    #[test]
    fn a_retargeted_vault_reads_and_writes_only_the_other_persons_envelope_and_file_and_the_first_is_untouched() {
        let (dir, store, vault) = fixture();
        set_up(&vault);
        let mine = made_up("a");
        vault.put("linkedin", "email", &mine).expect("put");
        let first_file = vault.file();
        // a second person: another envelope store and another file, on the same running vault
        let other_store = Arc::new(MemoryStore::default());
        let other_file = dir.path().join("second").join("casement.kdbx");
        vault.retarget(other_store.clone(), &other_file, None);
        assert_eq!(vault.file(), other_file);
        assert_eq!(vault.state(), Ok(State::NotSetUp), "the second person has no master yet");
        assert_eq!(vault.has("linkedin"), Err(VaultError::NotSetUp), "nothing of the first is read through the second");
        set_up(&vault);
        let theirs = made_up("b");
        vault.put("linkedin", "email", &theirs).expect("put");
        assert_eq!(vault.get("linkedin", "email").expect("get").expose(), theirs.expose());
        // back to the first: its value is there, and the second's never reached its file
        vault.retarget(store, &first_file, None);
        assert_eq!(vault.get("linkedin", "email").expect("get").expose(), mine.expose());
        assert!(other_file.exists() && first_file.exists() && other_file != first_file);
    }

    #[test]
    fn list_shows_one_row_per_entry_with_its_field_ids_name_kind_and_time_never_a_value_and_a_removed_reference_is_gone() {
        let (_dir, _store, vault) = fixture();
        set_up(&vault);
        let (form, intercepted) = (made_up("f"), made_up("i"));
        let email = made_up("m");
        vault.put_entry("site:linkedin", &[("email", &email), ("password", &form)]).expect("put form");
        let (name, kind) = (Secret::new("chave do provedor".to_owned()), Secret::new("stripe-access-token".to_owned()));
        vault.put_entry("ref:r0123abcd", &[("value", &intercepted), ("name", &name), ("kind", &kind)]).expect("put ref");
        let rows = vault.list().expect("list");
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].resource.as_str(), rows[0].fields.as_slice(), rows[0].name.as_str(), rows[0].kind.as_deref()),
            ("ref:r0123abcd", ["value".to_owned()].as_slice(), "chave do provedor", Some("stripe-access-token"))
        );
        assert_eq!(
            (rows[1].resource.as_str(), rows[1].fields.as_slice(), rows[1].kind.as_deref()),
            ("site:linkedin", ["email".to_owned(), "password".to_owned()].as_slice(), None),
            "one row, both field ids"
        );
        assert!(rows.iter().all(|r| r.at > 1_700_000_000));
        let shown = format!("{rows:?} {}", serde_json::to_string(&rows).unwrap_or_else(|_| format!("{rows:?}")));
        assert!(!shown.contains(form.expose()) && !shown.contains(intercepted.expose()), "a value in the list");
        // resolving works while the entry is there, and a removed entry fails with an error that says so
        assert_eq!(vault.resolve("[secret:r0123abcd]").expect("resolve").expose(), intercepted.expose());
        vault.remove("ref:r0123abcd").expect("remove");
        assert_eq!(vault.resolve("[secret:r0123abcd]").unwrap_err(), VaultError::ReferenceGone);
        assert_eq!(vault.resolve("not a reference!").unwrap_err(), VaultError::Invalid("reference"));
        assert_eq!(vault.list().expect("list").len(), 1);
    }

    /// BACKLOG B-160.
    #[test]
    fn a_made_up_value_is_never_read_back_and_leaves_the_list_when_its_field_is_written() {
        let (_dir, _store, vault) = fixture();
        set_up(&vault);
        let entry = "site:portal.test";
        vault.draft(entry, &["username", "password"]).expect("draft");
        let row = || vault.catalogue().expect("catalogue").into_iter().find(|r| r.name == entry).expect("the entry");
        assert_eq!(row().to_complete, ["username", "password"]);
        assert!(matches!(vault.get(entry, "password"), Err(VaultError::NotFound)));
        assert!(matches!(vault.login_of(&row()), Err(VaultError::NotFound)));
        let raw = raw_entries(&vault).into_iter().find(|(name, _)| name == entry).expect("the entry").1;
        assert!(raw["username"].len() == 32 && raw["password"].len() == 32 && raw["username"] != raw["password"]);
        assert!(matches!(vault.draft(entry, &["password"]), Err(VaultError::Invalid("site"))));
        let refused: [&[&str]; 4] = [&[], &["password", "password"], &["Senha"], &[TO_COMPLETE]];
        for wrong in refused {
            assert!(vault.draft("site:other.test", wrong).is_err(), "{wrong:?}");
        }

        let own = made_up("p");
        vault.put(entry, "password", &own).expect("put");
        assert_eq!(row().to_complete, ["username"]);
        let (user, password) = vault.login_of(&row()).expect("login");
        assert!(user.is_none() && password.expose() == own.expose());
        vault.put(entry, "username", &made_up("u")).expect("put");
        assert!(row().to_complete.is_empty() && vault.login_of(&row()).expect("login").0.is_some());
        assert_eq!(vault.has(entry).expect("has"), ["password", "username"]);
    }

    #[test]
    fn a_form_saves_one_entry_with_all_its_fields_in_one_write_and_a_reference_names_one_field() {
        let (_dir, _store, vault) = fixture();
        set_up(&vault);
        let (email, password) = (made_up("e1"), made_up("p1"));
        vault.put_entry("site:linkedin", &[("email", &email), ("password", &password)]).expect("put entry");
        assert_eq!(vault.sites().expect("sites").get("site:linkedin"), Some(&vec!["email".to_owned(), "password".to_owned()]));
        assert_eq!(vault.list().expect("list").len(), 1, "one row for one resource");
        // the file holds one entry
        assert_eq!(raw_entries(&vault).len(), 1);
        // a reference names one field of that entry, and resolves to that field only
        let reference = Vault::reference("site:linkedin", "password");
        assert_eq!(reference, "[secret:site:linkedin#password]");
        assert_eq!(vault.resolve(&reference).expect("resolve").expose(), password.expose());
        assert_eq!(vault.resolve("site:linkedin#email").expect("resolve").expose(), email.expose());
        assert_eq!(vault.resolve("[secret:site:linkedin#nope]").unwrap_err(), VaultError::ReferenceGone);
        assert_eq!(vault.resolve("[secret:site:other#email]").unwrap_err(), VaultError::ReferenceGone);
        // an invalid field list writes nothing
        let empty = Secret::new(String::new());
        assert_eq!(vault.put_entry("site:x", &[("a", &email), ("b", &empty)]), Err(VaultError::Invalid("value")));
        assert_eq!(vault.put_entry("site:x", &[("a", &email), ("a", &email)]), Err(VaultError::Invalid("field")));
        assert_eq!(vault.put_entry("site:x", &[]), Err(VaultError::Invalid("field")));
        assert_eq!(vault.has("site:x"), Ok(vec![]), "nothing half saved");
    }

    /// Every entry of the vault file read without the merge: title and the field ids with their values.
    fn raw_entries(vault: &Vault) -> Vec<(String, BTreeMap<String, String>)> {
        let mut raw = vault.open_raw().expect("raw open");
        let secrets = raw.secrets().expect("secrets");
        let mut out = Vec::new();
        let Ok(page) = secrets.list(&[GROUP], EntryPageRequest::first(100)) else { return out };
        for id in page.items {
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
            out.push((r.title.clone(), fields));
        }
        out
    }

    /// Two entries of one resource, as an older build could leave them: one field each, written without the merge.
    fn two_old_entries(vault: &Vault, email: &Secret, password: &Secret) {
        let mut raw = vault.open_raw().expect("raw open");
        {
            let mut secrets = raw.secrets().expect("secrets");
            for (field, value) in [("email", email), ("password", password)] {
                let stored = FieldValue::Protected(SecretString::new(value.expose()));
                secrets.create(&[GROUP], NewSecret::new("site:linkedin").with_field(field, stored), true).expect("create");
            }
        }
        Vault::commit(&mut raw).expect("commit");
    }

    #[test]
    fn two_old_entries_of_one_resource_are_merged_into_one_on_open_and_the_old_ones_go_after_the_read_back() {
        let (_dir, _store, vault) = fixture();
        set_up(&vault);
        let (email, password) = (made_up("e2"), made_up("p2"));
        two_old_entries(&vault, &email, &password);
        assert_eq!(raw_entries(&vault).len(), 2, "the file holds two entries before the merge");
        // the next operation opens the vault: the merge runs
        let rows = vault.list().expect("list");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fields, ["email", "password"]);
        let after = raw_entries(&vault);
        assert_eq!(after.len(), 1, "the old entries were removed");
        assert_eq!(after[0].1.get("email").map(String::as_str), Some(email.expose()));
        assert_eq!(after[0].1.get("password").map(String::as_str), Some(password.expose()));
        assert_eq!(vault.get("site:linkedin", "password").expect("get").expose(), password.expose());
        // a second open merges nothing and changes nothing
        assert_eq!(vault.list().expect("list").len(), 1);
    }

    #[test]
    fn a_merge_that_fails_loses_nothing() {
        use std::sync::atomic::Ordering::Relaxed;
        for fault in [Fault::BeforeWrite, Fault::BeforeRemove] {
            let (_dir, _store, vault) = fixture();
            set_up(&vault);
            let (email, password) = (made_up("e3"), made_up("p3"));
            two_old_entries(&vault, &email, &password);
            vault.fault.store(fault as u8, Relaxed);
            // the vault still opens (the merge failure is not fatal) and every value is still in the file
            let _ = vault.sites();
            let held = raw_entries(&vault);
            let all: Vec<&str> = held.iter().flat_map(|(_, f)| f.values().map(String::as_str)).collect();
            assert!(all.contains(&email.expose()) && all.contains(&password.expose()), "a value was lost after fault {}", fault as u8);
            // once the fault is gone the merge completes
            vault.fault.store(0, Relaxed);
            assert_eq!(vault.list().expect("list").len(), 1);
            let after = raw_entries(&vault);
            assert_eq!(after.len(), 1);
            assert_eq!(after[0].1.len(), 2);
        }
    }

    #[test]
    fn a_wrong_word_writes_nothing_and_the_right_ones_finish() {
        let (_dir, store, vault) = fixture();
        let setup = vault.begin_setup().expect("begin");
        let mut words = typed(&setup);
        words[1] = "zzzz".to_owned();
        assert_eq!(vault.finish_setup(&setup, &words), Err(VaultError::WordsMismatch));
        assert!(store.read().expect("read").is_none(), "nothing written after a wrong word");
        assert_eq!(vault.finish_setup(&setup, &typed(&setup)), Ok(()));
        assert!(matches!(vault.begin_setup(), Err(VaultError::AlreadySetUp)));
    }

    /// A stand-in for Windows Hello: a deterministic signature of 40 bytes over the challenge.
    struct FakeHello {
        available: bool,
    }

    impl Signer for FakeHello {
        fn sign(&self, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, masterkey::Error> {
            Ok(Zeroizing::new((0..40).map(|i| challenge[i % challenge.len()] ^ (i as u8).wrapping_mul(7)).collect()))
        }
    }

    impl Hello for FakeHello {
        fn available(&self) -> bool {
            self.available
        }
    }

    #[test]
    fn with_hello_available_the_master_is_sealed_by_wrap_1_and_the_status_says_so() {
        let (dir, store, vault) = fixture();
        let vault = vault.with_hello(Arc::new(FakeHello { available: true }));
        assert_eq!(vault.sealing(), Ok(None));
        set_up(&vault);
        let bytes = store.read().expect("read").expect("stored");
        assert_eq!(bytes.len(), envelope::LEN_HELLO);
        assert_eq!(vault.sealing(), Ok(Some(Sealing::Hello)));
        assert_eq!(Sealing::Hello.status(), "sealed by Windows Hello");
        assert_eq!(vault.state(), Ok(State::Ready));
        vault.put("linkedin", "email", &made_up("h")).expect("put");
        // the same envelope without the signer does not open: the vault reads as locked, never as clear
        let bare = Vault::with_kdf(store, &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 });
        assert_eq!(bare.state(), Ok(State::Locked));
        assert_eq!(bare.sealing(), Ok(Some(Sealing::Hello)));
    }

    #[test]
    fn without_hello_the_wrap_is_0_and_the_status_says_readable_by_this_user() {
        for hello in [None, Some(false)] {
            let (_dir, store, vault) = fixture();
            let vault = match hello {
                Some(available) => vault.with_hello(Arc::new(FakeHello { available })),
                None => vault,
            };
            set_up(&vault);
            assert_eq!(store.read().expect("read").expect("stored").len(), envelope::LEN_NONE);
            let sealing = vault.sealing().expect("sealing").expect("set up");
            assert_eq!((sealing, sealing.status()), (Sealing::CurrentUser, "readable by this Windows user"));
        }
    }

    #[test]
    fn the_envelope_holds_the_master_only_inside_a_wrap_0_envelope() {
        let (_dir, store, vault) = fixture();
        set_up(&vault);
        let bytes = store.read().expect("read").expect("stored");
        assert_eq!(bytes.len(), envelope::LEN_NONE);
        assert!(matches!(envelope::parse(bytes, Store::CredentialManager), Ok(Envelope::None(_))));
    }

    #[test]
    fn a_vault_file_under_another_master_does_not_open() {
        let (dir, _store, vault) = fixture();
        set_up(&vault);
        vault.put("linkedin", "email", &made_up("e")).expect("put");
        let other_store = Arc::new(MemoryStore::default());
        let stranger = Vault::with_kdf(other_store, &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 });
        // set up with a fresh master, then point it at the first vault's file: the key is another one
        let file = dir.path().join("casement.kdbx");
        let moved = dir.path().join("moved.kdbx");
        std::fs::rename(&file, &moved).expect("move");
        set_up(&stranger);
        std::fs::remove_file(&file).expect("remove the stranger's file");
        std::fs::rename(&moved, &file).expect("restore");
        assert_eq!(stranger.has("linkedin"), Err(VaultError::WrongKey));
    }

    #[test]
    fn a_vault_file_with_no_envelope_is_never_overwritten() {
        let (dir, _store, vault) = fixture();
        std::fs::write(dir.path().join("casement.kdbx"), b"x").expect("write");
        assert!(matches!(vault.begin_setup(), Err(VaultError::OrphanedVault)));
    }

    /// Independent review of P3b-1: a vault file whose presence cannot be asked is not "absent". The unreadable metadata is played
    /// through the vault's probe, since a test cannot make such a path honestly on Windows.
    #[test]
    fn a_vault_file_that_cannot_be_asked_is_an_error_and_nothing_is_set_up() {
        let (dir, store, mut vault) = fixture();
        let setup = vault.begin_setup().expect("a set-up begun while the path could be asked");
        vault.probe = |_| Err(std::io::Error::other("played: the metadata cannot be read"));
        assert_eq!(vault.state(), Err(VaultError::Invalid("vault file")), "neither set up nor not set up");
        assert!(matches!(vault.begin_setup(), Err(VaultError::Invalid("vault file"))));
        assert_eq!(vault.finish_setup_unattended(&setup), Err(VaultError::Invalid("vault file")));
        assert!(matches!(vault.open(), Err(VaultError::Invalid("vault file"))));
        assert!(store.read().expect("read").is_none(), "no envelope was written");
        assert!(!dir.path().join("casement.kdbx").exists(), "no file was created");
    }

    /// Independent review of P3b-1: the envelope a set-up wrote does not outlive a vault file that could not be made.
    #[test]
    fn a_set_up_whose_vault_file_cannot_be_made_removes_the_envelope_it_wrote() {
        let dir = crate::vault::testdir::tempdir().expect("temp dir");
        // The vault's folder is a file: the vault file cannot be created under it.
        let blocker = dir.path().join("vault");
        std::fs::write(&blocker, b"not a folder").expect("write");
        let store = Arc::new(MemoryStore::default());
        let mut vault = Vault::with_kdf(store.clone(), &blocker.join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 });
        vault.probe = |_| Ok(false);
        let setup = vault.begin_setup().expect("begin");
        assert_eq!(vault.finish_setup_unattended(&setup), Err(VaultError::Invalid("vault folder")));
        assert!(store.read().expect("read").is_none(), "the envelope this set-up wrote is gone");
        assert_eq!(std::fs::read(&blocker).expect("read"), b"not a folder", "not a byte of what was there changed");
        assert_eq!(vault.state(), Ok(State::NotSetUp), "the next start does not read a vault as set up");
    }

    #[test]
    fn a_damaged_envelope_reads_as_locked() {
        let (_dir, store, vault) = fixture();
        set_up(&vault);
        let mut bytes = store.read().expect("read").expect("stored").to_vec();
        bytes[10] ^= 1;
        store.write(&bytes).expect("write");
        assert_eq!(vault.state(), Ok(State::Locked));
    }

    #[test]
    fn a_blob_over_the_credential_limit_is_refused_and_nothing_is_written() {
        assert_eq!(check_size(&vec![0u8; MAX_BLOB]), Ok(()));
        assert_eq!(check_size(&vec![0u8; MAX_BLOB + 1]), Err(VaultError::TooLarge));
        let store = MemoryStore::default();
        assert_eq!(store.write(&vec![0u8; MAX_BLOB + 1]), Err(VaultError::TooLarge));
        assert!(store.read().expect("read").is_none());
    }

    #[test]
    fn ids_and_values_outside_the_rules_are_refused() {
        let (_dir, _store, vault) = fixture();
        assert_eq!(vault.put("Linked In", "email", &made_up("e")), Err(VaultError::Invalid("site")));
        assert_eq!(vault.put("linkedin", "", &made_up("e")), Err(VaultError::Invalid("field")));
        assert_eq!(vault.put("linkedin", "email", &Secret::new(String::new())), Err(VaultError::Invalid("value")));
    }

    #[test]
    fn debug_of_every_type_holding_a_secret_never_shows_it() {
        let (_dir, _store, vault) = fixture();
        let secret = made_up("d");
        let shown = format!("{secret:?}");
        assert!(shown.contains("<redacted>") && !shown.contains(secret.expose()));
        let setup = vault.begin_setup().expect("begin");
        let shown = format!("{setup:?}");
        // The whole text, not each word: "act", one of the recovery words, is inside "redacted".
        assert_eq!(shown, "Setup(<redacted>)");
        set_up(&vault);
        vault.put("linkedin", "email", &secret).expect("put");
        assert!(!format!("{vault:?}").contains(secret.expose()));
        for error in [VaultError::WrongKey, VaultError::Corrupted, VaultError::Invalid("value"), VaultError::Os(5)] {
            assert!(!format!("{error:?} {error}").contains(secret.expose()));
        }
    }

    /// Hits the real Credential Manager with a throwaway target, and deletes it. Run with `--ignored`.
    #[test]
    #[ignore = "writes to the real Windows Credential Manager"]
    fn the_credential_manager_stores_reads_and_deletes_a_blob() {
        use crate::vault::store::CredentialManager;
        let target = format!("InovaCC.Casement.Test{}.Master", std::process::id());
        let store = CredentialManager::new(&target);
        let blob: Vec<u8> = (0..envelope::LEN_NONE as u8).collect();
        assert!(store.read().expect("read absent").is_none());
        store.write(&blob).expect("write");
        let back = store.read().expect("read").expect("present");
        let same = back[..] == blob[..];
        store.delete().expect("delete");
        assert!(same, "the blob read back differs");
        assert!(store.read().expect("read after delete").is_none());
        assert_eq!(store.delete(), Ok(()), "deleting what is not there succeeds");
        assert_eq!(store.write(&vec![0u8; MAX_BLOB + 1]), Err(VaultError::TooLarge));
        assert!(store.read().expect("read").is_none(), "an oversized write left nothing");
    }
}
