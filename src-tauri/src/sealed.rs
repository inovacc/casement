//! One sealed record: `magic ‖ nonce (12) ‖ AES-256-GCM(plain)`, its additional data `prefix ‖ purpose ‖ id`.
//!
//! Casement's records carry [`MAGIC`] and [`PREFIX`], and the id of the file they are written to, so one sealed file
//! cannot be swapped for another of the same purpose. The key is a vault
//! subkey of the record's purpose (`vault::Vaults::subkey_quiet`); the nonce comes from the operating system's
//! generator, one per record, and a record is written once, never sealed again in place.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use rand::RngCore;
use zeroize::Zeroizing;

/// Casement's own records.
pub(crate) const MAGIC: &[u8; 4] = b"CSR1";
pub(crate) const PREFIX: &[u8] = b"casement/sealed/v1:";

pub(crate) const NONCE_LEN: usize = 12;
pub(crate) const TAG_LEN: usize = 16;

fn aad(prefix: &[u8], purpose: &str, id: &[u8]) -> Vec<u8> {
    [prefix, purpose.as_bytes(), b":", id].concat()
}

/// Seals `plain` as one of Casement's records of `purpose`, bound to `id`.
pub(crate) fn seal(key: &[u8; 32], purpose: &str, id: &str, plain: &[u8]) -> Option<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let body = cipher.encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: &aad(PREFIX, purpose, id.as_bytes()) }).ok()?;
    Some([MAGIC.as_slice(), &nonce, &body].concat())
}

/// The plain text of one of Casement's records, or `None` when it is not one or does not open under this key, purpose and id.
pub(crate) fn open(key: &[u8; 32], purpose: &str, id: &str, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let rest = sealed.strip_prefix(MAGIC.as_slice()).filter(|rest| rest.len() >= NONCE_LEN + TAG_LEN)?;
    let (nonce, body) = rest.split_at(NONCE_LEN);
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: &aad(PREFIX, purpose, id.as_bytes()) }).ok().map(Zeroizing::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [3; 32];

    #[test]
    fn a_record_opens_only_under_its_key_purpose_and_id_and_untouched() {
        let sealed = seal(&KEY, "lumi.peer-received", "01ABC", b"chat lines").unwrap();
        assert_eq!(open(&KEY, "lumi.peer-received", "01ABC", &sealed).as_deref().map(Vec::as_slice), Some(b"chat lines".as_slice()));
        assert!(open(&KEY, "lumi.peer-received", "01XYZ", &sealed).is_none(), "another file's id");
        assert!(open(&KEY, "jobs.employer", "01ABC", &sealed).is_none(), "another purpose");
        assert!(open(&[4; 32], "lumi.peer-received", "01ABC", &sealed).is_none(), "another key");
        for i in [0, 4, MAGIC.len() + NONCE_LEN, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(open(&KEY, "lumi.peer-received", "01ABC", &bad).is_none(), "byte {i} changed");
        }
    }

    #[test]
    fn two_seals_of_the_same_text_differ() {
        let a = seal(&KEY, "p", "i", b"same").unwrap();
        let b = seal(&KEY, "p", "i", b"same").unwrap();
        assert_ne!(a[MAGIC.len()..MAGIC.len() + NONCE_LEN], b[MAGIC.len()..MAGIC.len() + NONCE_LEN], "a fresh nonce each time");
    }
}
