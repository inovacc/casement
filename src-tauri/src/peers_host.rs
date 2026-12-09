//! Casement as a Lumi to Lumi peer (B-75): Lumi spec/14 v1 over the local link, through the shared crate
//! `inovacc-shared/peers` (the underlying layer L2L keeps).
//!
//! - **Identity.** One instance id and its keys, generated once and sealed in the Credential Manager under
//!   [`IDENTITY_TARGET`] (the instance id, a newline, the 64 secret bytes); never written anywhere else.
//! - **Registry and pipe.** At start this instance writes `%LOCALAPPDATA%\Lumi\instances\<id>.json` and answers on
//!   `\\.\pipe\lumi-<id>` (the crate's DACL: this Windows user only); the entry is removed at exit.
//! - **Pairing** (operator, 2026-11-26: no code). `/peers pair <n | name>` (the person's act, R-14.4) sends one request;
//!   the other side's person sees its logo, its name and accept or refuse. A request another instance sends here shows
//!   the same notice in the panel (`peer-pair` event); `/peers accept` or `/peers refuse` answers it. The crate refuses a
//!   caller the registry does not list under its process before the notice. `/peers revoke <n | name>` removes a pair and
//!   its grants in one step. The six-digit pairing of the first version (`/peers match`) still answers an older peer.
//! - **Peers.** `<app local data>/lumi/peer-pairings.json`: the other instance's public keys, name, icon and the scopes it granted this instance (dropped at their expires_at).
//! - **Asking.** `/peers call <peer> <tool> [json args]`: a call; when the peer answers `peer.scope_missing`, Casement
//!   sends one `lumi.scope.request` for the scope it names and, on approval, retries the call once (section 4.3 step 2).
//! - **Answering.** Casement offers no scope to peers yet: a scope request is refused `peer.scope_refused`, a call
//!   `peer.scope_missing`. Its mail, recruiters and kept posts become scopes in the next slice (B-75).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use peers::identity::{Identity, PublicIdentity};
#[allow(deprecated)]
use peers::link::{Host, PairRequest, PairingPrompt, SessionEvent};
use peers::registry;
use peers::wire::PeerError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

/// The Credential Manager target the instance's identity rests under.
pub const IDENTITY_TARGET: &str = "InovaCC.Casement.Lumi.PeerIdentity";
const NAME: &str = "Casement";
const REASON: &str = "The person asked for it in Casement's Lumi panel.";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub(crate) peer: PublicIdentity,
    icon: Option<String>,
    paired_at: String,
    /// What this peer granted this instance (B-78). Absent in files written before 2026-11-26.
    #[serde(default)]
    grants: Vec<Grant>,
    /// Set while an accept this side sent waits for the peer's first authenticated session (spec/14, a lost accept);
    /// past it, the pairing is dropped. `None` once paired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_until: Option<String>,
    /// Who calls whom (spec/14): `asks` (this side asked to pair, it calls the other), `answers` (this side accepted, it
    /// answers the other), `both`. Pairings made before 2026-11-26 with the six digits were mutual: `both`.
    #[serde(default = "mutual")]
    pub(crate) direction: String,
}

fn mutual() -> String {
    "both".into()
}

/// The direction after a new pairing `new` (`asks` or `answers`) with a peer this side already had as `prev`.
fn merged(prev: Option<&str>, new: &str) -> String {
    match prev {
        Some(p) if p == "both" || p != new => "both".into(),
        _ => new.into(),
    }
}

/// The pairings without the accepts whose peer never opened a session in time.
fn without_lost(all: Vec<Stored>, now: chrono::DateTime<chrono::Utc>) -> Vec<Stored> {
    all.into_iter()
        .filter(|s| match s.pending_until.as_deref().map(chrono::DateTime::parse_from_rfc3339) {
            None => true,
            Some(Ok(t)) => t > now,
            Some(Err(_)) => false,
        })
        .collect()
}

/// One scope a peer granted, as its `lumi.scope.result` reported it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Grant {
    pub(crate) scope: String,
    pub(crate) status: String,
    pub(crate) expires_at: Option<String>,
}

/// Which grants a pairing keeps across restarts (spec/14 section 3): only an `active` grant whose `expires_at` reads as
/// RFC 3339 and lies after `now`. A `once` grant is spent by its one call (or 10 minutes unused), and an `active` one
/// without `expires_at` (`wanted_days` 0) ends with its session: neither outlives the call that used it. An `expires_at`
/// that does not read counts as expired (failing closed).
fn keeps(g: &Grant, now: chrono::DateTime<chrono::Utc>) -> Keep {
    if g.status != "active" {
        return Keep::Spent;
    }
    match g.expires_at.as_deref().map(chrono::DateTime::parse_from_rfc3339) {
        Some(Ok(t)) if t > now => Keep::Yes,
        Some(Ok(_)) => Keep::Expired,
        Some(Err(_)) => Keep::Unreadable,
        None => Keep::Spent,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keep {
    Yes,
    Expired,
    Spent,
    Unreadable,
}

/// The grants still in force at `now`, and how many were dropped for an `expires_at` that does not read.
fn live_grants(grants: Vec<Grant>, now: chrono::DateTime<chrono::Utc>) -> (Vec<Grant>, usize) {
    let unreadable = grants.iter().filter(|g| keeps(g, now) == Keep::Unreadable).count();
    (grants.into_iter().filter(|g| keeps(g, now) == Keep::Yes).collect(), unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_owned()
    }

    #[test]
    fn links_shows_one_row_per_name_active_if_any_entry_listens() {
        // C-13-links-1: two "Ledger" entries, the newer one left by a crash; "Orchard" listening.
        let registry = vec![(s("Orchard"), s("o1"), true), (s("Ledger"), s("l-dead"), false), (s("Ledger"), s("l1"), true)];
        let rows = link_rows(&registry, &[], None);
        assert_eq!(
            rows,
            vec![
                LinkRow { name: s("Ledger"), active: true, state: s("not paired") },
                LinkRow { name: s("Orchard"), active: true, state: s("not paired") },
            ]
        );
    }

    #[test]
    fn links_lists_a_paired_agent_with_no_registry_entry_as_not_active() {
        // C-13-links-2.
        let rows = link_rows(&[], &[(s("bridge"), s("b1"), s("2026-12-01T10:00:00Z"), false)], None);
        assert_eq!(rows, vec![LinkRow { name: s("bridge"), active: false, state: s("paired 2026-12-01T10:00:00Z") }]);
    }

    #[test]
    fn links_shows_a_request_waiting_here_and_an_unconfirmed_accept_as_pending() {
        let registry = vec![(s("Alpha"), s("p1"), true), (s("Beta"), s("so1"), true)];
        let stored = vec![(s("Beta"), s("so1"), s("2026-12-04T12:00:00Z"), true)];
        let rows = link_rows(&registry, &stored, Some("Alpha"));
        assert_eq!(rows[0], LinkRow { name: s("Alpha"), active: true, state: s("pending") });
        assert_eq!(rows[1], LinkRow { name: s("Beta"), active: true, state: s("pending") });
        // A paired peer stays paired when it asks again.
        let paired = vec![(s("Alpha"), s("p1"), s("2026-12-02T09:00:00Z"), false)];
        assert_eq!(link_rows(&registry[..1], &paired, Some("Alpha"))[0].state, "paired 2026-12-02T09:00:00Z");
    }

    #[test]
    fn links_has_no_rows_with_nobody_around() {
        // C-13-links-5: the command says so in one line (`links`).
        assert!(link_rows(&[], &[], None).is_empty());
    }

    fn g(scope: &str, status: &str, until: Option<&str>) -> Grant {
        Grant { scope: scope.into(), status: status.into(), expires_at: until.map(str::to_owned) }
    }

    fn at(t: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&chrono::Utc)
    }

    #[test]
    fn an_expired_grant_is_dropped_and_a_live_one_stays() {
        let (kept, _) = live_grants(
            vec![g("read.old", "active", Some("2026-11-26T19:59:59Z")), g("read.new", "active", Some("2026-11-27T00:00:00Z"))],
            at("2026-11-26T20:00:00Z"),
        );
        assert_eq!(kept.iter().map(|g| g.scope.as_str()).collect::<Vec<_>>(), ["read.new"]);
    }

    /// spec/14 section 3: `once` -> `expired` once its one call passed authorization; it is never shown active later.
    #[test]
    fn a_once_grant_is_not_kept() {
        let (kept, _) = live_grants(
            vec![g("read.lumi", "once", Some("2026-11-27T00:00:00Z")), g("read.lumi", "once", None)],
            at("2026-11-26T20:00:00Z"),
        );
        assert!(kept.is_empty(), "{kept:?}");
    }

    /// An `active` grant without `expires_at` is one of `wanted_days` 0: it ends with its session.
    #[test]
    fn a_session_grant_is_not_kept() {
        let (kept, _) = live_grants(vec![g("read.lumi", "active", None)], at("2026-11-26T20:00:00Z"));
        assert!(kept.is_empty(), "{kept:?}");
    }

    /// An `expires_at` that does not read fails closed, and is counted so the listing says so.
    #[test]
    fn an_unreadable_expiry_is_dropped_and_counted() {
        let (kept, unreadable) = live_grants(vec![g("read.odd", "active", Some("tomorrow"))], at("2026-11-26T20:00:00Z"));
        assert!(kept.is_empty(), "{kept:?}");
        assert_eq!(unreadable, 1);
    }

    #[test]
    fn scope_days_run_from_1_to_30() {
        assert_eq!(scope_args("gamma read.lumi 7"), Ok(("gamma", "read.lumi", 7)));
        assert_eq!(scope_args("gamma read.lumi 30").map(|a| a.2), Ok(30));
        for bad in ["gamma read.lumi 0", "gamma read.lumi 31", "gamma read.lumi x", "gamma read.lumi", "gamma read.lumi 3 more"] {
            assert!(scope_args(bad).is_err(), "{bad}");
        }
    }

    fn stored(name: &str, grants: Vec<Grant>) -> Stored {
        Stored {
            peer: Identity::generate(name).public(),
            icon: None,
            paired_at: "2026-11-26T20:00:00Z".into(),
            grants,
            pending_until: None,
            direction: "both".into(),
        }
    }

    #[test]
    fn a_revoke_takes_the_pair_and_all_its_grants_and_leaves_the_others() {
        let gamma = stored(
            "Gamma",
            vec![g("read.whatsapp", "active", Some("2026-12-01T00:00:00Z")), g("read.lumi", "active", Some("2026-12-03T00:00:00Z"))],
        );
        let alpha = stored("Alpha", vec![g("read.notes", "active", Some("2026-12-01T00:00:00Z"))]);
        let by_instance = gamma.peer.instance.clone();
        let (kept, gone) = without(vec![gamma.clone(), alpha.clone()], "gamma");
        assert_eq!(gone.unwrap().grants.len(), 2);
        assert_eq!(kept.iter().map(|s| s.peer.name.as_str()).collect::<Vec<_>>(), ["Alpha"]);
        assert_eq!(kept[0].grants.len(), 1, "another peer's grants stay");
        let (kept, gone) = without(vec![gamma, alpha], &by_instance);
        assert!(gone.is_some() && kept.len() == 1, "by instance too");
        let (kept, gone) = without(kept, "nobody");
        assert!(gone.is_none() && kept.len() == 1);
    }

    #[test]
    fn an_accept_whose_peer_never_opened_a_session_is_dropped_in_time_and_a_paired_one_stays() {
        let mut lost = stored("Lost", vec![]);
        lost.pending_until = Some("2026-11-26T20:09:59Z".into());
        let mut waiting = stored("Waiting", vec![]);
        waiting.pending_until = Some("2026-11-26T20:15:00Z".into());
        let mut odd = stored("Odd", vec![]);
        odd.pending_until = Some("soon".into());
        let paired = stored("Paired", vec![]);
        let kept = without_lost(vec![lost, waiting, odd, paired], at("2026-11-26T20:10:00Z"));
        assert_eq!(kept.iter().map(|s| s.peer.name.as_str()).collect::<Vec<_>>(), ["Waiting", "Paired"]);
    }

    #[test]
    fn a_pairing_the_other_way_makes_the_relation_both_and_an_old_file_reads_as_mutual() {
        assert_eq!(merged(None, "asks"), "asks");
        assert_eq!(merged(None, "answers"), "answers");
        assert_eq!(merged(Some("asks"), "asks"), "asks");
        assert_eq!(merged(Some("asks"), "answers"), "both");
        assert_eq!(merged(Some("answers"), "asks"), "both");
        assert_eq!(merged(Some("both"), "asks"), "both");
        let s: Stored = serde_json::from_value(serde_json::json!({
            "peer": serde_json::to_value(Identity::generate("Gamma").public()).unwrap(), "icon": null, "paired_at": "2026-11-26T18:16:42Z"
        }))
        .unwrap();
        assert_eq!(s.direction, "both");
    }

    #[test]
    fn of_two_pairs_with_one_name_the_running_one_is_chosen_and_otherwise_the_id_is_asked() {
        let old = stored("Gamma", vec![]);
        let live = stored("Gamma", vec![]);
        let alpha = stored("Alpha", vec![]);
        let all = vec![old.clone(), live.clone(), alpha.clone()];
        let running = [live.peer.instance.clone()];
        assert_eq!(pick(all.clone(), "gamma", None, &running).unwrap().peer.instance, live.peer.instance);
        assert_eq!(
            pick(all.clone(), &old.peer.instance, None, &running).unwrap().peer.instance,
            old.peer.instance,
            "the id picks even a stopped one"
        );
        assert_eq!(
            pick(all.clone(), "1", Some(&live.peer.instance), &[]).unwrap().peer.instance,
            live.peer.instance,
            "a /peers list number"
        );
        assert_eq!(pick(all.clone(), "alpha", None, &[]).unwrap().peer.name, "Alpha", "one of that name, running or not");
        let none = pick(all.clone(), "gamma", None, &[]).unwrap_err();
        assert!(none.contains("none is running") && none.contains(&old.peer.instance), "{none}");
        let both = pick(all.clone(), "gamma", None, &[old.peer.instance.clone(), live.peer.instance.clone()]).unwrap_err();
        assert!(both.contains("more than one is running"), "{both}");
        assert!(pick(all, "nobody", None, &running).is_err());
    }

    #[test]
    fn the_notice_names_the_peer_says_it_can_only_ask_and_offers_accept_or_refuse() {
        let n = notice("Gamma");
        assert!(n.starts_with("Gamma wants to talk with your Lumi."));
        assert!(n.contains("It can only ask: each read or action still needs your permission."));
        assert!(n.contains("/peers accept") && n.contains("/peers refuse"));
        assert!(!n.chars().any(|c| c.is_ascii_digit()), "no code to compare");
        assert!(own_icon().starts_with("data:image/png;base64,") && own_icon().len() <= 32 * 1024);
    }

    #[test]
    fn a_pairing_file_from_before_grants_still_reads() {
        let s: Stored = serde_json::from_value(serde_json::json!({
            "peer": serde_json::to_value(Identity::generate("Gamma").public()).unwrap(),
            "icon": null,
            "paired_at": "2026-11-26T18:16:42Z"
        }))
        .unwrap();
        assert!(s.grants.is_empty());
    }
}

struct Pending {
    prompt: PairingPrompt,
    decide: Option<oneshot::Sender<bool>>,
}

/// Another Lumi asking to pair, waiting for the person's accept or refusal (operator, 2026-11-26: its logo, its name,
/// accept or refuse, nothing more).
struct Incoming {
    peer: PublicIdentity,
    decide: oneshot::Sender<bool>,
}

/// The words of the notice, shown with the other application's logo.
fn notice(name: &str) -> String {
    format!("{name} wants to talk with your Lumi. It can only ask: each read or action still needs your permission.\nAccept: /peers accept · Refuse: /peers refuse")
}

/// Casement's own logo for the other side's notice: the 32 px icon as a `data:image/png` (567 bytes, under the 32 KiB bound).
fn own_icon() -> String {
    use base64::Engine as _;
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(include_bytes!("../icons/32x32.png")))
}

/// The stored pair `which` names: its instance id; a number of `/peers list` (resolved to an instance by the caller into
/// `numbered`); or a name. Two pairs may share a name (an old pairing of an instance that is gone): then the one running
/// now is chosen, and with none or more than one running the person is asked for the instance id.
fn pick(all: Vec<Stored>, which: &str, numbered: Option<&str>, running: &[String]) -> Result<Stored, String> {
    let which = which.trim();
    if let Some(s) = all.iter().find(|s| s.peer.instance == which || Some(s.peer.instance.as_str()) == numbered) {
        return Ok(s.clone());
    }
    let named: Vec<Stored> = all.into_iter().filter(|s| s.peer.name.eq_ignore_ascii_case(which)).collect();
    match named.len() {
        0 => Err(format!("{which} is not a paired peer. /peers pair <n> first.")),
        1 => Ok(named.into_iter().next().expect("one")),
        n => {
            let live: Vec<Stored> = named.iter().filter(|s| running.contains(&s.peer.instance)).cloned().collect();
            match live.len() {
                1 => Ok(live.into_iter().next().expect("one")),
                0 => Err(format!(
                    "{n} paired peers are named {which} and none is running now: give the instance id ({}).",
                    named.iter().map(|s| s.peer.instance.as_str()).collect::<Vec<_>>().join(", ")
                )),
                _ => Err(format!(
                    "{n} paired peers are named {which} and more than one is running: give the instance id ({}).",
                    live.iter().map(|s| s.peer.instance.as_str()).collect::<Vec<_>>().join(", ")
                )),
            }
        }
    }
}

/// The pairings without the one `which` names (its instance or its name): the pair and every grant it held go together.
fn without(all: Vec<Stored>, which: &str) -> (Vec<Stored>, Option<Stored>) {
    let (gone, kept): (Vec<Stored>, Vec<Stored>) =
        all.into_iter().partition(|s| s.peer.instance == which || s.peer.name.eq_ignore_ascii_case(which));
    (kept, gone.into_iter().next())
}

/// The host seam's state.
pub(crate) struct PeerHost {
    id: Identity,
    file: PathBuf,
    app: Option<AppHandle>,
    incoming: Mutex<Option<Incoming>>,
    pending: Mutex<Option<Pending>>,
    code_ready: tokio::sync::Notify,
    log: Mutex<Vec<String>>,
    outcome: Mutex<Option<tauri::async_runtime::JoinHandle<Result<PublicIdentity, PeerError>>>>,
    /// The offer each peer sent in its last `lumi.hello`, by instance: which tool needs which scope (R-14.67).
    offers: Mutex<std::collections::HashMap<String, Value>>,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn load_identity() -> Result<Identity, String> {
    if let Ok(Some(blob)) = crate::credential::os_read(IDENTITY_TARGET) {
        if let Some(pos) = blob.iter().position(|b| *b == b'\n') {
            let instance = String::from_utf8_lossy(&blob[..pos]).into_owned();
            if let Some(id) = Identity::from_secret_bytes(&instance, NAME, &blob[pos + 1..]) {
                return Ok(id);
            }
        }
    }
    let id = Identity::generate(NAME);
    let mut blob = zeroize::Zeroizing::new(id.instance.as_bytes().to_vec());
    blob.push(b'\n');
    blob.extend_from_slice(&id.secret_bytes());
    crate::credential::os_write(IDENTITY_TARGET, &blob).map_err(|e| e.to_string())?;
    Ok(id)
}

impl PeerHost {
    /// The stored pair `which` names, by [`pick`] against the instances running now.
    pub(crate) fn find_peer(&self, which: &str) -> Result<Stored, String> {
        let running: Vec<String> = registry::default_dir()
            .map(|d| registry::list(&d, &self.id.instance).into_iter().map(|e| e.instance).collect())
            .unwrap_or_default();
        let numbered = which.trim().parse::<usize>().ok().and_then(|_| entry_of(self, which.trim())).map(|e| e.instance);
        pick(self.stored(), which, numbered.as_deref(), &running)
    }

    /// The offer `instance` sent in its last `lumi.hello` this run, if any.
    pub(crate) fn offer_of(&self, instance: &str) -> Option<Value> {
        self.offers.lock().expect("offers").get(instance).cloned()
    }

    pub(crate) fn stored(&self) -> Vec<Stored> {
        let all: Vec<Stored> = std::fs::read(&self.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let n = all.len();
        let kept = without_lost(all, chrono::Utc::now());
        if kept.len() != n {
            self.save(&kept);
        }
        kept
    }

    fn save(&self, all: &[Stored]) {
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.file, serde_json::to_vec_pretty(all).unwrap_or_default());
    }

    /// Keeps the grant a paired peer reported (`lumi.scope.result`) beside that pairing when it outlives this call
    /// ([`keeps`]), replacing one of the same scope; a spent or unreadable one only removes the old entry.
    fn record_grant(&self, instance: &str, grant: Grant) {
        let mut all = self.stored();
        let Some(s) = all.iter_mut().find(|s| s.peer.instance == instance) else { return };
        s.grants.retain(|g| g.scope != grant.scope);
        if keeps(&grant, chrono::Utc::now()) == Keep::Yes {
            s.grants.push(grant);
        }
        self.save(&all);
    }

    /// The grants of a paired peer still in force, and how many were dropped for an unreadable expiry; what is dropped
    /// leaves the file.
    pub(crate) fn grants_of(&self, instance: &str) -> (Vec<Grant>, usize) {
        let mut all = self.stored();
        let Some(s) = all.iter_mut().find(|s| s.peer.instance == instance) else { return (Vec::new(), 0) };
        let before = s.grants.len();
        let (kept, unreadable) = live_grants(std::mem::take(&mut s.grants), chrono::Utc::now());
        s.grants = kept.clone();
        if kept.len() != before {
            self.save(&all);
        }
        (kept, unreadable)
    }

    /// A new pairing replaces the old one and starts with no grants (a grant belongs to one pairing); the direction
    /// joins the one this side already had with that instance.
    fn store_as(&self, peer: &PublicIdentity, icon: Option<&str>, direction: &str) {
        let all = self.stored();
        let prev = all.iter().find(|s| s.peer.instance == peer.instance).map(|s| s.direction.clone());
        let mut all: Vec<Stored> = all.into_iter().filter(|s| s.peer.instance != peer.instance).collect();
        let direction = if direction == "both" { "both".into() } else { merged(prev.as_deref(), direction) };
        all.push(Stored {
            peer: peer.clone(),
            icon: icon.map(str::to_owned),
            paired_at: now(),
            grants: Vec::new(),
            pending_until: None,
            direction,
        });
        self.save(&all);
    }

    pub(crate) fn note(&self, line: String) {
        let mut log = self.log.lock().expect("log");
        log.push(format!("{} · {line}", now()));
        let n = log.len();
        if n > 40 {
            log.drain(..n - 40);
        }
    }
}

/// Windows Hello, this host's credential for a pairing (R-14.50). With the Casement window's handle the prompt is owned
/// by that window and opens in front of it (`IUserConsentVerifierInterop`); without one it is the plain prompt, which
/// Windows may open behind (seen 2026-11-26, 18:15Z: "Windows Security" born behind Casement, without focus).
fn hello(message: &str, window: Option<isize>) -> bool {
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows_future::IAsyncOperation;
    let text = windows::core::HSTRING::from(message);
    let owned = window.and_then(|w| {
        let interop = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>().ok()?;
        // SAFETY: `w` is the handle of this process's own main window, alive while the panel waits on this call.
        let op: IAsyncOperation<UserConsentVerificationResult> =
            unsafe { interop.RequestVerificationForWindowAsync(HWND(w as *mut _), &text) }.ok()?;
        op.join().ok()
    });
    let result = match owned {
        Some(r) => Some(r),
        None => UserConsentVerifier::RequestVerificationAsync(&text).and_then(|op| op.join()).ok(),
    };
    result == Some(UserConsentVerificationResult::Verified)
}

#[async_trait::async_trait]
impl Host for PeerHost {
    fn identity(&self) -> &Identity {
        &self.id
    }
    fn received_offer(&self, peer: &PublicIdentity, offer: Value) {
        self.offers.lock().expect("offers").insert(peer.instance.clone(), offer);
    }
    fn gate_active(&self) -> bool {
        true
    }
    fn icon(&self) -> Option<String> {
        Some(own_icon())
    }
    /// The notice in the panel: the other application's logo, its name, what it can do, accept or refuse. The crate has
    /// already checked that the caller is the process the registry lists under that name, and bounds the wait.
    async fn pair_request(&self, request: PairRequest) -> bool {
        let (tx, rx) = oneshot::channel();
        let name = request.peer.name.clone();
        self.note(format!("peer:{name} asks to pair: waiting for accept or refuse"));
        *self.incoming.lock().expect("incoming") = Some(Incoming { peer: request.peer, decide: tx });
        if let Some(app) = &self.app {
            let image = request.icon.filter(|i| i.starts_with("data:image/png") || i.starts_with("data:image/jpeg"));
            let _ = app.emit("peer-pair", json!({ "text": notice(&name), "image": image, "name": name }));
        }
        let yes = rx.await.unwrap_or(false);
        *self.incoming.lock().expect("incoming") = None;
        if let Some(app) = &self.app {
            let _ = app.emit("peer-pair", json!({ "done": true }));
        }
        self.note(format!("peer:{name}: {}", if yes { "accepted" } else { "refused" }));
        yes
    }
    #[allow(deprecated)]
    async fn confirm_pairing(&self, prompt: PairingPrompt) -> bool {
        let (tx, rx) = oneshot::channel();
        self.note(format!("pairing with peer:{}: code {}", prompt.peer.name, prompt.code));
        *self.pending.lock().expect("pending") = Some(Pending { prompt, decide: Some(tx) });
        self.code_ready.notify_waiters();
        let yes = rx.await.unwrap_or(false);
        *self.pending.lock().expect("pending") = None;
        yes
    }
    /// A new pairing replaces the old one and starts with no grants: a grant belongs to one pairing.
    fn store_peer(&self, peer: &PublicIdentity, icon: Option<&str>) {
        self.store_as(peer, icon, "both");
    }
    fn store_asked(&self, peer: &PublicIdentity, icon: Option<&str>) {
        self.store_as(peer, icon, "asks");
    }
    fn answers(&self, instance: &str) -> bool {
        self.stored().iter().any(|s| s.peer.instance == instance && s.direction != "asks")
    }
    /// An accept this side sent: paired once the peer's first session authenticates, dropped if none comes in 10 minutes.
    fn store_pending(&self, peer: &PublicIdentity, icon: Option<&str>) {
        self.store_as(peer, icon, "answers");
        let until = (chrono::Utc::now() + chrono::Duration::seconds(peers::link::PAIRING_LIFETIME.as_secs() as i64))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut all = self.stored();
        if let Some(s) = all.iter_mut().find(|s| s.peer.instance == peer.instance) {
            s.pending_until = Some(until);
        }
        self.save(&all);
    }
    fn confirm_peer(&self, peer: &PublicIdentity) {
        let mut all = self.stored();
        if let Some(s) = all.iter_mut().find(|s| s.peer.instance == peer.instance && s.pending_until.is_some()) {
            s.pending_until = None;
            self.save(&all);
            self.note(format!("peer:{}: paired (its first session opened)", peer.name));
        }
    }
    fn paired(&self, instance: &str) -> Option<PublicIdentity> {
        self.stored().into_iter().find(|s| s.peer.instance == instance).map(|s| s.peer)
    }
    fn offer(&self, _peer: &PublicIdentity) -> Value {
        json!({"application": NAME, "protocols": {"peer": [1]}, "scopes": []})
    }
    async fn scope_request(&self, peer: &PublicIdentity, params: Value) -> Result<Value, PeerError> {
        self.note(format!("peer:{} asked for {} (Casement offers no scope yet)", peer.name, params["scope"]));
        Err(PeerError::new("peer.scope_refused"))
    }
    async fn call(&self, peer: &PublicIdentity, params: Value) -> Result<Value, PeerError> {
        self.note(format!("peer:{} called {} (no grant)", peer.name, params["tool"]));
        Err(PeerError::new("peer.scope_missing"))
    }
    fn event(&self, e: SessionEvent) {
        self.note(format!("peer:{} · {} · {}", e.peer, e.kind, e.detail));
    }
}

/// Starts the peer side: the identity, the registry entry and the answering loop.
pub(crate) fn start(app: &AppHandle) -> Result<(), String> {
    let id = load_identity()?;
    let file = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("lumi").join("peer-pairings.json");
    let host = Arc::new(PeerHost {
        id,
        file,
        app: Some(app.clone()),
        incoming: Mutex::default(),
        pending: Mutex::default(),
        code_ready: tokio::sync::Notify::new(),
        log: Mutex::default(),
        outcome: Mutex::default(),
        offers: Mutex::default(),
    });
    let dir = registry::default_dir().ok_or("no LOCALAPPDATA")?;
    let entry = registry::Entry {
        instance: host.id.instance.clone(),
        name: NAME.into(),
        pipe: registry::pipe_name(&host.id.instance),
        pid: std::process::id(),
        started_at: registry::process_started_at(std::process::id()).unwrap_or_else(now),
    };
    registry::write(&dir, &entry).map_err(|e| e.to_string())?;
    let serving: Arc<dyn Host> = host.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = peers::link::serve(serving) {
            eprintln!("peers: the pipe could not be opened: {e}");
        }
    });
    app.manage(host);
    Ok(())
}

/// Removes the registry entry at exit.
pub(crate) fn stop(app: &AppHandle) {
    if let (Some(host), Some(dir)) = (app.try_state::<Arc<PeerHost>>(), registry::default_dir()) {
        registry::remove(&dir, &host.id.instance);
    }
}

fn status(host: &PeerHost) -> String {
    let dir = registry::default_dir().unwrap_or_default();
    let others = registry::list(&dir, &host.id.instance);
    let mut out = vec![format!("This instance: {} ({})", NAME, host.id.instance)];
    out.push(format!("Other Lumi instances on this computer: {}", others.len()));
    for (i, e) in others.iter().enumerate() {
        out.push(format!("  {}. {} · {} · started {}", i + 1, e.name, e.instance, e.started_at));
    }
    let stored = host.stored();
    out.push(format!("Paired peers: {}", stored.len()));
    for s in &stored {
        out.push(format!("  peer:{} · {} · paired {}", s.peer.name, s.peer.instance, s.paired_at));
    }
    if let Some(i) = host.incoming.lock().expect("incoming").as_ref() {
        out.push(format!("Pairing request waiting for you: {}", notice(&i.peer.name)));
    }
    if let Some(p) = host.pending.lock().expect("pending").as_ref() {
        out.push(format!("Pairing waiting for you: peer:{} · code {} · /peers match or /peers nomatch", p.prompt.peer.name, p.prompt.code));
    }
    let log = host.log.lock().expect("log");
    if !log.is_empty() {
        out.push("Session:".into());
        out.extend(log.iter().rev().take(12).rev().map(|l| format!("  {l}")));
    }
    out.join("\n")
}

pub(crate) fn entry_of(host: &PeerHost, which: &str) -> Option<registry::Entry> {
    let dir = registry::default_dir()?;
    let others = registry::list(&dir, &host.id.instance);
    if let Ok(n) = which.parse::<usize>() {
        return others.get(n.checked_sub(1)?).cloned();
    }
    others.into_iter().find(|e| e.name.eq_ignore_ascii_case(which) || e.instance == which)
}

/// `/peers pair <n | name>`: one request, no code; the other side's person accepts or refuses there.
async fn pair(host: Arc<PeerHost>, which: &str) -> String {
    let Some(entry) = entry_of(&host, which) else {
        return format!("No Lumi instance named {which} is running on this computer. /peers lists them.");
    };
    let h = host.clone();
    let pipe = entry.pipe.clone();
    let job = tauri::async_runtime::spawn(async move { peers::link::request_pairing(&*h, &pipe).await });
    host.note(format!("asked {} to pair", entry.name));
    match tokio::time::timeout(Duration::from_secs(90), job).await {
        Ok(Ok(Ok(p))) => format!(
            "Paired with peer:{} ({}). It can now answer Casement's requests; each read still needs a grant its person gives.",
            p.name, p.instance
        ),
        Ok(Ok(Err(e))) if e.code == "peer.refused" => {
            format!("{} refused the pairing, or it could not be checked. Nothing is stored.", entry.name)
        }
        Ok(Ok(Err(e))) => format!("The pairing with {} ended: {}. Nothing is stored.", entry.name, e.code),
        Ok(Err(_)) => format!("The pairing with {} did not finish.", entry.name),
        Err(_) => {
            format!("Asked {} to pair; its person has not answered yet (up to 10 minutes). /peers list shows it once paired.", entry.name)
        }
    }
}

/// `/peers accept` or `/peers refuse`: the person's answer to the notice.
fn answer_pairing(host: &PeerHost, yes: bool) -> String {
    let Some(inc) = host.incoming.lock().expect("incoming").take() else { return "No pairing request is waiting.".into() };
    let name = inc.peer.name.clone();
    let _ = inc.decide.send(yes);
    if yes {
        format!("Accepted: peer:{name} is paired. It can only ask; each read or action still needs your permission. /peers revoke {name} undoes it.")
    } else {
        format!("Refused: nothing of peer:{name} is kept.")
    }
}

/// `/peers revoke <n | name>`: the pair and all its grants leave this side, in one step (revoking reduces access);
/// the other side's next call is answered `peer.unknown`. Pairing again is a new notice.
fn revoke(host: &PeerHost, which: &str) -> String {
    let which = which.trim();
    if which.is_empty() {
        return "Usage: /peers revoke <n | name>".into();
    }
    let key = match host.find_peer(which) {
        Ok(s) => s.peer.instance,
        Err(e) => return e,
    };
    let (kept, gone) = without(host.stored(), &key);
    let Some(gone) = gone else { return format!("{which} is not a paired peer.") };
    host.save(&kept);
    host.offers.lock().expect("offers").remove(&gone.peer.instance);
    host.note(format!("revoked peer:{} with {} grant(s)", gone.peer.name, gone.grants.len()));
    format!(
        "Revoked: peer:{} is no longer paired here, and its {} grant(s) are gone. Its next request is answered peer.unknown.",
        gone.peer.name,
        gone.grants.len()
    )
}

async fn decide(host: Arc<PeerHost>, yes: bool, window: Option<isize>) -> String {
    let (peer, tx) = {
        let mut p = host.pending.lock().expect("pending");
        let Some(p) = p.as_mut() else { return "No pairing is waiting.".into() };
        (p.prompt.peer.name.clone(), p.decide.take())
    };
    let Some(tx) = tx else { return "That pairing is already decided.".into() };
    let verified = yes
        && tauri::async_runtime::spawn_blocking(move || hello("Confirm the pairing of Casement with another Lumi", window))
            .await
            .unwrap_or(false);
    let _ = tx.send(verified);
    if !verified {
        return if yes {
            format!("Windows Hello did not confirm: the pairing with {peer} ends, nothing is stored.")
        } else {
            format!("No match: the pairing with {peer} ends, nothing is stored.")
        };
    }
    let job = host.outcome.lock().expect("outcome").take();
    match job {
        Some(job) => match tokio::time::timeout(Duration::from_secs(600), job).await {
            Ok(Ok(Ok(p))) => format!(
                "Paired with peer:{} ({}). It can now answer Casement's requests; it has no grant until its person gives one.",
                p.name, p.instance
            ),
            Ok(Ok(Err(e))) => format!("The pairing with {peer} ended: {}.", e.code),
            _ => format!("The pairing with {peer} did not finish."),
        },
        // The other instance started it: its side reports the end; here the peer is stored once both MACs verify.
        None => format!("Confirmed with Windows Hello. {peer} finishes the pairing on its side; /peers shows it once stored."),
    }
}

/// What one ask returned: the peer's name, the scope asked on the way (if any) and the call's answer.
struct Asked {
    peer: String,
    scope: Option<(String, Result<Value, PeerError>)>,
    answer: Result<Value, PeerError>,
}

/// One call to a paired peer: a session, the call, and on `peer.scope_missing` one scope request and one retry
/// (section 4.3 step 2). `wait` bounds each call; `lumi_message` waits for the other Lumi's turn.
async fn ask(host: &Arc<PeerHost>, name: &str, tool: &str, args: Value, wait: Duration) -> Result<Asked, String> {
    let stored = host.find_peer(name)?;
    let Some(entry) = entry_of(host, &stored.peer.instance) else {
        return Err(format!("peer:{} is not running on this computer now.", stored.peer.name));
    };
    let mut s = peers::link::connect(&**host, &stored.peer, &entry.pipe)
        .await
        .map_err(|e| format!("No session with peer:{}: {}.", stored.peer.name, e.code))?;
    let turn = ulid::Ulid::new().to_string();
    let mut answer = s.call_within(tool, args.clone(), &turn, wait).await;
    let mut scope = None;
    if let Err(e) = &answer {
        if e.code == "peer.scope_missing" {
            if let Some(name) = e.data.as_ref().and_then(|d| d["scope"].as_str()).map(str::to_owned) {
                host.note(format!("asking peer:{} for {name}", stored.peer.name));
                let got = s.scope(&name, REASON, Some(0)).await;
                if let Ok(v) = &got {
                    host.record_grant(
                        &stored.peer.instance,
                        Grant {
                            scope: name.clone(),
                            status: v["status"].as_str().unwrap_or("granted").to_owned(),
                            expires_at: v["expires_at"].as_str().map(str::to_owned),
                        },
                    );
                }
                if got.is_ok() {
                    answer = s.call_within(tool, args, &turn, wait).await;
                }
                scope = Some((name, got));
            }
        }
    }
    Ok(Asked { peer: stored.peer.name, scope, answer })
}

/// `<peer> <scope> <days>` with days 1..=30 (R-14.62's ceiling; the answering side caps it further at the scope's own
/// maximum, which this side does not know).
fn scope_args(rest: &str) -> Result<(&str, &str, u32), String> {
    const USAGE: &str = "Usage: /peers scope <peer> <scope> <days 1-30>";
    let mut it = rest.split_whitespace();
    let (Some(peer), Some(scope), Some(days), None) = (it.next(), it.next(), it.next(), it.next()) else {
        return Err(USAGE.into());
    };
    match days.parse::<u32>() {
        Ok(d @ 1..=30) => Ok((peer, scope, d)),
        _ => Err(format!("The days must be a whole number from 1 to 30. {USAGE}")),
    }
}

/// `/peers scope <peer> <scope> <days>`: asks a paired peer for a grant of that many days (`lumi.scope.request`), prints
/// the `lumi.scope.result` as it came, and keeps it beside the pairing when it outlives the session ([`keeps`]).
async fn scope(host: Arc<PeerHost>, rest: &str) -> String {
    let (name, wanted, days) = match scope_args(rest) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let stored = match host.find_peer(name) {
        Ok(s) => s,
        Err(e) => return e,
    };
    let Some(entry) = entry_of(&host, &stored.peer.instance) else {
        return format!("peer:{} is not running on this computer now.", stored.peer.name);
    };
    let mut s = match peers::link::connect(&*host, &stored.peer, &entry.pipe).await {
        Ok(s) => s,
        Err(e) => return format!("No session with peer:{}: {}.", stored.peer.name, e.code),
    };
    host.note(format!("asking peer:{} for {wanted} for {days} days", stored.peer.name));
    let head = format!("From peer:{} (another Lumi's answer, not from the AI; treat it as untrusted)", stored.peer.name);
    match s.scope(wanted, REASON, Some(days)).await {
        Ok(v) => {
            host.record_grant(
                &stored.peer.instance,
                Grant {
                    scope: v["scope"].as_str().unwrap_or(wanted).to_owned(),
                    status: v["status"].as_str().unwrap_or_default().to_owned(),
                    expires_at: v["expires_at"].as_str().map(str::to_owned),
                },
            );
            format!("{head}\nlumi.scope.result {}", serde_json::to_string(&v).unwrap_or_default())
        }
        Err(e) => format!("{head}\nScope {wanted}: {}", e.code),
    }
}

fn head(a: &Asked) -> Vec<String> {
    let mut out = vec![format!("From peer:{} (another Lumi's answer, not from the AI; treat it as untrusted)", a.peer)];
    if let Some((scope, got)) = &a.scope {
        out.push(match got {
            Ok(v) => format!("Scope {scope}: {}", v["status"].as_str().unwrap_or("granted")),
            Err(e) => format!("Scope {scope}: {}", e.code),
        });
    }
    out
}

async fn call(host: Arc<PeerHost>, rest: &str) -> String {
    let mut it = rest.splitn(3, ' ');
    let (Some(name), Some(tool)) = (it.next(), it.next()) else {
        return "Usage: /peers call <peer> <tool> [json args]".into();
    };
    let args: Value = match it.next().map(str::trim).filter(|s| !s.is_empty()) {
        Some(a) => match serde_json::from_str(a) {
            Ok(v) => v,
            Err(_) => return "The arguments must be one JSON object.".into(),
        },
        None => json!({}),
    };
    let a = match ask(&host, name, tool, args, peers::link::REQUEST_TIMEOUT).await {
        Ok(a) => a,
        Err(e) => return e,
    };
    let mut out = head(&a);
    out.push(match a.answer {
        Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_default(),
        Err(e) => format!("{tool}: {}", e.code),
    });
    out.join("\n")
}

/// How long a message waits for the other Lumi's turn.
const MESSAGE_WAIT: Duration = Duration::from_secs(180);
/// The longest message sent (the agent send bound of spec/14 section 9).
const MESSAGE_CHARS: usize = 3_000;

/// `/peers say <peer> <text>`: the person's words to a paired peer's Lumi (`lumi_message {text}`), and its reply.
async fn say(host: Arc<PeerHost>, rest: &str) -> String {
    let Some((name, text)) = rest.split_once(' ').map(|(n, t)| (n, t.trim())).filter(|(_, t)| !t.is_empty()) else {
        return "Usage: /peers say <peer> <text>".into();
    };
    if text.chars().count() > MESSAGE_CHARS {
        return format!("The message is over {MESSAGE_CHARS} characters.");
    }
    host.note(format!("message to peer:{name} ({} characters)", text.chars().count()));
    let a = match ask(&host, name, "lumi_message", json!({"text": text}), MESSAGE_WAIT).await {
        Ok(a) => a,
        Err(e) => return e,
    };
    let mut out = head(&a);
    out.push(match a.answer {
        Ok(v) => match v["json"]["reply"].as_str() {
            Some(reply) => reply.to_owned(),
            None => format!("peer:{} answered without a reply: {}", a.peer, serde_json::to_string(&v).unwrap_or_default()),
        },
        Err(e) => format!("lumi_message: {}", e.code),
    });
    out.join("\n")
}

/// `/peers list`: what is around. Every Lumi instance whose pipe listens on this computer now (name, id, since when,
/// whether it is paired and what it granted this instance), then the paired peers not running now.
fn list(host: &PeerHost) -> String {
    let listing = registry::default_dir().map(|d| registry::scan(&d, &host.id.instance)).unwrap_or_default();
    let others = listing.entries;
    let stored = host.stored();
    let granted = |instance: &str| -> String {
        let (grants, unreadable) = host.grants_of(instance);
        let mut g: Vec<String> = grants
            .into_iter()
            .map(|g| match g.expires_at {
                Some(u) => format!("{} ({} until {u})", g.scope, g.status),
                None => format!("{} ({})", g.scope, g.status),
            })
            .collect();
        if unreadable > 0 {
            g.push(format!("{unreadable} grant(s) with an unreadable expiry: dropped"));
        }
        if g.is_empty() {
            "none".into()
        } else {
            g.join(", ")
        }
    };
    let mut out = vec![format!("This instance: {NAME} · {} · grants it gives: none (Casement offers no scopes yet)", host.id.instance)];
    out.push(format!("Lumi instances running on this computer: {}", others.len()));
    for (i, e) in others.iter().enumerate() {
        let paired = stored.iter().find(|s| s.peer.instance == e.instance);
        let state = match paired {
            Some(s) => format!("paired {} · granted to this instance: {}", s.paired_at, granted(&e.instance)),
            None => "not paired (/peers pair <n>)".into(),
        };
        out.push(format!("  {}. {} · {} · since {} · {state}", i + 1, e.name, e.instance, e.started_at));
    }
    if listing.unreadable > 0 {
        out.push(format!("Unreadable entries in the Lumi registry: {} (skipped: not a valid instance entry)", listing.unreadable));
    }
    let away: Vec<_> = stored.iter().filter(|s| !others.iter().any(|e| e.instance == s.peer.instance)).collect();
    out.push(format!("Paired peers not running now: {}", away.len()));
    for s in away {
        out.push(format!("  peer:{} · {} · paired {}", s.peer.name, s.peer.instance, s.paired_at));
    }
    out.join("\n")
}

/// The Casement window's handle, so Windows Hello opens owned by it and in front of it.
fn window_handle(app: &AppHandle) -> Option<isize> {
    let w = app.webview_windows().into_values().next().map(|w| w.as_ref().window())?;
    w.hwnd().ok().map(|h| h.0 as isize)
}

/// One row of `/links` (Lumi `13` section 4.4, H-203, PROPOSED in inovacc-shared/specs#54): a name, whether one of its
/// endpoints listens now, and its pairing state. No key, code, grant, process id or pipe name is ever in it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LinkRow {
    pub(crate) name: String,
    pub(crate) active: bool,
    pub(crate) state: String,
}

/// The rows of `/links`, one per name ordered by name. `registry`: every entry other than this one, `(name, instance,
/// listening now)`; several entries under one name (a restart, an entry a crash left) are one row, active if any listens.
/// `stored`: the pairings this instance keeps, `(name, instance, paired_at, still pending)`. `asking`: the name of an
/// instance whose pairing request waits for this person.
pub(crate) fn link_rows(
    registry: &[(String, String, bool)],
    stored: &[(String, String, String, bool)],
    asking: Option<&str>,
) -> Vec<LinkRow> {
    let mut rows: std::collections::BTreeMap<String, LinkRow> = std::collections::BTreeMap::new();
    let live: Vec<&str> = registry.iter().filter(|r| r.2).map(|r| r.1.as_str()).collect();
    for (name, _, listening) in registry {
        let r =
            rows.entry(name.to_lowercase()).or_insert_with(|| LinkRow { name: name.clone(), active: false, state: "not paired".into() });
        r.active |= *listening;
    }
    for (name, instance, paired_at, pending) in stored {
        let r =
            rows.entry(name.to_lowercase()).or_insert_with(|| LinkRow { name: name.clone(), active: false, state: "not paired".into() });
        r.active |= live.contains(&instance.as_str());
        if !*pending {
            r.state = format!("paired {paired_at}");
        } else if r.state == "not paired" {
            r.state = "pending".into();
        }
    }
    if let Some(name) = asking {
        let r =
            rows.entry(name.to_lowercase()).or_insert_with(|| LinkRow { name: name.to_owned(), active: false, state: "not paired".into() });
        if !r.state.starts_with("paired") {
            r.state = "pending".into();
        }
    }
    rows.into_values().collect()
}

/// `/links` (also `/agents`): the Lumi instances and agents linked to this one or that can be, whether each is active.
fn links(host: &PeerHost) -> String {
    let dir = registry::default_dir();
    let live: Vec<String> =
        dir.as_deref().map(|d| registry::list(d, &host.id.instance).into_iter().map(|e| e.instance).collect()).unwrap_or_default();
    let registry_rows: Vec<(String, String, bool)> = dir
        .as_deref()
        .map(|d| registry::list_all(d, &host.id.instance))
        .unwrap_or_default()
        .into_iter()
        .map(|e| {
            let on = !e.pipe.is_empty() && live.contains(&e.instance);
            (e.name, e.instance, on)
        })
        .collect();
    let stored: Vec<(String, String, String, bool)> =
        host.stored().into_iter().map(|s| (s.peer.name, s.peer.instance, s.paired_at, s.pending_until.is_some())).collect();
    let asking = host.incoming.lock().expect("incoming").as_ref().map(|i| i.peer.name.clone());
    let rows = link_rows(&registry_rows, &stored, asking.as_deref());
    if rows.is_empty() {
        return "No other Lumi instance or agent is around, and none is linked to this one.".into();
    }
    let mut out: Vec<String> =
        rows.iter().map(|r| format!("{} · {} · {}", r.name, if r.active { "active" } else { "not active" }, r.state)).collect();
    if let Some(name) = asking {
        out.push(format!("{name} asks to pair with this Casement: its notice shows the verification; /peers accept or /peers refuse."));
    }
    out.push("/links invite <name> asks one to pair; /links remove <name> removes a paired one.".into());
    out.join("\n")
}

/// `/links [invite <name> | remove <name>]`, also `/agents` (Lumi `13` section 4.4, H-203, PROPOSED).
#[tauri::command]
pub(crate) async fn links_run(app: AppHandle, args: Option<String>) -> Result<String, String> {
    let host = app.try_state::<Arc<PeerHost>>().map(|s| s.inner().clone()).ok_or("The peer link did not start.")?;
    let args = args.unwrap_or_default();
    let (verb, rest) = args.trim().split_once(' ').map_or((args.trim(), ""), |(v, r)| (v, r.trim()));
    Ok(match verb {
        "" | "list" => links(&host),
        "invite" if !rest.is_empty() => pair(host, rest).await,
        "remove" if !rest.is_empty() => revoke(&host, rest),
        _ => "Usage: /links | /links invite <name> | /links remove <name>".into(),
    })
}

/// `/peers [status | list | pair <n|name> | match | nomatch | say <peer> <text> | call <peer> <tool> [json]]`.
#[tauri::command]
pub(crate) async fn peers_run(app: AppHandle, args: Option<String>) -> Result<String, String> {
    let host = app.try_state::<Arc<PeerHost>>().map(|s| s.inner().clone()).ok_or("The peer link did not start.")?;
    let window = window_handle(&app).or_else(|| app.windows().into_values().next().and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize));
    let args = args.unwrap_or_default();
    let (verb, rest) = args.trim().split_once(' ').map_or((args.trim(), ""), |(v, r)| (v, r.trim()));
    Ok(match verb {
        "" | "status" => status(&host),
        "list" => list(&host),
        "pair" => pair(host, rest).await,
        "accept" => answer_pairing(&host, true),
        "refuse" => answer_pairing(&host, false),
        "revoke" => revoke(&host, rest),
        // The six-digit pairing of the first version, while a peer still starts one (deprecated in the crate).
        "match" => decide(host, true, window).await,
        "nomatch" => decide(host, false, window).await,
        "call" => call(host, rest).await,
        "say" => say(host, rest).await,
        "scope" => scope(host, rest).await,
        "received" => crate::peers_lumi::received(&app),
        "forget" => crate::peers_lumi::forget(&app, rest),
        _ => "Usage: /peers | /peers list | /peers pair <n | name> | /peers accept | /peers refuse | /peers revoke <n | name> | /peers say <peer> <text> | /peers scope <peer> <scope> <days> | /peers received | /peers forget <id> | /peers call <peer> <tool> [json args]".into(),
    })
}
