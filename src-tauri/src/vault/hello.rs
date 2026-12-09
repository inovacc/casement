//! The Windows Hello signer of wrap 1 (K-40, K-41): `KeyCredentialManager` behind the [`Hello`] trait.
//!
//! The Windows calls sit behind one small seam, [`KeyStore`], so that the error mapping and the choices around it are tested with
//! a stand-in and no test ever raises a prompt. Only `winrt::Keys` talks to Windows, and it has no `unsafe`.
//!
//! The key is made by [`Hello::prepare`] (setup, a person is present) and by nothing else: `sign` only opens it, so a missing key
//! at open time reads as the wrong key (recovery from the words, K-45) and never makes a new key in the background.

use super::vault::Hello;
use masterkey::envelope::Signer;
use masterkey::Error;
use zeroize::Zeroizing;

/// What the key store said when it could not do what was asked, before it is mapped to an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// There is no key of that name.
    NotFound,
    /// The person dismissed the prompt or chose a password instead.
    Canceled,
    /// A key of that name is already there (a create that lost a race).
    AlreadyExists,
    /// The device or the call is unusable: locked, absent, or Windows failed.
    Unusable,
}

/// The four things the signer asks of Windows Hello.
pub(crate) trait KeyStore: Send + Sync {
    /// `KeyCredentialManager.IsSupportedAsync`: shows nothing.
    fn supported(&self) -> bool;
    /// Whether the key `name` exists (`OpenAsync`: shows nothing).
    fn exists(&self, name: &str) -> Result<bool, Failure>;
    /// Makes the key `name`, never replacing one (`RequestCreateAsync`, `FailIfExists`): replacing would orphan the envelope the
    /// old key opens.
    fn create(&self, name: &str) -> Result<(), Failure>;
    /// `RequestSignAsync` over `challenge` with the key `name`: shows the prompt.
    fn sign(&self, name: &str, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure>;
}

/// The error each failure of the key store becomes. A missing key is the wrong key (K-45: recovered only through the words).
pub(crate) fn error_of(failure: Failure) -> Error {
    match failure {
        Failure::Canceled => Error::Cancelled,
        Failure::NotFound => Error::WrongKey,
        Failure::AlreadyExists | Failure::Unusable => Error::Unsupported,
    }
}

/// The signer of wrap 1 over a key store.
pub(crate) struct KeyHello<K> {
    keys: K,
    name: String,
}

impl<K: KeyStore> Signer for KeyHello<K> {
    fn sign(&self, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
        self.keys.sign(&self.name, challenge).map_err(error_of)
    }
}

impl<K: KeyStore> Hello for KeyHello<K> {
    fn available(&self) -> bool {
        self.keys.supported()
    }

    fn prepare(&self) -> Result<(), Error> {
        match self.keys.exists(&self.name) {
            Ok(true) => Ok(()),
            Ok(false) => match self.keys.create(&self.name) {
                Ok(()) | Err(Failure::AlreadyExists) => Ok(()),
                Err(f) => Err(error_of(f)),
            },
            Err(f) => Err(error_of(f)),
        }
    }
}

/// The Windows Hello signer for the key `name` (`InovaCC.<App>.<Store>`, K-40).
pub fn windows_hello_named(name: &str) -> std::sync::Arc<dyn Hello> {
    std::sync::Arc::new(KeyHello { keys: winrt::Keys, name: name.to_owned() })
}

/// The Windows Hello signer of the vault, over the key [`super::labels::HELLO_KEY`].
pub fn windows_hello() -> std::sync::Arc<dyn Hello> {
    windows_hello_named(super::labels::HELLO_KEY)
}

mod winrt {
    use super::{Failure, KeyStore};
    use windows::core::HSTRING;
    use windows::Security::Credentials::{KeyCredential, KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus};
    use windows::Security::Cryptography::CryptographicBuffer;
    use zeroize::{Zeroize, Zeroizing};

    /// `KeyCredentialManager`, called plainly. The prompt is not tied to the app window: the `windows` crate has no
    /// `IKeyCredentialManagerInterop`, and the Hello prompt of the calendar confirm (`UserConsentVerifier`) is called plainly too.
    pub(super) struct Keys;

    /// The failure a status other than `Success` stands for.
    pub(super) fn failure(status: KeyCredentialStatus) -> Failure {
        if status == KeyCredentialStatus::NotFound {
            Failure::NotFound
        } else if status == KeyCredentialStatus::UserCanceled || status == KeyCredentialStatus::UserPrefersPassword {
            Failure::Canceled
        } else if status == KeyCredentialStatus::CredentialAlreadyExists {
            Failure::AlreadyExists
        } else {
            Failure::Unusable
        }
    }

    fn open(name: &str) -> Result<KeyCredential, Failure> {
        let found = KeyCredentialManager::OpenAsync(&HSTRING::from(name)).and_then(|op| op.join()).map_err(|_| Failure::Unusable)?;
        let status = found.Status().map_err(|_| Failure::Unusable)?;
        if status == KeyCredentialStatus::Success {
            found.Credential().map_err(|_| Failure::Unusable)
        } else {
            Err(failure(status))
        }
    }

    impl KeyStore for Keys {
        fn supported(&self) -> bool {
            KeyCredentialManager::IsSupportedAsync().and_then(|op| op.join()).unwrap_or(false)
        }

        fn exists(&self, name: &str) -> Result<bool, Failure> {
            match open(name) {
                Ok(_) => Ok(true),
                Err(Failure::NotFound) => Ok(false),
                Err(f) => Err(f),
            }
        }

        fn create(&self, name: &str) -> Result<(), Failure> {
            let made = KeyCredentialManager::RequestCreateAsync(&HSTRING::from(name), KeyCredentialCreationOption::FailIfExists)
                .and_then(|op| op.join())
                .map_err(|_| Failure::Unusable)?;
            let status = made.Status().map_err(|_| Failure::Unusable)?;
            if status == KeyCredentialStatus::Success {
                Ok(())
            } else {
                Err(failure(status))
            }
        }

        fn sign(&self, name: &str, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
            let credential = open(name)?;
            let data = CryptographicBuffer::CreateFromByteArray(challenge).map_err(|_| Failure::Unusable)?;
            let signed = credential.RequestSignAsync(&data).and_then(|op| op.join()).map_err(|_| Failure::Unusable)?;
            let status = signed.Status().map_err(|_| Failure::Unusable)?;
            if status != KeyCredentialStatus::Success {
                return Err(failure(status));
            }
            let buffer = signed.Result().map_err(|_| Failure::Unusable)?;
            let mut out = windows::core::Array::<u8>::new();
            CryptographicBuffer::CopyToByteArray(&buffer, &mut out).map_err(|_| Failure::Unusable)?;
            let copy = Zeroizing::new(out.to_vec());
            out.zeroize();
            Ok(copy)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn each_status_of_windows_is_the_failure_the_vault_acts_on() {
            assert_eq!(failure(KeyCredentialStatus::NotFound), Failure::NotFound);
            assert_eq!(failure(KeyCredentialStatus::UserCanceled), Failure::Canceled);
            assert_eq!(failure(KeyCredentialStatus::UserPrefersPassword), Failure::Canceled);
            assert_eq!(failure(KeyCredentialStatus::CredentialAlreadyExists), Failure::AlreadyExists);
            assert_eq!(failure(KeyCredentialStatus::SecurityDeviceLocked), Failure::Unusable);
            assert_eq!(failure(KeyCredentialStatus::UnknownError), Failure::Unusable);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A key store in memory that records what it was asked and fails as told.
    #[derive(Default)]
    struct Fake {
        supported: bool,
        exists: Mutex<bool>,
        exists_fails: Option<Failure>,
        create_fails: Option<Failure>,
        sign_fails: Option<Failure>,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Fake {
        fn note(&self, call: &'static str) {
            self.calls.lock().expect("test mutex").push(call);
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().expect("test mutex").clone()
        }
    }

    impl KeyStore for &Fake {
        fn supported(&self) -> bool {
            self.note("supported");
            self.supported
        }

        fn exists(&self, _name: &str) -> Result<bool, Failure> {
            self.note("exists");
            self.exists_fails.map_or_else(|| Ok(*self.exists.lock().expect("test mutex")), Err)
        }

        fn create(&self, _name: &str) -> Result<(), Failure> {
            self.note("create");
            if let Some(f) = self.create_fails {
                return Err(f);
            }
            *self.exists.lock().expect("test mutex") = true;
            Ok(())
        }

        fn sign(&self, _name: &str, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
            self.note("sign");
            if let Some(f) = self.sign_fails {
                return Err(f);
            }
            if !*self.exists.lock().expect("test mutex") {
                return Err(Failure::NotFound);
            }
            Ok(Zeroizing::new((0..64).map(|i| challenge[i % challenge.len()] ^ (i as u8).wrapping_mul(11)).collect()))
        }
    }

    fn hello(fake: &Fake) -> KeyHello<&Fake> {
        KeyHello { keys: fake, name: "InovaCC.Test.Vault".to_owned() }
    }

    #[test]
    fn every_failure_of_the_key_store_becomes_the_error_the_vault_acts_on() {
        assert_eq!(error_of(Failure::Canceled), Error::Cancelled);
        assert_eq!(error_of(Failure::NotFound), Error::WrongKey);
        assert_eq!(error_of(Failure::AlreadyExists), Error::Unsupported);
        assert_eq!(error_of(Failure::Unusable), Error::Unsupported);
    }

    #[test]
    fn a_signer_error_reaches_the_caller_as_that_error() {
        for (failure, error) in [(Failure::Canceled, Error::Cancelled), (Failure::Unusable, Error::Unsupported)] {
            let fake = Fake { supported: true, sign_fails: Some(failure), ..Fake::default() };
            assert_eq!(hello(&fake).sign(b"c").err(), Some(error));
        }
    }

    #[test]
    fn signing_never_makes_a_key_and_a_missing_key_reads_as_the_wrong_key() {
        let fake = Fake { supported: true, ..Fake::default() };
        assert_eq!(hello(&fake).sign(b"challenge").err(), Some(Error::WrongKey));
        assert_eq!(fake.calls(), ["sign"], "no create, no exists: sign only opens");
    }

    #[test]
    fn available_is_what_windows_says_and_asks_nothing_else() {
        for supported in [true, false] {
            let fake = Fake { supported, ..Fake::default() };
            assert_eq!(hello(&fake).available(), supported);
            assert_eq!(fake.calls(), ["supported"]);
        }
    }

    #[test]
    fn prepare_makes_the_key_once_and_leaves_an_existing_key_alone() {
        let fake = Fake { supported: true, ..Fake::default() };
        let signer = hello(&fake);
        assert_eq!(signer.prepare(), Ok(()));
        assert_eq!(signer.prepare(), Ok(()));
        assert_eq!(fake.calls(), ["exists", "create", "exists"]);
    }

    #[test]
    fn prepare_reports_a_dismissed_prompt_and_an_unusable_device_and_accepts_a_lost_race() {
        let cases = [
            (Fake { create_fails: Some(Failure::Canceled), ..Fake::default() }, Err(Error::Cancelled)),
            (Fake { create_fails: Some(Failure::Unusable), ..Fake::default() }, Err(Error::Unsupported)),
            (Fake { create_fails: Some(Failure::AlreadyExists), ..Fake::default() }, Ok(())),
            (Fake { exists_fails: Some(Failure::Unusable), ..Fake::default() }, Err(Error::Unsupported)),
        ];
        for (fake, expected) in cases {
            assert_eq!(hello(&fake).prepare(), expected);
        }
    }

    /// The vault over this signer, with the choice of wrap made by `finish_setup` (K-34, K-40).
    mod through_the_vault {
        use super::*;
        use crate::vault::error::VaultError;
        use crate::vault::store::{EnvelopeStore, MemoryStore};
        use crate::vault::vault::{Sealing, State, Vault};
        use safe::storage::vault::KdfChoice;
        use std::sync::Arc;

        /// The key store of the vault under test: owned, so the signer can be an `Arc<dyn Hello>`.
        struct Shared(Arc<Fake>);
        impl KeyStore for Shared {
            fn supported(&self) -> bool {
                (&*self.0).supported()
            }
            fn exists(&self, name: &str) -> Result<bool, Failure> {
                (&*self.0).exists(name)
            }
            fn create(&self, name: &str) -> Result<(), Failure> {
                (&*self.0).create(name)
            }
            fn sign(&self, name: &str, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
                (&*self.0).sign(name, challenge)
            }
        }

        fn vault_over(fake: &Arc<Fake>) -> (crate::vault::testdir::TempDir, Arc<MemoryStore>, Vault) {
            let dir = crate::vault::testdir::tempdir().expect("temp dir");
            let store = Arc::new(MemoryStore::default());
            let vault = Vault::with_kdf(store.clone(), &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 })
                .with_hello(Arc::new(KeyHello { keys: Shared(fake.clone()), name: "InovaCC.Test.Vault".to_owned() }));
            (dir, store, vault)
        }

        fn set_up(vault: &Vault) -> Result<(), VaultError> {
            let setup = vault.begin_setup().expect("begin");
            let words = setup.words();
            let typed = setup.positions().map(|p| words[p - 1].to_owned());
            vault.finish_setup(&setup, &typed)
        }

        #[test]
        fn a_supported_signer_makes_the_key_and_seals_with_wrap_1() {
            let fake = Arc::new(Fake { supported: true, ..Fake::default() });
            let (_dir, store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Ok(()));
            assert_eq!(vault.sealing(), Ok(Some(Sealing::Hello)));
            assert!(fake.calls().contains(&"create"));
            assert_eq!(store.read().expect("read").expect("stored").len(), masterkey::envelope::LEN_HELLO);
        }

        #[test]
        fn an_unsupported_signer_is_never_asked_for_a_key_and_the_setup_seals_with_wrap_0() {
            let fake = Arc::new(Fake { supported: false, ..Fake::default() });
            let (_dir, _store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Ok(()));
            assert_eq!(vault.sealing(), Ok(Some(Sealing::CurrentUser)));
            assert_eq!(fake.calls(), ["supported"], "no key made, no prompt");
        }

        #[test]
        fn a_dismissed_prompt_is_an_error_and_writes_nothing() {
            let fake = Arc::new(Fake { supported: true, create_fails: Some(Failure::Canceled), ..Fake::default() });
            let (_dir, store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Err(VaultError::Cancelled));
            assert!(store.read().expect("read").is_none());
            assert_eq!(vault.state(), Ok(State::NotSetUp));
        }

        #[test]
        fn an_unusable_device_falls_back_to_wrap_0() {
            let fake = Arc::new(Fake { supported: true, create_fails: Some(Failure::Unusable), ..Fake::default() });
            let (_dir, _store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Ok(()));
            assert_eq!(vault.sealing(), Ok(Some(Sealing::CurrentUser)));
        }

        #[test]
        fn the_background_reading_never_prompts_and_one_prompt_serves_the_session() {
            let fake = Arc::new(Fake { supported: true, ..Fake::default() });
            let (dir, store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Ok(()));
            let signs = |f: &Fake| f.calls().iter().filter(|c| **c == "sign").count();
            let after_setup = signs(&fake);
            assert_eq!(vault.state_quiet(), Ok(State::Ready));
            assert_eq!(vault.state(), Ok(State::Ready));
            assert_eq!(signs(&fake), after_setup, "the read-back of setup opened it; nothing signs again");
            // the next run of the application: the same envelope, nothing unsealed yet
            let restarted = Vault::with_kdf(store, &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 })
                .with_hello(Arc::new(KeyHello { keys: Shared(fake.clone()), name: "InovaCC.Test.Vault".to_owned() }));
            for _ in 0..3 {
                assert_eq!(restarted.state_quiet(), Ok(State::Locked));
            }
            assert_eq!(signs(&fake), after_setup, "a background reading never signs");
            assert_eq!(restarted.state(), Ok(State::Ready));
            assert_eq!(signs(&fake), after_setup + 1);
            assert_eq!(restarted.state_quiet(), Ok(State::Ready));
            assert_eq!(restarted.state(), Ok(State::Ready));
            assert_eq!(signs(&fake), after_setup + 1, "one prompt serves the session");
        }

        #[test]
        fn a_quiet_key_never_signs_and_is_given_once_a_person_s_act_has_opened_the_master() {
            let fake = Arc::new(Fake { supported: true, ..Fake::default() });
            let (dir, store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Ok(()));
            let signs = |f: &Fake| f.calls().iter().filter(|c| **c == "sign").count();
            let after_setup = signs(&fake);
            let restarted = Vault::with_kdf(store, &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 })
                .with_hello(Arc::new(KeyHello { keys: Shared(fake.clone()), name: "InovaCC.Test.Vault".to_owned() }));
            for _ in 0..3 {
                assert_eq!(restarted.subkey_quiet("jobs.form-outcome", 1).err(), Some(VaultError::WrongKey));
            }
            assert_eq!(signs(&fake), after_setup, "a quiet key never signs");
            assert!(restarted.subkey("jobs.form-outcome", 1).is_ok());
            assert_eq!(signs(&fake), after_setup + 1);
            assert_eq!(
                restarted.subkey_quiet("jobs.form-outcome", 1).ok().map(|k| *k),
                restarted.subkey("jobs.form-outcome", 1).ok().map(|k| *k)
            );
            assert_eq!(signs(&fake), after_setup + 1, "one prompt serves the session");
        }

        #[test]
        fn a_lost_hello_key_leaves_the_vault_locked_and_is_not_made_again_in_the_background() {
            let fake = Arc::new(Fake { supported: true, ..Fake::default() });
            let (dir, store, vault) = vault_over(&fake);
            assert_eq!(set_up(&vault), Ok(()));
            // the same envelope on a machine whose Hello holds no such key
            let lost = Arc::new(Fake { supported: true, ..Fake::default() });
            let again = Vault::with_kdf(store, &dir.path().join("casement.kdbx"), KdfChoice::AesKdf { rounds: 1 })
                .with_hello(Arc::new(KeyHello { keys: Shared(lost.clone()), name: "InovaCC.Test.Vault".to_owned() }));
            assert_eq!(again.state(), Ok(State::Locked));
            assert!(!lost.calls().contains(&"create"));
        }
    }
}
