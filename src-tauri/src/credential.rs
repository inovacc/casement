//! The platform credential in the Windows Credential Manager (`spec/20` R-20.7 to R-20.9, R-20.48): a generic credential under the
//! target [`TARGET`], kept as the credential's own bytes. It writes with `CredWriteW` directly and never through the `keyring` crate.
//!
//! The Credential Manager calls and the blob decoder live here, the store is this type itself (no trait object), and there is
//! no last-written time (nothing here shows a credential's date). This is the application's ONE Credential Manager layer: the vault
//! (`vault/store.rs`) reads, writes and deletes its master's envelope through `os_read`, `os_write` and `os_delete` with its own
//! target, so there is no second copy of the `unsafe` calls. This crate is edition 2021, so `let` chains are written as nested `if let`.
//!
//! The store lends the value to one call at a time (`transport::CredentialSource`, R-04.13) and holds no copy: every `lend` reads the
//! Credential Manager fresh, into a buffer that is wiped when the closure returns. `Debug` says `<redacted>` or `none`.
//!
//! [`adopt`] copies the credential another application already holds, when this application has none, from the rows of an optional
//! `credential-transfers.json` beside the vault's `transfers.json`. It reads the source's entry and never changes or deletes it.

use lumi::transport::wire::{CredentialHandle, CredentialSource};
use std::fmt;
use windows::core::{HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};
use zeroize::{Zeroize, Zeroizing};

/// The Credential Manager target this application's platform credential rests under.
pub const TARGET: &str = "InovaCC.Casement.Lumi.Platform";

/// The code a turn answers with when the stored credential cannot be read .
pub const UNREADABLE: &str = "platform.credential_unreadable";

/// One credential transfer: copy the blob at `source_target` to `dest_target` of the Credential Manager. Names only, never a value. The
/// credential counterpart of the vault's `VaultTransfer` (`vault/transfer.rs`): the same idea, a source, a destination, no secret.
///
/// The rows are local configuration: [`default_credential_transfers`] has none, and [`credential_transfers_from`] reads the person's own
/// `credential-transfers.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialTransfer {
    /// The name of the source the credential comes from: what `Adoption::From` names.
    pub name: String,
    pub source_target: String,
    pub dest_target: String,
}

/// The rows built in: none. A first start adopts nothing unless the person wrote a `credential-transfers.json`.
pub fn default_credential_transfers() -> Vec<CredentialTransfer> {
    Vec::new()
}

/// One row of `credential-transfers.json`: `{"name": "...", "source_target": "...", "dest_target": "..."}`; `dest_target` is optional
/// and is this application's [`TARGET`] when absent.
#[derive(serde::Deserialize)]
struct CredentialRow {
    name: String,
    source_target: String,
    #[serde(default)]
    dest_target: Option<String>,
}

/// The rows of the optional file `file`, in order. An absent, unreadable or malformed file is no rows; a row that does not parse is
/// skipped and the others stay. Names of Credential Manager targets only, never a value.
pub fn credential_transfers_from(file: &std::path::Path) -> Vec<CredentialTransfer> {
    let Ok(text) = std::fs::read_to_string(file) else { return Vec::new() };
    let Ok(values) = serde_json::from_str::<Vec<serde_json::Value>>(&text) else { return Vec::new() };
    values
        .into_iter()
        .filter_map(|v| serde_json::from_value::<CredentialRow>(v).ok())
        .map(|r| CredentialTransfer {
            name: r.name,
            source_target: r.source_target,
            dest_target: r.dest_target.unwrap_or_else(|| TARGET.to_owned()),
        })
        .collect()
}

/// The Credential Manager refused: the Windows error code, never a byte of the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreError(pub u32);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the Credential Manager answered error {:#010x}", self.0)
    }
}

/// A blob that is neither UTF-8 nor UTF-16LE text, or whose text holds a control character. Carries no byte of the blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable;

/// Where the credential stands, for the panel and the status command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Present,
    Absent,
    Unreadable,
}

impl State {
    /// The word the status command answers with.
    pub fn word(self) -> &'static str {
        match self {
            State::Present => "present",
            State::Absent => "absent",
            State::Unreadable => "unreadable",
        }
    }
}

// ---- the three Credential Manager calls (the only `unsafe` here) -------------------------------------------------------------------

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn os_error(e: &windows::core::Error) -> StoreError {
    // The HRESULT's bits are the code; the cast keeps them.
    StoreError(e.code().0 as u32)
}

fn is_not_found(e: &windows::core::Error) -> bool {
    e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0)
}

/// Writes `blob` as a generic credential of this user on this machine (`CRED_PERSIST_LOCAL_MACHINE`).
pub(crate) fn os_write(target: &str, blob: &[u8]) -> Result<(), StoreError> {
    let mut name = wide(target);
    let size = u32::try_from(blob.len()).map_err(|_| StoreError(u32::MAX))?;
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: size,
        CredentialBlob: blob.as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: `credential` points at `name` (NUL-terminated, alive for the call) and at `blob` (`size` bytes, alive for the call);
    // `CredWriteW` only reads through both and copies them into the store, so the `cast_mut` is never written through.
    unsafe { CredWriteW(&credential, 0) }.map_err(|e| os_error(&e))
}

/// Reads the credential's blob; `None` when there is none. The operating system's copy is wiped before it is freed.
pub(crate) fn os_read(target: &str) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
    let name = wide(target);
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and alive for the call; `found` is a valid out-pointer that the call fills on success.
    let called = unsafe { CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut found) };
    if let Err(e) = called {
        return if is_not_found(&e) { Ok(None) } else { Err(os_error(&e)) };
    }
    // SAFETY: the call succeeded, so `found` points at a CREDENTIALW the system allocated; its blob (`CredentialBlobSize` bytes at
    // `CredentialBlob`) is read once into our own wipe-on-drop buffer, zeroed in place, and the allocation is released with `CredFree`
    // exactly once. `found` is not used afterwards.
    let copy = unsafe {
        let credential = &*found;
        let size = credential.CredentialBlobSize as usize;
        let mut copy = Zeroizing::new(Vec::with_capacity(size));
        if size > 0 && !credential.CredentialBlob.is_null() {
            let blob = std::slice::from_raw_parts_mut(credential.CredentialBlob, size);
            copy.extend_from_slice(blob);
            blob.zeroize();
        }
        CredFree(found.cast());
        copy
    };
    Ok(Some(copy))
}

/// Deletes the credential at `target`; deleting one that is not there succeeds. Added for the vault (`vault/store.rs`), which removes the
/// envelope of a setup whose read-back failed (the earlier application `vault/src/os.rs` `delete`). Nothing else in this application calls it.
pub(crate) fn os_delete(target: &str) -> Result<(), StoreError> {
    let name = wide(target);
    // SAFETY: `name` is NUL-terminated and alive for the call.
    match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(e) if is_not_found(&e) => Ok(()),
        Err(e) => Err(os_error(&e)),
    }
}

// ---- the blob's text -------------------------------------------------------------------------------------------------------------

/// The text of a credential blob (the earlier application `vault/src/blob.rs`): other applications store a key as UTF-16LE (the `keyring` crate does),
/// the earlier application writes UTF-8; this decodes both, refuses everything else, and never decodes lossily.
///
/// - UTF-16LE when the length is even, every high byte is zero (ASCII or Latin-1 text, which a key is) and the UTF-8 reading is not
///   usable (invalid, or it holds a NUL).
/// - Otherwise strict UTF-8. One trailing NUL or newline is dropped.
/// - A text that holds a control character, or is empty after the trim, is refused.
///
/// An empty blob is no credential and answers an empty text.
pub fn decode_credential(bytes: &[u8]) -> Result<Zeroizing<String>, Unreadable> {
    if bytes.is_empty() {
        return Ok(Zeroizing::new(String::new()));
    }
    let utf8 = std::str::from_utf8(bytes).ok().map(trim_one);
    let utf8_usable = utf8.is_some_and(|s| !s.contains('\0'));
    let text: Zeroizing<String> = if utf8_usable {
        Zeroizing::new(utf8.unwrap_or_default().to_owned())
    } else if let Some(wide) = utf16le(bytes) {
        Zeroizing::new(trim_one(&wide).to_owned())
    } else {
        return Err(Unreadable);
    };
    if text.is_empty() || text.chars().any(char::is_control) {
        return Err(Unreadable);
    }
    Ok(text)
}

/// The blob as UTF-16LE, or `None` when its length is odd, a high byte is not zero, or it holds an unpaired surrogate.
fn utf16le(bytes: &[u8]) -> Option<Zeroizing<String>> {
    // `chunks_exact` where the earlier application uses `as_chunks`: the same split, on an older toolchain.
    if !bytes.len().is_multiple_of(2) || bytes.as_chunks::<2>().0.iter().any(|p| p[1] != 0) {
        return None;
    }
    let units: Zeroizing<Vec<u16>> = Zeroizing::new(bytes.as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes([p[0], p[1]])).collect());
    let mut out = Zeroizing::new(String::with_capacity(units.len()));
    for c in char::decode_utf16(units.iter().copied()) {
        out.push(c.ok()?);
    }
    Some(out)
}

/// `s` without one trailing NUL or newline.
fn trim_one(s: &str) -> &str {
    s.strip_suffix('\0').or_else(|| s.strip_suffix('\n')).unwrap_or(s)
}

// ---- the credential --------------------------------------------------------------------------------------------------------------

/// The platform credential in the Credential Manager. Holds only the target's name.
#[derive(Clone)]
pub struct PlatformCredential {
    target: String,
}

impl Default for PlatformCredential {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformCredential {
    /// The credential at this application's [`TARGET`].
    pub fn new() -> Self {
        Self { target: TARGET.to_owned() }
    }

    /// The credential at another target (a test's own entry).
    pub fn at(target: &str) -> Self {
        Self { target: target.to_owned() }
    }

    /// Where the credential stands. A store that cannot be read counts as absent: the turn then fails closed.
    pub fn state(&self) -> State {
        match os_read(&self.target) {
            Ok(Some(bytes)) if !bytes.is_empty() => match decode_credential(&bytes) {
                Ok(_) => State::Present,
                Err(Unreadable) => State::Unreadable,
            },
            _ => State::Absent,
        }
    }

    /// The credential's text, for a call the shell makes itself (`consent.rs`); `None` when none is stored or it cannot be read.
    pub fn secret(&self) -> Option<Zeroizing<String>> {
        match os_read(&self.target) {
            Ok(Some(bytes)) if !bytes.is_empty() => decode_credential(&bytes).ok(),
            _ => None,
        }
    }

    /// Whether a readable credential is stored.
    pub fn present(&self) -> bool {
        self.state() == State::Present
    }

    /// Whether a credential is stored that cannot be read: not UTF-8 or UTF-16LE text, or text with a control character. Such a value
    /// is never sent; the turn answers [`UNREADABLE`] before any request is made.
    #[allow(dead_code)] // the engine and the status command read `state`; `present` and this are the named accessors the earlier application has
    pub fn unreadable(&self) -> bool {
        self.state() == State::Unreadable
    }

    /// Whether anything (even an unreadable blob) is stored: `adopt` never overwrites it.
    fn holds_anything(&self) -> bool {
        matches!(os_read(&self.target), Ok(Some(b)) if !b.is_empty())
    }

    /// Replaces the stored credential with `value`. The value is never logged.
    ///
    /// # Errors
    /// The store refused (the Windows error code, never the value).
    #[allow(dead_code)] // no key-entry step in this slice; the adopted copy is written by `adopt` through `os_write`
    pub fn store(&self, value: &str) -> Result<(), StoreError> {
        os_write(&self.target, value.as_bytes())
    }
}

impl CredentialSource for PlatformCredential {
    fn lend(&self, f: &mut dyn FnMut(CredentialHandle<'_>)) {
        // The blob is decoded (UTF-8, or UTF-16LE as other applications store it), read fresh and wiped when it drops after the closure.
        // A blob that cannot be read lends nothing; `unreadable` says so.
        if let Ok(Some(bytes)) = os_read(&self.target) {
            if !bytes.is_empty() {
                if let Ok(text) = decode_credential(&bytes) {
                    f(CredentialHandle::new(text.as_bytes()));
                }
            }
        }
    }
}

impl fmt::Debug for PlatformCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PlatformCredential {{ target: {}, value: {} }}", self.target, if self.present() { "<redacted>" } else { "none" })
    }
}

// ---- adoption --------------------------------------------------------------------------------------------------------------------

/// What `adopt` did, with no value in it: `From(product)` is "adopted from product", `Own` is "own", `None` and `Failed` are "none" in the
/// managed state's words (`lib.rs` `PlatformAdoption`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Adoption {
    /// This application already had a credential; nothing was read from a donor and nothing was written.
    Own,
    /// The credential was copied from this product (its name only: a transfer row's `name`).
    From(String),
    /// No donor held a readable credential.
    None,
    /// A donor held one but the copy could not be written.
    Failed,
}

impl Adoption {
    /// The product the credential came from, if it was copied.
    pub fn product(&self) -> Option<&str> {
        match self {
            Adoption::From(p) => Some(p),
            _ => None,
        }
    }
}

/// When a row's destination holds nothing, copies the blob of the first row (the built-in rows, then those of `file`) whose source holds a
/// readable credential. A COPY: the source's entry is never changed or deleted. A credential the destination already has is never
/// overwritten.
pub fn adopt(file: Option<&std::path::Path>) -> Adoption {
    let mut rows = default_credential_transfers();
    if let Some(file) = file {
        rows.extend(credential_transfers_from(file));
    }
    adopt_from(&rows)
}

/// [`adopt`] over a given table, so a test works on targets of its own.
pub fn adopt_from(rows: &[CredentialTransfer]) -> Adoption {
    for row in rows {
        if PlatformCredential::at(&row.dest_target).holds_anything() {
            return Adoption::Own;
        }
        let Ok(Some(blob)) = os_read(&row.source_target) else { continue };
        if blob.is_empty() || decode_credential(&blob).is_err() {
            continue;
        }
        // The blob is copied as the donor stored it, so the copy decodes exactly as the original does.
        return match os_write(&row.dest_target, &blob) {
            Ok(()) => Adoption::From(row.name.clone()),
            Err(_) => Adoption::Failed,
        };
    }
    Adoption::None
}

// ---- moving the key from one program to another ----------------------------------------------------------------------------------

/// `casement --platform-key-export`: writes the stored key to standard output, for a program reading it on a pipe.
pub(crate) const EXPORT_ARG: &str = "--platform-key-export";
/// `casement --platform-key-import`: stores the key read from standard input, replacing the one stored.
pub(crate) const IMPORT_ARG: &str = "--platform-key-import";

/// The key read from a pipe, by the same rule as a stored blob ([`decode_credential`], which drops one trailing newline):
/// text, no control character, not empty. A Windows line end (`\r\n`) counts as one newline.
fn piped_key(bytes: &[u8]) -> Result<Zeroizing<String>, &'static str> {
    let bytes = bytes.strip_suffix(b"\r\n").unwrap_or(bytes);
    match decode_credential(bytes) {
        Ok(text) if !text.is_empty() => Ok(text),
        _ => Err("the input is not a key: empty, not text, or it holds a control character"),
    }
}

/// The key moved through a pipe and never through a screen, a file or a command line (operator, 2026-12-04: Casement moves to
/// the shared platform key that the credential-delivery tool holds, `<tool> vault tenant-key <tenant> | casement --platform-key-import`; the key it had
/// is first kept in that tool's vault, `casement --platform-key-export | <tool> vault payload … --stdin`). Runs before the window
/// and the single-instance plugin: `None` when the arguments ask neither, else the process's exit code. Each refuses a
/// terminal on the side the key travels, so the key is never shown or typed; a line on standard error says what was done,
/// never the value.
pub(crate) fn command_line(mut args: impl Iterator<Item = String>) -> Option<i32> {
    use std::io::{IsTerminal as _, Read as _, Write as _};
    let asked = args.next()?;
    match asked.as_str() {
        EXPORT_ARG => {
            if std::io::stdout().is_terminal() {
                eprintln!("casement {EXPORT_ARG}: standard output is a terminal; pipe it into the program that keeps the key");
                return Some(2);
            }
            let Some(key) = PlatformCredential::new().secret() else {
                eprintln!("casement {EXPORT_ARG}: no readable key is stored under {TARGET}");
                return Some(1);
            };
            let mut out = std::io::stdout().lock();
            match out.write_all(key.as_bytes()).and_then(|()| out.flush()) {
                Ok(()) => {
                    eprintln!("casement {EXPORT_ARG}: the key under {TARGET} was written to the pipe");
                    Some(0)
                }
                Err(e) => {
                    eprintln!("casement {EXPORT_ARG}: the pipe refused it ({})", e.kind());
                    Some(1)
                }
            }
        }
        IMPORT_ARG => {
            if std::io::stdin().is_terminal() {
                eprintln!("casement {IMPORT_ARG}: standard input is a terminal; pipe the key in from the program that keeps it");
                return Some(2);
            }
            let mut raw = Zeroizing::new(Vec::new());
            if let Err(e) = std::io::stdin().lock().take(64 * 1024).read_to_end(&mut raw) {
                eprintln!("casement {IMPORT_ARG}: the pipe could not be read ({})", e.kind());
                return Some(1);
            }
            let key = match piped_key(&raw) {
                Ok(k) => k,
                Err(why) => {
                    eprintln!("casement {IMPORT_ARG}: {why}; nothing was stored");
                    return Some(1);
                }
            };
            // The setup card's path (`platform_setup.rs`): checked with the platform first, stored only when it accepts it.
            let said = |what: &str| eprintln!("casement {IMPORT_ARG}: {what}");
            match crate::platform_setup::configure(None, &key) {
                crate::platform_setup::SetupResult::Stored => {
                    said(&format!("the platform accepted the key; it was stored under {TARGET} and reads back the same"));
                    Some(0)
                }
                crate::platform_setup::SetupResult::Rejected => {
                    said("the platform refused the key; nothing was stored");
                    Some(1)
                }
                crate::platform_setup::SetupResult::Malformed => {
                    said("the input is not a key (a space or a control character inside, or over 512 bytes); nothing was stored");
                    Some(1)
                }
                crate::platform_setup::SetupResult::Unreachable => {
                    said("the platform could not be reached or its answer could not be read; nothing was stored");
                    Some(1)
                }
                crate::platform_setup::SetupResult::StoreFailed => {
                    said(&format!("the platform accepted the key, but the Credential Manager did not store it under {TARGET} or gave it back different"));
                    Some(1)
                }
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piped_key_drops_one_newline_and_refuses_what_is_not_a_key() {
        assert_eq!(piped_key(b"ak_live_x\n").as_deref().map(String::as_str), Ok("ak_live_x"));
        assert_eq!(piped_key(b"ak_live_x\r\n").as_deref().map(String::as_str), Ok("ak_live_x"));
        assert_eq!(piped_key(b"ak_live_x").as_deref().map(String::as_str), Ok("ak_live_x"));
        for bad in [&b""[..], b"\n", b"\r\n", b"a\n\n", b"a\tb", b"\xff\xfe\xfd"] {
            assert!(piped_key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn other_arguments_are_not_the_key_commands() {
        assert_eq!(command_line(std::iter::empty()), None);
        assert_eq!(command_line(["--lumi".to_owned(), "/x".to_owned()].into_iter()), None);
        assert_eq!(command_line(["--platform-key".to_owned()].into_iter()), None);
    }

    /// Removes a test's own entry.
    fn remove(target: &str) {
        let _ = os_delete(target);
    }

    /// Removes its targets when it goes out of scope, so a test that fails half-way leaves nothing in the real Credential
    /// Manager (BUGS `B-credential-test-intermittent-on-the-real-credential-manager`: a failed run left two).
    struct Cleanup(Vec<String>);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            for target in &self.0 {
                remove(target);
            }
        }
    }

    #[test]
    fn targets_are_removed_when_their_guard_goes_even_by_a_panic() {
        let target = format!("{TARGET}.test-guard-{}", std::process::id());
        let inner = target.clone();
        let failed = std::panic::catch_unwind(move || {
            let _cleanup = Cleanup(vec![inner.clone()]);
            os_write(&inner, b"made-up").expect("write");
            assert!(os_read(&inner).expect("read").is_some());
            panic!("a test failing half-way");
        });
        assert!(failed.is_err());
        assert!(os_read(&target).expect("read after").is_none(), "the guard removed it");
    }

    #[test]
    fn there_are_no_default_rows_and_the_rows_of_the_file_come_in_order_to_this_applications_target() {
        assert!(default_credential_transfers().is_empty());
        let dir = std::env::temp_dir().join(format!("casement-credential-rows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("credential-transfers.json");
        assert!(credential_transfers_from(&file).is_empty(), "an absent file is no rows");
        std::fs::write(
            &file,
            r#"[{"name":"One","source_target":"Source.One"},{"name":5},{"name":"Two","source_target":"Source.Two","dest_target":"Dest.Two"}]"#,
        )
        .expect("write");
        let rows = credential_transfers_from(&file);
        let seen: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.source_target.as_str(), r.dest_target.as_str())).collect();
        assert_eq!(seen, [("One", "Source.One", TARGET), ("Two", "Source.Two", "Dest.Two")]);
        std::fs::write(&file, "not json").expect("write");
        assert!(credential_transfers_from(&file).is_empty(), "a file that is not an array is no rows");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A value built at run time, never a literal credential shape.
    fn made_up() -> String {
        ["test", "value", &std::process::id().to_string()].join("-")
    }

    fn wide_bytes(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn utf8_and_utf16le_blobs_decode_to_the_same_text() {
        let v = made_up();
        assert_eq!(decode_credential(v.as_bytes()).expect("utf8").as_str(), v);
        assert_eq!(decode_credential(&wide_bytes(&v)).expect("utf16").as_str(), v);
        assert_eq!(decode_credential(format!("{v}\n").as_bytes()).expect("newline").as_str(), v);
    }

    #[test]
    fn an_unreadable_blob_is_refused_and_an_empty_one_is_no_credential() {
        assert_eq!(decode_credential(&[b'a', 0, b'b', 0, 0xff]).unwrap_err(), Unreadable);
        assert_eq!(decode_credential(b"a\x07b").unwrap_err(), Unreadable);
        assert_eq!(decode_credential(b"").expect("empty").as_str(), "");
    }

    /// The real Credential Manager, under targets of this test's own that it removes at the end: the donor stays as it was after the
    /// copy, and a second `adopt` leaves the copy alone.
    #[test]
    fn adopt_copies_the_first_readable_donor_once_and_leaves_the_donor_as_it_was() {
        let pid = std::process::id();
        let (own_t, bad_t, good_t) =
            (format!("{TARGET}.test-own-{pid}"), format!("{TARGET}.test-bad-{pid}"), format!("{TARGET}.test-good-{pid}"));
        let _cleanup = Cleanup(vec![own_t.clone(), bad_t.clone(), good_t.clone()]);
        let own = PlatformCredential::at(&own_t);
        let v = made_up();
        // An unreadable first donor is skipped; the second is copied.
        os_write(&bad_t, &[b'a', 0, b'b', 0, 0xff]).expect("write bad donor");
        os_write(&good_t, &wide_bytes(&v)).expect("write good donor");
        let row = |name: &str, source: &str| CredentialTransfer {
            name: name.to_owned(),
            source_target: source.to_owned(),
            dest_target: own_t.clone(),
        };
        let donors = [row("First", &bad_t), row("Second", &good_t)];
        assert_eq!(adopt_from(&donors), Adoption::From("Second".to_owned()));
        let mut lent = Vec::new();
        own.lend(&mut |h| lent.extend_from_slice(h.expose()));
        assert_eq!(lent, v.as_bytes());
        // The donor still holds exactly its own bytes.
        let kept = os_read(&good_t).expect("read").expect("still there");
        assert_eq!(kept.as_slice(), wide_bytes(&v).as_slice());
        // Having one now, a second adoption changes nothing.
        assert_eq!(adopt_from(&donors), Adoption::Own);
        assert!(!format!("{own:?}").contains(&v));
    }

    #[test]
    fn with_no_donor_nothing_is_adopted() {
        let own_t = format!("{TARGET}.test-empty-{}", std::process::id());
        let own = PlatformCredential::at(&own_t);
        let nobody = CredentialTransfer {
            name: "Nobody".to_owned(),
            source_target: "InovaCC.Casement.Lumi.Platform.test-no-such-donor".to_owned(),
            dest_target: own_t,
        };
        assert_eq!(adopt_from(&[nobody]), Adoption::None);
        assert_eq!(own.state(), State::Absent);
    }
}
