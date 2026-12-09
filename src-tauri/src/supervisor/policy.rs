//! The supervisor's decisions, apart from its threads and processes: when a heartbeat is lost, how long a restart waits,
//! when a domain goes to quarantine (`docs/designs/platform-architecture.md`, "Supervision and limits"; ADR 0006).
//!
//! Everything here takes the time as a value, so a test moves the clock by hand and nothing sleeps.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The supervisor's clock: the time since the clock began. It never goes back.
pub(crate) trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

/// The machine's monotonic clock.
pub(crate) struct SystemClock(Instant);

impl SystemClock {
    pub(crate) fn new() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// A clock a test moves.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Default)]
pub(crate) struct ManualClock(Mutex<Duration>);

#[cfg_attr(not(test), allow(dead_code))]
impl ManualClock {
    pub(crate) fn advance(&self, by: Duration) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) += by;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The numbers of the heartbeat.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeartbeatRule {
    /// The time between two heartbeats.
    pub period: Duration,
    /// How many heartbeats in a row may go unanswered before the runtime is ended.
    pub misses: u32,
    /// A tick that comes more than this many periods after the one before it means the machine was suspended.
    pub suspend_gap_periods: u32,
}

/// What one tick of the heartbeat decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Beat {
    /// Send the next heartbeat.
    Send,
    /// The machine was suspended between the last tick and this one: the count starts again and the next is sent.
    Resumed,
    /// Too many in a row went unanswered: end the runtime.
    Lost,
}

/// The count of unanswered heartbeats of one run of a runtime.
#[derive(Debug)]
pub(crate) struct Heartbeat {
    last_tick: Duration,
    misses: u32,
}

impl Heartbeat {
    pub(crate) fn new(now: Duration) -> Self {
        Self { last_tick: now, misses: 0 }
    }

    /// One tick. `answered`: the heartbeat sent at the tick before was answered, or none was sent yet.
    pub(crate) fn tick(&mut self, now: Duration, answered: bool, rule: &HeartbeatRule) -> Beat {
        let gap = now.saturating_sub(self.last_tick);
        self.last_tick = now;
        if gap > rule.period.saturating_mul(rule.suspend_gap_periods) {
            // A suspended machine answers nothing, and neither did this supervisor count: what was unanswered is forgiven.
            self.misses = 0;
            return Beat::Resumed;
        }
        self.misses = if answered { 0 } else { self.misses + 1 };
        if self.misses >= rule.misses {
            Beat::Lost
        } else {
            Beat::Send
        }
    }
}

/// When a ready runtime is asked to drain for being idle: `None` while something holds its domain, or when the domain
/// is never stopped for being idle (`idle` is `None`). A time already set stays: the count does not start again while
/// nothing holds the domain.
pub(crate) fn idle_until(now: Duration, held: bool, idle: Option<Duration>, already: Option<Duration>) -> Option<Duration> {
    if held {
        return None;
    }
    let idle = idle?;
    Some(already.unwrap_or(now + idle))
}

/// What is left before `until`, or `None` when it has come.
pub(crate) fn left(now: Duration, until: Duration) -> Option<Duration> {
    Some(until.saturating_sub(now)).filter(|left| !left.is_zero())
}

/// The numbers of the restart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RestartRule {
    /// The wait before the first restart; each restart in a row doubles it.
    pub backoff_base: Duration,
    /// The longest wait.
    pub backoff_cap: Duration,
    /// This many failures inside the window put the domain in quarantine.
    pub failure_limit: u32,
    pub failure_window: Duration,
}

/// The failures of one domain, kept while they are inside the window.
#[derive(Debug, Default)]
pub(crate) struct Failures(VecDeque<Duration>);

impl Failures {
    /// Records a failure at `now` and returns how many are inside the window, this one counted.
    pub(crate) fn record(&mut self, now: Duration, window: Duration) -> u32 {
        self.0.push_back(now);
        self.count(now, window)
    }

    /// How many failures are inside the window that ends at `now`. Older ones are forgotten.
    pub(crate) fn count(&mut self, now: Duration, window: Duration) -> u32 {
        while self.0.front().is_some_and(|at| now.saturating_sub(*at) >= window) {
            self.0.pop_front();
        }
        u32::try_from(self.0.len()).unwrap_or(u32::MAX)
    }

    /// Forgets every failure: a person started the domain by hand.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// The wait before a restart that follows `in_a_row` restarts in a row: the base, doubled for each of them, never longer
/// than the cap. The failures in the window do not set it: the fifth of them is quarantine, so they alone would never
/// reach the cap; a domain that fails every few minutes for an hour does.
pub(crate) fn backoff(in_a_row: u32, rule: &RestartRule) -> Duration {
    let doublings = in_a_row.min(31);
    rule.backoff_base.saturating_mul(1u32 << doublings).min(rule.backoff_cap)
}

/// Whether a run that was ready for `ready_for` was a good one, after which the doubling starts again: it stayed ready
/// for a whole failure window.
pub(crate) fn steady(ready_for: Duration, rule: &RestartRule) -> bool {
    ready_for >= rule.failure_window
}

/// What follows a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Wait this long, then start it again.
    Backoff(Duration),
    /// Nothing holds the domain: no restart. The next activation starts it.
    Stop,
    /// Too many failures inside the window: no restart until a person starts it by hand.
    Quarantine,
}

/// The decision after a failure. `failures` counts the ones inside the window, the last one too; `in_a_row` the
/// restarts in a row before it; `held`: something holds the domain. The limit is looked at first: a domain that fails
/// again and again is quarantined whoever holds it.
pub(crate) fn after_failure(failures: u32, in_a_row: u32, held: bool, rule: &RestartRule) -> Verdict {
    if failures >= rule.failure_limit {
        Verdict::Quarantine
    } else if held {
        Verdict::Backoff(backoff(in_a_row, rule))
    } else {
        Verdict::Stop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const BEAT: HeartbeatRule = HeartbeatRule { period: Duration::from_secs(5), misses: 3, suspend_gap_periods: 3 };
    const RESTART: RestartRule = RestartRule {
        backoff_base: SECOND,
        backoff_cap: Duration::from_secs(30),
        failure_limit: 5,
        failure_window: Duration::from_secs(600),
    };

    #[test]
    fn the_backoff_doubles_from_the_base_to_the_cap() {
        let waits: Vec<u64> = (0..8).map(|n| backoff(n, &RESTART).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(backoff(u32::MAX, &RESTART), RESTART.backoff_cap);
    }

    #[test]
    fn only_a_run_ready_for_a_whole_window_starts_the_doubling_again() {
        assert!(!steady(Duration::ZERO, &RESTART));
        assert!(!steady(RESTART.failure_window - SECOND, &RESTART));
        assert!(steady(RESTART.failure_window, &RESTART));
    }

    #[test]
    fn the_failure_window_slides() {
        let clock = ManualClock::default();
        let mut failures = Failures::default();
        assert_eq!(failures.record(clock.now(), RESTART.failure_window), 1);
        clock.advance(Duration::from_secs(300));
        assert_eq!(failures.record(clock.now(), RESTART.failure_window), 2);
        // One second before the first failure is ten minutes old, it still counts.
        clock.advance(Duration::from_secs(299));
        assert_eq!(failures.count(clock.now(), RESTART.failure_window), 2);
        clock.advance(SECOND);
        assert_eq!(failures.count(clock.now(), RESTART.failure_window), 1);
        clock.advance(Duration::from_secs(300));
        assert_eq!(failures.count(clock.now(), RESTART.failure_window), 0);
        assert_eq!(failures.record(clock.now(), RESTART.failure_window), 1);
    }

    #[test]
    fn the_fifth_failure_inside_the_window_is_quarantine_and_the_fourth_is_not() {
        let clock = ManualClock::default();
        let mut failures = Failures::default();
        let mut verdicts = Vec::new();
        for in_a_row in 0..5 {
            clock.advance(Duration::from_secs(60));
            verdicts.push(after_failure(failures.record(clock.now(), RESTART.failure_window), in_a_row, true, &RESTART));
        }
        let s = Duration::from_secs;
        assert_eq!(
            verdicts,
            [Verdict::Backoff(s(1)), Verdict::Backoff(s(2)), Verdict::Backoff(s(4)), Verdict::Backoff(s(8)), Verdict::Quarantine]
        );
    }

    #[test]
    fn failures_spread_wider_than_the_window_are_not_quarantine_and_their_wait_reaches_the_cap() {
        let clock = ManualClock::default();
        let mut failures = Failures::default();
        let mut waits = Vec::new();
        // One failure every 150 s: never five inside ten minutes, and no run ready for a whole window between them.
        for in_a_row in 0..12 {
            clock.advance(Duration::from_secs(150));
            match after_failure(failures.record(clock.now(), RESTART.failure_window), in_a_row, true, &RESTART) {
                Verdict::Backoff(wait) => waits.push(wait.as_secs()),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30, 30, 30, 30, 30]);
    }

    #[test]
    fn a_failure_with_no_holder_is_not_restarted() {
        assert_eq!(after_failure(1, 0, false, &RESTART), Verdict::Stop);
        assert_eq!(after_failure(4, 3, false, &RESTART), Verdict::Stop);
        assert_eq!(after_failure(1, 0, true, &RESTART), Verdict::Backoff(SECOND));
        // A failure not counted (the heartbeat lost just after a resume) is restarted like a first one.
        assert_eq!(after_failure(0, 0, true, &RESTART), Verdict::Backoff(SECOND));
        // The limit is looked at before the holder.
        assert_eq!(after_failure(5, 4, false, &RESTART), Verdict::Quarantine);
    }

    #[test]
    fn failures_forgotten_by_hand_count_from_nothing() {
        let mut failures = Failures::default();
        for _ in 0..5 {
            failures.record(SECOND, RESTART.failure_window);
        }
        failures.clear();
        assert_eq!(failures.record(SECOND, RESTART.failure_window), 1);
    }

    #[test]
    fn three_heartbeats_unanswered_in_a_row_are_a_loss_and_an_answer_starts_the_count_again() {
        let clock = ManualClock::default();
        let mut beat = Heartbeat::new(clock.now());
        let mut tick = |answered| {
            clock.advance(BEAT.period);
            beat.tick(clock.now(), answered, &BEAT)
        };
        // The first tick has nothing to have been answered.
        assert_eq!(tick(true), Beat::Send);
        assert_eq!(tick(false), Beat::Send);
        assert_eq!(tick(false), Beat::Send);
        assert_eq!(tick(true), Beat::Send);
        assert_eq!(tick(false), Beat::Send);
        assert_eq!(tick(false), Beat::Send);
        assert_eq!(tick(false), Beat::Lost);
    }

    #[test]
    fn a_suspend_gap_starts_the_count_again_and_is_never_a_loss() {
        let clock = ManualClock::default();
        let mut beat = Heartbeat::new(clock.now());
        clock.advance(BEAT.period);
        assert_eq!(beat.tick(clock.now(), true, &BEAT), Beat::Send);
        clock.advance(BEAT.period);
        assert_eq!(beat.tick(clock.now(), false, &BEAT), Beat::Send);
        clock.advance(BEAT.period);
        assert_eq!(beat.tick(clock.now(), false, &BEAT), Beat::Send);
        // Two misses are counted. The machine sleeps eight hours; the tick after it would have been the third miss.
        clock.advance(Duration::from_secs(8 * 3600));
        assert_eq!(beat.tick(clock.now(), false, &BEAT), Beat::Resumed);
        // The count began again: it takes three more unanswered ticks to lose it.
        for expected in [Beat::Send, Beat::Send, Beat::Lost] {
            clock.advance(BEAT.period);
            assert_eq!(beat.tick(clock.now(), false, &BEAT), expected);
        }
    }

    #[test]
    fn the_idle_time_counts_from_the_moment_nothing_holds_the_domain_and_not_again() {
        let idle = Some(Duration::from_secs(60));
        let now = Duration::from_secs(100);
        // Held: no end, whatever was set.
        assert_eq!(idle_until(now, true, idle, None), None);
        assert_eq!(idle_until(now, true, idle, Some(Duration::from_secs(120))), None);
        // Not held: the end is set once and stays where it was set.
        assert_eq!(idle_until(now, false, idle, None), Some(Duration::from_secs(160)));
        assert_eq!(idle_until(now, false, idle, Some(Duration::from_secs(120))), Some(Duration::from_secs(120)));
        // A domain that is never stopped for being idle has no end.
        assert_eq!(idle_until(now, false, None, None), None);
        assert_eq!(idle_until(now, false, None, Some(Duration::from_secs(120))), None);
    }

    #[test]
    fn what_is_left_of_a_wait_is_nothing_once_its_end_has_come() {
        let until = Duration::from_secs(160);
        assert_eq!(left(Duration::from_secs(100), until), Some(Duration::from_secs(60)));
        assert_eq!(left(until - SECOND, until), Some(SECOND));
        assert_eq!(left(until, until), None);
        assert_eq!(left(until + SECOND, until), None);
    }

    #[test]
    fn a_tick_three_periods_late_is_not_a_suspend_and_one_later_than_that_is() {
        let mut beat = Heartbeat::new(Duration::ZERO);
        assert_eq!(beat.tick(BEAT.period * 3, false, &BEAT), Beat::Send);
        let mut beat = Heartbeat::new(Duration::ZERO);
        assert_eq!(beat.tick(BEAT.period * 3 + SECOND, false, &BEAT), Beat::Resumed);
    }
}
