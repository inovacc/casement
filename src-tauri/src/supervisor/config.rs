//! The configuration file: the supervisor's numbers a person may change without a build
//! (`docs/designs/platform-architecture.md`, "Supervision and limits"). One TOML file, `casement.toml`, in the
//! application's configuration folder. It is read once, at start, and never written: a file that is not there means the
//! defaults compiled in, and so does every key that is not there.
//!
//! ```toml
//! [supervisor]
//! memory_limit_mib = 512        # every domain, unless it has its own
//! heartbeat_period_ms = 5000
//! idle_ms = 60000               # a ready runtime nothing holds is asked to stop after this; 0: never
//!
//! [domain.alpha]
//! memory_limit_mib = 256
//! idle_ms = 300000
//! keep_alive = true             # never stopped for being idle, whatever idle_ms says
//! ```
//!
//! Nothing in the file stops the start. A file that cannot be read or is not TOML gives the defaults; a key nobody knows
//! or a value of the wrong kind (a number that is not whole, or not above 0 where 0 means nothing) is left out and the
//! rest is taken. Each of those is one warning, which
//! the shell writes to `supervisor.log` and shows in Lumi's panel as a note of the app.

use std::path::Path;
use std::time::Duration;

use toml::{Table, Value};

use super::{Settings, BYTES_PER_MIB};

/// The file's name, in the application's configuration folder.
pub(crate) const FILE: &str = "casement.toml";
/// The table of the numbers every domain shares.
const SUPERVISOR: &str = "supervisor";
/// The table of the domains' own numbers: `[domain.<id>]`.
const DOMAIN: &str = "domain";
/// The table of the shell's own settings (`shell.rs`): the file is one, so its reader is one, though this module is the
/// supervisor's.
const SHELL: &str = "shell";
/// `[shell]`: whether closing the window hides it to the tray (`true`, the default) or quits.
const CLOSE_HIDES: &str = "close_hides";
/// A key a domain may set for itself, and the default of all in `[supervisor]`.
const MEMORY_LIMIT_MIB: &str = "memory_limit_mib";
/// The same: how long a ready runtime that nothing holds keeps running. Zero means it is never stopped for that.
const IDLE_MS: &str = "idle_ms";
/// A domain's own: `true` keeps its runtime whatever the idle time says.
const KEEP_ALIVE: &str = "keep_alive";

/// The settings of the file at `path`, with what was wrong in it. No file: the defaults and no warning.
pub(crate) fn load(path: &Path) -> (Settings, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), Vec::new()),
        Err(e) => (Settings::default(), vec![format!("{FILE} could not be read ({e}): the defaults are used.")]),
    }
}

/// The settings a file's text gives, with what was wrong in it.
pub(crate) fn parse(text: &str) -> (Settings, Vec<String>) {
    let mut settings = Settings::default();
    let mut warnings = Vec::new();
    let file = match text.parse::<Table>() {
        Ok(file) => file,
        Err(e) => return (settings, vec![format!("{FILE} is not valid TOML ({}): the defaults are used.", e.message())]),
    };
    for (key, value) in &file {
        match (key.as_str(), value) {
            (SUPERVISOR, Value::Table(numbers)) => shared(numbers, &mut settings, &mut warnings),
            (DOMAIN, Value::Table(domains)) => {
                for (domain, value) in domains {
                    match value {
                        Value::Table(numbers) => own(domain, numbers, &mut settings, &mut warnings),
                        _ => warnings.push(format!("{FILE}: `{DOMAIN}.{domain}` must be a table: it is left out.")),
                    }
                }
            }
            (SHELL, Value::Table(keys)) => shell(keys, &mut settings, &mut warnings),
            (SUPERVISOR | DOMAIN | SHELL, _) => warnings.push(format!("{FILE}: `{key}` must be a table: it is left out.")),
            _ => warnings.push(unknown(key)),
        }
    }
    (settings, warnings)
}

fn unknown(key: &str) -> String {
    format!("{FILE}: the key `{key}` is not known: it is left out.")
}

/// A whole number above 0, or a warning that names the key.
fn positive(key: &str, value: &Value, warnings: &mut Vec<String>) -> Option<u64> {
    match value {
        Value::Integer(n) if *n > 0 => u64::try_from(*n).ok(),
        _ => {
            warnings.push(format!("{FILE}: `{key}` must be a whole number above 0: the default is used."));
            None
        }
    }
}

/// A whole number, zero included, or a warning that names the key.
fn whole(key: &str, value: &Value, warnings: &mut Vec<String>) -> Option<u64> {
    match value {
        Value::Integer(n) if *n >= 0 => u64::try_from(*n).ok(),
        _ => {
            warnings.push(format!("{FILE}: `{key}` must be a whole number, 0 or above: the default is used."));
            None
        }
    }
}

/// `true` or `false`, or a warning that names the key.
fn yes_or_no(key: &str, value: &Value, warnings: &mut Vec<String>) -> Option<bool> {
    match value {
        Value::Boolean(yes) => Some(*yes),
        _ => {
            warnings.push(format!("{FILE}: `{key}` must be true or false: the default is used."));
            None
        }
    }
}

/// As `positive`, for a number that is kept in 32 bits.
fn positive_u32(key: &str, value: &Value, warnings: &mut Vec<String>) -> Option<u32> {
    let n = positive(key, value, warnings)?;
    let small = u32::try_from(n).ok();
    if small.is_none() {
        warnings.push(format!("{FILE}: `{key}` is too large: the default is used."));
    }
    small
}

fn mib(n: u64) -> u64 {
    n.saturating_mul(BYTES_PER_MIB)
}

/// The numbers of `[supervisor]`.
fn shared(numbers: &Table, settings: &mut Settings, warnings: &mut Vec<String>) {
    for (key, value) in numbers {
        let name = format!("{SUPERVISOR}.{key}");
        let ms = |warnings: &mut Vec<String>| positive(&name, value, warnings).map(Duration::from_millis);
        let count = |warnings: &mut Vec<String>| positive_u32(&name, value, warnings);
        match key.as_str() {
            "hello_wait_ms" => settings.hello_wait = ms(warnings).unwrap_or(settings.hello_wait),
            "drain_wait_ms" => settings.drain_wait = ms(warnings).unwrap_or(settings.drain_wait),
            "max_frame_bytes" => settings.max_frame = count(warnings).unwrap_or(settings.max_frame),
            "requests_in_flight" => settings.requests_in_flight = count(warnings).unwrap_or(settings.requests_in_flight),
            "heartbeat_period_ms" => settings.heartbeat.period = ms(warnings).unwrap_or(settings.heartbeat.period),
            "heartbeat_misses" => settings.heartbeat.misses = count(warnings).unwrap_or(settings.heartbeat.misses),
            "suspend_gap_periods" => {
                settings.heartbeat.suspend_gap_periods = count(warnings).unwrap_or(settings.heartbeat.suspend_gap_periods)
            }
            "backoff_base_ms" => settings.restart.backoff_base = ms(warnings).unwrap_or(settings.restart.backoff_base),
            "backoff_cap_ms" => settings.restart.backoff_cap = ms(warnings).unwrap_or(settings.restart.backoff_cap),
            "failure_limit" => settings.restart.failure_limit = count(warnings).unwrap_or(settings.restart.failure_limit),
            "failure_window_s" => {
                settings.restart.failure_window =
                    positive(&name, value, warnings).map(Duration::from_secs).unwrap_or(settings.restart.failure_window);
            }
            MEMORY_LIMIT_MIB => settings.memory_limit = positive(&name, value, warnings).map(mib).unwrap_or(settings.memory_limit),
            IDLE_MS => settings.idle = whole(&name, value, warnings).map(Duration::from_millis).unwrap_or(settings.idle),
            _ => warnings.push(unknown(&name)),
        }
    }
}

/// The keys of `[shell]`.
fn shell(keys: &Table, settings: &mut Settings, warnings: &mut Vec<String>) {
    for (key, value) in keys {
        let name = format!("{SHELL}.{key}");
        match key.as_str() {
            CLOSE_HIDES => settings.shell.close_hides = yes_or_no(&name, value, warnings).unwrap_or(settings.shell.close_hides),
            _ => warnings.push(unknown(&name)),
        }
    }
}

/// The numbers of `[domain.<id>]`.
fn own(domain: &str, numbers: &Table, settings: &mut Settings, warnings: &mut Vec<String>) {
    for (key, value) in numbers {
        let name = format!("{DOMAIN}.{domain}.{key}");
        match key.as_str() {
            MEMORY_LIMIT_MIB => {
                if let Some(n) = positive(&name, value, warnings) {
                    settings.domain_memory_limit.insert(domain.to_owned(), mib(n));
                }
            }
            IDLE_MS => {
                if let Some(ms) = whole(&name, value, warnings) {
                    settings.domain_idle.insert(domain.to_owned(), Duration::from_millis(ms));
                }
            }
            KEEP_ALIVE => match yes_or_no(&name, value, warnings) {
                Some(true) => {
                    settings.keep_alive.insert(domain.to_owned());
                }
                Some(false) => {
                    settings.keep_alive.remove(domain);
                }
                None => {}
            },
            _ => warnings.push(unknown(&name)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_gives_the_defaults_and_no_warning() {
        let (settings, warnings) = parse("");
        let defaults = Settings::default();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.memory_limit, defaults.memory_limit);
        assert_eq!(settings.heartbeat.period, defaults.heartbeat.period);
        assert_eq!(settings.restart.failure_limit, defaults.restart.failure_limit);
        assert_eq!(settings.memory_limit_of("alpha"), defaults.memory_limit);
    }

    #[test]
    fn a_file_that_is_not_there_gives_the_defaults_and_no_warning() {
        let absent = std::env::temp_dir().join(format!("casement-config-test-{}", std::process::id())).join(FILE);
        let (settings, warnings) = load(&absent);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.memory_limit, Settings::default().memory_limit);
    }

    #[test]
    fn every_number_of_the_supervisor_is_read() {
        let text = r"
            [supervisor]
            hello_wait_ms = 1500
            drain_wait_ms = 700
            max_frame_bytes = 4096
            requests_in_flight = 3
            heartbeat_period_ms = 250
            heartbeat_misses = 7
            suspend_gap_periods = 9
            backoff_base_ms = 20
            backoff_cap_ms = 900
            failure_limit = 2
            failure_window_s = 60
            memory_limit_mib = 128
        ";
        let (s, warnings) = parse(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!((s.hello_wait, s.drain_wait), (Duration::from_millis(1500), Duration::from_millis(700)));
        assert_eq!((s.max_frame, s.requests_in_flight), (4096, 3));
        assert_eq!((s.heartbeat.period, s.heartbeat.misses, s.heartbeat.suspend_gap_periods), (Duration::from_millis(250), 7, 9));
        assert_eq!((s.restart.backoff_base, s.restart.backoff_cap), (Duration::from_millis(20), Duration::from_millis(900)));
        assert_eq!((s.restart.failure_limit, s.restart.failure_window), (2, Duration::from_secs(60)));
        assert_eq!(s.memory_limit, 128 * BYTES_PER_MIB);
    }

    #[test]
    fn a_domain_s_own_limit_wins_over_the_shared_one_for_that_domain_only() {
        let (settings, warnings) = parse("[supervisor]\nmemory_limit_mib = 300\n[domain.alpha]\nmemory_limit_mib = 64\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.memory_limit_of("alpha"), 64 * BYTES_PER_MIB);
        assert_eq!(settings.memory_limit_of("gamma"), 300 * BYTES_PER_MIB);
    }

    #[test]
    fn the_idle_time_is_shared_or_a_domain_s_own_and_zero_or_keep_alive_mean_never() {
        let defaults = Settings::default();
        assert_eq!(defaults.idle_of("alpha"), Some(defaults.idle));
        let text = "[supervisor]\nidle_ms = 9000\n[domain.alpha]\nidle_ms = 250\n[domain.beta]\nidle_ms = 0\n[domain.agenda]\nidle_ms = 700\nkeep_alive = true\n[domain.gamma]\nkeep_alive = false\n";
        let (settings, warnings) = parse(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.idle_of("alpha"), Some(Duration::from_millis(250)));
        assert_eq!(settings.idle_of("gamma"), Some(Duration::from_millis(9000)));
        assert_eq!(settings.idle_of("beta"), None, "a domain's own 0 means never");
        assert_eq!(settings.idle_of("agenda"), None, "kept alive whatever its idle time");
        let (settings, warnings) = parse("[supervisor]\nidle_ms = 0\n[domain.alpha]\nidle_ms = 250\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!((settings.idle_of("gamma"), settings.idle_of("alpha")), (None, Some(Duration::from_millis(250))));
    }

    #[test]
    fn an_idle_time_or_a_keep_alive_of_the_wrong_kind_keeps_the_default_with_a_warning() {
        let defaults = Settings::default();
        for bad in ["-1", "1.5", "\"long\"", "true"] {
            let (settings, warnings) = parse(&format!("[supervisor]\nidle_ms = {bad}\n[domain.alpha]\nidle_ms = {bad}\n"));
            assert_eq!(warnings.len(), 2, "{bad}: {warnings:?}");
            assert!(
                warnings.iter().any(|w| w.contains("`supervisor.idle_ms`"))
                    && warnings.iter().any(|w| w.contains("`domain.alpha.idle_ms`")),
                "{warnings:?}"
            );
            assert_eq!(settings.idle_of("alpha"), Some(defaults.idle), "{bad}");
        }
        let (settings, warnings) = parse("[domain.alpha]\nkeep_alive = 1\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("`domain.alpha.keep_alive`"), "{warnings:?}");
        assert_eq!(settings.idle_of("alpha"), Some(defaults.idle));
    }

    #[test]
    fn an_unknown_key_is_a_warning_that_names_it_and_the_rest_is_taken() {
        let text =
            "colour = 1\n[supervisor]\nheartbeat_misses = 4\nheartbeat_mises = 9\n[domain.alpha]\nidle_s = 5\nmemory_limit_mib = 64\n";
        let (settings, warnings) = parse(text);
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        for key in ["`colour`", "`supervisor.heartbeat_mises`", "`domain.alpha.idle_s`"] {
            assert!(warnings.iter().any(|w| w.contains(key)), "{key} in {warnings:?}");
        }
        assert_eq!(settings.heartbeat.misses, 4);
        assert_eq!(settings.memory_limit_of("alpha"), 64 * BYTES_PER_MIB);
    }

    #[test]
    fn a_value_that_is_not_a_whole_number_above_zero_keeps_the_default_with_a_warning() {
        let defaults = Settings::default();
        for bad in ["0", "-5", "1.5", "\"many\"", "true"] {
            let (settings, warnings) = parse(&format!(
                "[supervisor]\nheartbeat_period_ms = {bad}\nmemory_limit_mib = {bad}\n[domain.alpha]\nmemory_limit_mib = {bad}\n"
            ));
            assert_eq!(warnings.len(), 3, "{bad}: {warnings:?}");
            for key in ["`supervisor.heartbeat_period_ms`", "`supervisor.memory_limit_mib`", "`domain.alpha.memory_limit_mib`"] {
                assert!(warnings.iter().any(|w| w.contains(key)), "{key} in {warnings:?}");
            }
            assert_eq!(settings.heartbeat.period, defaults.heartbeat.period, "{bad}");
            assert_eq!(settings.memory_limit_of("alpha"), defaults.memory_limit, "{bad}");
        }
        let (settings, warnings) = parse("[supervisor]\nfailure_limit = 5000000000\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(settings.restart.failure_limit, defaults.restart.failure_limit);
    }

    #[test]
    fn the_shell_s_table_says_whether_closing_hides_and_a_wrong_key_or_value_is_a_warning() {
        assert!(parse("").0.shell.close_hides);
        let (settings, warnings) = parse("[shell]\nclose_hides = false\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!settings.shell.close_hides);
        let (settings, warnings) = parse("[shell]\nclose_hides = \"no\"\ntray = true\n");
        assert!(settings.shell.close_hides);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("`shell.close_hides`")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("`shell.tray`")), "{warnings:?}");
        let (_, warnings) = parse("shell = 1\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn a_file_that_is_not_toml_gives_the_defaults_and_one_warning() {
        let (settings, warnings) = parse("[supervisor\nmemory_limit_mib = 64\n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("not valid TOML"), "{warnings:?}");
        assert_eq!(settings.memory_limit, Settings::default().memory_limit);
        let (_, warnings) = parse("supervisor = 3\ndomain = \"alpha\"\n[other]\n");
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }
}
