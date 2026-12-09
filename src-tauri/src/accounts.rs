//! Several accounts of one application (operator, 2026-12-09: "quiero traer la feature de multiaplicaciones, perfiles, así yo
//! puedo abrir una cuenta de WhatsApp o N cuentas de WhatsApp … mi cuenta de Teams personal y mi cuenta de Teams corporativo,
//! mi cuenta de Gmail personal y mi cuenta de Gmail corporativo … Hacer esas separaciones."; docs/BACKLOG.md B-111, slices S1
//! and S2). The model is the reference shell's slots: each added account has a browser profile folder of its own, so its cookies and sign-in
//! never meet another account's.
//!
//! An account belongs to a family, the application's `profile` (`apps.rs`): the applications that share a profile (Gmail, Google
//! Chat, Google Calendar and Google Drive share `gmail`) share their accounts, so "Google corporate" is one account serving all
//! four. The default account is implicit: id `default`, the application's own profile, name "Default". It has no row until it is
//! renamed; its sessions and folders are the ones the application always had. An added account has a row in the `account` table
//! of the `apps` store ([`crate::app_state`], the fourth batch) and the profile `<family>--<id>`; no application's own profile
//! holds `--`, so the two cannot meet.
//!
//! The shell's broker is the only opener of the database. `/app <name> account …` is [`accounts_run`]; the tabs resolve the
//! account a tab opens in with [`resolve_for`].

use std::sync::Arc;

use broker::Broker;
use rusqlite::{params, Connection};
use tauri::{AppHandle, Manager};

use crate::app_state::DOMAIN;
use crate::apps::{self, App, Kind};

/// The id of the account every application has: its own profile, the session it always had.
pub(crate) const DEFAULT_ID: &str = "default";

/// The default account's name until it is renamed.
pub(crate) const DEFAULT_NAME: &str = "Default";

/// The longest account label, in characters (the reference shell's limit, `profiles.rs` of the reference shell).
pub(crate) const MAX_LABEL: usize = 48;

/// How many added accounts there may be in all, across every application (the reference shell's limit, `profiles.rs:40` of the reference shell).
pub(crate) const MAX_ACCOUNTS: usize = 32;

/// What joins a family and an account id in a profile's name; no application's own profile holds it.
const SEPARATOR: &str = "--";

/// The id an account whose label has no letter or digit gets.
const FALLBACK_ID: &str = "account";

const ADDED: &str = "account.added";
const RENAMED: &str = "account.renamed";
const LOCKED: &str = "account.locked";
const UNLOCKED: &str = "account.unlocked";

/// What `/app <name> account` answers to words it does not understand.
const USAGE: &str = "Usage: /app <name> account list | add <label> | rename <id> <label> | remove <id>";

/// What `account remove` answers: removing an account deletes its session folder, which is not done yet.
const REMOVE_NOT_YET: &str = "Removing an account deletes its session folder, so it is not available yet. Nothing was changed.";

/// One account of an application's family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    /// The account's id: `default`, or the slug of its label made unique in the family.
    pub(crate) id: String,
    /// What the person calls it.
    pub(crate) name: String,
    /// The browser profile folder's name under `<app data>/profiles`.
    pub(crate) profile: String,
}

impl Account {
    /// Whether this is the account the application always had.
    pub(crate) fn is_default(&self) -> bool {
        self.id == DEFAULT_ID
    }
}

/// `label` as an id: its lower-case ASCII letters and digits, every other run of characters one `-`, trimmed of `-`; `account`
/// when nothing is left.
pub(crate) fn slug(label: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c.to_ascii_lowercase());
        } else {
            gap = true;
        }
    }
    if out.is_empty() {
        FALLBACK_ID.to_owned()
    } else {
        out
    }
}

/// The id for a new account labelled `label` in a family whose accounts hold the ids `taken`: the label's [`slug`], then
/// `<slug>-2`, `<slug>-3` … until one is free. `default` is always taken, so no label takes it.
pub(crate) fn fresh_id(label: &str, taken: &[&str]) -> String {
    let base = slug(label);
    let free = |id: &str| id != DEFAULT_ID && !taken.contains(&id);
    if free(&base) {
        return base;
    }
    // One of `taken.len() + 1` candidates is free: the taken ones cannot cover them all.
    let last = taken.len().saturating_add(2);
    (2..=last).map(|n| format!("{base}-{n}")).find(|id| free(id)).unwrap_or_else(|| format!("{base}-{}", last.saturating_add(1)))
}

/// `label` as an account's name: trimmed, 1 to [`MAX_LABEL`] characters, no control character.
pub(crate) fn valid_name(label: &str) -> Result<String, String> {
    let name = label.trim();
    let length = name.chars().count();
    if length == 0 {
        return Err("Give the account a label: /app <name> account add <label>.".to_owned());
    }
    if length > MAX_LABEL {
        return Err(format!("An account's label has at most {MAX_LABEL} characters; this one has {length}."));
    }
    if name.chars().any(char::is_control) {
        return Err("An account's label holds no control character.".to_owned());
    }
    Ok(name.to_owned())
}

/// The browser profile of account `id` in `family`: the family itself for the default account, `<family>--<id>` for the others.
pub(crate) fn profile_for(family: &str, id: &str) -> String {
    if id == DEFAULT_ID {
        family.to_owned()
    } else {
        format!("{family}{SEPARATOR}{id}")
    }
}

/// The family a profile belongs to: what comes before the first `--`, or the whole profile.
pub(crate) fn family_of(profile: &str) -> &str {
    profile.split_once(SEPARATOR).map_or(profile, |(family, _)| family)
}

/// The default account of `family`, with the name it was renamed to when it was.
fn default_account(family: &str, name: Option<String>) -> Account {
    Account { id: DEFAULT_ID.to_owned(), name: name.unwrap_or_else(|| DEFAULT_NAME.to_owned()), profile: profile_for(family, DEFAULT_ID) }
}

/// Whether the words ask for the default account: none, or `default` in any case.
fn wants_default(wanted: Option<&str>) -> bool {
    wanted.map(str::trim).is_none_or(|w| w.is_empty() || w.eq_ignore_ascii_case(DEFAULT_ID))
}

/// The account `wanted` names among `accounts`: none or `default` is the default account; otherwise an id, or else an exact name,
/// in any case.
fn pick<'a>(accounts: &'a [Account], wanted: Option<&str>) -> Option<&'a Account> {
    if wants_default(wanted) {
        return accounts.iter().find(|a| a.is_default());
    }
    let word = wanted?.trim().to_lowercase();
    accounts.iter().find(|a| a.id == word).or_else(|| accounts.iter().find(|a| a.name.to_lowercase() == word))
}

/// The account of `accounts`, other than `except`, whose name or id `name` repeats in any case: two accounts the person cannot
/// tell apart by what they typed are refused.
fn clash<'a>(name: &str, accounts: &'a [Account], except: Option<&str>) -> Option<&'a Account> {
    let word = name.to_lowercase();
    accounts.iter().filter(|a| Some(a.id.as_str()) != except).find(|a| a.name.to_lowercase() == word || a.id == word)
}

/// Whether one more added account fits when `existing` are held.
fn room(existing: usize) -> Result<(), String> {
    if existing >= MAX_ACCOUNTS {
        return Err(format!("Casement keeps at most {MAX_ACCOUNTS} added accounts in all; nothing was added."));
    }
    Ok(())
}

/// `default (Default), work (Work)`.
fn listing(accounts: &[Account]) -> String {
    accounts.iter().map(|a| format!("{} ({})", a.id, a.name)).collect::<Vec<_>>().join(", ")
}

/// The refusal for an account that is not among `accounts`, naming the ones that are.
fn unknown(family: &str, wanted: &str, accounts: &[Account]) -> String {
    format!("No account \"{}\" of {family}. Accounts that exist: {}.", wanted.trim(), listing(accounts))
}

/// The accounts of `family` on `conn`: the default first, then the added ones in the order they were added.
fn accounts_of(conn: &Connection, family: &str) -> Result<Vec<Account>, String> {
    let mut statement = conn.prepare("SELECT id, name FROM account WHERE family = ?1 ORDER BY rowid").map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params![family], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut default_name = None;
    let mut added = Vec::new();
    for (id, name) in rows {
        if id == DEFAULT_ID {
            default_name = Some(name);
        } else {
            added.push(Account { profile: profile_for(family, &id), id, name });
        }
    }
    let mut all = vec![default_account(family, default_name)];
    all.append(&mut added);
    Ok(all)
}

/// The accounts of `family`: the default first, then the added ones in the order they were added.
pub(crate) fn list(broker: &Broker, family: &str) -> Result<Vec<Account>, String> {
    broker.shell_read(DOMAIN, |conn| accounts_of(conn, family))
}

/// Adds an account labelled `label` to `family` at `at` and answers it. Refused: a bad label, a label that repeats the name or id
/// of an account of the family, and the account after the [`MAX_ACCOUNTS`]th.
pub(crate) fn add(broker: &Broker, family: &str, label: &str, at: &str) -> Result<Account, String> {
    let name = valid_name(label)?;
    broker.shell_write(DOMAIN, &format!("accounts-{at}"), ADDED, |conn| {
        let held: i64 =
            conn.query_row("SELECT COUNT(*) FROM account WHERE id <> ?1", params![DEFAULT_ID], |r| r.get(0)).map_err(|e| e.to_string())?;
        room(usize::try_from(held).unwrap_or(usize::MAX))?;
        let existing = accounts_of(conn, family)?;
        if let Some(same) = clash(&name, &existing, None) {
            return Err(format!("The account {} ({}) already has that name; give the new one another label.", same.id, same.name));
        }
        let taken: Vec<&str> = existing.iter().map(|a| a.id.as_str()).collect();
        let id = fresh_id(&name, &taken);
        let profile = profile_for(family, &id);
        conn.execute(
            "INSERT INTO account(family, id, name, profile, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![family, id, name, profile, at],
        )
        .map_err(|e| e.to_string())?;
        Ok((Account { id, name, profile }, 1))
    })
}

/// Gives the account `wanted` (an id or a name) of `family` the name `label` at `at` and answers it. The default account may be
/// renamed: its row is made then, and its profile stays the application's own.
pub(crate) fn rename(broker: &Broker, family: &str, wanted: &str, label: &str, at: &str) -> Result<Account, String> {
    let name = valid_name(label)?;
    broker.shell_write(DOMAIN, &format!("accounts-{at}"), RENAMED, |conn| {
        let existing = accounts_of(conn, family)?;
        let target = pick(&existing, Some(wanted)).ok_or_else(|| unknown(family, wanted, &existing))?.clone();
        if let Some(same) = clash(&name, &existing, Some(&target.id)) {
            return Err(format!("The account {} ({}) already has that name; give this one another label.", same.id, same.name));
        }
        conn.execute(
            "INSERT INTO account(family, id, name, profile, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(family, id) DO UPDATE SET name = excluded.name",
            params![family, target.id, name, target.profile, at],
        )
        .map_err(|e| e.to_string())?;
        Ok((Account { name, ..target }, 1))
    })
}

/// The account `wanted` names in `family`: none or `default` is the default account, an id or an exact name (in any case) is that
/// account; any other word is an error naming the accounts that exist.
pub(crate) fn resolve(broker: &Broker, family: &str, wanted: Option<&str>) -> Result<Account, String> {
    let all = list(broker, family)?;
    pick(&all, wanted).cloned().ok_or_else(|| unknown(family, wanted.unwrap_or_default(), &all))
}

/// The value of the `lock` column of an account locked behind the PIN (`lock.rs`); the column is empty for an account that is not.
pub(crate) const LOCK_PIN: &str = "pin";

/// Marks account `id` of `family` locked (`Some("pin")`) or not (`None`) at `at`, and answers the account. The column is owned
/// here; `lock.rs` decides what a lock means. The default account has no row until it is renamed, so locking it makes its row
/// (named [`DEFAULT_NAME`], its profile the application's own); unlocking it leaves the row, with the column empty. Refused: an id
/// the family has not got.
pub(crate) fn set_lock(broker: &Broker, family: &str, id: &str, lock: Option<&str>, at: &str) -> Result<Account, String> {
    broker.shell_write(DOMAIN, &format!("accounts-{at}"), if lock.is_some() { LOCKED } else { UNLOCKED }, |conn| {
        let existing = accounts_of(conn, family)?;
        let target = pick(&existing, Some(id)).ok_or_else(|| unknown(family, id, &existing))?.clone();
        conn.execute(
            "INSERT INTO account(family, id, name, profile, created_at, lock) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(family, id) DO UPDATE SET lock = excluded.lock",
            params![family, target.id, target.name, target.profile, at, lock],
        )
        .map_err(|e| e.to_string())?;
        Ok((target, 1))
    })
}

/// The accounts of `family` that are locked, in the order their rows were made. The default account is among them only when its
/// row says so.
pub(crate) fn locked(broker: &Broker, family: &str) -> Result<Vec<Account>, String> {
    broker.shell_read(DOMAIN, |conn| {
        let mut statement = conn
            .prepare("SELECT id, name FROM account WHERE family = ?1 AND lock IS NOT NULL ORDER BY rowid")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![family], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().map(|(id, name)| Account { profile: profile_for(family, &id), id, name }).collect())
    })
}

/// Runs `work` against the shell's broker on a thread that may block, so a command never holds the async runtime.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Broker) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let task = tauri::async_runtime::spawn_blocking(move || {
        let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
        work(&broker)
    });
    task.await.map_err(|e| e.to_string())?
}

/// [`resolve`] for the tabs: the default account is answered with no database read (so opening an application as it always
/// opened needs nothing new); any other word is looked up on a thread that may block.
pub(crate) async fn resolve_for(app: &AppHandle, family: &str, wanted: Option<&str>) -> Result<Account, String> {
    if wants_default(wanted) {
        return Ok(default_account(family, None));
    }
    let (family, wanted) = (family.to_owned(), wanted.map(str::to_owned));
    blocking(app.clone(), move |broker| resolve(broker, &family, wanted.as_deref())).await
}

/// What a `/app <name> account` line asks.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    List,
    Add(String),
    Rename(String, String),
    Remove(String),
}

/// The first word of `text` and what follows it, trimmed.
fn word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let (first, rest) = text.split_at(end);
    (first, rest.trim())
}

/// `<application id> account <verb> [words]` as the application's id and the action. The label is everything after the verb (or
/// after the id, for `rename`), as typed.
fn parse(args: &str) -> Result<(String, Action), String> {
    let (application, rest) = word(args);
    let (noun, rest) = word(rest);
    let (verb, rest) = word(rest);
    if application.is_empty() || !noun.eq_ignore_ascii_case("account") {
        return Err(USAGE.to_owned());
    }
    let action = match verb.to_lowercase().as_str() {
        "list" | "" if rest.is_empty() => Action::List,
        "add" => Action::Add(rest.to_owned()),
        "rename" => {
            let (id, label) = word(rest);
            Action::Rename(id.to_owned(), label.to_owned())
        }
        "remove" => Action::Remove(rest.to_owned()),
        _ => return Err(USAGE.to_owned()),
    };
    Ok((application.to_lowercase(), action))
}

/// `WhatsApp has 2 accounts: default (Default), work (Work). Open one with /app whatsapp as <id>.`
fn list_text(def: &App, accounts: &[Account]) -> String {
    let n = accounts.len();
    let plural = if n == 1 { "account" } else { "accounts" };
    format!("{} has {n} {plural}: {}. Open one with /app {} as <id>.", def.name, listing(accounts), def.id)
}

/// Does `action` for application `def` against `broker`, at `at`, and says what happened.
fn run(broker: &Broker, def: &App, action: Action, at: &str) -> Result<String, String> {
    let family = def.profile;
    match action {
        Action::List => Ok(list_text(def, &list(broker, family)?)),
        Action::Add(label) => {
            let account = add(broker, family, &label, at)?;
            Ok(format!(
                "Added account {} ({}) to {}. Open it with /app {} as {}; it starts signed out, with a session of its own.",
                account.id, account.name, def.name, def.id, account.id
            ))
        }
        Action::Rename(id, label) => {
            if id.is_empty() {
                return Err(USAGE.to_owned());
            }
            let account = rename(broker, family, &id, &label, at)?;
            Ok(format!("{}'s account {} is now called {}.", def.name, account.id, account.name))
        }
        Action::Remove(_) => Ok(REMOVE_NOT_YET.to_owned()),
    }
}

/// `/app <name> account list | add <label> | rename <id> <label> | remove <id>`: the accounts of one application. `args` is
/// `<application id> account <verb> …`. The Browser has none: it opens any address in one session.
#[tauri::command]
pub(crate) async fn accounts_run(args: String, app: AppHandle) -> Result<String, String> {
    let (application, action) = parse(&args)?;
    let def = apps::find(&application).ok_or_else(|| format!("Unknown application: {application}"))?;
    if def.kind == Kind::Browser {
        return Err("The Browser has no accounts: it opens any address in one session.".to_owned());
    }
    let at = crate::app_state::stamp_now();
    blocking(app, move |broker| run(broker, def, action, &at)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::{broker_in, TestFolder};

    const AT: &str = "2026-12-09T10:00:00.000Z";

    #[test]
    fn a_label_becomes_a_slug_of_lower_case_letters_digits_and_single_dashes() {
        assert_eq!(slug("Work"), "work");
        assert_eq!(slug("  My Work Account!! "), "my-work-account");
        assert_eq!(slug("a___b---c"), "a-b-c");
        assert_eq!(slug("Número 2"), "n-mero-2");
        assert_eq!(slug("12"), "12");
    }

    #[test]
    fn a_label_with_no_letter_or_digit_slugs_to_account() {
        for label in ["", "   ", "!!!", "éñ", "---"] {
            assert_eq!(slug(label), "account", "{label:?}");
        }
    }

    #[test]
    fn a_slug_taken_gets_the_next_number_and_default_is_never_given() {
        assert_eq!(fresh_id("Work", &[]), "work");
        assert_eq!(fresh_id("Work", &["default", "work"]), "work-2");
        assert_eq!(fresh_id("Work", &["work", "work-2", "work-3"]), "work-4");
        assert_eq!(fresh_id("Work", &["work", "work-3"]), "work-2", "the first free number");
        assert_eq!(fresh_id("Default", &[]), "default-2", "no label takes the id default, even when it is not listed as taken");
        assert_eq!(fresh_id("default", &["default", "default-2"]), "default-3");
        assert_eq!(fresh_id("!!!", &["account"]), "account-2");
    }

    #[test]
    fn a_label_has_one_to_forty_eight_characters_and_no_control_character() {
        assert_eq!(valid_name("  Work  "), Ok("Work".to_owned()));
        assert!(valid_name("").is_err() && valid_name("   ").is_err());
        assert_eq!(valid_name(&"a".repeat(48)).map(|n| n.len()), Ok(48));
        assert!(valid_name(&"a".repeat(49)).is_err());
        assert_eq!(valid_name(&"é".repeat(48)).map(|n| n.chars().count()), Ok(48), "characters are counted, not bytes");
        assert!(valid_name(&"é".repeat(49)).is_err());
        assert!(valid_name("a\u{7}b").is_err() && valid_name("a\nb").is_err());
        assert!(valid_name(&format!("{}  ", "a".repeat(48))).is_ok(), "the trim comes before the count");
    }

    #[test]
    fn the_default_account_keeps_the_applications_profile_and_an_added_one_has_a_profile_of_its_own() {
        assert_eq!(profile_for("gmail", "default"), "gmail");
        assert_eq!(profile_for("gmail", "work"), "gmail--work");
        assert_eq!(family_of("gmail--work"), "gmail");
        assert_eq!(family_of("gmail"), "gmail");
    }

    #[test]
    fn no_application_profile_can_equal_an_added_accounts() {
        for a in apps::APPS {
            assert!(!a.profile.contains(SEPARATOR), "{} has the profile {}", a.id, a.profile);
        }
        for a in apps::APPS {
            // an id is a slug: it never holds two dashes in a row, so `family--id` splits back to the same pair
            let id = fresh_id("a---b", &[]);
            assert_eq!(family_of(&profile_for(a.profile, &id)), a.profile);
        }
    }

    #[test]
    fn a_new_family_has_only_the_default_account() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        let all = list(&broker, "whatsapp").unwrap();
        assert_eq!(all, [default_account("whatsapp", None)]);
        assert_eq!((all[0].id.as_str(), all[0].name.as_str(), all[0].profile.as_str()), ("default", "Default", "whatsapp"));
    }

    #[test]
    fn an_added_account_has_its_slug_as_id_and_a_profile_and_comes_back_in_order() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        let work = add(&broker, "whatsapp", "  Work ", AT).unwrap();
        assert_eq!((work.id.as_str(), work.name.as_str(), work.profile.as_str()), ("work", "Work", "whatsapp--work"));
        let ids: Vec<String> = list(&broker, "whatsapp").unwrap().into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["default", "work"]);
    }

    #[test]
    fn a_label_that_only_differs_in_punctuation_gets_a_numbered_id() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        add(&broker, "teams", "Work", AT).unwrap();
        let again = add(&broker, "teams", "work!", AT).unwrap();
        assert_eq!((again.id.as_str(), again.profile.as_str()), ("work-2", "teams--work-2"));
        let ids: Vec<String> = list(&broker, "teams").unwrap().into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["default", "work", "work-2"]);
    }

    #[test]
    fn two_families_each_have_their_own_work_and_two_profiles_never_repeat() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        let a = add(&broker, "gmail", "Work", AT).unwrap();
        let b = add(&broker, "teams", "Work", AT).unwrap();
        assert_eq!((a.id.as_str(), b.id.as_str()), ("work", "work"));
        assert_ne!(a.profile, b.profile);
        assert_eq!(list(&broker, "gmail").unwrap().len(), 2);
        assert_eq!(list(&broker, "teams").unwrap().len(), 2);
    }

    #[test]
    fn a_label_that_repeats_another_accounts_name_or_id_is_refused() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        add(&broker, "teams", "Work", AT).unwrap();
        assert!(add(&broker, "teams", "WORK", AT).unwrap_err().contains("already has that name"));
        assert!(add(&broker, "teams", "default", AT).is_err(), "the default account answers to its id");
        assert!(add(&broker, "teams", "Default", AT).is_err(), "and to its name");
        assert_eq!(list(&broker, "teams").unwrap().len(), 2, "a refusal wrote nothing");
    }

    #[test]
    fn the_thirty_second_added_account_fits_and_the_thirty_third_does_not() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        for n in 0..MAX_ACCOUNTS {
            add(&broker, &format!("family{}", n % 4), &format!("Account {n}"), AT).unwrap_or_else(|e| panic!("account {n}: {e}"));
        }
        let refused = add(&broker, "family0", "One too many", AT).unwrap_err();
        assert!(refused.contains("at most 32"), "{refused}");
        assert!(room(MAX_ACCOUNTS - 1).is_ok() && room(MAX_ACCOUNTS).is_err() && room(usize::MAX).is_err());
        // renaming the default account is not adding one
        assert!(rename(&broker, "family0", "default", "Personal", AT).is_ok());
    }

    #[test]
    fn an_account_is_renamed_by_id_or_name_and_its_id_and_profile_stay() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        add(&broker, "teams", "Work", AT).unwrap();
        let renamed = rename(&broker, "teams", "WORK", "Corporate", AT).unwrap();
        assert_eq!((renamed.id.as_str(), renamed.name.as_str(), renamed.profile.as_str()), ("work", "Corporate", "teams--work"));
        let again = rename(&broker, "teams", "corporate", "Job", AT).unwrap();
        assert_eq!(again.id, "work");
        assert!(rename(&broker, "teams", "nobody", "X", AT).unwrap_err().contains("Accounts that exist: default (Default), work (Job)."));
        assert!(rename(&broker, "teams", "work", "  ", AT).is_err());
    }

    #[test]
    fn the_default_account_can_be_renamed_and_keeps_the_applications_profile() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        let renamed = rename(&broker, "teams", "default", "Personal", AT).unwrap();
        assert_eq!((renamed.id.as_str(), renamed.name.as_str(), renamed.profile.as_str()), ("default", "Personal", "teams"));
        add(&broker, "teams", "Work", AT).unwrap();
        let all = list(&broker, "teams").unwrap();
        assert_eq!(all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Personal", "Work"]);
        assert_eq!(all[0].profile, "teams");
        let again = rename(&broker, "teams", "default", "Me", AT).unwrap();
        assert_eq!(again.name, "Me");
        assert_eq!(resolve(&broker, "teams", Some("Me")).unwrap().id, "default");
        assert!(add(&broker, "teams", "me", AT).is_err());
    }

    #[test]
    fn resolve_takes_none_and_default_for_the_default_an_id_or_an_exact_name_for_an_added_one_and_names_the_accounts_otherwise() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        add(&broker, "gmail", "Google Corporate", AT).unwrap();
        assert!(resolve(&broker, "gmail", None).unwrap().is_default());
        assert!(resolve(&broker, "gmail", Some("default")).unwrap().is_default());
        assert!(resolve(&broker, "gmail", Some(" DEFAULT ")).unwrap().is_default());
        assert_eq!(resolve(&broker, "gmail", Some("google-corporate")).unwrap().profile, "gmail--google-corporate");
        assert_eq!(resolve(&broker, "gmail", Some("google corporate")).unwrap().id, "google-corporate");
        let unknown = resolve(&broker, "gmail", Some("nobody")).unwrap_err();
        assert_eq!(unknown, "No account \"nobody\" of gmail. Accounts that exist: default (Default), google-corporate (Google Corporate).");
        assert!(resolve(&broker, "gmail", Some("google")).is_err(), "a name must match exactly");
    }

    #[test]
    fn the_four_google_applications_share_one_family_and_so_their_accounts() {
        let family = |id: &str| apps::find(id).unwrap().profile;
        assert_eq!(family("gmail"), family("google-chat"));
        assert_eq!(family("gmail"), family("google-calendar"));
        assert_eq!(family("gmail"), family("google-drive"));
    }

    #[test]
    fn the_words_after_the_application_become_an_action() {
        let ok = |s: &str| parse(s).unwrap();
        assert_eq!(ok("whatsapp account list"), ("whatsapp".to_owned(), Action::List));
        assert_eq!(ok("whatsapp account"), ("whatsapp".to_owned(), Action::List));
        assert_eq!(ok("Gmail ACCOUNT add Google  Corporate "), ("gmail".to_owned(), Action::Add("Google  Corporate".to_owned())));
        assert_eq!(ok("teams account add"), ("teams".to_owned(), Action::Add(String::new())));
        assert_eq!(ok("teams account rename work The Job"), ("teams".to_owned(), Action::Rename("work".to_owned(), "The Job".to_owned())));
        assert_eq!(ok("teams account remove work"), ("teams".to_owned(), Action::Remove("work".to_owned())));
        for bad in ["", "teams", "teams accounts list", "teams account frobnicate", "teams account list extra"] {
            assert_eq!(parse(bad), Err(USAGE.to_owned()), "{bad:?}");
        }
    }

    #[test]
    fn an_account_is_locked_and_unlocked_and_the_default_one_gets_its_row_when_locked() {
        let folder = TestFolder::new("accounts-lock");
        let broker = broker_in(folder.0.clone());
        assert!(locked(&broker, "whatsapp").unwrap().is_empty(), "nothing is locked to begin with");
        add(&broker, "whatsapp", "Work", AT).unwrap();
        let work = set_lock(&broker, "whatsapp", "WORK", Some(LOCK_PIN), AT).unwrap();
        assert_eq!((work.id.as_str(), work.profile.as_str()), ("work", "whatsapp--work"));
        let default = set_lock(&broker, "whatsapp", "default", Some(LOCK_PIN), AT).unwrap();
        assert_eq!((default.id.as_str(), default.name.as_str(), default.profile.as_str()), ("default", "Default", "whatsapp"));
        let held: Vec<(String, String)> = locked(&broker, "whatsapp").unwrap().into_iter().map(|a| (a.id, a.profile)).collect();
        assert_eq!(held, [("work".to_owned(), "whatsapp--work".to_owned()), ("default".to_owned(), "whatsapp".to_owned())]);
        assert!(locked(&broker, "teams").unwrap().is_empty(), "another family is untouched");
        // locking made no new account: the family still lists its two
        assert_eq!(list(&broker, "whatsapp").unwrap().len(), 2);
        // unlocking clears the column and keeps the row (and the name it was renamed to)
        rename(&broker, "whatsapp", "default", "Personal", AT).unwrap();
        set_lock(&broker, "whatsapp", "default", None, AT).unwrap();
        let held: Vec<String> = locked(&broker, "whatsapp").unwrap().into_iter().map(|a| a.id).collect();
        assert_eq!(held, ["work"]);
        assert_eq!(resolve(&broker, "whatsapp", Some("personal")).unwrap().id, "default");
        let refused = set_lock(&broker, "whatsapp", "nobody", Some(LOCK_PIN), AT).unwrap_err();
        assert!(refused.contains("No account \"nobody\" of whatsapp"), "{refused}");
    }

    #[test]
    fn the_commands_answer_in_sentences_and_removing_is_not_available_yet() {
        let folder = TestFolder::new("accounts");
        let broker = broker_in(folder.0.clone());
        let whatsapp = apps::find("whatsapp").unwrap();
        let said = |action| run(&broker, whatsapp, action, AT).unwrap();
        assert_eq!(said(Action::List), "WhatsApp has 1 account: default (Default). Open one with /app whatsapp as <id>.");
        assert_eq!(
            said(Action::Add("Work".to_owned())),
            "Added account work (Work) to WhatsApp. Open it with /app whatsapp as work; it starts signed out, with a session of its own."
        );
        assert_eq!(said(Action::List), "WhatsApp has 2 accounts: default (Default), work (Work). Open one with /app whatsapp as <id>.");
        assert_eq!(said(Action::Rename("work".to_owned(), "Job".to_owned())), "WhatsApp's account work is now called Job.");
        assert_eq!(said(Action::Remove("work".to_owned())), REMOVE_NOT_YET);
        assert_eq!(list(&broker, "whatsapp").unwrap().len(), 2, "removing changed nothing");
        assert_eq!(run(&broker, whatsapp, Action::Rename(String::new(), "x".to_owned()), AT), Err(USAGE.to_owned()));
        assert!(run(&broker, whatsapp, Action::Add(String::new()), AT).is_err());
    }
}
