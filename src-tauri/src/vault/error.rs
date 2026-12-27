use std::fmt;

/// Why a vault operation failed. No value here ever carries a secret (K-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum VaultError {
    /// No envelope: the vault was never set up.
    NotSetUp,
    /// An envelope exists: setup would overwrite it.
    AlreadySetUp,
    /// A vault file exists with no envelope: its key is lost, and setup never overwrites a vault.
    OrphanedVault,
    /// The words typed back are not the ones shown.
    WordsMismatch,
    /// The envelope or the vault file does not open under this Windows user's key (K-33).
    WrongKey,
    /// The envelope is damaged (K-30).
    Corrupted,
    /// The blob is over the Credential Manager's limit; nothing was written (K-23).
    TooLarge,
    /// A site or field id, or a value, that the vault refuses.
    Invalid(&'static str),
    /// Nothing stored under that name.
    NotFound,
    /// A reference whose entry is gone: it never resolves to an empty or a made-up value.
    ReferenceGone,
    /// The operating system's random generator failed.
    Rng,
    /// The person dismissed the Windows Hello prompt; nothing was written.
    Cancelled,
    /// A credential blob is neither UTF-8 nor UTF-16LE text, or the text holds a control character.
    Unreadable,
    /// A Windows call failed: its code.
    Os(u32),
    /// The `safe` library refused: the kind of refusal.
    Storage(safe::storage::ErrorKind),
    /// The check of the vault file that failed. One that fails while saving leaves the file as it was.
    Check(&'static str),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSetUp => f.write_str("the vault is not set up"),
            Self::AlreadySetUp => f.write_str("the vault is already set up"),
            Self::OrphanedVault => f.write_str("a vault file exists without its key"),
            Self::WordsMismatch => f.write_str("the words do not match"),
            Self::WrongKey => f.write_str("the vault does not open with this key"),
            Self::Corrupted => f.write_str("the key envelope is damaged"),
            Self::TooLarge => f.write_str("the blob is too large for the credential store"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::NotFound => f.write_str("not found"),
            Self::ReferenceGone => f.write_str("the reference points at an entry that is gone"),
            Self::Rng => f.write_str("the random generator failed"),
            Self::Cancelled => f.write_str("the Windows Hello prompt was dismissed"),
            Self::Unreadable => f.write_str("the stored credential could not be read"),
            Self::Os(code) => write!(f, "windows error {code}"),
            Self::Storage(kind) => write!(f, "vault file: {kind:?}"),
            Self::Check(what) => write!(f, "vault file: {what}"),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<masterkey::Error> for VaultError {
    fn from(e: masterkey::Error) -> Self {
        use masterkey::Error as E;
        match e {
            E::Corrupted => Self::Corrupted,
            E::WrongKey => Self::WrongKey,
            E::TooLarge => Self::TooLarge,
            E::Rng => Self::Rng,
            E::Cancelled => Self::Cancelled,
            E::InvalidPhrase => Self::Invalid("words"),
            _ => Self::Invalid("key"),
        }
    }
}

impl From<safe::storage::SafeError> for VaultError {
    fn from(e: safe::storage::SafeError) -> Self {
        use safe::storage::{error::IntegrityError, ErrorKind as K, SafeError};
        if let SafeError::IntegrityFailure(IntegrityError::VerifyFailed { what }) = &e {
            return Self::Check(what);
        }
        match e.kind() {
            K::AuthenticationFailure => Self::WrongKey,
            kind => Self::Storage(kind),
        }
    }
}
