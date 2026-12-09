//! What the companion keeps between runs: the certificate with its key, and the paired devices with the last address.
//!
//! Where: the Windows Credential Manager, through `credential.rs` (this application's one layer of `unsafe` calls to it), as the wiring guide's
//! `store.rs` does (`lumi/example/browser-host`). It is not a file of Casement's folders: a session token is a credential at rest, and the
//! operating system's store is where a credential rests. Two entries under one service name: `certificate` (the crate's own key-store blob) and
//! `devices` (JSON: the last address and port, and for each device its number, label, time and session token). A buffer that holds a token is
//! wiped when dropped and is never formatted, logged or written to a file. The store sits behind [`Vault`] so a test writes no entry.
//!
//! `forget` removes both entries: `/companion off` leaves nothing of the pairing at rest.

#[cfg(test)]
use std::collections::HashMap;
use std::net::SocketAddrV4;
use std::sync::{Arc, Mutex, PoisonError};

use lumi::companion::{Kept, KeyStore};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

/// The Credential Manager target prefix of every entry of the companion.
const SERVICE: &str = "InovaCC.Casement.Companion";
const CERTIFICATE: &str = "certificate";
const DEVICES: &str = "devices";

/// A protected store of named secrets.
pub trait Vault: Send + Sync {
    /// The bytes under `name`, or `None` when there is none.
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String>;
    /// Replaces the bytes under `name`.
    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Removes `name`; none is not an error.
    fn remove(&self, name: &str) -> Result<(), String>;
}

/// The Windows Credential Manager, one generic credential per name under [`SERVICE`].
pub struct Os;

impl Os {
    fn target(name: &str) -> String {
        format!("{SERVICE}.{name}")
    }
}

impl Vault for Os {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        crate::credential::os_read(&Self::target(name)).map_err(|e| e.to_string())
    }

    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        crate::credential::os_write(&Self::target(name), bytes).map_err(|e| e.to_string())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        crate::credential::os_delete(&Self::target(name)).map_err(|e| e.to_string())
    }
}

/// The store the application uses.
pub fn os_vault() -> Arc<dyn Vault> {
    Arc::new(Os)
}

/// A store in memory: the tests'.
#[cfg(test)]
#[derive(Default)]
pub struct Memory(Mutex<HashMap<String, Zeroizing<Vec<u8>>>>);

#[cfg(test)]
impl Memory {
    /// Whether nothing at all is held.
    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }
}

#[cfg(test)]
impl Vault for Memory {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner).get(name).cloned())
    }

    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(name.to_owned(), Zeroizing::new(bytes.to_vec()));
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(name);
        Ok(())
    }
}

/// The certificate's key store: the crate's blob in the `certificate` entry.
pub struct CertKeys(pub Arc<dyn Vault>);

impl KeyStore for CertKeys {
    fn read(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.get(CERTIFICATE)?.map(|b| b.to_vec()))
    }

    fn write(&self, bytes: &[u8]) -> Result<(), String> {
        self.0.put(CERTIFICATE, bytes)
    }
}

/// One device as written. The token is wiped when this is dropped.
#[derive(Serialize, Deserialize)]
struct Rec {
    id: u64,
    label: String,
    since: u64,
    token: String,
}

impl Drop for Rec {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    #[serde(default)]
    addr: Option<String>,
    #[serde(default)]
    devices: Vec<Rec>,
}

/// What a start finds kept.
#[derive(Default)]
pub struct Loaded {
    pub devices: Vec<Kept>,
    pub addr: Option<SocketAddrV4>,
}

/// The kept devices and the certificate.
pub struct Persist {
    vault: Arc<dyn Vault>,
    /// One read-modify-write at a time: the crate saves from its own threads.
    turn: Mutex<()>,
}

impl Persist {
    pub fn new(vault: Arc<dyn Vault>) -> Self {
        Self { vault, turn: Mutex::new(()) }
    }

    fn read(&self) -> Result<Saved, String> {
        let Some(bytes) = self.vault.get(DEVICES)? else { return Ok(Saved::default()) };
        serde_json::from_slice(&bytes).map_err(|_| "the kept devices could not be read".to_owned())
    }

    fn write(&self, saved: &Saved) -> Result<(), String> {
        let bytes = Zeroizing::new(serde_json::to_vec(saved).map_err(|_| "the devices could not be kept".to_owned())?);
        self.vault.put(DEVICES, &bytes)
    }

    /// What is kept. A damaged entry is an error here (the start then restores nothing and says so); the next save replaces it.
    pub fn load(&self) -> Result<Loaded, String> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let saved = self.read()?;
        let devices = saved
            .devices
            .iter()
            .map(|r| Kept { id: r.id, label: r.label.clone(), since_unix: r.since, token: Zeroizing::new(r.token.clone()) })
            .collect();
        Ok(Loaded { devices, addr: saved.addr.as_deref().and_then(|a| a.parse().ok()) })
    }

    /// The kept devices as the panel may list them: number and label, never a token.
    pub fn listing(&self) -> Vec<(u64, String)> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.read().map(|s| s.devices.iter().map(|r| (r.id, r.label.clone())).collect()).unwrap_or_default()
    }

    /// Remembers where the server listens, to bind it again at the next start.
    pub fn save_addr(&self, addr: SocketAddrV4) -> Result<(), String> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut saved = self.read().unwrap_or_default();
        saved.addr = Some(addr.to_string());
        self.write(&saved)
    }

    /// Replaces the kept devices with `devices`, keeping the address.
    pub fn save(&self, devices: &[Kept]) -> Result<(), String> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut saved = self.read().unwrap_or_default();
        saved.devices =
            devices.iter().map(|d| Rec { id: d.id, label: d.label.clone(), since: d.since_unix, token: d.token.to_string() }).collect();
        self.write(&saved)
    }

    /// Forgets the pairing: the devices with their tokens, the address and the certificate. Nothing of it rests in the store afterwards; how many
    /// devices there were. Nothing kept is not an error.
    pub fn forget(&self) -> Result<usize, String> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let count = self.read().map(|s| s.devices.len()).unwrap_or(0);
        self.vault.remove(DEVICES)?;
        self.vault.remove(CERTIFICATE)?;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn remembered(id: u64, token: &str) -> Kept {
        Kept { id, label: "Android · Chrome".into(), since_unix: 100, token: Zeroizing::new(token.to_owned()) }
    }

    fn persist() -> (Persist, Arc<Memory>) {
        let vault = Arc::new(Memory::default());
        (Persist::new(vault.clone()), vault)
    }

    #[test]
    fn devices_and_the_address_come_back_as_they_were_kept() {
        let (p, _) = persist();
        assert!(p.load().unwrap().devices.is_empty());
        p.save(&[remembered(1, "t1"), remembered(2, "t2")]).unwrap();
        p.save_addr(SocketAddrV4::new(Ipv4Addr::new(192, 168, 0, 9), 41_000)).unwrap();
        p.save(&[remembered(2, "t2")]).unwrap();
        let loaded = p.load().unwrap();
        assert_eq!(loaded.devices.iter().map(|k| (k.id, k.since_unix)).collect::<Vec<_>>(), vec![(2, 100)]);
        assert_eq!(loaded.addr, Some(SocketAddrV4::new(Ipv4Addr::new(192, 168, 0, 9), 41_000)));
        assert_eq!(p.listing(), vec![(2, "Android · Chrome".to_owned())]);
    }

    #[test]
    fn forget_removes_the_devices_the_address_and_the_certificate_and_says_how_many() {
        let (p, vault) = persist();
        p.save(&[remembered(1, "t1"), remembered(2, "t2")]).unwrap();
        p.save_addr(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 5)).unwrap();
        CertKeys(vault.clone()).write(b"blob").unwrap();
        assert_eq!(p.forget().unwrap(), 2);
        assert!(vault.get(DEVICES).unwrap().is_none() && vault.get(CERTIFICATE).unwrap().is_none(), "nothing rests in the store");
        assert_eq!(p.forget().unwrap(), 0, "nothing kept is not an error");
        assert!(p.load().unwrap().devices.is_empty());
    }

    #[test]
    fn a_damaged_entry_is_an_error_to_load_and_is_replaced_by_the_next_save() {
        let (p, vault) = persist();
        vault.put(DEVICES, b"not json").unwrap();
        assert_eq!(p.load().err().as_deref(), Some("the kept devices could not be read"));
        assert!(p.listing().is_empty());
        p.save(&[remembered(1, "t1")]).unwrap();
        assert_eq!(p.load().unwrap().devices.len(), 1);
    }

    #[test]
    fn the_certificate_goes_to_its_own_entry_through_the_crates_key_store() {
        let (_, vault) = persist();
        let keys = CertKeys(vault.clone());
        assert_eq!(keys.read().unwrap(), None);
        keys.write(b"blob").unwrap();
        assert_eq!(keys.read().unwrap(), Some(b"blob".to_vec()));
        assert!(vault.get(DEVICES).unwrap().is_none(), "the devices entry is another one");
    }

    #[test]
    fn an_entry_name_stays_under_the_companions_own_target() {
        assert_eq!(Os::target(DEVICES), "InovaCC.Casement.Companion.devices");
    }
}
