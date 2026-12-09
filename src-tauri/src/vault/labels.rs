//! Every label and target name the vault uses, in one place (K-15; the table is the earlier application's `docs/KEYS.md`). A label is never edited: a
//! change is a new version constant (K-13). Ported from the earlier application `crates/vault/src/labels.rs` with this application's names.

/// The application name in every label (`inovacc.<app>.<purpose>.v<N>`).
pub const APP: &str = "casement";
/// The purpose of the KDBX key: label `inovacc.casement.vault.v1`.
pub const PURPOSE_VAULT: &str = "vault";
/// Its version.
pub const VERSION_VAULT: u32 = 1;
/// The Credential Manager target of the master's envelope (K-22): `InovaCC.<App>.<Store>.Master`.
pub const ENVELOPE_TARGET: &str = "InovaCC.Casement.Vault.Master";
/// The name of the Windows Hello key that would sign for wrap 1 (K-40): `InovaCC.<App>.<Store>`. This application's own vault is never
/// sealed with Hello (wrap 0 only, see `vault.rs` `finish_setup`), so nothing creates this key; the name is kept so that the label table
/// stays complete.
pub const HELLO_KEY: &str = "InovaCC.Casement.Vault";
