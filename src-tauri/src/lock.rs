//! Locking an application's account behind a PIN (docs/BACKLOG.md B-111, slice S3; operator, 2026-12-09: "la parte de clave … yo
//! podría bloquear una aplicación para no ser vista."). Brought from the reference shell's app lock (`src-tauri/src/lock.rs` of the reference shell), which
//! this file follows where Casement is the same and says so where it differs ("flag, don't fake").
//!
//! What is the same as the reference shell's: one PIN, kept only as an Argon2id verifier (never the PIN, never logged); 5 wrong
//! PINs in a row are free and each further try waits 30 s; a right PIN resets the count; an unlock lasts while the person is on
//! that account and ends [`GRACE_MS`] (60 s) after they leave it, and when Casement ends; the page keeps running behind the lock
//! (the reference shell's Pin mode, the only one of its two modes brought: the account's page is not closed, its sign-in and its notices go on,
//! only the person's view of it and every caller's access are shut); removing the PIN is refused while any account is locked.
//!
//! What differs from the reference shell's, and why:
//! - the verifier is one entry of Casement's vault (`casement:lock`, field `pin-verifier`, protected), where the reference shell seals it in a file
//!   of its own settings folder; the vault is the one place Casement keeps a secret, and its entries are never shown;
//! - the PHC string comes from `argon2` 0.6 (`hash_password_with_salt`, a random 16-byte salt from the operating system), where
//!   the reference shell's is 0.5; the string is the verifier and carries its own salt and parameters;
//! - the lock is per account of an application's family (`accounts.rs`), by the account's browser profile: `gmail` is one lock for
//!   Gmail, Google Chat, Google Calendar and Google Drive, which share that session;
//! - the attempts are one count for the whole run, as the reference shell's, but a try holds the attempts' mutex while it verifies, so two tries
//!   at the same moment cannot both pass the wait (the reference shell checks, releases and verifies; two at once could);
//! - a new PIN has 6 to 12 digits and a costlier verifier, because it also approves what Lumi proposes (`spec/19` R-19.45, R-19.117: one
//!   credential per installation); a PIN of 4 or 5 digits set before that keeps opening locked accounts and approves nothing
//!   ([`gate_state`]);
//! - the grace counts from when the account's tab stops being the SELECTED tab; the reference shell also counts the window being minimized,
//!   hidden to the tray or sitting on Home or Settings, which here is the same as "no tab of this account is selected" except for
//!   the window minimized: Casement does not read that state;
//! - not brought (this slice): Windows Hello, relocking when Windows locks, hiding notices (Casement has none yet), Lumi's PIN gate
//!   for sends, the `Off` mode, a lock for the Browser (it has no accounts).
//!
//! The state of a run is in memory: which profiles are locked (read from the `account.lock` column at start and kept in step with
//! it) and which of them are unlocked now, each with when its person left it. Every locked account starts closed at every start.
//!
//! The lock fails closed (docs/BACKLOG.md B-110, operator's instruction; not a port of anything in the reference shell, whose lock was not read for this):
//! when the list of locked accounts cannot be read (the database is missing or a family's query fails), nothing says which accounts
//! are locked, so EVERY account of every application is treated as locked and closed until a read succeeds. The read is tried again
//! on every later lock query (`closed_flags`, `profile_closed`, `is_locked`, `any_locked`, `/lock status`), with no pause between
//! tries. Unlocking such an account still needs the PIN (`lock_unlock` finds the account locked), and removing the PIN is refused
//! while the list is unknown. The Browser has no accounts and is never closed by this. [`Session::apply_read`] is the pure step.
//! `tabs.rs` asks [`LockState::closed_flags`] on every access to its tabs, so a closed tab has no page for any lookup.
//!
//! The PIN reaches this file only as an argument of the commands below, from the panel's own form or the lock panel of the main
//! window (`src/lock-form.tsx`, `src/lock-screen.ts`), never in a Lumi command's text. It is wrapped in `Zeroizing` on arrival and
//! is in no log, no error, no `Debug` and no answer.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use broker::Broker;
use lumi::gate::GateState;
use rand::{rngs::OsRng, RngCore};
use serde::Serialize;
use tauri::{AppHandle, Manager, Webview};
use zeroize::Zeroizing;

use crate::accounts::{self, Account, LOCK_PIN};
use crate::apps::{self, Kind};
use crate::vault::{Secret, VaultError, Vaults};

/// The vault entry and field that hold the verifier. Listed by `/vault` like any entry; `/vault remove` and `/vault rename` refuse
/// this one (`vault/mod.rs`), so a Lumi turn cannot delete the verifier and then set a PIN of its own.
pub(crate) const SITE: &str = "casement:lock";
const FIELD: &str = "pin-verifier";

/// A new PIN has at least this many digits and at most [`MAX_PIN`] (`spec/19` R-19.117).
const MIN_PIN: usize = 6;
const MAX_PIN: usize = 12;

/// How long an unlocked account stays open once the person has left it (the reference shell's `GRACE`, 60 s), in milliseconds.
pub(crate) const GRACE_MS: u64 = 60_000;
/// Wrong PINs in a row before each further try must wait [`BACKOFF_MS`] (the reference shell's `FREE_TRIES`).
const FREE_TRIES: u32 = 5;
/// The wait between tries once the free ones are used (the reference shell's `BACKOFF`, 30 s), in milliseconds.
const BACKOFF_MS: u64 = 30_000;

/// The verifier's cost: memory in KiB, passes and lanes (`spec/19` R-19.45: at least 64 MiB, at least 3, exactly 4).
const COST: (u32, u32, u32) = (65_536, 3, 4);

/// The webview labels that may hand a PIN over: Lumi's panel (its inline form), and the main window for the lock panel only.
const PANEL: &str = "lumi";
const MAIN: &str = "main";

const VAULT_NOT_READY: &str = "The vault is not available yet, so the PIN cannot be read or kept. Try again in a moment.";
const NO_PIN: &str = "No PIN is set yet: run /lock pin first.";
const PIN_SHAPE: &str = "A PIN is 6 to 12 digits.";
const STATE_MISSING: &str = "The lock is not available yet.";

/// Milliseconds since this run first asked, from a clock that does not go back. Only differences of it are used.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A new PIN is 6 to 12 ASCII digits (the reference shell's `valid_pin`: its length is in bytes, and a non-digit byte refuses a non-ASCII digit).
pub(crate) fn valid_pin(pin: &str) -> bool {
    (MIN_PIN..=MAX_PIN).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

/// The verifier of `pin` with `salt`: the PHC string `$argon2id$v=19$m=…,t=…,p=…$<salt>$<hash>` of Argon2id at
/// [`COST`]. `None` when the salt is refused (under 8 bytes or over 48) or the hash could not be made.
pub(crate) fn verifier(pin: &str, salt: &[u8]) -> Option<String> {
    let params = Params::new(COST.0, COST.1, COST.2, None).ok()?;
    hashed(&Argon2::new(Algorithm::Argon2id, Version::V0x13, params), pin, salt)
}

/// Whether the PIN behind `verifier` may approve what Lumi proposes: its cost is the specification's. [`set_pin`] makes such a verifier
/// only from a PIN of the length it asks, so an older PIN, of 4 digits or more and a lower cost, is not one.
fn approves(verifier: &str) -> bool {
    PasswordHash::new(verifier).is_ok_and(|parsed| {
        parsed.algorithm.as_str() == "argon2id"
            && Params::try_from(&parsed).is_ok_and(|p| p.m_cost() >= COST.0 && p.t_cost() >= COST.1 && p.p_cost() == COST.2)
    })
}

/// The approval gate's state for what the vault said of the verifier: only a PIN that [`approves`] makes it active, and a verifier that
/// cannot be read never does (`spec/19` section 3.1).
fn gate_of(kept: Result<Option<&str>, ()>) -> GateState {
    match kept {
        Ok(Some(verifier)) if approves(verifier) => GateState::Active,
        Ok(_) => GateState::InitializationPending,
        Err(()) => GateState::RecoveryRequired,
    }
}

/// The state Lumi's engine is told, read from the vault: outside `Active` it offers the model no tool that writes (R-19.13). Reads a
/// file and derives a key: not for a thread that must not wait.
pub(crate) fn gate_state(app: &AppHandle) -> GateState {
    let kept = stored_verifier(app);
    gate_of(kept.as_ref().map(|found| found.as_ref().map(Secret::expose)).map_err(|_| ()))
}

/// The same state with the verifier an approval is checked against, both from one read of the vault; the verifier only while the PIN may
/// approve.
pub(crate) fn approval_pin(app: &AppHandle) -> (GateState, Option<zeroize::Zeroizing<String>>) {
    let kept = stored_verifier(app);
    let state = gate_of(kept.as_ref().map(|found| found.as_ref().map(Secret::expose)).map_err(|_| ()));
    let verifier = kept.ok().flatten().filter(|_| state == GateState::Active);
    (state, verifier.map(|v| zeroize::Zeroizing::new(v.expose().to_owned())))
}

fn hashed(argon: &Argon2<'_>, pin: &str, salt: &[u8]) -> Option<String> {
    argon.hash_password_with_salt(pin.as_bytes(), salt).ok().map(|h| h.to_string())
}

/// Whether `pin` is the one `verifier` was made from. A text that is not a verifier matches nothing. The parameters are the ones in
/// the verifier's own string.
pub(crate) fn matches(verifier: &str, pin: &str) -> bool {
    PasswordHash::new(verifier).is_ok_and(|parsed| Argon2::default().verify_password(pin.as_bytes(), &parsed).is_ok())
}

/// Whether an unlock whose person left the account at `left_at` (milliseconds on the run's clock; `None` while they are on it) has
/// run out at `now`: at `grace` milliseconds exactly, not before.
pub(crate) fn closed_again(left_at: Option<u64>, now: u64, grace: u64) -> bool {
    left_at.is_some_and(|at| now.saturating_sub(at) >= grace)
}

/// Whether a streak of `wrong` PINs in a row, the last at `last_wrong_at`, makes a try at `now` wait: `Some(seconds left, rounded
/// up, at least 1)`. The first [`FREE_TRIES`] wrong PINs cost nothing; from the next try on each waits [`BACKOFF_MS`] after the last
/// wrong one.
pub(crate) fn must_wait(wrong: u32, last_wrong_at: Option<u64>, now: u64) -> Option<u64> {
    if wrong < FREE_TRIES {
        return None;
    }
    let left = BACKOFF_MS.checked_sub(now.saturating_sub(last_wrong_at?)).filter(|ms| *ms > 0)?;
    Some(left.div_ceil(1000))
}

/// Why a try with a PIN was refused.
#[derive(Debug, PartialEq, Eq)]
enum Denied {
    /// Too many wrong PINs: seconds to wait.
    Wait(u64),
    Wrong,
}

impl Denied {
    fn text(&self) -> String {
        match self {
            Self::Wait(secs) => format!("Too many wrong PINs: try again in {secs} s."),
            Self::Wrong => "Wrong PIN.".to_owned(),
        }
    }
}

/// The wrong PINs in a row in this run, and when the last came.
#[derive(Debug, Default)]
struct Attempts {
    wrong: u32,
    last_wrong: Option<u64>,
}

/// Which profiles are locked, and which of those are unlocked now with when their person left them.
#[derive(Debug, Default)]
struct Session {
    /// The browser profiles (`accounts.rs`: the family for the default account, `<family>--<id>`) whose account is locked.
    locked: HashSet<String>,
    /// The locked profiles unlocked now: `None` while the person is on that account, else when they left it.
    open: HashMap<String, Option<u64>>,
    /// The list of locked accounts could not be read: every account profile is held as locked until a read succeeds.
    unknown: bool,
}

/// Whether `profile` belongs to an application with accounts (any but the Browser): the profiles a lock whose list is unknown closes.
/// A profile no application names is not one.
pub(crate) fn account_profile(profile: &str) -> bool {
    let family = accounts::family_of(profile);
    apps::APPS.iter().any(|a| a.kind != Kind::Browser && a.profile == family)
}

/// Whether `profile` is held by the lock: its row says locked, or the list is unknown and it is an account's profile (fail closed).
pub(crate) fn held(locked: bool, unknown: bool, profile: &str) -> bool {
    locked || (unknown && account_profile(profile))
}

impl Session {
    /// Whether `profile` is held by the lock now (locked, or unknown-and-an-account).
    fn holds(&self, profile: &str) -> bool {
        held(self.locked.contains(profile), self.unknown, profile)
    }

    /// Takes the result of reading the locked accounts: a success replaces the list and ends the unknown state; a failure keeps the
    /// list as it was and starts it (every account is then closed).
    fn apply_read(&mut self, read: Result<HashSet<String>, String>) {
        match read {
            Ok(found) => {
                self.locked = found;
                self.unknown = false;
            }
            Err(_) => self.unknown = true,
        }
    }

    /// Whether `profile`'s account is closed at `now`: held, and either not unlocked or unlocked with its grace run out.
    fn closed(&self, profile: &str, now: u64) -> bool {
        self.holds(profile) && !self.open.get(profile).is_some_and(|left| !closed_again(*left, now, GRACE_MS))
    }

    /// Moves the clock to `now` with `selected` the profile of the tab the person is on (none at Home or with no profile): an
    /// unlock whose grace ran out is forgotten FIRST (so a return after the grace does not renew it); the selected account's
    /// unlock is then held open, and every other unlock starts its grace if it had not.
    fn follow(&mut self, selected: Option<&str>, now: u64) {
        self.open.retain(|profile, left| held(self.locked.contains(profile), self.unknown, profile) && !closed_again(*left, now, GRACE_MS));
        for (profile, left) in &mut self.open {
            if Some(profile.as_str()) == selected {
                *left = None;
            } else if left.is_none() {
                *left = Some(now);
            }
        }
    }
}

/// The lock's state, managed by Tauri (`lib.rs`): the session and the wrong-PIN count, behind a mutex each. The session's is held for
/// the length of one read or write and never while anything else is called; the attempts' is held while a PIN is verified.
#[derive(Debug, Default)]
pub(crate) struct LockState {
    session: Mutex<Session>,
    attempts: Mutex<Attempts>,
    /// How the list of locked accounts is read again while it is unknown; none in a state made by a test.
    source: Mutex<Option<Source>>,
}

/// The way to read the list of locked profiles, kept to retry a failed read.
struct Source(Box<dyn Fn() -> Result<HashSet<String>, String> + Send + Sync>);

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Source")
    }
}

/// The profiles whose account is locked, read from the `account.lock` column of every family of an application with accounts. The
/// first family that cannot be read is the error: a partial list would leave the others open.
fn read_locked(app: &AppHandle) -> Result<HashSet<String>, String> {
    let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
    let mut families: Vec<&str> = apps::APPS.iter().filter(|a| a.kind != Kind::Browser).map(|a| a.profile).collect();
    families.sort_unstable();
    families.dedup();
    let mut held = HashSet::new();
    for family in families {
        let found = accounts::locked(&broker, family).map_err(|e| format!("the locked accounts of {family} could not be read: {e}"))?;
        held.extend(found.into_iter().map(|a| a.profile));
    }
    Ok(held)
}

impl LockState {
    /// The state at start: every account whose row says it is locked is locked, and none is unlocked. When the list cannot be read
    /// (no database, or a family's query fails) the state is UNKNOWN and fails closed: every account of every application is closed
    /// until a later read succeeds (see the module's text).
    pub(crate) fn load(app: &AppHandle) -> Self {
        let state = Self::default();
        let reader = app.clone();
        *state.source.lock().unwrap_or_else(PoisonError::into_inner) = Some(Source(Box::new(move || read_locked(&reader))));
        let read = read_locked(app);
        if let Err(e) = &read {
            eprintln!("lock: {e}; every account is closed until the list is read");
        }
        state.session().apply_read(read);
        state
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// While the list of locked accounts is unknown, reads it again (the session's mutex is not held during the read). Called at the
    /// start of every query below that needs to know what is locked.
    fn settle(&self) {
        if !self.session().unknown {
            return;
        }
        let read = self.source.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|source| (source.0)());
        if let Some(read) = read {
            if read.is_ok() {
                eprintln!("lock: the list of locked accounts was read again");
            }
            self.session().apply_read(read);
        }
    }

    /// For each tab (its profile, or none), whether it is closed now; the profile of the tab the person is on moves the grace along.
    /// Called by `tabs.rs` on every access to its tabs.
    pub(crate) fn closed_flags(&self, selected: Option<&str>, profiles: &[Option<&str>]) -> Vec<bool> {
        self.settle();
        self.flags_at(selected, profiles, now_ms())
    }

    fn flags_at(&self, selected: Option<&str>, profiles: &[Option<&str>], now: u64) -> Vec<bool> {
        let mut session = self.session();
        session.follow(selected, now);
        profiles.iter().map(|p| p.is_some_and(|p| session.closed(p, now))).collect()
    }

    /// Whether `profile`'s account is closed now: a page webview made for it is made with no area, so it is never seen before the tabs
    /// are laid out again (`tabs.rs`, `create_view`).
    pub(crate) fn profile_closed(&self, profile: &str) -> bool {
        self.settle();
        self.session().closed(profile, now_ms())
    }

    /// Whether `profile`'s account is locked (closed or unlocked now); while the list is unknown, every account's is.
    fn is_locked(&self, profile: &str) -> bool {
        self.settle();
        self.session().holds(profile)
    }

    /// Whether any account is locked; while the list is unknown, one may be, so yes.
    fn any_locked(&self) -> bool {
        self.settle();
        let session = self.session();
        session.unknown || !session.locked.is_empty()
    }

    /// Locks `profile` now: it is closed at once, whatever unlock it had.
    fn lock_profile(&self, profile: &str) {
        let mut session = self.session();
        session.locked.insert(profile.to_owned());
        session.open.remove(profile);
    }

    /// Takes the lock off `profile` for good (until it is locked again).
    fn release_profile(&self, profile: &str) {
        let mut session = self.session();
        session.locked.remove(profile);
        session.open.remove(profile);
    }

    /// Unlocks `profile` for this run: open while its person is on it, closed again [`GRACE_MS`] after they leave it.
    fn open_profile(&self, profile: &str) {
        let mut session = self.session();
        if session.holds(profile) {
            session.open.insert(profile.to_owned(), None);
        }
    }

    /// Checks `pin` against `verifier`, counting wrong tries: refused while a streak makes the try wait; a right PIN resets the
    /// count; a wrong one adds one. `clock` is read once the attempts are held, so a try that waited for another reads the time
    /// after it. The attempts stay held while the PIN is verified: tries are one at a time.
    fn attempt_with(&self, verifier: &str, pin: &str, clock: impl Fn() -> u64) -> Result<(), Denied> {
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        let now = clock();
        if let Some(secs) = must_wait(attempts.wrong, attempts.last_wrong, now) {
            return Err(Denied::Wait(secs));
        }
        if matches(verifier, pin) {
            *attempts = Attempts::default();
            Ok(())
        } else {
            attempts.wrong = attempts.wrong.saturating_add(1);
            attempts.last_wrong = Some(now);
            // The count only: never the PIN.
            eprintln!("lock: a wrong PIN ({} in a row)", attempts.wrong);
            Err(Denied::Wrong)
        }
    }

    fn attempt(&self, verifier: &str, pin: &str) -> Result<(), Denied> {
        self.attempt_with(verifier, pin, now_ms)
    }
}

fn state(app: &AppHandle) -> Result<tauri::State<'_, LockState>, String> {
    app.try_state::<LockState>().ok_or_else(|| STATE_MISSING.to_owned())
}

/// Only the webviews in `allowed` hand a PIN over or lock anything: a page webview matches no capability and is refused earlier,
/// and this stops the other of Casement's two from using a command that is not its own.
fn only(webview: &Webview, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&webview.label()) {
        Ok(())
    } else {
        Err("The lock takes a PIN only from its own form.".to_owned())
    }
}

/// The verifier kept in the vault, `None` when there is none yet.
fn stored_verifier(app: &AppHandle) -> Result<Option<Secret>, String> {
    let vaults = app.try_state::<Vaults>().ok_or_else(|| VAULT_NOT_READY.to_owned())?;
    let vault = vaults.vault().ok_or_else(|| VAULT_NOT_READY.to_owned())?;
    match vault.get(SITE, FIELD) {
        Ok(found) => Ok(Some(found)),
        Err(VaultError::NotFound) => Ok(None),
        Err(e) => Err(format!("The vault could not be read: {e}")),
    }
}

/// Checks `pin` against the kept verifier, counting wrong tries.
fn check_pin(app: &AppHandle, pin: &str) -> Result<(), String> {
    let kept = stored_verifier(app)?.ok_or_else(|| NO_PIN.to_owned())?;
    state(app)?.attempt(kept.expose(), pin).map_err(|denied| denied.text())
}

/// The application and account a command names, resolved.
struct Target {
    def: &'static apps::App,
    account: Account,
}

impl Target {
    /// `WhatsApp · Work`.
    fn name(&self) -> String {
        format!("{} · {}", self.def.name, self.account.name)
    }

    /// The names of every application that shares this account's session (`gmail`'s are four), `WhatsApp` for one.
    fn applications(&self) -> String {
        sharing(self.def.profile)
    }
}

/// The applications whose accounts share the family `profile`, by name.
fn sharing(family: &str) -> String {
    apps::APPS.iter().filter(|a| a.kind != Kind::Browser && a.profile == family).map(|a| a.name).collect::<Vec<_>>().join(", ")
}

fn target(app: &AppHandle, application: &str, account: Option<&str>) -> Result<Target, String> {
    let def = apps::find(&application.trim().to_lowercase()).ok_or_else(|| format!("Unknown application: {}", application.trim()))?;
    if def.kind == Kind::Browser {
        return Err("The Browser has no accounts: it opens any address in one session, so it cannot be locked.".to_owned());
    }
    let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
    let account = accounts::resolve(&broker, def.profile, account)?;
    Ok(Target { def, account })
}

/// Runs `work` on a thread that may block (the vault opens a file and derives a key; Argon2 takes a moment).
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || work(&app)).await.map_err(|e| e.to_string())?
}

/// What the forms need to know: whether a PIN exists (so the form asks for the current one), and how many accounts are locked.
#[derive(Serialize)]
pub(crate) struct LockStatus {
    has_pin: bool,
    locked: usize,
}

#[tauri::command]
pub(crate) async fn lock_status(webview: Webview, app: AppHandle) -> Result<LockStatus, String> {
    only(&webview, &[PANEL, MAIN])?;
    blocking(app, |app| {
        let has_pin = stored_verifier(app)?.is_some();
        let lock = state(app)?;
        lock.settle();
        let locked = lock.session().locked.len();
        Ok(LockStatus { has_pin, locked })
    })
    .await
}

/// Sets the PIN, or changes it (which needs the current one). The new one is made into a verifier with a fresh random salt.
#[tauri::command]
pub(crate) async fn lock_set_pin(webview: Webview, app: AppHandle, current: Option<String>, new_pin: String) -> Result<String, String> {
    only(&webview, &[PANEL])?;
    let (current, new_pin) = (current.map(Zeroizing::new), Zeroizing::new(new_pin));
    blocking(app, move |app| set_pin(app, current.as_deref().map(String::as_str), &new_pin)).await
}

fn set_pin(app: &AppHandle, current: Option<&str>, new_pin: &str) -> Result<String, String> {
    if !valid_pin(new_pin) {
        return Err(PIN_SHAPE.to_owned());
    }
    let existing = stored_verifier(app)?;
    if let Some(kept) = &existing {
        let given = current.filter(|c| !c.is_empty()).ok_or_else(|| "Type the current PIN to change it.".to_owned())?;
        state(app)?.attempt(kept.expose(), given).map_err(|denied| denied.text())?;
    }
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let made = verifier(new_pin, &salt).ok_or_else(|| "The PIN could not be made into a verifier.".to_owned())?;
    let vaults = app.try_state::<Vaults>().ok_or_else(|| VAULT_NOT_READY.to_owned())?;
    let vault = vaults.vault().ok_or_else(|| VAULT_NOT_READY.to_owned())?;
    vault.put(SITE, FIELD, &Secret::new(made)).map_err(|e| format!("The PIN was not kept: {e}"))?;
    eprintln!("lock: the PIN was {}", if existing.is_some() { "changed" } else { "set" });
    Ok(if existing.is_some() { "Done: the PIN was changed.".to_owned() } else { "Done: the PIN is set.".to_owned() })
}

/// Removes the PIN, with the PIN; refused while any account is locked (it would have no way back in).
#[tauri::command]
pub(crate) async fn lock_clear_pin(webview: Webview, app: AppHandle, pin: String) -> Result<String, String> {
    only(&webview, &[PANEL])?;
    let pin = Zeroizing::new(pin);
    blocking(app, move |app| {
        check_pin(app, &pin)?;
        if state(app)?.any_locked() {
            return Err("Unlock every locked application first: /lock off <app> for each (/lock list names them).".to_owned());
        }
        let vaults = app.try_state::<Vaults>().ok_or_else(|| VAULT_NOT_READY.to_owned())?;
        let vault = vaults.vault().ok_or_else(|| VAULT_NOT_READY.to_owned())?;
        vault.remove(SITE).map_err(|e| format!("The PIN was not removed: {e}"))?;
        eprintln!("lock: the PIN was removed");
        Ok("Done: the PIN was removed.".to_owned())
    })
    .await
}

/// `/lock <app> [as <account>]`: locks that account at once. Needs a PIN to exist.
#[tauri::command]
pub(crate) async fn lock_mark(webview: Webview, app: AppHandle, application: String, account: Option<String>) -> Result<String, String> {
    only(&webview, &[PANEL])?;
    blocking(app, move |app| {
        let lock = state(app)?;
        if stored_verifier(app)?.is_none() {
            return Err(NO_PIN.to_owned());
        }
        let found = target(app, &application, account.as_deref())?;
        let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
        accounts::set_lock(&broker, found.def.profile, &found.account.id, Some(LOCK_PIN), &crate::app_state::stamp_now())?;
        lock.lock_profile(&found.account.profile);
        crate::tabs::lock_changed(app)?;
        Ok(format!(
            "{} is locked ({}). Its page keeps running behind the lock and is closed to Lumi and to every command until /lock unlock {} is answered with the PIN, or its tab's lock panel.",
            found.name(),
            found.applications(),
            found.def.id
        ))
    })
    .await
}

/// `/lock off <app> [as <account>]`: takes the lock off that account, with the PIN.
#[tauri::command]
pub(crate) async fn lock_off(
    webview: Webview,
    app: AppHandle,
    application: String,
    account: Option<String>,
    pin: String,
) -> Result<String, String> {
    only(&webview, &[PANEL])?;
    let pin = Zeroizing::new(pin);
    blocking(app, move |app| {
        let lock = state(app)?;
        let found = target(app, &application, account.as_deref())?;
        if !lock.is_locked(&found.account.profile) {
            return Err(format!("{} is not locked.", found.name()));
        }
        check_pin(app, &pin)?;
        let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
        accounts::set_lock(&broker, found.def.profile, &found.account.id, None, &crate::app_state::stamp_now())?;
        lock.release_profile(&found.account.profile);
        crate::tabs::lock_changed(app)?;
        Ok(format!("Done: {} is no longer locked.", found.name()))
    })
    .await
}

/// Unlocks that account for this run, with the PIN: open while its person is on it, closed again 60 s after they leave it. From
/// Lumi's panel (`/lock unlock`) and from the lock panel of the main window.
#[tauri::command]
pub(crate) async fn lock_unlock(
    webview: Webview,
    app: AppHandle,
    application: String,
    account: Option<String>,
    pin: String,
) -> Result<String, String> {
    only(&webview, &[PANEL, MAIN])?;
    let pin = Zeroizing::new(pin);
    blocking(app, move |app| {
        let lock = state(app)?;
        let found = target(app, &application, account.as_deref())?;
        if !lock.is_locked(&found.account.profile) {
            return Err(format!("{} is not locked.", found.name()));
        }
        check_pin(app, &pin)?;
        lock.open_profile(&found.account.profile);
        crate::tabs::lock_changed(app)?;
        eprintln!("lock: {} unlocked", found.account.profile);
        Ok(format!("Done: {} is unlocked.", found.name()))
    })
    .await
}

/// One row of `/lock list`: the applications that share the account's session, the account's name, and whether it is closed now.
type Row = (String, String, bool);

/// `/lock list`'s answer from its rows.
fn listing(rows: &[Row]) -> String {
    if rows.is_empty() {
        return "No account is locked.".to_owned();
    }
    let noun = if rows.len() == 1 { "account is" } else { "accounts are" };
    let lines = rows
        .iter()
        .map(|(applications, name, closed)| format!("{applications} · {name}: {}", if *closed { "closed" } else { "unlocked now" }));
    format!("{} {noun} locked:\n{}", rows.len(), lines.collect::<Vec<_>>().join("\n"))
}

/// `/lock list`: the locked accounts, each closed or unlocked now. Names only.
#[tauri::command]
pub(crate) async fn lock_list(webview: Webview, app: AppHandle) -> Result<String, String> {
    only(&webview, &[PANEL])?;
    blocking(app, |app| {
        let lock = state(app)?;
        let broker = app.try_state::<Arc<Broker>>().ok_or_else(|| "the database is not available".to_owned())?;
        let mut families: Vec<&str> = apps::APPS.iter().filter(|a| a.kind != Kind::Browser).map(|a| a.profile).collect();
        families.sort_unstable();
        families.dedup();
        let now = now_ms();
        let mut rows: Vec<Row> = Vec::new();
        for family in families {
            for found in accounts::locked(&broker, family)? {
                let closed = lock.session().closed(&found.profile, now);
                rows.push((sharing(family), found.name, closed));
            }
        }
        Ok(listing(&rows))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A salt a test uses; a real one is random (`set_pin`).
    const SALT: [u8; 16] = [7; 16];

    /// The digits of a PIN the tests use, built at run time like every value of this kind.
    fn pin(digits: usize) -> String {
        (0..digits).map(|n| char::from(b'1' + u8::try_from(n % 9).unwrap())).collect()
    }

    /// A verifier made with the cheapest parameters Argon2 accepts, so a test that verifies many times stays fast; `matches` reads
    /// the parameters from the string, so it verifies it as it would a real one.
    fn cheap(pin: &str) -> String {
        cheap_with(pin, &SALT)
    }

    fn cheap_with(pin: &str, salt: &[u8]) -> String {
        let params = Params::new(8, 1, 1, None).expect("the cheapest parameters");
        hashed(&Argon2::new(Algorithm::Argon2id, Version::V0x13, params), pin, salt).expect("a verifier")
    }

    #[test]
    fn a_new_pin_is_six_to_twelve_ascii_digits() {
        assert!(!valid_pin(&pin(5)), "five digits");
        assert!(valid_pin(&pin(6)), "six digits");
        assert!(valid_pin(&pin(12)), "twelve digits");
        assert!(!valid_pin(&pin(13)), "thirteen digits");
        assert!(!valid_pin(""), "empty");
        assert!(!valid_pin("12a456"), "a letter");
        assert!(!valid_pin("123456 "), "a space");
        assert!(!valid_pin("-12345"), "a sign");
        assert!(!valid_pin("１２３４５"), "full-width digits are not ASCII digits (and are longer than 6 bytes)");
        assert!(!valid_pin("١٢٣٤٥٦"), "Arabic-Indic digits are refused");
    }

    #[test]
    fn a_verifier_is_an_argon2id_phc_string_with_its_salt_and_matches_only_its_pin() {
        let right = pin(6);
        let made = verifier(&right, &SALT).expect("a verifier");
        assert!(made.starts_with("$argon2id$v=19$"), "{made}");
        assert!(!made.contains(&right), "the PIN is not in its verifier");
        assert!(matches(&made, &right));
        assert!(!matches(&made, &pin(7)), "another PIN");
        assert_eq!(gate_of(Ok(Some(&made))), GateState::Active, "a PIN set now approves what Lumi proposes");
        // (the default parameters are slow in a test build: the cases below use the cheapest ones, which `matches` reads from the string)
        let quick = cheap(&right);
        assert!(!matches(&quick, ""), "no PIN");
        assert!(!matches(&quick, &format!("{right} ")), "the PIN with a space");
        assert_eq!(quick, cheap(&right), "the same salt makes the same verifier");
        assert_ne!(quick, cheap_with(&right, &[8; 16]), "another salt makes another one");
        assert_ne!(cheap(&pin(5)), quick, "another PIN makes another one");
    }

    #[test]
    fn lumi_is_told_the_gate_is_active_only_with_a_pin_that_may_approve() {
        assert_eq!(gate_of(Ok(None)), GateState::InitializationPending, "no PIN");
        let older = hashed(&Argon2::default(), &pin(4), &SALT).expect("a verifier");
        assert!(matches(&older, &pin(4)), "the older PIN still opens a locked account");
        assert_eq!(gate_of(Ok(Some(&older))), GateState::InitializationPending, "and approves nothing");
        assert_eq!(gate_of(Ok(Some("plain"))), GateState::InitializationPending, "a text that is no verifier");
        assert_eq!(gate_of(Err(())), GateState::RecoveryRequired, "the vault could not be read");
    }

    #[test]
    fn a_salt_that_is_too_short_or_too_long_makes_no_verifier() {
        assert_eq!(verifier(&pin(4), &[1; 7]), None);
        assert_eq!(verifier(&pin(4), &[]), None);
        assert_eq!(verifier(&pin(4), &[1; 49]), None);
    }

    #[test]
    fn a_text_that_is_not_a_verifier_matches_nothing() {
        let right = pin(5);
        let made = cheap(&right);
        let truncated = &made[..made.len() - 4];
        for bad in ["", "plain", right.as_str(), "$argon2id$", "$argon2id$v=19$m=8,t=1,p=1$", "argon2id$salt$hash", truncated] {
            assert!(!matches(bad, &right), "{bad:?}");
        }
        assert!(matches(&made, &right), "the cheap verifier itself matches, so the refusals above are the text's");
        let other = made.replacen("$argon2id$", "$argon2i$", 1);
        assert!(!matches(&other, &right), "a hash made for another variant does not match");
    }

    #[test]
    fn an_unlock_runs_out_at_the_grace_and_not_before() {
        assert!(!closed_again(None, 1_000_000, GRACE_MS), "the person is still on it");
        assert!(!closed_again(Some(10_000), 10_000, GRACE_MS), "the moment they left");
        assert!(!closed_again(Some(10_000), 69_999, GRACE_MS), "59 999 ms after");
        assert!(closed_again(Some(10_000), 70_000, GRACE_MS), "60 000 ms after");
        assert!(closed_again(Some(10_000), 70_001, GRACE_MS));
        assert!(!closed_again(Some(10_000), 5_000, GRACE_MS), "a clock that reads earlier than the leaving does not close it");
        assert!(closed_again(Some(0), u64::MAX, GRACE_MS), "the far end of the clock");
        assert!(closed_again(Some(u64::MAX), u64::MAX, 0), "a grace of nothing closes at once");
    }

    #[test]
    fn five_wrong_pins_are_free_and_each_one_after_waits_thirty_seconds() {
        let at = 100_000;
        for wrong in 0..FREE_TRIES {
            assert_eq!(must_wait(wrong, Some(at), at), None, "{wrong} wrong in a row");
        }
        assert_eq!(must_wait(4, Some(at), at), None, "4 wrong");
        assert_eq!(must_wait(5, Some(at), at), Some(30), "5 wrong: the next try waits the whole 30 s");
        assert_eq!(must_wait(6, Some(at), at), Some(30), "6 wrong");
        assert_eq!(must_wait(u32::MAX, Some(at), at), Some(30), "the count never wraps");
        assert_eq!(must_wait(5, None, at), None, "no wrong PIN was ever stamped");
    }

    #[test]
    fn the_wait_ends_at_thirty_seconds_exactly_and_counts_down_in_whole_seconds_rounded_up() {
        let at = 100_000;
        assert_eq!(must_wait(5, Some(at), at + 1), Some(30), "29 999 ms left");
        assert_eq!(must_wait(5, Some(at), at + 1_000), Some(29));
        assert_eq!(must_wait(5, Some(at), at + 29_000), Some(1));
        assert_eq!(must_wait(5, Some(at), at + 29_999), Some(1), "1 ms left is 1 s");
        assert_eq!(must_wait(5, Some(at), at + 30_000), None, "30 000 ms: the wait is over");
        assert_eq!(must_wait(5, Some(at), at + 30_001), None);
        assert_eq!(must_wait(5, Some(at), at - 1), Some(30), "a clock earlier than the wrong PIN does not underflow");
    }

    #[test]
    fn a_wrong_pin_is_counted_a_right_one_resets_and_the_sixth_try_waits() {
        let lock = LockState::default();
        let (right, wrong) = (pin(6), pin(7));
        let made = cheap(&right);
        let time = Cell::new(1_000u64);
        let clock = || time.get();
        for n in 1..=5 {
            assert_eq!(lock.attempt_with(&made, &wrong, clock), Err(Denied::Wrong), "wrong {n}");
        }
        // five wrong in a row: the next try waits, even with the right PIN
        assert_eq!(lock.attempt_with(&made, &right, clock), Err(Denied::Wait(30)));
        time.set(1_000 + 29_999);
        assert_eq!(lock.attempt_with(&made, &right, clock), Err(Denied::Wait(1)));
        assert_eq!(lock.attempts.lock().unwrap().wrong, 5, "a try that waited was not counted");
        time.set(1_000 + 30_000);
        assert_eq!(lock.attempt_with(&made, &right, clock), Ok(()), "the wait is over and the PIN is right");
        assert_eq!(lock.attempts.lock().unwrap().wrong, 0, "a right PIN resets the count");
        // after the reset the five free tries are back
        for _ in 0..5 {
            assert_eq!(lock.attempt_with(&made, &wrong, clock), Err(Denied::Wrong));
        }
        assert_eq!(lock.attempt_with(&made, &wrong, clock), Err(Denied::Wait(30)));
    }

    #[test]
    fn a_wrong_pin_after_the_wait_is_counted_and_starts_the_wait_again() {
        let lock = LockState::default();
        let (right, wrong) = (pin(4), pin(5));
        let made = cheap(&right);
        let time = Cell::new(0u64);
        let clock = || time.get();
        for _ in 0..5 {
            let _ = lock.attempt_with(&made, &wrong, clock);
        }
        time.set(30_000);
        assert_eq!(lock.attempt_with(&made, &wrong, clock), Err(Denied::Wrong), "the sixth try is made after the wait, and is wrong");
        assert_eq!(lock.attempt_with(&made, &right, clock), Err(Denied::Wait(30)), "so the seventh waits again");
        assert_eq!(Denied::Wait(7).text(), "Too many wrong PINs: try again in 7 s.");
        assert_eq!(Denied::Wrong.text(), "Wrong PIN.");
    }

    #[test]
    fn every_locked_account_starts_closed_and_an_unlock_holds_while_its_person_is_on_it() {
        let lock = LockState::default();
        lock.lock_profile("whatsapp");
        lock.lock_profile("whatsapp--work");
        let tabs = [Some("whatsapp"), Some("whatsapp--work"), Some("teams"), None];
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 0), [true, true, false, false], "locked ones closed, others and Home not");
        lock.open_profile("whatsapp");
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 10), [false, true, false, false]);
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 10_000_000), [false, true, false, false], "on it for any length of time");
        assert!(lock.is_locked("whatsapp") && lock.any_locked());
    }

    #[test]
    fn an_unlock_closes_sixty_seconds_after_the_person_leaves_and_a_return_after_that_does_not_renew_it() {
        let lock = LockState::default();
        lock.lock_profile("whatsapp");
        lock.open_profile("whatsapp");
        let tabs = [Some("whatsapp"), None];
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 1_000), [false, false]);
        // the person goes to the tab at Home (no profile)
        assert_eq!(lock.flags_at(None, &tabs, 5_000), [false, false], "just left");
        assert_eq!(lock.flags_at(None, &tabs, 5_000 + 59_999), [false, false], "59 999 ms after");
        // back on it in time: held open again, and the clock starts over when they leave again
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 5_000 + 59_999), [false, false]);
        assert_eq!(lock.flags_at(None, &tabs, 70_000), [false, false]);
        assert_eq!(lock.flags_at(None, &tabs, 70_000 + 60_000), [true, false], "60 000 ms after the second leaving");
        // returning later does not bring it back
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 70_000 + 3_600_000), [true, false]);
    }

    #[test]
    fn a_return_after_the_grace_with_no_look_in_between_finds_it_closed() {
        let lock = LockState::default();
        lock.lock_profile("teams");
        lock.open_profile("teams");
        let tabs = [Some("teams")];
        assert_eq!(lock.flags_at(Some("teams"), &tabs, 0), [false]);
        assert_eq!(lock.flags_at(None, &tabs, 100), [false], "left at 100");
        // nothing asks for two minutes, then the person selects the tab: the grace is read before the selection renews anything
        assert_eq!(lock.flags_at(Some("teams"), &tabs, 120_100), [true]);
    }

    #[test]
    fn locking_closes_at_once_releasing_opens_for_good_and_a_profile_that_is_not_locked_cannot_be_unlocked() {
        let lock = LockState::default();
        lock.open_profile("slack");
        assert!(!lock.is_locked("slack"), "opening something that is not locked locks nothing");
        assert_eq!(lock.flags_at(Some("slack"), &[Some("slack")], 0), [false]);
        lock.lock_profile("slack");
        lock.open_profile("slack");
        assert_eq!(lock.flags_at(Some("slack"), &[Some("slack")], 1), [false]);
        lock.lock_profile("slack");
        assert_eq!(lock.flags_at(Some("slack"), &[Some("slack")], 2), [true], "locked again while open: closed at once");
        lock.release_profile("slack");
        assert!(!lock.any_locked());
        assert_eq!(lock.flags_at(Some("slack"), &[Some("slack")], 3), [false]);
    }

    #[test]
    fn two_accounts_of_one_application_are_locked_and_unlocked_on_their_own() {
        let lock = LockState::default();
        lock.lock_profile("whatsapp");
        lock.lock_profile("whatsapp--work");
        lock.open_profile("whatsapp--work");
        let tabs = [Some("whatsapp"), Some("whatsapp--work")];
        assert_eq!(lock.flags_at(Some("whatsapp--work"), &tabs, 0), [true, false]);
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 1), [true, false], "going to the closed one starts the open one's grace");
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 60_001), [true, true]);
    }

    #[test]
    fn the_listing_names_the_applications_the_account_and_whether_it_is_closed() {
        assert_eq!(listing(&[]), "No account is locked.");
        let one = [("WhatsApp".to_owned(), "Work".to_owned(), true)];
        assert_eq!(listing(&one), "1 account is locked:\nWhatsApp · Work: closed");
        let two = [one[0].clone(), ("Gmail, Google Chat".to_owned(), "Default".to_owned(), false)];
        assert_eq!(listing(&two), "2 accounts are locked:\nWhatsApp · Work: closed\nGmail, Google Chat · Default: unlocked now");
    }

    #[test]
    fn the_google_applications_share_one_lock_and_the_browser_has_none() {
        let google = sharing("gmail");
        for name in ["Gmail", "Google Chat", "Google Calendar", "Google Drive"] {
            assert!(google.contains(name), "{google}");
        }
        assert_eq!(sharing("whatsapp"), "WhatsApp");
        assert!(!sharing("web").contains("Browser"), "the Browser is not an application with accounts");
    }

    fn unknown_lock() -> LockState {
        let lock = LockState::default();
        lock.session().apply_read(Err("the database is not available".to_owned()));
        lock
    }

    #[test]
    fn an_account_profile_is_one_of_an_application_with_accounts_and_never_the_browser_or_a_stranger() {
        for profile in ["whatsapp", "whatsapp--work", "gmail", "gmail--a--b", "linkedin"] {
            assert!(account_profile(profile), "{profile}");
        }
        for profile in ["web", "web--x", "", "nothing", "--work", "whatsap"] {
            assert!(!account_profile(profile), "{profile:?}");
        }
        assert!(held(true, false, "web"), "a row that says locked is held whatever the profile");
        assert!(held(false, true, "slack"), "unknown and an account's profile");
        assert!(!held(false, true, "web"), "unknown, but the Browser has no accounts");
        assert!(!held(false, false, "slack"), "known and not locked");
    }

    #[test]
    fn when_the_list_cannot_be_read_every_account_is_closed_and_the_browser_and_home_are_not() {
        let lock = unknown_lock();
        let tabs = [Some("whatsapp"), Some("gmail--work"), Some("web"), None];
        assert_eq!(lock.flags_at(Some("whatsapp"), &tabs, 0), [true, true, false, false]);
        assert!(lock.is_locked("whatsapp") && lock.is_locked("jobs--x"));
        assert!(!lock.is_locked("web"));
        let session = lock.session();
        assert!(session.unknown && session.locked.is_empty());
    }

    #[test]
    fn an_unreadable_list_still_needs_the_pin_to_open_an_account_and_the_grace_still_ends_it() {
        let lock = unknown_lock();
        let tabs = [Some("slack")];
        // not locked by any row, yet held: unlocking it is allowed only through the same PIN path (`lock_unlock` checks `holds`)
        lock.open_profile("slack");
        assert_eq!(lock.flags_at(Some("slack"), &tabs, 1), [false], "unlocked with the PIN, on it");
        assert_eq!(lock.flags_at(None, &tabs, 5_000), [false], "just left");
        assert_eq!(lock.flags_at(None, &tabs, 5_000 + GRACE_MS), [true], "closed again at the grace");
        lock.open_profile("web");
        assert!(!lock.session().open.contains_key("web"), "the Browser is not held, so nothing is opened for it");
    }

    #[test]
    fn removing_the_pin_is_refused_while_the_list_is_unknown_because_any_account_may_be_locked() {
        assert!(unknown_lock().any_locked(), "an unknown list may hold a locked account");
        assert!(!LockState::default().any_locked(), "a known empty list is the only one that allows removing the PIN");
        let one = LockState::default();
        one.lock_profile("slack");
        assert!(one.any_locked());
    }

    #[test]
    fn a_successful_read_ends_the_unknown_state_and_only_the_locked_accounts_stay_closed() {
        let lock = unknown_lock();
        lock.open_profile("slack");
        let found: HashSet<String> = ["whatsapp".to_owned()].into_iter().collect();
        lock.session().apply_read(Ok(found));
        assert!(!lock.session().unknown);
        let tabs = [Some("whatsapp"), Some("slack"), Some("teams")];
        assert_eq!(lock.flags_at(Some("teams"), &tabs, 10), [true, false, false], "slack is no longer held; its stale unlock is forgotten");
        assert!(lock.session().open.is_empty());
    }

    #[test]
    fn a_failed_read_keeps_the_list_it_had_and_starts_the_unknown_state() {
        let lock = LockState::default();
        lock.lock_profile("teams");
        lock.session().apply_read(Err("a family failed".to_owned()));
        {
            let session = lock.session();
            assert!(session.locked.contains("teams") && session.unknown);
        }
        lock.session().apply_read(Ok(HashSet::new()));
        {
            let session = lock.session();
            assert!(!session.unknown && session.locked.is_empty(), "the new list replaces the old one");
        }
        assert_eq!(lock.flags_at(None, &[Some("teams")], 0), [false]);
    }

    #[test]
    fn a_read_that_fails_again_while_unknown_changes_nothing() {
        let lock = unknown_lock();
        lock.session().apply_read(Err("still down".to_owned()));
        assert!(lock.session().unknown);
        assert_eq!(lock.flags_at(None, &[Some("x")], 0), [true]);
    }

    #[test]
    fn the_lock_names_no_pin_in_its_debug_text_or_its_refusals() {
        let lock = LockState::default();
        let right = pin(8);
        let made = cheap(&right);
        let _ = lock.attempt_with(&made, &pin(9), || 0);
        let shown = format!("{lock:?} {:?} {}", Denied::Wrong, Denied::Wrong.text());
        assert!(!shown.contains(&right) && !shown.contains(&pin(9)), "{shown}");
        assert!(!format!("{:?}", Secret::new(made.clone())).contains(&made), "the verifier in its Secret is redacted too");
    }
}
