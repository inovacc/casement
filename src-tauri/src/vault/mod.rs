//! This application's own password vault, and the copy into it of the vaults a person configured as sources.
//!
//! The vault is a KDBX4 file of `safe`, keyed by a subkey of the `masterkey` chain, the master in one Credential Manager envelope, with
//! this application's names: label `inovacc.casement.vault.v1`, envelope target `InovaCC.Casement.Vault.Master`, file
//! `<app local data>/vault/casement.kdbx`. `labels`, `error`, `secret`, `store`, `hello` and `vault` keep the structure, doc comments and
//! K-numbered rule references of an earlier application of the same author; where one deviates it says so where it sits. `donor.rs`,
//! `transfer.rs` and `recovery.rs` are new.
//!
//! The vault is made at the first start WITHOUT any prompt, sealed as wrap 0 (the master in the Credential Manager envelope, readable by
//! this Windows user), as a source does when the person has not chosen Windows Hello (`Vault::finish_setup`, no signer given). Making it
//! necessarily produces the 24 recovery words (the master is derived from them: `Phrase::master`, K-1). There is no setup screen, so
//! nobody can be asked to write them down. Operator's decision of 2026-11-21 (the application is in development): `recovery.rs` SAVES them
//! in `<Documents>\Casement\casement-recovery-words.txt` when the vault is made, and the application verifies that file against the vault
//! by itself at each start (`recovery::check`), with no typing. The words never reach a log, a `Debug`, an error text or an event. They
//! also stay in memory in a wipe-on-drop `Setup` until `vault_recovery_words_once` hands them to the `main` webview a single time and
//! drops them; Home offers that only when the document is missing.
//!
//! What is copied into the vault, from where and to which group is DATA: a `VaultTransfer` row (`transfer.rs`) of
//! `<app local data>/vault/transfers.json`, which the person writes (no source is built in), and, for a password-keyed store opened with
//! DPAPI, the folder given to `/vault import <path-to-folder>` with its settings in `dpapi-vault.json` beside that file.
//!
//! Nothing here reaches a webview but counts and outcome words (`vault_status`), the recovery check's two words and, once, the words.
//!
//! `unsafe` exists in `credential.rs` only, the one Credential Manager layer; the vault's store (`store.rs`) calls it with its own target.
//!
//! The vault keeps the whole public surface of that earlier application (`put`, `get`, `sites`, `list`, `resolve`, `subkey`, the quiet reads and so on) although
//! this slice uses a part of it, so the dead-code lint is off for the module.
#![allow(dead_code)]

mod donor;
mod error;
pub(crate) mod fill;
mod from_chat;
mod hello;
mod labels;
mod recovery;
mod secret;
mod store;
/// The label of the vault's secret form window (`vault-form.html`, `src/vault-form.ts`, capability `vault-form.json`).
pub(crate) const FORM: &str = "vault-form";

/// Opens the secret form for `site` and `field` (`replace` makes the entry read-only in the form). A form already open is closed
/// first, so one is open at a time. No value is in the address: only the entry's id, the field's id and the mode.
pub(crate) fn open_form(app: &AppHandle, site: &str, field: &str, replace: bool) -> Result<(), String> {
    if let Some(old) = app.get_webview_window(FORM) {
        let _ = old.destroy();
    }
    let enc = |s: &str| {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    let url = format!("vault-form.html?site={}&field={}&mode={}", enc(site), enc(field), if replace { "replace" } else { "add" });
    owned(app, tauri::WebviewWindowBuilder::new(app, FORM, tauri::WebviewUrl::App(url.into())))?
        .additional_browser_args(crate::engine_args::ENGINE_ARGS)
        .title("Vault")
        .inner_size(420.0, 380.0)
        .resizable(false)
        .focused(true)
        .build()
        .map(|_| ())
        .map_err(|e| format!("The vault's form could not be opened: {e}"))
}

/// The vault's windows belong to Casement's main window (a Windows owned window): above Casement only, hidden while it is minimized,
/// closed with it. Never topmost over the desktop (operator, 2026-11-26: the notice floated over another application with Casement minimized).
fn owned<'a>(
    app: &'a AppHandle,
    builder: tauri::WebviewWindowBuilder<'a, tauri::Wry, AppHandle>,
) -> Result<tauri::WebviewWindowBuilder<'a, tauri::Wry, AppHandle>, String> {
    // The main window holds several webviews (`add_child`), so it is a `Window` and not a `WebviewWindow`: `get_webview_window("main")`
    // answers None (found 2026-11-27: `/vault add` answered "Casement's main window is missing."). It is owned through its HWND.
    let main = app.get_window("main").ok_or("Casement's main window is missing.")?;
    let hwnd = main.hwnd().map_err(|e| format!("The vault's window could not be attached to Casement: {e}"))?;
    Ok(builder.owner_raw(hwnd))
}

/// What the form may write: an entry id and a field id the vault accepts, and a value that is not empty. Taken only from the form's
/// own webview, so neither the panel, nor a page, nor the model can write through it.
pub(crate) fn form_input(label: &str, site: &str, field: &str, value: &str) -> Result<(), String> {
    if label != FORM {
        return Err("The vault takes a value only from its own form.".to_owned());
    }
    let id =
        |s: &str| !s.is_empty() && s.len() <= 48 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_:.".contains(&b));
    if !id(site) || !id(field) {
        return Err("The entry and the field are lower-case letters, digits and - _ : . (up to 48).".to_owned());
    }
    if value.is_empty() {
        return Err("The value is empty: nothing was saved.".to_owned());
    }
    Ok(())
}

/// The form's save: the value goes to the vault and nowhere else (not to a log, the panel or the model); the answer names the entry
/// and the field, never the value.
#[tauri::command]
pub(crate) async fn vault_form_save(
    webview: tauri::Webview,
    app: AppHandle,
    site: String,
    field: String,
    value: String,
) -> Result<String, String> {
    form_input(webview.label(), &site, &field, &value)?;
    let secret = Secret::new(value);
    tauri::async_runtime::spawn_blocking(move || {
        let vaults = app.state::<Vaults>();
        let vault = vaults.vault.as_ref().ok_or("The vault is not available on this computer.")?;
        vault.put(&site, &field, &secret).map_err(|e| format!("Nothing was saved: {e}"))?;
        fill::forget();
        Ok(format!("Saved in the vault: {site} · {field}."))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The login form inside Lumi's panel (B-vault-form-in-lumi, specs LIB-72, spec/10 R-10.56..R-10.58): `/vault add <site>` draws it,
/// the person types the user name and the password, and this saves both under `site:<domain>`, the entry the sign-in fill reads.
/// Only the panel's webview may call it; the values go to the vault and nowhere else, and the answer names only the entry.
#[tauri::command]
pub(crate) async fn vault_login_save(
    webview: tauri::Webview,
    app: AppHandle,
    site: String,
    username: String,
    password: String,
) -> Result<String, String> {
    if webview.label() != "lumi" {
        return Err("The vault takes a login only from Lumi's form.".to_owned());
    }
    let entry = crate::companion::login_entry(&site).ok_or("Write the page: the address of the site.")?;
    if password.is_empty() {
        return Err("The password is empty: nothing was saved.".to_owned());
    }
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Vaults>().put_login(&entry, &username, &password).map_err(|e| format!("Nothing was saved: {e}"))?;
        Ok(format!("Saved in the vault: {entry} (user name and password)."))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The fields of a bank's entry, in the order the form asks them: the agency and the account are required, the password's digits
/// and the verification key are kept when typed.
pub(crate) const BANK_FIELDS: [&str; 4] = ["agency", "account", "password", "verification"];

/// The vault entry of a banking application: `site:<profile>`, so a bank's Open Finance page, which shares the personal
/// account's session, shares its entry, and the company account (PJ) has its own. None for any other application.
pub(crate) fn bank_entry(app_id: &str) -> Option<String> {
    crate::apps::find(app_id).filter(|a| a.category == "banking").map(|a| format!("site:{}", a.profile))
}

/// What the bank form may keep: each typed value with its field, in [`BANK_FIELDS`]' order, the empty optional ones left out.
/// The agency and the account are required, and no value is longer than 64 bytes or holds a control character.
pub(crate) fn bank_fields(values: [&str; 4]) -> Result<Vec<(&'static str, &str)>, String> {
    if values[0].trim().is_empty() || values[1].trim().is_empty() {
        return Err("Write the agency and the account: nothing was saved.".to_owned());
    }
    if values.iter().any(|v| v.len() > 64 || v.chars().any(char::is_control)) {
        return Err("A value is too long or holds a control character: nothing was saved.".to_owned());
    }
    Ok(BANK_FIELDS.into_iter().zip(values).filter(|(_, v)| !v.is_empty()).collect())
}

/// The bank form inside Lumi's panel (operator, 2026-12-02): agency, account, the password's digits and the verification key
/// of one banking application, kept as one entry. Only the panel's webview may call it; the values go to the vault and nowhere
/// else, and the answer names the entry and how many fields it holds, never a value.
#[tauri::command]
pub(crate) async fn vault_bank_save(
    webview: tauri::Webview,
    app: AppHandle,
    bank: String,
    agency: String,
    account: String,
    digits: String,
    verification: String,
) -> Result<String, String> {
    if webview.label() != "lumi" {
        return Err("The vault takes a bank's access only from Lumi's form.".to_owned());
    }
    let entry = bank_entry(&bank).ok_or("That is not one of Casement's banking applications.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let (agency, account) = (agency.trim().to_owned(), account.trim().to_owned());
        let kept = bank_fields([&agency, &account, &digits, &verification])?;
        let secrets: Vec<(&str, Secret)> = kept.iter().map(|(f, v)| (*f, Secret::new((*v).to_owned()))).collect();
        let fields: Vec<(&str, &Secret)> = secrets.iter().map(|(f, s)| (*f, s)).collect();
        let vaults = app.state::<Vaults>();
        let vault = vaults.vault.as_ref().ok_or("The vault is not available on this computer.")?;
        vault.put_entry(&entry, &fields).map_err(|e| format!("Nothing was saved: {e}"))?;
        fill::forget();
        Ok(format!("Saved in the vault: {entry} ({} fields).", fields.len()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `/vault` and `/cofre` (spec/26 R-13.38, R-10.64; specs H-193): the vault's entries by group, name, type and date, never a value;
/// `find <words>` narrows them; `remove <n>` says what it would delete and `remove <n> confirm` deletes it. The command takes no
/// secret and its answer shows none. `add` and `replace` open the secret form, its own window, where the value is typed (B-79).
#[tauri::command]
pub(crate) async fn vault_run(app: AppHandle, args: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let vaults = app.state::<Vaults>();
        let vault = vaults.vault.as_ref().ok_or("The vault is not available on this computer.")?;
        let rows = vault.catalogue().map_err(|e| format!("The vault could not be read: {e}"))?;
        let args = args.as_deref().unwrap_or("").trim();
        if let Some(rest) = args.strip_prefix("from-chat") {
            return Ok(from_chat::run(&app, rest.trim()));
        }
        if let Some(found) = draft_target(&rows, args) {
            let (entry, fields) = match found {
                Ok(pair) => pair,
                Err(text) => return Ok(text),
            };
            let names: Vec<&str> = fields.iter().map(String::as_str).collect();
            vault.draft(&entry, &names).map_err(|e| format!("Nothing was made: {e}"))?;
            fill::forget();
            let page = entry.trim_start_matches("site:");
            return Ok(format!(
                "Made in the vault: {entry}, to complete: {}. Its values are made up and go to no page. /vault add {page} opens the form where the \
                 person writes them; /vault replace <n> <field> changes one.",
                names.join(", ")
            ));
        }
        if let Some(found) = rename_target(&rows, args) {
            let (row, to) = match found {
                Ok(pair) => pair,
                Err(text) => return Ok(text),
            };
            // The values move inside the vault: read from the old entry, written under the new one, the old one removed only
            // after the new one is saved. None of them reaches the answer, a log or the panel.
            let (username, password) = vault.login_of(row).map_err(|e| format!("Nothing was renamed: {e}"))?;
            let mut fields: Vec<(&str, &Secret)> = Vec::new();
            if let Some(u) = username.as_ref() {
                fields.push(("username", u));
            }
            fields.push(("password", &password));
            vault.put_entry(&to, &fields).map_err(|e| format!("Nothing was renamed: {e}"))?;
            vault.remove_listed(row).map_err(|e| format!("{to} was saved, but {} could not be removed: {e}", row.name))?;
            fill::forget();
            return Ok(format!("Renamed: {} is now {to} (user name and password kept).", row.name));
        }
        let text = answer(
            &rows,
            args,
            |row| {
                if is_lock_entry(row) {
                    return Err(LOCK_ENTRY_KEPT.to_owned());
                }
                vault.remove_listed(row).map_err(|e| e.to_string()).inspect(|()| fill::forget())
            },
            |site, field, replace| open_form(&app, site, field, replace),
            |row| fill::open_target(&app, row),
        );
        Ok(text)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `/vault draft <site> [<field> ...]` (operator, 2026-12-31, BACKLOG B-160: "pongas una seña mock … que yo la voy a cambiar"): `None` when
/// `args` is not a draft; otherwise the new entry and its fields, or the answer that says why not. The line takes the names of the fields
/// and no value: a name starts with a letter, so an identity number typed there is refused.
pub(crate) fn draft_target(rows: &[vault::Listed], args: &str) -> Option<Result<(String, Vec<String>), String>> {
    let mut words = args.split_whitespace();
    if !matches!(words.next(), Some("draft" | "borrador")) {
        return None;
    }
    let Some(site) = words.next() else {
        return Some(Err("Usage: /vault draft <site> [<field> ...]. No value goes in the line.".to_owned()));
    };
    let bank = bank_entry(site);
    let known = site.contains('.') || crate::apps::find(site).is_some();
    let Some(entry) = bank.clone().or_else(|| crate::companion::login_entry(site)).filter(|_| known) else {
        return Some(Err("Write the page: the address of the site, or the name of an application.".to_owned()));
    };
    if let Some(row) = rows.iter().find(|r| r.name == entry) {
        return Some(Err(format!("{entry} is already in the vault ({}). Nothing was changed.", row.group)));
    }
    let mut fields: Vec<String> = words.map(str::to_owned).collect();
    if fields.is_empty() {
        let usual: &[&str] = if bank.is_some() { &BANK_FIELDS } else { &["username", "password"] };
        fields = usual.iter().map(|f| (*f).to_owned()).collect();
    }
    let named = |f: &String| {
        f.starts_with(|c: char| c.is_ascii_lowercase())
            && f.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
    };
    if !fields.iter().all(named) {
        return Some(Err(
            "The name of a field starts with a letter and has lower-case letters, digits, - and _. No value goes in the line.".to_owned(),
        ));
    }
    Some(Ok((entry, fields)))
}

/// `/vault rename <n> <site>` (operator, 2026-11-27: the PicPay Empresas login was saved for `portal-empresas.picpay.com` and its
/// sign-in runs on `sellerdash.picpay.com`; "la dirección lo consigue, actualízalo"): `None` when `args` is not a rename; otherwise
/// the entry and its new name `site:<domain>`, or the answer that says why not. Only a login of the person's own (`sites`) moves.
pub(crate) fn rename_target<'a>(rows: &'a [vault::Listed], args: &str) -> Option<Result<(&'a vault::Listed, String), String>> {
    let words: Vec<&str> = args.split_whitespace().collect();
    let (n, site) = match words.as_slice() {
        ["rename" | "renombrar", n, site] => (*n, *site),
        ["rename" | "renombrar", ..] => return Some(Err("Usage: /vault rename <n> <site>, n from /vault.".to_owned())),
        _ => return None,
    };
    let Some(row) = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| rows.get(i)) else {
        return Some(Err(format!("There is no entry {n}: the vault lists {} (see /vault).", rows.len())));
    };
    if is_lock_entry(row) {
        return Some(Err(LOCK_ENTRY_KEPT.to_owned()));
    }
    if row.group != "sites" {
        return Some(Err(format!("{} came from {} and is kept as it arrived; only your own logins are renamed.", row.name, row.group)));
    }
    let Some(to) = crate::companion::login_entry(site) else {
        return Some(Err("Write the new page: the address of the site.".to_owned()));
    };
    if to == row.name {
        return Some(Err(format!("{} already has that name.", row.name)));
    }
    if rows.iter().any(|r| r.name == to && r.group == row.group) {
        return Some(Err(format!("{to} already exists in the vault; nothing was renamed.")));
    }
    Some(Ok((row, to)))
}

/// The entry that holds the PIN lock's verifier (`lock.rs`) is changed only by `/lock pin`: removing it would unlock nothing and lose the
/// way in, and a verifier of a Lumi turn's choosing would be a PIN of its own.
fn is_lock_entry(row: &vault::Listed) -> bool {
    row.name == crate::lock::SITE
}

/// What `/vault remove`, `rename` and `replace` answer for the lock's entry.
const LOCK_ENTRY_KEPT: &str =
    "That entry holds the PIN lock's verifier and is changed only with /lock pin (and removed with /lock pin off).";

/// The day of a Unix time, UTC.
fn day(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map_or_else(|| "?".to_owned(), |d| d.format("%Y-%m-%d").to_string())
}

fn line(n: usize, r: &vault::Listed) -> String {
    let group = if r.group.is_empty() { "(root)" } else { &r.group };
    let left = if r.to_complete.is_empty() { String::new() } else { format!(" · to complete: {}", r.to_complete.join(", ")) };
    format!("{n}. {} · {group} · {} · {}{left}", r.name, r.kind, day(r.modified))
}

/// The answer of `/vault <args>` over `rows`; `remove` runs only on `confirm`.
pub(crate) fn answer(
    rows: &[vault::Listed],
    args: &str,
    remove: impl FnOnce(&vault::Listed) -> Result<(), String>,
    open: impl FnOnce(&str, &str, bool) -> Result<(), String>,
    use_entry: impl FnOnce(&vault::Listed) -> Result<String, String>,
) -> String {
    let words: Vec<&str> = args.split_whitespace().collect();
    match words.as_slice() {
        [] | ["list"] => list(rows.iter().enumerate(), rows.len(), "in the vault"),
        ["find" | "buscar", rest @ ..] if !rest.is_empty() => {
            let needle = rest.join(" ").to_lowercase();
            let hits: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.name.to_lowercase().contains(&needle) || r.group.to_lowercase().contains(&needle))
                .collect();
            let n = hits.len();
            list(hits.into_iter(), n, &format!("match \"{needle}\""))
        }
        ["remove" | "delete" | "eliminar", n, rest @ ..] => {
            let Some(row) = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| rows.get(i)) else {
                return format!("There is no entry {n}: the vault lists {} (see /vault).", rows.len());
            };
            if rest != ["confirm"] {
                return format!(
                    "This would delete {}. It cannot be undone. To delete it, type /vault remove {n} confirm",
                    line(n.parse().unwrap_or(0), row)
                );
            }
            match remove(row) {
                Ok(()) => format!("Deleted: {} · {}.", row.name, if row.group.is_empty() { "(root)" } else { &row.group }),
                Err(e) => format!("Nothing was deleted: {e}"),
            }
        }
        ["add" | "añadir", site, rest @ ..] if rest.len() <= 1 => {
            let field = rest.first().copied().unwrap_or("password");
            match open(site, field, false) {
                Ok(()) => format!(
                    "The vault's form is open in its own window for {site} · {field}. Type the value there: it goes to the vault and never \
                     through Lumi, the model or a log."
                ),
                Err(e) => e,
            }
        }
        ["replace" | "reemplazar", n, rest @ ..] if rest.len() <= 1 => {
            let Some(row) = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| rows.get(i)) else {
                return format!("There is no entry {n}: the vault lists {} (see /vault).", rows.len());
            };
            if is_lock_entry(row) {
                return LOCK_ENTRY_KEPT.to_owned();
            }
            if row.group != "sites" {
                return format!(
                    "{} came from {} and is kept as it arrived; replacing it there is not built. To keep a new value of your own, use \
                     /vault add <entry> [field].",
                    row.name, row.group
                );
            }
            let field = rest.first().copied().unwrap_or("password");
            match open(&row.name, field, true) {
                Ok(()) => format!("The vault's form is open in its own window to replace {} · {field}.", row.name),
                Err(e) => e,
            }
        }
        ["use" | "usar", n] => {
            let Some(row) = n.parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| rows.get(i)) else {
                return format!("There is no entry {n}: the vault lists {} (see /vault).", rows.len());
            };
            use_entry(row).unwrap_or_else(|e| e)
        }
        _ => "Usage: /vault [find <words> | use <n> | add <entry> [field] | draft <site> [<field> ...] | replace <n> [field] | remove <n> [confirm]]".to_owned(),
    }
}

fn list<'a>(rows: impl Iterator<Item = (usize, &'a vault::Listed)>, count: usize, what: &str) -> String {
    if count == 0 {
        return format!(
            "No entry {what}. To add one: /vault add <site> (a form opens in the panel; the values are typed there, never in the chat)."
        );
    }
    let noun = if count == 1 { "entry" } else { "entries" };
    let mut out = vec![format!("{count} {noun} {what} (name · group · type · changed; never a value):")];
    out.extend(rows.map(|(i, r)| line(i + 1, r)));
    out.join("\n")
}

#[cfg(test)]
mod testdir;
mod transfer;
#[allow(clippy::module_inception)]
mod vault;

pub use error::VaultError;
pub use labels::ENVELOPE_TARGET;
pub use secret::Secret;
pub use store::CredentialManager;
pub use vault::{Setup, State, Vault};

use donor::{Mode, VaultImport};
use recovery::RecoveryCheck;
use serde::{Serialize, Serializer};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tauri::{AppHandle, Manager, State as TauriState};
use transfer::{Row, VaultTransfer};
use zeroize::Zeroizing;

/// What the panel and Home may know about the vault: whether it is there, how many entries it holds (the marker entries do not count),
/// what happened to each transfer, and whether the recovery document opens it. Counts and outcome words only: no title, no user name, no
/// value, no word of the phrase.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Status {
    pub present: bool,
    pub entries: usize,
    pub imports: Vec<VaultImport>,
    /// `{ document: found | missing | unreadable, matches: true | false | null }`.
    pub recovery: RecoveryCheck,
    /// Message M-4 (`docs/designs/stored-identity.md`) when the vault's file is here and the key that opens it is not; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<&'static str>,
}

/// Message M-4: the vault's file is here, the key that opens it is not. Home's vault line says it; nothing was written.
pub(crate) const LOCKED: &str =
    "The vault is locked: its file is here, but the key that opens it is not in this Windows account. Nothing was changed.";

/// The vault and what the start did, kept in the managed state. Shared by the commands.
pub(crate) struct Vaults {
    /// The vault; `None` when its folder could not be found, or it could not be made or opened.
    vault: Option<Arc<Vault>>,
    /// `%LOCALAPPDATA%`, which the paths of `transfers.json` may name.
    local: Option<PathBuf>,
    /// The person's Documents folder, where the recovery document is.
    documents: Option<PathBuf>,
    /// `<app local data>/vault/transfers.json`.
    transfers_file: Option<PathBuf>,
    /// The rows as last read.
    rows: Mutex<Vec<Row>>,
    status: Mutex<Status>,
}

/// The 24 words of the vault made at this start, until the one command that hands them out. `None` when the vault already existed (its
/// words were shown, or not, at the start that made it) or after the words were handed out.
pub(crate) struct RecoveryWords(Mutex<Option<Setup>>);

/// The words as one answer to the `main` webview. Serialised as a list of strings and wiped when dropped, which is right after the
/// serialisation; the JSON buffer the framework builds is not under this crate's control (K-63).
pub(crate) struct Words(Vec<Zeroizing<String>>);

impl Serialize for Words {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|w| w.as_str()))
    }
}

/// One row of the transfer table for the webview: names, paths, labels, targets and the group; no secret exists in a row.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TransferView {
    pub name: String,
    /// `false` for a row that did not parse; the rest is then empty.
    pub readable: bool,
    pub transfer: Option<VaultTransfer>,
    pub source_label: Option<String>,
    pub dest_label: Option<String>,
}

/// An error as one word for the webview, never a value.
fn word(e: &VaultError) -> String {
    format!("vault.{}", donor::kind(e))
}

/// M-4 when making the vault was refused because its file is here and the key that opens it is not; nothing otherwise.
fn locked_message(e: &VaultError, kdbx: &Path) -> Option<&'static str> {
    // A file that cannot be asked counts as there: the message never says less than the refusal did.
    (matches!(e, VaultError::WrongKey | VaultError::Corrupted) && !matches!(kdbx.try_exists(), Ok(false))).then_some(LOCKED)
}

/// `<app local data>/vault/casement.kdbx`.
fn file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("vault").join("casement.kdbx"))
}

/// `<app local data>/vault/credential-transfers.json`: the optional list of Credential Manager sources for the platform credential
/// (`credential.rs`), beside the vault's own `transfers.json`.
pub(crate) fn credential_transfers_file(app: &AppHandle) -> Option<PathBuf> {
    file(app).ok().map(|kdbx| kdbx.with_file_name("credential-transfers.json"))
}

/// Makes the vault when it does not exist, with nobody present. `Some(setup)` carries the words of a vault made now.
///
/// The words are saved to the Documents folder BEFORE the vault is made (`recovery::save`), so a vault never exists whose words are only in
/// memory when the folder could be written. When the folder cannot be written the vault is still made and the words stay available through
/// the once-only command; the check then answers `missing` ("not saved"). When making the vault fails after the document was written, the
/// document (this call's own new file) is removed again.
fn ensure(vault: &Vault, documents: Option<&Path>) -> Result<Option<Setup>, VaultError> {
    match vault.state()? {
        State::Ready => Ok(None),
        State::Locked => Err(VaultError::WrongKey),
        State::NotSetUp => {
            let setup = vault.begin_setup()?;
            let saved = documents.and_then(|d| match recovery::save(d, &vault.file(), &setup) {
                Ok(path) => Some(path),
                Err(e) => {
                    // The kind only: never a path's content, never a word.
                    eprintln!("casement: the recovery words were not saved ({:?})", e.kind());
                    None
                }
            });
            match vault.finish_setup_unattended(&setup) {
                Ok(()) => Ok(Some(setup)),
                Err(e) => {
                    if let Some(path) = saved {
                        let _ = std::fs::remove_file(path);
                    }
                    Err(e)
                }
            }
        }
    }
}

/// Start-up, after the profile import: makes this application's vault when there is none (saving its recovery words), then runs each row
/// of the transfer table without a prompt (`donor::import_all`), then checks the recovery document. Never fails the start: a problem is the
/// status's outcome.
pub(crate) fn start(app: &AppHandle) -> (Vaults, RecoveryWords) {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let documents = app.path().document_dir().ok();
    let unavailable = |why: String, message: Option<&'static str>| {
        // The names of the four default rows stand for the table, which is not read when the vault is not there.
        let imports = transfer::default_transfers(local.as_deref().unwrap_or(Path::new("")), Path::new(""))
            .into_iter()
            .map(|t| VaultImport { source: t.name, outcome: "failed", entries: 0, detail: Some(format!("own vault unavailable ({why})")) })
            .collect();
        (
            Vaults {
                vault: None,
                local: local.clone(),
                documents: documents.clone(),
                transfers_file: None,
                rows: Mutex::new(Vec::new()),
                status: Mutex::new(Status { present: false, entries: 0, imports, recovery: RecoveryCheck::missing(), message }),
            },
            RecoveryWords(Mutex::new(None)),
        )
    };
    let kdbx = match file(app) {
        Ok(kdbx) => kdbx,
        Err(_) => return unavailable("no data folder".to_owned(), None),
    };
    let vault = Vault::new(Arc::new(CredentialManager::new(ENVELOPE_TARGET)), &kdbx);
    let words = match ensure(&vault, documents.as_deref()) {
        Ok(words) => words,
        Err(e) => return unavailable(word(&e), locked_message(&e, &kdbx)),
    };
    let transfers_file = kdbx.with_file_name("transfers.json");
    let rows = match &local {
        Some(local) => transfer::load(&transfers_file, local, &kdbx),
        // Without `%LOCALAPPDATA%` the default rows have relative paths, which `donor::import_one` reports as `no-donor`.
        None => transfer::default_transfers(Path::new(""), &kdbx).into_iter().map(Row::Ready).collect(),
    };
    let imports = donor::import_all(&vault, &rows);
    let entries = vault.imports_state().map(|(_, total)| total).unwrap_or(0);
    let recovery = recovery::check(documents.as_deref(), &vault);
    let status = Status { present: true, entries, imports, recovery, message: None };
    (
        Vaults {
            vault: Some(Arc::new(vault)),
            local,
            documents,
            transfers_file: Some(transfers_file),
            rows: Mutex::new(rows),
            status: Mutex::new(status),
        },
        RecoveryWords(Mutex::new(words)),
    )
}

impl Vaults {
    /// The vault itself, for `/google`'s `Sealed` seam (`google_command.rs`); `None` when it could not be made or opened.
    pub(crate) fn vault(&self) -> Option<Arc<Vault>> {
        self.vault.clone()
    }

    /// Keeps one site login (`site:<host or app id>`, user name, password) as one entry, for the companion page's `save_login`
    /// (`companion/mod.rs`). An empty user name keeps the password only. The error names no value.
    pub(crate) fn put_login(&self, entry: &str, username: &str, password: &str) -> Result<(), String> {
        let vault = self.vault.as_ref().ok_or("the vault is not available on this computer")?;
        let (u, p) = (Secret::new(username.to_owned()), Secret::new(password.to_owned()));
        let fields: Vec<(&str, &Secret)> =
            if username.is_empty() { vec![("password", &p)] } else { vec![("username", &u), ("password", &p)] };
        vault.put_entry(entry, &fields).map_err(|e| e.to_string())?;
        fill::forget();
        Ok(())
    }

    /// The vault's key of one purpose, for a store of this application that seals its records (`sealed.rs`); never a
    /// prompt (`Vault::subkey_quiet`). The error is a word for the person, never a key or a path.
    pub(crate) fn subkey_quiet(&self, purpose: &str, version: u32) -> Result<Zeroizing<[u8; 32]>, &'static str> {
        let vault = self.vault.as_ref().ok_or("the vault is not available")?;
        vault.subkey_quiet(purpose, version).map_err(|_| "the vault is not open")
    }

    fn snapshot(&self) -> Status {
        self.status.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Runs the row called `name` now (the table is read again first, so a row added to `transfers.json` runs without a restart) and
    /// updates the status. Idempotent through the row's marker. With `Mode::WithHello` a Windows Hello source is opened with a prompt
    /// (the person triggers it, so the prompt is expected).
    fn run_transfer(&self, name: &str, mode: Mode) -> Result<VaultImport, String> {
        let vault = self.vault.as_ref().ok_or_else(|| "vault.unavailable".to_owned())?;
        if let (Some(file), Some(local)) = (&self.transfers_file, &self.local) {
            let fresh = transfer::load(file, local, &vault.file());
            *self.rows.lock().unwrap_or_else(PoisonError::into_inner) = fresh;
        }
        let row = self.rows.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|r| r.name() == name).cloned();
        let result = match row {
            Some(Row::Ready(t)) => {
                let (markers, _) = vault.imports_state().map_err(|e| word(&e))?;
                donor::import_one(vault, &t, mode, &markers)
            }
            Some(Row::Unreadable(n)) => donor::unreadable(&n),
            // A password-keyed store sealed with DPAPI is not keyed by the key chain, so it is no row of `transfers.json`: an
            // absolute path names its folder, and its settings are read from `dpapi-vault.json` beside `transfers.json`.
            // A row of the table with that name still wins. `/vault import <path-to-folder>`.
            None if std::path::Path::new(name).is_absolute() => {
                let settings = self
                    .transfers_file
                    .as_ref()
                    .map(|file| donor::dpapi_vault::Settings::load(&file.with_file_name(donor::dpapi_vault::SETTINGS_FILE)))
                    .unwrap_or_default();
                donor::dpapi_vault::run(vault, std::path::Path::new(name), &settings)
            }
            None => return Err("vault.unknown_transfer".to_owned()),
        };
        let entries = vault.imports_state().map(|(_, total)| total).ok();
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        match status.imports.iter_mut().find(|i| i.source == name) {
            Some(slot) => *slot = result.clone(),
            None => status.imports.push(result.clone()),
        }
        if let Some(entries) = entries {
            status.entries = entries;
        }
        Ok(result)
    }

    /// The table as last read, for the webview.
    fn transfers(&self) -> Vec<TransferView> {
        self.rows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|row| match row {
                Row::Ready(t) => TransferView {
                    name: t.name.clone(),
                    readable: true,
                    source_label: Some(t.source_key.label()),
                    dest_label: Some(t.dest_key.label()),
                    transfer: Some(t.clone()),
                },
                Row::Unreadable(name) => {
                    TransferView { name: name.clone(), readable: false, transfer: None, source_label: None, dest_label: None }
                }
            })
            .collect()
    }

    /// Checks the recovery document again and keeps the answer in the status.
    fn recheck(&self) -> RecoveryCheck {
        let check = match &self.vault {
            Some(vault) => recovery::check(self.documents.as_deref(), vault),
            None => RecoveryCheck::missing(),
        };
        self.status.lock().unwrap_or_else(PoisonError::into_inner).recovery = check.clone();
        check
    }
}

/// Home's status line: whether the vault is there, how many entries it holds, what happened to each transfer, and whether the recovery
/// document opens the vault. Counts and outcomes only.
#[tauri::command]
pub(crate) fn vault_status(vaults: TauriState<'_, Vaults>) -> Status {
    vaults.snapshot()
}

/// Copies one source's entries now, asking Windows Hello to open its envelope (the person triggers it, so the prompt is expected). Used
/// for a source that start-up reported `needs-hello`. Answers that row's new outcome.
#[tauri::command]
pub(crate) async fn vault_import_with_hello(app: AppHandle, source: String) -> Result<VaultImport, String> {
    // The prompt and the key derivations block, so they run off the async workers.
    tauri::async_runtime::spawn_blocking(move || app.state::<Vaults>().run_transfer(&source, Mode::WithHello))
        .await
        .map_err(|e| e.to_string())?
}

/// Runs one row of the transfer table again, by name, with no prompt (a Hello source answers `needs-hello`). Idempotent through the row's
/// marker. Answers that row's outcome.
#[tauri::command]
pub(crate) async fn vault_transfer_run(app: AppHandle, name: String) -> Result<VaultImport, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Vaults>().run_transfer(&name, Mode::Quiet)).await.map_err(|e| e.to_string())?
}

/// The transfer table: names, paths, labels, targets and groups. No secret is in a row.
#[tauri::command]
pub(crate) fn vault_transfers(vaults: TauriState<'_, Vaults>) -> Vec<TransferView> {
    vaults.transfers()
}

/// Reads the recovery document again and answers whether it opens the vault (two words, no phrase).
#[tauri::command]
pub(crate) async fn vault_recovery_check(app: AppHandle) -> Result<RecoveryCheck, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Vaults>().recheck()).await.map_err(|e| e.to_string())
}

/// The 24 recovery words of the vault made at this start, ONCE, to the `main` webview only; afterwards (and for any other webview) nothing.
/// The words are taken out of the state before they are copied, so a second call, or a failed one, finds none.
#[tauri::command]
pub(crate) fn vault_recovery_words_once(webview: tauri::Webview, held: TauriState<'_, RecoveryWords>) -> Result<Option<Words>, String> {
    if webview.label() != "main" {
        return Err("vault.words_main_only".to_owned());
    }
    let setup = held.0.lock().unwrap_or_else(PoisonError::into_inner).take();
    Ok(setup.map(|s| Words(s.words().into_iter().map(|w| Zeroizing::new(w.to_owned())).collect())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::store::EnvelopeStore;

    #[test]
    fn a_bank_s_entry_is_named_by_its_session_and_only_a_bank_has_one() {
        assert_eq!(bank_entry("itau").as_deref(), Some("site:itau"));
        assert_eq!(bank_entry("itau-pj").as_deref(), Some("site:itau-pj"), "the company account has its own");
        assert_eq!(bank_entry("itau-open").as_deref(), Some("site:itau"), "Open Finance shares the personal account's");
        assert_eq!(bank_entry("youtube"), None);
        assert_eq!(bank_entry("no-such-app"), None);
    }

    #[test]
    fn the_bank_form_needs_agency_and_account_and_keeps_only_what_was_typed() {
        assert_eq!(bank_fields(["1234", "56789-0", "", ""]).unwrap(), vec![("agency", "1234"), ("account", "56789-0")]);
        assert_eq!(bank_fields(["1234", "56789-0", "11", "zz"]).unwrap().iter().map(|(f, _)| *f).collect::<Vec<_>>(), BANK_FIELDS);
        assert_eq!(
            bank_fields(["1234", "5", "", "k"]).unwrap().iter().map(|(f, _)| *f).collect::<Vec<_>>(),
            ["agency", "account", "verification"]
        );
        assert!(bank_fields(["", "5", "1", "k"]).is_err(), "no agency");
        assert!(bank_fields(["1234", "  ", "1", "k"]).is_err(), "an account of spaces");
        let long = "9".repeat(65);
        assert!(bank_fields(["1234", "5", &long, ""]).is_err(), "one past the limit");
        assert!(bank_fields(["1234", "5", &long[..64], ""]).is_ok(), "the limit itself");
        assert!(
            bank_fields([
                "1234", "5
6", "", ""
            ])
            .is_err(),
            "a line break"
        );
    }

    #[test]
    fn rename_moves_only_an_own_login_to_a_new_free_site_name() {
        let row = |group: &str, name: &str| vault::Listed {
            group: group.into(),
            name: name.into(),
            kind: "form",
            modified: 0,
            to_complete: Vec::new(),
        };
        let rows = vec![
            row("extra-logins/sites", "site:picpay.com"),
            row("sites", "site:portal-empresas.picpay.com"),
            row("sites", "site:sellerdash.example.com"),
        ];
        assert!(rename_target(&rows, "find picpay").is_none());
        let (moved, to) = rename_target(&rows, "rename 2 https://sellerdash.picpay.com/auth").unwrap().unwrap();
        assert_eq!((moved.name.as_str(), to.as_str()), ("site:portal-empresas.picpay.com", "site:sellerdash.picpay.com"));
        assert!(rename_target(&rows, "rename 1 sellerdash.picpay.com").unwrap().is_err(), "a donor's login is kept as it arrived");
        assert!(rename_target(&rows, "rename 2 sellerdash.example.com").unwrap().is_err(), "an existing name is not overwritten");
        assert!(rename_target(&rows, "rename 2 portal-empresas.picpay.com").unwrap().is_err());
        assert!(rename_target(&rows, "rename 9 x.com").unwrap().is_err());
        assert!(rename_target(&rows, "rename 2").unwrap().is_err());
    }

    /// BACKLOG B-160.
    #[test]
    fn a_draft_names_a_new_entry_and_its_fields_and_takes_no_value() {
        let have = vec![vault::Listed {
            group: "extra-logins/sites".into(),
            name: "site:portal.test".into(),
            kind: "fields",
            modified: 0,
            to_complete: vec!["cnpj".into(), "password".into()],
        }];
        let made = |args: &str| draft_target(&have, args).unwrap();
        let pair = |entry: &str, fields: &[&str]| Ok((entry.to_owned(), fields.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>()));
        assert_eq!(made("draft https://www8.other.test/a?b=1"), pair("site:www8.other.test", &["username", "password"]));
        assert_eq!(
            made("draft www8.other.test cnpj username access-code"),
            pair("site:www8.other.test", &["cnpj", "username", "access-code"])
        );
        assert_eq!(made("draft itau"), pair("site:itau", &BANK_FIELDS));
        for refused in [
            "draft",
            "draft nothing-of-that-name",
            "draft portal.test",
            "draft www8.other.test 12345678901",
            "draft www8.other.test ana.test",
        ] {
            assert!(made(refused).is_err(), "{refused}");
        }
        assert!(draft_target(&have, "add www8.other.test").is_none());
        assert!(line(1, &have[0]).ends_with(" · to complete: cnpj, password"), "{}", line(1, &have[0]));
    }

    #[test]
    fn only_the_vault_s_own_form_writes_a_value_and_add_and_replace_open_it() {
        assert!(form_input(FORM, "agilize", "password", "x").is_ok());
        for other in ["main", "lumi", "page-1", ""] {
            assert!(form_input(other, "agilize", "password", "x").is_err(), "{other} must not write to the vault");
        }
        assert!(form_input(FORM, "agilize", "password", "").is_err());
        assert!(form_input(FORM, "Agilize Senha", "password", "x").is_err());

        let rows = vec![
            vault::Listed {
                group: "extra-logins/sites".into(),
                name: "site:agilizecontabilidade.com.br".into(),
                kind: "fields",
                modified: 0,
                to_complete: Vec::new(),
            },
            vault::Listed { group: "sites".into(), name: "agilize".into(), kind: "form", modified: 0, to_complete: Vec::new() },
        ];
        let mut opened = None;
        let text = answer(
            &rows,
            "add agilize cnpj",
            |_| unreachable!(),
            |s, f, r| {
                opened = Some((s.to_owned(), f.to_owned(), r));
                Ok(())
            },
            |_| unreachable!(),
        );
        assert_eq!(opened, Some(("agilize".into(), "cnpj".into(), false)), "{text}");
        let mut opened = None;
        answer(
            &rows,
            "replace 2",
            |_| unreachable!(),
            |s, f, r| {
                opened = Some((s.to_owned(), f.to_owned(), r));
                Ok(())
            },
            |_| unreachable!(),
        );
        assert_eq!(opened, Some(("agilize".into(), "password".into(), true)));
        let text = answer(
            &rows,
            "replace 1",
            |_| unreachable!(),
            |_, _, _| panic!("an imported entry is not replaced in place"),
            |_| unreachable!(),
        );
        let used = answer(&rows, "use 1", |_| unreachable!(), |_, _, _| unreachable!(), |r| Ok(format!("opened {}", r.name)));
        assert_eq!(used, "opened site:agilizecontabilidade.com.br");
        assert!(text.contains("came from extra-logins/sites"), "{text}");
    }
    #[test]
    fn the_words_serialise_as_a_list_and_the_status_carries_no_title() {
        let words = Words(vec![Zeroizing::new("alpha".to_owned()), Zeroizing::new("bravo".to_owned())]);
        assert_eq!(serde_json::to_string(&words).expect("json"), r#"["alpha","bravo"]"#);
        let status = Status {
            present: true,
            entries: 3,
            imports: vec![VaultImport { source: "beta".to_owned(), outcome: "needs-hello", entries: 0, detail: None }],
            recovery: RecoveryCheck { document: "found", matches: Some(true) },
            message: None,
        };
        assert_eq!(
            serde_json::to_string(&status).expect("json"),
            r#"{"present":true,"entries":3,"imports":[{"source":"beta","outcome":"needs-hello","entries":0,"detail":null}],"recovery":{"document":"found","matches":true}}"#
        );
    }

    #[test]
    fn an_error_is_one_word_for_the_webview() {
        assert_eq!(word(&VaultError::WrongKey), "vault.wrong-key");
        assert_eq!(word(&VaultError::NotSetUp), "vault.no-envelope");
    }

    /// `docs/designs/stored-identity.md`, R-10 and case B-5: the vault's file is here and no envelope is. No set-up runs, the file is
    /// what it was, no envelope and no recovery document is written, and the status carries M-4.
    #[test]
    fn a_vault_file_with_no_envelope_is_locked_and_nothing_is_set_up_over_it() {
        use crate::vault::store::MemoryStore;
        use crate::vault::testdir::tempdir;
        use safe::storage::vault::KdfChoice;

        let dir = tempdir().expect("temp dir");
        let kdbx = dir.path().join("vault").join("casement.kdbx");
        let docs = dir.path().join("Documents");
        // A vault made under one envelope store...
        let first = Vault::with_kdf(Arc::new(MemoryStore::default()), &kdbx, KdfChoice::AesKdf { rounds: 1 });
        assert_eq!(ensure(&first, None).map(|s| s.is_some()), Ok(true), "no file and no envelope: set up as before (B-6)");
        let before = std::fs::read(&kdbx).expect("the vault's file");
        // ...met by a start whose envelope store is empty: another Windows account's, or an entry that was removed.
        let empty = Arc::new(MemoryStore::default());
        let vault = Vault::with_kdf(empty.clone(), &kdbx, KdfChoice::AesKdf { rounds: 1 });
        assert_eq!(vault.state(), Ok(State::Locked));
        let refused = ensure(&vault, Some(&docs)).map(|s| s.is_some());
        assert_eq!(refused, Err(VaultError::WrongKey));
        assert_eq!(std::fs::read(&kdbx).expect("the vault's file"), before, "not a byte of the file changed");
        assert!(empty.read().expect("read").is_none(), "no envelope was written");
        assert!(!docs.exists(), "no recovery document was written");
        assert_eq!(locked_message(&VaultError::WrongKey, &kdbx), Some(LOCKED));
        assert!(LOCKED.starts_with("The vault is locked: its file is here"));
        // The same refusal with no file is not this case: it has its own word and no M-4.
        assert_eq!(locked_message(&VaultError::WrongKey, &dir.path().join("absent.kdbx")), None);
        assert_eq!(locked_message(&VaultError::NotSetUp, &kdbx), None);
    }
}
