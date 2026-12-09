//! Where the envelope rests: one store, behind a trait so a test never touches the operating system.
//!
//! Deviations from the earlier application `crates/vault/src/store.rs`: the Windows calls are not in a `vault/os.rs` of their own but in this
//! application's one Credential Manager layer, `crate::credential` (`os_read`, `os_write`, `os_delete`), so the `unsafe` exists once;
//! and the trait has no `written` (the last-written time of an envelope is shown by the earlier application's status screen, which this application
//! has not got).

use super::error::VaultError;
use zeroize::Zeroizing;

/// A blob above this cannot be a credential (K-23).
pub const MAX_BLOB: usize = 2560;

/// The one place the master's envelope rests (K-20).
pub trait EnvelopeStore: Send + Sync {
    /// The name the envelope rests under (the Credential Manager target). A Hello envelope binds it (K-40).
    fn target(&self) -> &str;

    /// The stored bytes, or `None` when nothing is stored.
    ///
    /// # Errors
    /// The store could not be read.
    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError>;

    /// Replaces the stored bytes. Refuses a blob over [`MAX_BLOB`] with [`VaultError::TooLarge`] and writes nothing.
    ///
    /// # Errors
    /// `TooLarge`, or the store refused.
    fn write(&self, bytes: &[u8]) -> Result<(), VaultError>;

    /// Removes what is stored; removing nothing succeeds.
    ///
    /// # Errors
    /// The store refused.
    fn delete(&self) -> Result<(), VaultError>;
}

/// K-23: the size check, before anything is written; never a truncation.
pub(crate) fn check_size(bytes: &[u8]) -> Result<(), VaultError> {
    if bytes.len() > MAX_BLOB {
        Err(VaultError::TooLarge)
    } else {
        Ok(())
    }
}

/// The Windows Credential Manager (K-21): a generic credential under `target`, written with `CredWriteW` directly.
#[derive(Debug, Clone)]
pub struct CredentialManager {
    target: String,
}

impl CredentialManager {
    /// A store at `target` (K-22).
    pub fn new(target: &str) -> Self {
        Self { target: target.to_owned() }
    }
}

impl EnvelopeStore for CredentialManager {
    fn target(&self) -> &str {
        &self.target
    }

    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        crate::credential::os_read(&self.target).map_err(os_error)
    }

    fn write(&self, bytes: &[u8]) -> Result<(), VaultError> {
        check_size(bytes)?;
        crate::credential::os_write(&self.target, bytes).map_err(os_error)
    }

    fn delete(&self) -> Result<(), VaultError> {
        crate::credential::os_delete(&self.target).map_err(os_error)
    }
}

/// The Credential Manager's refusal as the vault's error: the Windows code, never a byte of the blob.
fn os_error(e: crate::credential::StoreError) -> VaultError {
    VaultError::Os(e.0)
}

/// An in-memory store for tests.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore(std::sync::Mutex<Option<Zeroizing<Vec<u8>>>>);

#[cfg(test)]
impl EnvelopeStore for MemoryStore {
    fn target(&self) -> &str {
        "test.target"
    }

    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        Ok(self.0.lock().expect("test mutex").as_ref().map(|b| Zeroizing::new(b.to_vec())))
    }

    fn write(&self, bytes: &[u8]) -> Result<(), VaultError> {
        check_size(bytes)?;
        *self.0.lock().expect("test mutex") = Some(Zeroizing::new(bytes.to_vec()));
        Ok(())
    }

    fn delete(&self) -> Result<(), VaultError> {
        *self.0.lock().expect("test mutex") = None;
        Ok(())
    }
}
