//! `/control [status]`: what is enabled and why (backlog B-125). One line per capability, in a fixed order: whether it is enabled,
//! and the reason, read from state the application already records. A capability that depends on another names the one that is
//! missing.
//!
//! The core is pure: [`resolve`] turns [`Facts`] (plain values the impure layer gathered) into the capabilities, [`render`] turns
//! them into text. [`gather`] is the impure layer and uses only cheap reads: the vault's presence flags, one row of the import
//! account, one row of the Gmail inventory, one sign-in time per application. It never scans messages and never reads a secret.
//!
//! This first slice only reads; it records no state of its own and has no view in the main panel yet.

use std::sync::Arc;

use broker::Broker;
use tauri::{AppHandle, Manager};

use crate::vault::Vaults;

const USAGE: &str = "Use /control [status]";
/// Why a missing sign-in time says nothing: on 2026-12-10 only one application's page reader records a sign-in
/// (`B-control-cannot-tell-whether-an-application-is-signed-in`).
const NO_SIGN_IN_RECORD: &str = "Casement does not record sign-ins for this application yet, so this is not known";

/// What the application knows about one capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Enabled,
    Disabled,
    /// The state is not recorded, or could not be read.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Capability {
    pub(crate) key: &'static str,
    pub(crate) name: &'static str,
    pub(crate) state: State,
    pub(crate) reason: String,
    /// The keys of the capabilities this one depends on (for the backfill, either one is enough).
    pub(crate) needs: Vec<&'static str>,
}

/// What the vault says about the Google entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GoogleFact {
    /// The vault is not set up or is locked: nothing can be said.
    VaultNotReady,
    /// The vault refused to answer.
    Unreadable,
    /// Which entries exist: an OAuth client, and a consent (a refresh token).
    Sealed { client: bool, token: bool },
}

/// A read of the database: it failed, or it answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recorded<T> {
    Unreadable,
    Value(T),
}

/// The account of the latest import of a Takeout file (`mail_import_run`, `stores/mail/src/lib.rs:118`). The store records the
/// file's name, not its path; the name is not read here (it is the person's text and stays out of the answer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportRun {
    pub(crate) file_bytes: u64,
    pub(crate) read_bytes: u64,
    pub(crate) messages: u64,
}

/// What the database says about one application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AppUse {
    NotRegistered,
    /// Registered, but its page may not show notifications.
    NoNotifications,
    Unreadable,
    NeverSignedIn,
    /// When it was last seen signed in.
    SignedIn(String),
}

/// Everything [`resolve`] needs, gathered by the impure layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) google: GoogleFact,
    pub(crate) import: Recorded<Option<ImportRun>>,
    /// When the latest Gmail inventory snapshot was checked.
    pub(crate) inventory: Recorded<Option<String>>,
    pub(crate) gmail: AppUse,
    pub(crate) outlook: AppUse,
    pub(crate) slack: AppUse,
    pub(crate) teams: AppUse,
}

fn cap(key: &'static str, name: &'static str, state: State, reason: impl Into<String>, needs: &[&'static str]) -> Capability {
    Capability { key, name, state, reason: reason.into(), needs: needs.to_vec() }
}

fn google_capability(fact: &GoogleFact) -> Capability {
    let (state, reason) = match fact {
        GoogleFact::VaultNotReady => {
            (State::Unknown, "the vault is not ready (not set up or locked), so its entries cannot be read".to_owned())
        }
        GoogleFact::Unreadable => (State::Unknown, "the vault could not be read".to_owned()),
        GoogleFact::Sealed { client: true, token: true } => {
            (State::Enabled, "an OAuth client is sealed in the vault and a consent is recorded (not tested against Google here)".to_owned())
        }
        GoogleFact::Sealed { client: true, token: false } => {
            (State::Disabled, "an OAuth client is sealed but no consent is recorded; run /google conectar".to_owned())
        }
        GoogleFact::Sealed { client: false, .. } => {
            (State::Disabled, "no OAuth client is sealed in the vault; run /google cliente, then /google conectar".to_owned())
        }
    };
    cap("google", "Google APIs authorised", state, reason, &[])
}

fn mail_api_capability(google: &Capability) -> Capability {
    let (state, reason) = match google.state {
        State::Enabled => (State::Enabled, "mail is read through the Google API, with no page".to_owned()),
        State::Disabled => (State::Disabled, format!("needs {}", google.name)),
        State::Unknown => (State::Unknown, format!("depends on {}, whose state is unknown", google.name)),
    };
    cap("mail_api", "Mail through the API", state, reason, &["google"])
}

fn takeout_capability(import: &Recorded<Option<ImportRun>>) -> Capability {
    let (state, reason) = match import {
        Recorded::Unreadable => (State::Unknown, "the mail store could not be read".to_owned()),
        Recorded::Value(None) => (State::Disabled, "no Takeout import is recorded; /mail import <file.mbox> reads one".to_owned()),
        Recorded::Value(Some(run)) => (
            State::Unknown,
            format!(
                "an import is recorded ({} messages), but only the file's name is kept, so whether the file is present now is not known",
                run.messages
            ),
        ),
    };
    cap("takeout", "Takeout file known", state, reason, &[])
}

fn position_of(import: &Recorded<Option<ImportRun>>, inventory: &Recorded<Option<String>>) -> String {
    let mut parts = Vec::new();
    match import {
        Recorded::Value(Some(run)) if run.file_bytes == 0 => parts.push("the last import records no file size".to_owned()),
        Recorded::Value(Some(run)) if run.read_bytes < run.file_bytes => {
            parts.push(format!("the last import is unfinished: {} of {} bytes read", run.read_bytes, run.file_bytes));
        }
        Recorded::Value(Some(run)) if run.read_bytes == run.file_bytes => {
            parts.push(format!("the last import read all of its {} bytes", run.file_bytes));
        }
        Recorded::Value(Some(run)) => {
            parts.push(format!("the last import records {} bytes read of a file of {}", run.read_bytes, run.file_bytes))
        }
        Recorded::Value(None) => parts.push("no import is recorded".to_owned()),
        Recorded::Unreadable => parts.push("the import account could not be read".to_owned()),
    }
    match inventory {
        Recorded::Value(Some(at)) => parts.push(format!("a Gmail inventory was checked at {at}")),
        Recorded::Value(None) => parts.push("no Gmail inventory is recorded".to_owned()),
        Recorded::Unreadable => parts.push("the Gmail inventory could not be read".to_owned()),
    }
    parts.join("; ")
}

fn backfill_capability(google: &Capability, takeout: &Capability, facts: &Facts) -> Capability {
    let source = match (google.state, takeout.state) {
        (State::Enabled, State::Enabled) => Some("through the Google API and from the Takeout file"),
        (State::Enabled, _) => Some("through the Google API"),
        (_, State::Enabled) => Some("from the Takeout file"),
        _ => None,
    };
    let (state, reason) = match (source, google.state, takeout.state) {
        (Some(source), _, _) => (State::Enabled, format!("can run {source}; {}", position_of(&facts.import, &facts.inventory))),
        (None, State::Disabled, State::Disabled) => (State::Disabled, format!("needs {} or {}", google.name, takeout.name)),
        (None, State::Unknown, _) => (State::Unknown, format!("depends on {}, whose state is unknown", google.name)),
        (None, _, _) => (State::Unknown, format!("depends on {}, whose state is unknown", takeout.name)),
    };
    cap("backfill", "Mail backfill", state, reason, &["google", "takeout"])
}

fn notify_capability(facts: &Facts) -> Capability {
    let apps = [("Gmail", &facts.gmail), ("Outlook", &facts.outlook)];
    let (state, reason) =
        if let Some((name, at)) = apps.iter().find_map(|(n, u)| if let AppUse::SignedIn(at) = u { Some((*n, at)) } else { None }) {
            (State::Enabled, format!("{name} may show notifications and was last seen signed in at {at}"))
        } else if apps.iter().any(|(_, u)| **u == AppUse::Unreadable) {
            (State::Unknown, "the application database could not be read".to_owned())
        } else if apps.iter().any(|(_, u)| **u == AppUse::NeverSignedIn) {
            (State::Unknown, format!("Gmail and Outlook can notify, but no sign-in is recorded for either; {NO_SIGN_IN_RECORD}"))
        } else {
            (State::Disabled, "no registered mail application shows page notifications".to_owned())
        };
    cap("mail_notify", "Mail notification", state, reason, &[])
}

fn optional_capability(key: &'static str, name: &'static str, used: &AppUse) -> Capability {
    let (state, reason) = match used {
        AppUse::SignedIn(at) => (State::Enabled, format!("optional; registered and last seen signed in at {at}")),
        AppUse::NeverSignedIn => (State::Unknown, format!("optional; registered, no sign-in is recorded; {NO_SIGN_IN_RECORD}")),
        AppUse::NotRegistered | AppUse::NoNotifications => (State::Disabled, "optional; not registered".to_owned()),
        AppUse::Unreadable => (State::Unknown, "the application database could not be read".to_owned()),
    };
    cap(key, name, state, reason, &[])
}

/// The capabilities in their fixed order, with every dependency resolved.
pub(crate) fn resolve(facts: &Facts) -> Vec<Capability> {
    let google = google_capability(&facts.google);
    let mail_api = mail_api_capability(&google);
    let takeout = takeout_capability(&facts.import);
    let backfill = backfill_capability(&google, &takeout, facts);
    let notify = notify_capability(facts);
    let slack = optional_capability("slack", "Slack", &facts.slack);
    let teams = optional_capability("teams", "Teams", &facts.teams);
    vec![google, mail_api, backfill, takeout, notify, slack, teams]
}

/// One line per capability: `<name>: enabled|not enabled|unknown — <reason>`.
pub(crate) fn render(capabilities: &[Capability]) -> String {
    capabilities
        .iter()
        .map(|c| {
            let word = match c.state {
                State::Enabled => "enabled",
                State::Disabled => "not enabled",
                State::Unknown => "unknown",
            };
            format!("{}: {word} \u{2014} {}", c.name, c.reason)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the arguments ask for the status (nothing, or `status` / `estado`).
fn wants_status(args: &str) -> bool {
    matches!(args.trim().to_lowercase().as_str(), "" | "status" | "estado")
}

fn app_use(broker: Option<&Broker>, id: &str, notifications_only: bool) -> AppUse {
    let Some(def) = crate::apps::find(id) else { return AppUse::NotRegistered };
    if notifications_only && !crate::page_notify::wants_notifications(def) {
        return AppUse::NoNotifications;
    }
    let Some(broker) = broker else { return AppUse::Unreadable };
    match crate::app_state::signed_in_at(broker, id) {
        Ok(Some(at)) => AppUse::SignedIn(at),
        Ok(None) => AppUse::NeverSignedIn,
        Err(_) => AppUse::Unreadable,
    }
}

/// The latest import's account: one row by primary key.
fn latest_import(broker: &Broker) -> Recorded<Option<ImportRun>> {
    let read = broker.shell_read(crate::stores::MAIL, |conn| {
        let mut statement = conn
            .prepare("SELECT file_bytes, read_bytes, messages FROM mail_import_run ORDER BY run DESC LIMIT 1")
            .map_err(|e| e.to_string())?;
        let mut rows = statement
            .query_map([], |r| {
                let n = |i: usize| {
                    let v = r.get::<_, i64>(i)?;
                    u64::try_from(v).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(i, v))
                };
                Ok(ImportRun { file_bytes: n(0)?, read_bytes: n(1)?, messages: n(2)? })
            })
            .map_err(|e| e.to_string())?;
        rows.next().transpose().map_err(|e| e.to_string())
    });
    read.map_or(Recorded::Unreadable, Recorded::Value)
}

/// When the newest Gmail inventory snapshot was checked: one row per account, the id lists are not touched.
fn latest_inventory(broker: &Broker) -> Recorded<Option<String>> {
    let read = broker.shell_read(crate::stores::MAIL, |conn| {
        let mut statement =
            conn.prepare("SELECT checked_at FROM gmail_inventory ORDER BY checked_at DESC LIMIT 1").map_err(|e| e.to_string())?;
        let mut rows = statement.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.next().transpose().map_err(|e| e.to_string())
    });
    read.map_or(Recorded::Unreadable, Recorded::Value)
}

/// The blocking reads, run off the window's thread.
fn gather(app: &AppHandle) -> Facts {
    let google = match app.try_state::<Vaults>().and_then(|v| v.vault()) {
        None => GoogleFact::VaultNotReady,
        Some(vault) => match crate::google_command::presence_of(vault) {
            Ok((client, token)) => GoogleFact::Sealed { client, token },
            Err(google::GoogleError::VaultNotReady) => GoogleFact::VaultNotReady,
            Err(_) => GoogleFact::Unreadable,
        },
    };
    let state = app.try_state::<Arc<Broker>>();
    let broker: Option<&Broker> = state.as_ref().map(|b| &***b);
    let (import, inventory) = match broker {
        Some(b) => (latest_import(b), latest_inventory(b)),
        None => (Recorded::Unreadable, Recorded::Unreadable),
    };
    Facts {
        google,
        import,
        inventory,
        gmail: app_use(broker, "gmail", true),
        outlook: app_use(broker, "outlook", true),
        slack: app_use(broker, "slack", false),
        teams: app_use(broker, "teams", false),
    }
}

/// `/control [status]`. Async so Tauri runs it off the window's thread; the reads go through `spawn_blocking`.
#[tauri::command]
pub(crate) async fn control_run(args: String, app: AppHandle) -> String {
    if !wants_status(&args) {
        return USAGE.to_owned();
    }
    tauri::async_runtime::spawn_blocking(move || render(&resolve(&gather(&app))))
        .await
        .unwrap_or_else(|_| "The control view failed inside.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(file_bytes: u64, read_bytes: u64) -> ImportRun {
        ImportRun { file_bytes, read_bytes, messages: 10 }
    }

    fn enabled() -> Facts {
        Facts {
            google: GoogleFact::Sealed { client: true, token: true },
            import: Recorded::Value(Some(run(100, 100))),
            inventory: Recorded::Value(Some("2026-12-10".into())),
            gmail: AppUse::SignedIn("t1".into()),
            outlook: AppUse::NotRegistered,
            slack: AppUse::SignedIn("t2".into()),
            teams: AppUse::SignedIn("t3".into()),
        }
    }

    fn disabled() -> Facts {
        Facts {
            google: GoogleFact::Sealed { client: false, token: false },
            import: Recorded::Value(None),
            inventory: Recorded::Value(None),
            gmail: AppUse::NeverSignedIn,
            outlook: AppUse::NeverSignedIn,
            slack: AppUse::NotRegistered,
            teams: AppUse::NeverSignedIn,
        }
    }

    fn unknown() -> Facts {
        Facts {
            google: GoogleFact::Unreadable,
            import: Recorded::Unreadable,
            inventory: Recorded::Unreadable,
            gmail: AppUse::Unreadable,
            outlook: AppUse::Unreadable,
            slack: AppUse::Unreadable,
            teams: AppUse::Unreadable,
        }
    }

    fn of<'a>(list: &'a [Capability], key: &str) -> &'a Capability {
        list.iter().find(|c| c.key == key).expect("capability present")
    }

    #[test]
    fn the_order_is_fixed_and_render_has_one_line_each() {
        let list = resolve(&enabled());
        let keys: Vec<&str> = list.iter().map(|c| c.key).collect();
        assert_eq!(keys, ["google", "mail_api", "backfill", "takeout", "mail_notify", "slack", "teams"]);
        assert_eq!(render(&list).lines().count(), list.len());
        for (line, c) in render(&list).lines().zip(&list) {
            assert!(line.starts_with(&format!("{}: ", c.name)), "{line}");
        }
    }

    #[test]
    fn everything_enabled() {
        let list = resolve(&enabled());
        assert!(list.iter().filter(|c| c.key != "takeout").all(|c| c.state == State::Enabled), "{list:?}");
        assert_eq!(of(&list, "takeout").state, State::Unknown, "an import row does not say the file is present now");
        assert!(of(&list, "takeout").reason.contains("10 messages"));
        assert!(of(&list, "backfill").reason.contains("read all of its 100 bytes"));
    }

    #[test]
    fn everything_unknown_when_nothing_could_be_read() {
        let list = resolve(&unknown());
        assert!(list.iter().all(|c| c.state == State::Unknown), "{list:?}");
    }

    #[test]
    fn mail_through_the_api_needs_google_and_names_it() {
        let list = resolve(&disabled());
        let mail = of(&list, "mail_api");
        assert_eq!(mail.state, State::Disabled);
        assert_eq!(mail.reason, "needs Google APIs authorised");
        assert_eq!(mail.needs, ["google"]);
    }

    #[test]
    fn backfill_needs_google_or_takeout_and_names_both_when_neither_is_there() {
        let list = resolve(&disabled());
        let backfill = of(&list, "backfill");
        assert_eq!(backfill.state, State::Disabled);
        assert_eq!(backfill.reason, "needs Google APIs authorised or Takeout file known");
        assert_eq!(backfill.needs, ["google", "takeout"]);
    }

    #[test]
    fn backfill_runs_on_google_alone_and_reports_where_the_last_import_stopped() {
        let mut only_import = disabled();
        only_import.import = Recorded::Value(Some(run(100, 40)));
        let list = resolve(&only_import);
        let backfill = of(&list, "backfill");
        assert_eq!(backfill.state, State::Unknown, "an import row alone does not say a file is there to read");
        assert_eq!(backfill.reason, "depends on Takeout file known, whose state is unknown");

        let mut unfinished = enabled();
        unfinished.import = Recorded::Value(Some(run(100, 40)));
        assert!(of(&resolve(&unfinished), "backfill").reason.contains("unfinished: 40 of 100 bytes"));
        unfinished.import = Recorded::Value(Some(run(100, 99)));
        assert!(of(&resolve(&unfinished), "backfill").reason.contains("unfinished: 99 of 100 bytes"));
        unfinished.import = Recorded::Value(Some(run(100, 101)));
        assert!(of(&resolve(&unfinished), "backfill").reason.contains("records 101 bytes read of a file of 100"));
        unfinished.import = Recorded::Value(Some(run(0, 0)));
        assert!(of(&resolve(&unfinished), "backfill").reason.contains("records no file size"));

        let mut only_google = enabled();
        only_google.import = Recorded::Value(None);
        let list = resolve(&only_google);
        assert_eq!(of(&list, "backfill").state, State::Enabled);
        assert!(of(&list, "backfill").reason.contains("through the Google API"));
        assert_eq!(of(&list, "takeout").state, State::Disabled);
    }

    #[test]
    fn backfill_is_unknown_when_one_dependency_is_unknown_and_the_other_is_not_enabled() {
        let mut facts = disabled();
        facts.google = GoogleFact::VaultNotReady;
        let list = resolve(&facts);
        assert_eq!(of(&list, "backfill").state, State::Unknown);
        assert!(of(&list, "backfill").reason.contains("Google APIs authorised"));
    }

    #[test]
    fn a_vault_that_is_not_ready_says_so_and_makes_the_dependent_unknown() {
        let mut facts = enabled();
        facts.google = GoogleFact::VaultNotReady;
        let list = resolve(&facts);
        assert_eq!(of(&list, "google").state, State::Unknown);
        assert!(of(&list, "google").reason.contains("vault is not ready"));
        assert_eq!(of(&list, "mail_api").state, State::Unknown);
    }

    #[test]
    fn a_client_without_consent_is_not_enabled_and_says_which_step_is_missing() {
        let mut facts = enabled();
        facts.google = GoogleFact::Sealed { client: true, token: false };
        let list = resolve(&facts);
        assert_eq!(of(&list, "google").state, State::Disabled);
        assert!(of(&list, "google").reason.contains("/google conectar"));
    }

    #[test]
    fn notification_needs_a_mail_application_seen_signed_in() {
        let list = resolve(&disabled());
        assert_eq!(of(&list, "mail_notify").state, State::Unknown, "no recorded sign-in says nothing while nothing records one");
        assert!(of(&list, "mail_notify").reason.contains("does not record sign-ins"));
        let mut facts = disabled();
        facts.outlook = AppUse::SignedIn("t".into());
        assert_eq!(of(&resolve(&facts), "mail_notify").state, State::Enabled);
        let mut facts = disabled();
        facts.gmail = AppUse::NoNotifications;
        facts.outlook = AppUse::NotRegistered;
        assert_eq!(of(&resolve(&facts), "mail_notify").state, State::Disabled);
    }

    #[test]
    fn an_optional_application_without_a_recorded_sign_in_is_unknown() {
        let list = resolve(&disabled());
        assert_eq!(of(&list, "slack").reason, "optional; not registered");
        assert_eq!(of(&list, "teams").state, State::Unknown);
        assert!(of(&list, "teams").reason.starts_with("optional; registered, no sign-in is recorded; "));
        assert_eq!(of(&list, "slack").state, State::Disabled);
    }

    #[test]
    fn render_words_and_separator() {
        let text = render(&resolve(&disabled()));
        assert!(text.contains("Google APIs authorised: not enabled \u{2014} "));
        let text = render(&resolve(&unknown()));
        assert!(text.contains("Slack: unknown \u{2014} "));
        assert!(render(&resolve(&enabled())).contains("Teams: enabled \u{2014} "));
    }

    #[test]
    fn only_nothing_or_status_asks_for_the_status() {
        assert!(wants_status(""));
        assert!(wants_status("  Status "));
        assert!(wants_status("estado"));
        assert!(!wants_status("google"));
        assert!(!wants_status("status now"));
        assert_eq!(USAGE, "Use /control [status]");
    }
}
