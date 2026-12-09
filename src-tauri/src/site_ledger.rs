//! The site ledger (`docs/designs/packs-and-page-scripts.md`, R-20, R-21): when the last admitted run of each script
//! started in each profile, so a script is not run again sooner than its interval. In memory, the shell's own, with
//! no Tauri type. It holds a time per profile and script and no address.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// When the last admitted run of a script started, by profile and script.
#[derive(Debug, Default)]
pub(crate) struct Ledger {
    started: HashMap<(String, String), Instant>,
}

impl Ledger {
    /// Admits a run of `script` in `profile` at `now` and keeps that time, or refuses it.
    ///
    /// # Errors
    /// The milliseconds left until the script may start again, at least 1. A refused run changes nothing.
    pub(crate) fn admit(&mut self, profile: &str, script: &str, interval: Duration, now: Instant) -> Result<(), u64> {
        let key = (profile.to_owned(), script.to_owned());
        if let Some(last) = self.started.get(&key) {
            let since = now.saturating_duration_since(*last);
            if since < interval {
                let left = u64::try_from((interval - since).as_millis()).unwrap_or(u64::MAX);
                return Err(left.max(1));
            }
        }
        self.started.insert(key, now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_starts_again_only_after_its_interval_counted_from_the_last_admitted_start() {
        let (mut ledger, t0, interval) = (Ledger::default(), Instant::now(), Duration::from_millis(2_000));
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0), Ok(()));
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0 + Duration::from_millis(500)), Err(1_500));
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0 + Duration::from_millis(1_999)), Err(1));
        // A refused run did not move the time: the interval still counts from the first start.
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0 + interval), Ok(()));
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0 + interval + Duration::from_millis(1)), Err(1_999));
    }

    #[test]
    fn another_profile_and_another_script_have_their_own_time() {
        let (mut ledger, t0, interval) = (Ledger::default(), Instant::now(), Duration::from_millis(2_000));
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0), Ok(()));
        assert_eq!(ledger.admit("linkedin", "linkedin-jobs/listing", interval, t0), Ok(()));
        assert_eq!(ledger.admit("jobs", "linkedin-jobs/detail", interval, t0), Ok(()));
        assert!(ledger.admit("jobs", "linkedin-jobs/listing", interval, t0).is_err());
    }
}
