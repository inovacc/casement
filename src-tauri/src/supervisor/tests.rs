use super::policy::ManualClock;
use super::*;
use RuntimeState as S;

const ALL: [S; 9] = [S::Registered, S::Starting, S::Initializing, S::Ready, S::Draining, S::Stopped, S::Failed, S::Backoff, S::Quarantined];
const EVENTS: [Event; 11] = [
    Event::Activate,
    Event::StartByHand,
    Event::Retry,
    Event::BackoffOver,
    Event::Unheld,
    Event::TooMany,
    Event::Greeted,
    Event::Ready,
    Event::DrainAsked,
    Event::Ended,
    Event::Fault,
];

/// The domains told to the quarantine hook, in order.
type Told = Arc<Mutex<Vec<&'static str>>>;

fn temp() -> PathBuf {
    std::env::temp_dir().join(format!("casement-supervisor-test-{}", std::process::id()))
}

/// A supervisor of one domain on a worker file that is not there, so every start fails at once.
fn failing(settings: Settings) -> (Supervisor, Arc<ManualClock>, Told) {
    let (clock, told) = (Arc::new(ManualClock::default()), Told::default());
    let hook = Arc::clone(&told);
    let on_quarantine: QuarantineChanged = Box::new(move |domain| hook.lock().unwrap().push(domain));
    let supervisor = Supervisor::new(["alpha"], temp().join("absent.exe"), temp().join("logs"), settings, clock.clone(), on_quarantine);
    (supervisor, clock, told)
}

fn supervisor() -> Supervisor {
    failing(Settings::default()).0
}

/// The defaults with a wait before a restart short enough for a test to see five restarts.
fn quick_restarts() -> Settings {
    let mut settings = Settings::default();
    settings.restart.backoff_base = Duration::from_millis(1);
    settings.restart.backoff_cap = Duration::from_millis(4);
    settings
}

/// A supervisor on the worker a build left in the profile's folder (`<target>/debug/casement-worker.exe`), which is one
/// of the folders above this test's own executable.
#[cfg(windows)]
fn with_the_built_worker(settings: Settings) -> Supervisor {
    with_the_built_worker_of(&["alpha"], settings)
}

/// The same, for the domains named.
#[cfg(windows)]
fn with_the_built_worker_of(domains: &[&'static str], settings: Settings) -> Supervisor {
    let exe = std::env::current_exe().expect("this test's own path");
    let worker = exe.ancestors().map(|dir| dir.join(WORKER_EXE)).find(|file| file.is_file());
    let worker = worker.unwrap_or_else(|| panic!("build the worker first (cargo build -p casement-worker): none above {}", exe.display()));
    Supervisor::new(domains.iter().copied(), worker, temp().join("logs"), settings, Arc::new(SystemClock::new()), Box::new(|_| {}))
}

fn row(supervisor: &Supervisor, domain: &str) -> RuntimeRow {
    supervisor.list().into_iter().find(|r| r.domain == domain).expect("the domain is listed")
}

/// Waits for a domain's row to be as `wanted` says; returns it then, or as it is when the wait is over.
fn becomes(supervisor: &Supervisor, domain: &str, wanted: impl Fn(&RuntimeRow) -> bool) -> RuntimeRow {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let row = row(supervisor, domain);
        if wanted(&row) || Instant::now() > until {
            return row;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits for a domain to reach `state`; returns its row then, or its row when the wait is over.
fn reaches(supervisor: &Supervisor, domain: &str, state: S) -> RuntimeRow {
    becomes(supervisor, domain, |row| row.state == state)
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_reaches_ready_is_measured_and_stops_at_quit() {
    let supervisor = with_the_built_worker(Settings::default());
    supervisor.activate("alpha");
    // A second activation while it starts or runs changes nothing.
    supervisor.activate("alpha");
    let row = reaches(&supervisor, "alpha", S::Ready);
    assert_eq!((row.state, row.last_failure.clone()), (S::Ready, None));
    let pid = row.pid.expect("a ready runtime has a process");
    assert_ne!(pid, std::process::id());
    assert!(row.private_bytes.expect("its memory is sampled") > 0);
    supervisor.shutdown();
    let row = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((row.state, row.pid, row.last_failure), (S::Stopped, None, None));
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn closing_the_job_object_ends_the_worker() {
    let supervisor = with_the_built_worker(Settings::default());
    supervisor.activate("alpha");
    assert_eq!(reaches(&supervisor, "alpha", S::Ready).state, S::Ready);
    // The runtime's own thread still holds a sender, so the worker's input stays open: only the job can end it.
    let live = supervisor.0.table().get_mut("alpha").and_then(|e| e.live.take());
    drop(live);
    // Nothing holds the domain, so the failure is followed by a stop and no restart.
    let row = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((row.state, row.restarts, row.failures), (S::Stopped, 0, 1));
    assert!(row.last_failure.as_deref().is_some_and(|why| why.starts_with("it ended without being asked")), "{:?}", row.last_failure);
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_killed_while_a_tab_holds_its_domain_is_started_again() {
    let supervisor = with_the_built_worker(Settings::default());
    supervisor.tab_shows(1, Some("alpha"));
    let first = reaches(&supervisor, "alpha", S::Ready);
    assert_eq!((first.state, first.restarts, first.holders), (S::Ready, 0, 1));
    let killed = first.pid.expect("a ready runtime has a process");
    os::end(killed).expect("the worker can be ended");
    // `Failed` lasts only until the runtime's thread decides; what stays to be seen is the wait before the restart.
    let waiting = becomes(&supervisor, "alpha", |row| row.state == S::Backoff || row.restarts == 1);
    assert!(
        waiting.last_failure.as_deref().is_some_and(|why| why.starts_with("it ended without being asked")),
        "{:?}",
        waiting.last_failure
    );
    assert!(waiting.last_failure_at.is_some());
    let again = becomes(&supervisor, "alpha", |row| row.state == S::Ready && row.restarts == 1);
    assert_eq!((again.state, again.restarts, again.failures), (S::Ready, 1, 1));
    assert!(again.pid.is_some_and(|pid| pid != killed), "{:?} after {killed}", again.pid);
    assert!(again.last_failure.is_some(), "the last failure stays to be read");
    supervisor.shutdown();
    assert_eq!(reaches(&supervisor, "alpha", S::Stopped).state, S::Stopped);
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_answers_its_heartbeats() {
    let mut settings = Settings::default();
    settings.heartbeat.period = Duration::from_millis(20);
    let supervisor = with_the_built_worker(settings);
    supervisor.tab_shows(1, Some("alpha"));
    let pid = reaches(&supervisor, "alpha", S::Ready).pid.expect("a ready runtime has a process");
    // Twenty periods: three unanswered would have ended it long before.
    std::thread::sleep(Duration::from_millis(400));
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.pid, row.restarts, row.last_failure), (S::Ready, Some(pid), 0, None));
    supervisor.shutdown();
}

#[test]
fn the_path_of_a_run_from_registered_to_stopped() {
    let mut state = S::Registered;
    for (event, to) in [
        (Event::Activate, S::Starting),
        (Event::Greeted, S::Initializing),
        (Event::Ready, S::Ready),
        (Event::DrainAsked, S::Draining),
        (Event::Ended, S::Stopped),
        (Event::Activate, S::Starting),
    ] {
        state = next(state, event).unwrap_or_else(|| panic!("{state:?} takes {event:?}"));
        assert_eq!(state, to);
    }
}

#[test]
fn the_path_of_a_failure_through_the_wait_to_the_next_start_and_to_quarantine() {
    let mut state = S::Ready;
    for (event, to) in [
        (Event::Fault, S::Failed),
        (Event::Retry, S::Backoff),
        (Event::BackoffOver, S::Starting),
        (Event::Ended, S::Failed),
        (Event::TooMany, S::Quarantined),
        (Event::StartByHand, S::Starting),
        (Event::Fault, S::Failed),
        (Event::Unheld, S::Stopped),
    ] {
        state = next(state, event).unwrap_or_else(|| panic!("{state:?} takes {event:?}"));
        assert_eq!(state, to);
    }
}

#[test]
fn an_end_not_asked_for_is_a_failure_and_one_asked_for_is_a_stop() {
    for live in [S::Starting, S::Initializing, S::Ready] {
        assert_eq!(next(live, Event::Ended), Some(S::Failed), "{live:?}");
        assert_eq!(next(live, Event::Fault), Some(S::Failed), "{live:?}");
    }
    assert_eq!(next(S::Draining, Event::Ended), Some(S::Stopped));
    // The drain wait over, or a frame cut by the end: still the stop that was asked for.
    assert_eq!(next(S::Draining, Event::Fault), Some(S::Stopped));
}

#[test]
fn an_activation_starts_only_a_registered_or_stopped_runtime_and_a_hand_also_a_quarantined_one() {
    for state in ALL {
        assert_eq!(next(state, Event::Activate).is_some(), matches!(state, S::Registered | S::Stopped), "{state:?}");
        assert_eq!(next(state, Event::StartByHand).is_some(), matches!(state, S::Registered | S::Stopped | S::Quarantined), "{state:?}");
    }
}

#[test]
fn every_other_pair_changes_nothing() {
    let taken: &[(S, Event)] = &[
        (S::Registered, Event::Activate),
        (S::Stopped, Event::Activate),
        (S::Registered, Event::StartByHand),
        (S::Stopped, Event::StartByHand),
        (S::Quarantined, Event::StartByHand),
        (S::Failed, Event::Retry),
        (S::Failed, Event::Unheld),
        (S::Failed, Event::TooMany),
        (S::Backoff, Event::Unheld),
        (S::Backoff, Event::BackoffOver),
        (S::Starting, Event::Greeted),
        (S::Initializing, Event::Ready),
        (S::Ready, Event::DrainAsked),
        (S::Starting, Event::Ended),
        (S::Starting, Event::Fault),
        (S::Initializing, Event::Ended),
        (S::Initializing, Event::Fault),
        (S::Ready, Event::Ended),
        (S::Ready, Event::Fault),
        (S::Draining, Event::Ended),
        (S::Draining, Event::Fault),
    ];
    for state in ALL {
        for event in EVENTS {
            assert_eq!(next(state, event).is_some(), taken.contains(&(state, event)), "{state:?} {event:?}");
        }
    }
}

#[test]
fn the_numbers_of_the_heartbeat_and_the_restart_are_the_named_defaults() {
    let settings = Settings::default();
    assert_eq!((settings.heartbeat.period, settings.heartbeat.misses), (Duration::from_secs(5), 3));
    assert_eq!((settings.restart.backoff_base, settings.restart.backoff_cap), (Duration::from_secs(1), Duration::from_secs(30)));
    assert_eq!((settings.restart.failure_limit, settings.restart.failure_window), (5, Duration::from_secs(600)));
}

#[test]
fn a_start_initialises_no_runtime() {
    let rows = supervisor().list();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].domain, rows[0].state, rows[0].pid), ("alpha", S::Registered, None));
    assert_eq!((rows[0].private_bytes, rows[0].restarts, rows[0].last_failure.clone()), (None, 0, None));
    assert_eq!((rows[0].failures, rows[0].backoff_ms, rows[0].holders), (0, None, 0));
}

#[test]
fn a_failure_with_no_holder_is_followed_by_a_stop_and_the_next_activation_tries_again() {
    let supervisor = supervisor();
    supervisor.activate("alpha");
    let row = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((row.state, row.pid, row.restarts, row.failures), (S::Stopped, None, 0, 1));
    assert_eq!(row.last_failure.as_deref(), Some(WORKER_NOT_FOUND));
    assert!(row.last_failure_at.is_some());
    supervisor.activate("alpha");
    let row = becomes(&supervisor, "alpha", |row| row.state == S::Stopped && row.failures == 2);
    assert_eq!((row.state, row.restarts, row.failures), (S::Stopped, 0, 2));
}

#[test]
fn a_held_domain_is_started_again_after_each_failure_and_quarantined_at_the_limit() {
    let (supervisor, _clock, told) = failing(quick_restarts());
    supervisor.tab_shows(1, Some("alpha"));
    let row = reaches(&supervisor, "alpha", S::Quarantined);
    // Five failures inside the window: four were followed by a restart, the fifth by quarantine.
    assert_eq!((row.state, row.restarts, row.failures, row.holders), (S::Quarantined, 4, 5, 1));
    assert_eq!(row.last_failure.as_deref(), Some(WORKER_NOT_FOUND));
    assert_eq!(becomes_told(&told, 1), ["alpha"]);
}

#[test]
fn a_tab_does_not_start_a_quarantined_domain_and_a_start_by_hand_does() {
    let (supervisor, _clock, told) = failing(quick_restarts());
    supervisor.tab_shows(1, Some("alpha"));
    assert_eq!(reaches(&supervisor, "alpha", S::Quarantined).restarts, 4);
    // Another tab opens an application of the domain, and the first one opens it again.
    supervisor.tab_shows(2, Some("alpha"));
    supervisor.activate("alpha");
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.restarts, row.failures, row.holders), (S::Quarantined, 4, 5, 2));
    // By hand: the count is cleared and it starts. The worker is still missing, so it fails five more times.
    let said = supervisor.start_by_hand("alpha").expect("the domain is known");
    assert_eq!(said, "alpha left quarantine and is starting.");
    let row = becomes(&supervisor, "alpha", |row| row.state == S::Quarantined && row.restarts == 8);
    assert_eq!((row.state, row.restarts, row.failures), (S::Quarantined, 8, 5));
    // Told three times: into quarantine, out of it by hand, into it again.
    let told = becomes_told(&told, 3);
    assert_eq!(told, ["alpha", "alpha", "alpha"]);
}

/// Waits for the quarantine hook to have been told `times` times: it is told just after the state changes.
fn becomes_told(told: &Told, times: usize) -> Vec<&'static str> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let now = told.lock().unwrap().clone();
        if now.len() >= times || Instant::now() > until {
            return now;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn failures_older_than_the_window_do_not_count_and_a_quit_ends_the_wait_before_a_restart() {
    // A first wait far longer than this test's own patience: a quit that did not end the wait shows as a state that is
    // never reached, not as a number of milliseconds.
    let mut settings = Settings::default();
    settings.restart.backoff_base = Duration::from_secs(30);
    let (supervisor, clock, told) = failing(settings);
    for n in 1..=4 {
        supervisor.activate("alpha");
        let row = becomes(&supervisor, "alpha", |row| row.state == S::Stopped && row.failures == n);
        assert_eq!((row.state, row.failures), (S::Stopped, n));
    }
    clock.advance(supervisor.0.settings.restart.failure_window);
    assert_eq!(row(&supervisor, "alpha").failures, 0);
    // Held now: the fifth failure is the first inside the window, so it waits for a restart and is not quarantined.
    supervisor.tab_shows(1, Some("alpha"));
    let row = reaches(&supervisor, "alpha", S::Backoff);
    assert_eq!((row.state, row.failures, row.restarts), (S::Backoff, 1, 0));
    assert_eq!(row.backoff_ms, Some(30_000), "the clock did not move, so the whole first wait is left");
    supervisor.shutdown();
    // The wait is 30 s and `reaches` gives up after 10: only a wait the quit ended gets here as `Stopped`.
    let row = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((row.state, row.restarts, row.backoff_ms), (S::Stopped, 0, None));
    assert!(told.lock().unwrap().is_empty());
}

#[test]
fn a_tab_that_closes_during_the_wait_ends_it_with_no_restart() {
    let mut settings = Settings::default();
    settings.restart.backoff_base = Duration::from_secs(30);
    let (supervisor, _clock, _told) = failing(settings);
    supervisor.tab_shows(1, Some("alpha"));
    assert_eq!(reaches(&supervisor, "alpha", S::Backoff).holders, 1);
    supervisor.tab_shows(1, None);
    // The wait is 30 s and `reaches` gives up after 10: only a wait the closing tab ended gets here as `Stopped`.
    let row = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((row.state, row.restarts, row.holders), (S::Stopped, 0, 0));
}

/// A supervisor whose domain is put in `Ready`, in run 7, with no process behind it, and this heartbeat period.
fn ready_with_no_process(period: Duration) -> Supervisor {
    let mut settings = Settings::default();
    settings.heartbeat.period = period;
    let (supervisor, _clock, _told) = failing(settings);
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.state = S::Ready;
        entry.run = 7;
    };
    supervisor
}

#[test]
fn heartbeats_nobody_answers_end_the_run_as_a_lost_heartbeat() {
    let supervisor = ready_with_no_process(Duration::from_millis(2));
    let (to_worker, sent) = mpsc::channel::<Envelope>();
    let (_the_run_goes_on, stop) = mpsc::channel::<()>();
    // The test's clock stands still, so no tick looks like a suspend, however late this thread runs.
    beat(&supervisor.0, "alpha", 7, &to_worker, &AtomicU64::new(0), &stop);
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.last_failure.as_deref()), (S::Failed, Some(HEARTBEAT_LOST)));
    // The first three ticks each sent one; the fourth found the third miss.
    assert_eq!(sent.try_iter().filter(|frame| frame.kind == Kind::Heartbeat).count(), 3);
}

#[test]
fn answered_heartbeats_keep_the_run() {
    let supervisor = ready_with_no_process(Duration::from_millis(50));
    let (to_worker, sent) = mpsc::channel::<Envelope>();
    let (the_run_goes_on, stop) = mpsc::channel::<()>();
    let answered = Arc::new(AtomicU64::new(0));
    // Stands in for the worker and the reader: answers four heartbeats, then the run ends.
    let worker = {
        let answered = Arc::clone(&answered);
        std::thread::spawn(move || {
            for frame in sent.iter().take(4) {
                answered.fetch_max(frame.id, Ordering::SeqCst);
            }
            drop(the_run_goes_on);
        })
    };
    beat(&supervisor.0, "alpha", 7, &to_worker, &answered, &stop);
    worker.join().expect("the stand-in ends");
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.last_failure), (S::Ready, None));
    assert!(answered.load(Ordering::SeqCst) > 0, "heartbeats were sent and answered");
}

#[test]
fn a_heartbeat_thread_of_an_earlier_run_changes_nothing() {
    let supervisor = ready_with_no_process(Duration::from_millis(2));
    let (to_worker, _sent) = mpsc::channel::<Envelope>();
    let (_the_run_goes_on, stop) = mpsc::channel::<()>();
    // Run 6 lost its heartbeat; the domain is in run 7.
    beat(&supervisor.0, "alpha", 6, &to_worker, &AtomicU64::new(0), &stop);
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.last_failure), (S::Ready, None));
    // And the earlier run's own thread, coming late, decides nothing either.
    assert_eq!(restarts(&supervisor.0, "alpha", 6), None);
    assert!(!supervisor.0.step("alpha", Some(6), Event::Ended, Some("late")).is_some());
    assert_eq!(row_state(&supervisor), S::Ready);
}

fn row_state(supervisor: &Supervisor) -> S {
    row(supervisor, "alpha").state
}

/// A supervisor whose held domain is put in `Failed`, in run 7, as a run's own thread finds it after the run.
fn failed_and_held(change: impl FnOnce(&mut Entry)) -> (Supervisor, Arc<ManualClock>) {
    let (supervisor, clock, _told) = failing(quick_restarts());
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.state = S::Failed;
        entry.run = 7;
        entry.holders.hold(Holder::Tab(1));
        change(entry);
    };
    (supervisor, clock)
}

#[test]
fn a_heartbeat_lost_just_after_a_resume_is_restarted_and_not_counted() {
    for (forgiven, counted) in [(true, 0), (false, 1)] {
        let (supervisor, _clock) = failed_and_held(|entry| entry.forgiven = forgiven);
        assert_eq!(restarts(&supervisor.0, "alpha", 7), Some(8));
        let row = row(&supervisor, "alpha");
        assert_eq!((row.state, row.restarts, row.failures), (S::Starting, 1, counted), "forgiven: {forgiven}");
    }
}

#[test]
fn a_run_ready_for_a_whole_window_starts_the_doubling_again() {
    let window = Settings::default().restart.failure_window;
    // Three restarts in a row before this failure; after it, one more, or the first of a new row.
    for (ready_for, in_a_row) in [(window, 1), (window - Duration::from_secs(1), 4)] {
        let (supervisor, clock) = failed_and_held(|entry| {
            entry.in_a_row = 3;
            entry.ready_at = Some(Duration::ZERO);
        });
        clock.advance(ready_for);
        assert_eq!(restarts(&supervisor.0, "alpha", 7), Some(8));
        assert_eq!(supervisor.0.table().get("alpha").map(|e| e.in_a_row), Some(in_a_row), "ready for {ready_for:?}");
    }
}

#[test]
fn a_tab_holds_one_domain_at_a_time_and_nothing_starts_after_a_quit() {
    let (clock, hook): (Arc<ManualClock>, QuarantineChanged) = (Arc::default(), Box::new(|_| {}));
    let supervisor = Supervisor::new(["alpha", "jobs"], temp().join("absent.exe"), temp().join("logs"), Settings::default(), clock, hook);
    // Quitting first: after it no tab and no hand starts a runtime, so the holders are counted with nothing beside them.
    supervisor.shutdown();
    supervisor.activate("alpha");
    assert_eq!(supervisor.start_by_hand("jobs").as_deref(), Ok("jobs is not started: Casement is closing."));
    assert!(supervisor.list().iter().all(|r| r.state == S::Registered && r.failures == 0));
    let holders = |supervisor: &Supervisor| supervisor.list().iter().map(|r| (r.domain, r.holders)).collect::<Vec<_>>();
    supervisor.tab_shows(7, Some("alpha"));
    assert_eq!(holders(&supervisor), [("alpha", 1), ("jobs", 0)]);
    supervisor.tab_shows(7, Some("jobs"));
    assert_eq!(holders(&supervisor), [("alpha", 0), ("jobs", 1)]);
    supervisor.tab_shows(7, None);
    assert_eq!(holders(&supervisor), [("alpha", 0), ("jobs", 0)]);
}

#[test]
fn a_start_by_hand_of_a_domain_nobody_registered_is_refused_with_the_domains() {
    let refused = supervisor().start_by_hand("nowhere").expect_err("no such domain");
    assert_eq!(refused, "No domain is named nowhere. The domains: alpha.");
}

#[test]
fn a_domain_nobody_registered_is_not_started() {
    let supervisor = supervisor();
    supervisor.activate("nowhere");
    supervisor.tab_shows(1, Some("nowhere"));
    assert_eq!(supervisor.list().len(), 1);
    assert_eq!(row(&supervisor, "alpha").holders, 0);
}

#[test]
fn a_quit_with_nothing_running_returns_at_once() {
    let supervisor = supervisor();
    let started = Instant::now();
    supervisor.shutdown();
    assert!(started.elapsed() < supervisor.0.settings.drain_wait);
}

#[cfg(windows)]
#[test]
fn the_sample_of_this_process_has_memory() {
    let usage = os::usage(std::process::id()).expect("this process can be asked");
    assert!(usage.private_bytes > 0);
}

#[test]
fn a_domain_s_memory_limit_is_its_own_or_the_shared_one_and_is_listed() {
    let mut settings = Settings::default();
    assert_eq!(settings.memory_limit, DEFAULT_MEMORY_LIMIT_MIB * BYTES_PER_MIB);
    settings.domain_memory_limit.insert("alpha".to_owned(), 64 * BYTES_PER_MIB);
    assert_eq!(settings.memory_limit_of("jobs"), settings.memory_limit);
    let row = row(&failing(settings).0, "alpha");
    assert_eq!((row.memory_limit_bytes, row.peak_job_bytes), (64 * BYTES_PER_MIB, None));
}

#[test]
fn the_stress_command_is_refused_outside_a_debug_start_for_an_unknown_domain_and_with_no_ready_runtime() {
    let settings = Settings { allow_debug: false, ..Settings::default() };
    let refused = failing(settings).0.stress("alpha", 1).expect_err("not a debug start");
    assert!(refused.contains("development command"), "{refused}");
    let settings = Settings { allow_debug: true, ..Settings::default() };
    let supervisor = failing(settings).0;
    assert_eq!(supervisor.stress("nowhere", 1).expect_err("no such domain"), "No domain is named nowhere. The domains: alpha.");
    assert_eq!(supervisor.stress("alpha", 1).expect_err("nothing runs"), "alpha has no ready runtime to ask.");
}

#[test]
fn a_supervisor_made_with_no_file_has_no_warning() {
    assert!(supervisor().warnings().is_empty());
}

#[cfg(windows)]
#[test]
fn closing_a_job_ends_its_watch_and_a_job_with_no_process_has_a_peak_of_nothing() {
    let (job, watch) = os::Job::new(64 * BYTES_PER_MIB).expect("a job with a limit and a port");
    assert!(job.peak_bytes().is_some(), "the job can be asked for its peak");
    let heard = std::thread::spawn(move || watch.hear());
    drop(job);
    assert_eq!(heard.join().expect("the watch's thread ends"), os::Heard::End);
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_that_asks_for_more_than_its_limit_is_ended_for_it_and_started_again() {
    let mut settings = Settings { allow_debug: true, ..Settings::default() };
    settings.domain_memory_limit.insert("alpha".to_owned(), 64 * BYTES_PER_MIB);
    let supervisor = with_the_built_worker(settings);
    supervisor.tab_shows(1, Some("alpha"));
    let first = reaches(&supervisor, "alpha", S::Ready);
    assert_eq!((first.state, first.memory_limit_bytes), (S::Ready, 64 * BYTES_PER_MIB));
    assert!(first.peak_job_bytes.is_some_and(|peak| peak > 0), "{:?}", first.peak_job_bytes);
    let ended = first.pid.expect("a ready runtime has a process");
    supervisor.stress("alpha", 200).expect("the runtime is asked");
    let again = becomes(&supervisor, "alpha", |row| row.state == S::Ready && row.restarts == 1);
    assert_eq!((again.state, again.restarts, again.failures), (S::Ready, 1, 1));
    assert!(again.last_failure.as_deref().is_some_and(|why| why.starts_with(MEMORY_LIMIT)), "{:?}", again.last_failure);
    assert!(again.pid.is_some_and(|pid| pid != ended), "{:?} after {ended}", again.pid);
    supervisor.shutdown();
    assert_eq!(reaches(&supervisor, "alpha", S::Stopped).state, S::Stopped);
}

/// A supervisor whose domain is put in `Ready`, in run 7, with no process behind it, on a clock the test moves.
fn ready_on_a_moved_clock(settings: Settings) -> (Supervisor, Arc<ManualClock>) {
    let (supervisor, clock, _told) = failing(settings);
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.state = S::Ready;
        entry.run = 7;
    };
    (supervisor, clock)
}

fn run_of(supervisor: &Supervisor) -> u64 {
    supervisor.0.table().get("alpha").map_or(0, |e| e.run)
}

const IDLE_MS: u64 = 60_000;

#[test]
fn the_idle_time_is_the_named_default() {
    let settings = Settings::default();
    assert_eq!((settings.idle, settings.idle_of("alpha")), (Duration::from_millis(IDLE_MS), Some(Duration::from_millis(IDLE_MS))));
}

#[test]
fn the_last_holder_leaving_a_ready_runtime_starts_its_idle_time_and_one_coming_back_ends_it() {
    let (supervisor, clock) = ready_on_a_moved_clock(Settings::default());
    supervisor.tab_shows(1, Some("alpha"));
    supervisor.tab_shows(2, Some("alpha"));
    assert_eq!((row(&supervisor, "alpha").holders, row(&supervisor, "alpha").idle_ms), (2, None));
    // One of two tabs closes: something still holds the domain.
    supervisor.tab_shows(1, None);
    assert_eq!((row(&supervisor, "alpha").holders, row(&supervisor, "alpha").idle_ms), (1, None));
    assert_eq!(supervisor.0.idle_step("alpha", 7), None);
    // The last one turns into another application: the idle time starts, and the runtime goes on.
    supervisor.tab_shows(2, None);
    let idle = row(&supervisor, "alpha");
    assert_eq!((idle.state, idle.holders, idle.idle_ms), (S::Ready, 0, Some(IDLE_MS)));
    clock.advance(Duration::from_secs(20));
    assert_eq!(row(&supervisor, "alpha").idle_ms, Some(IDLE_MS - 20_000));
    assert_eq!(supervisor.0.idle_step("alpha", 7), Some(Duration::from_millis(IDLE_MS - 20_000)));
    // A holder comes back before the time is over: no count, the same run, nothing asked of the runtime.
    supervisor.tab_shows(3, Some("alpha"));
    let held = row(&supervisor, "alpha");
    assert_eq!((held.state, held.holders, held.idle_ms, held.last_stop), (S::Ready, 1, None, None));
    assert_eq!((run_of(&supervisor), supervisor.0.idle_step("alpha", 7)), (7, None));
    // And when it leaves again the whole idle time is counted again, not what was left.
    supervisor.tab_shows(3, None);
    assert_eq!(row(&supervisor, "alpha").idle_ms, Some(IDLE_MS));
}

#[test]
fn a_runtime_nothing_held_for_its_idle_time_is_asked_to_drain_and_stops_with_no_failure() {
    let (supervisor, clock) = ready_on_a_moved_clock(Settings::default());
    let drain_wait = supervisor.0.settings.drain_wait;
    supervisor.tab_shows(1, Some("alpha"));
    supervisor.tab_shows(1, None);
    // One second before the time is over nothing is asked.
    clock.advance(Duration::from_millis(IDLE_MS - 1000));
    assert_eq!(supervisor.0.idle_step("alpha", 7), Some(Duration::from_secs(1)));
    assert_eq!(row(&supervisor, "alpha").state, S::Ready);
    clock.advance(Duration::from_secs(1));
    // The time is over: the drain is asked, and what is left to wait for is the drain wait.
    assert_eq!(supervisor.0.idle_step("alpha", 7), Some(drain_wait));
    let draining = row(&supervisor, "alpha");
    assert_eq!((draining.state, draining.last_stop, draining.idle_ms), (S::Draining, Some(StopWhy::Idle), None));
    // The worker answers and ends: the stop that was asked for.
    assert!(supervisor.0.step("alpha", Some(7), Event::Ended, Some("it ended as asked")).is_some());
    let stopped = row(&supervisor, "alpha");
    assert_eq!((stopped.state, stopped.pid, stopped.last_stop), (S::Stopped, None, Some(StopWhy::Idle)));
    assert_eq!((stopped.failures, stopped.restarts, stopped.last_failure), (0, 0, None), "an idle stop is no failure");
    // Nothing holds the domain, so the run's own thread starts nothing after it.
    assert_eq!(restarts(&supervisor.0, "alpha", 7), None);
    assert_eq!(row_state(&supervisor), S::Stopped);
}

#[test]
fn a_drain_nobody_answers_still_ends_as_the_stop_that_was_asked_for() {
    let (supervisor, clock) = ready_on_a_moved_clock(Settings::default());
    let drain_wait = supervisor.0.settings.drain_wait;
    supervisor.tab_shows(1, Some("alpha"));
    supervisor.tab_shows(1, None);
    clock.advance(Duration::from_millis(IDLE_MS));
    assert_eq!(supervisor.0.idle_step("alpha", 7), Some(drain_wait));
    // Inside the drain wait the runtime is left to end by itself.
    clock.advance(drain_wait - Duration::from_millis(1));
    assert_eq!(supervisor.0.idle_step("alpha", 7), Some(Duration::from_millis(1)));
    assert_eq!(row_state(&supervisor), S::Draining);
    // The wait is over: the job object is closed, and it is a stop, not a failure.
    clock.advance(Duration::from_millis(1));
    assert_eq!(supervisor.0.idle_step("alpha", 7), None);
    let stopped = row(&supervisor, "alpha");
    assert_eq!((stopped.state, stopped.last_stop), (S::Stopped, Some(StopWhy::Idle)));
    assert_eq!((stopped.failures, stopped.restarts, stopped.last_failure), (0, 0, None));
}

#[test]
fn a_holder_that_comes_back_as_the_idle_time_ends_keeps_its_runtime() {
    let (supervisor, clock) = ready_on_a_moved_clock(Settings::default());
    supervisor.tab_shows(1, Some("alpha"));
    supervisor.tab_shows(1, None);
    clock.advance(Duration::from_millis(IDLE_MS));
    // The tab opens the application again a moment before the heartbeat thread acts on the time it read.
    supervisor.tab_shows(1, Some("alpha"));
    assert!(!supervisor.0.drain("alpha", Some(7), StopWhy::Idle, true));
    assert_eq!((row_state(&supervisor), run_of(&supervisor)), (S::Ready, 7));
    // And an idle drain is not asked of a runtime whose idle time has not come, held or not.
    supervisor.tab_shows(1, None);
    assert!(!supervisor.0.drain("alpha", Some(7), StopWhy::Idle, true));
    assert_eq!(row_state(&supervisor), S::Ready);
}

#[test]
fn a_holder_that_comes_back_during_the_drain_gets_a_start_that_is_no_restart() {
    let (supervisor, clock) = ready_on_a_moved_clock(Settings::default());
    supervisor.tab_shows(1, Some("alpha"));
    supervisor.tab_shows(1, None);
    clock.advance(Duration::from_millis(IDLE_MS));
    assert!(supervisor.0.idle_step("alpha", 7).is_some());
    // Too late to keep the process: the tab holds the domain while it drains.
    supervisor.tab_shows(1, Some("alpha"));
    assert_eq!((row_state(&supervisor), row(&supervisor, "alpha").holders), (S::Draining, 1));
    assert!(supervisor.0.step("alpha", Some(7), Event::Ended, Some("it ended as asked")).is_some());
    // The run's own thread, after the run: something holds the domain, so the next run begins.
    assert_eq!(restarts(&supervisor.0, "alpha", 7), Some(8));
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.restarts, row.failures, row.last_stop), (S::Starting, 0, 0, None));
}

#[test]
fn a_domain_kept_alive_or_with_no_idle_time_is_never_stopped_for_being_idle() {
    let mut kept = Settings::default();
    kept.keep_alive.insert("alpha".to_owned());
    let never = Settings { idle: Duration::ZERO, ..Settings::default() };
    for settings in [kept, never] {
        let (supervisor, clock) = ready_on_a_moved_clock(settings);
        supervisor.tab_shows(1, Some("alpha"));
        supervisor.tab_shows(1, None);
        assert_eq!(row(&supervisor, "alpha").idle_ms, None);
        clock.advance(Duration::from_secs(24 * 60 * 60));
        assert_eq!(supervisor.0.idle_step("alpha", 7), None);
        let row = row(&supervisor, "alpha");
        assert_eq!((row.state, row.holders, row.last_stop), (S::Ready, 0, None));
    }
}

#[test]
fn a_runtime_that_becomes_ready_with_no_holder_begins_its_idle_time_then() {
    let (supervisor, clock, _told) = failing(Settings::default());
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.state = S::Initializing;
        entry.run = 7;
    };
    clock.advance(Duration::from_secs(5));
    assert!(supervisor.0.step("alpha", Some(7), Event::Ready, None).is_some());
    assert_eq!(row(&supervisor, "alpha").idle_ms, Some(IDLE_MS));
    // With a holder it begins none.
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.state = S::Initializing;
        entry.holders.hold(Holder::Tab(1));
    };
    assert!(supervisor.0.step("alpha", Some(7), Event::Ready, None).is_some());
    assert_eq!(row(&supervisor, "alpha").idle_ms, None);
}

#[test]
fn a_stop_by_hand_drains_a_ready_runtime_whatever_holds_it_and_it_stays_stopped() {
    let (supervisor, _clock) = ready_on_a_moved_clock(Settings::default());
    supervisor.tab_shows(1, Some("alpha"));
    assert_eq!(supervisor.stop_by_hand("nowhere").expect_err("no such domain"), "No domain is named nowhere. The domains: alpha.");
    assert_eq!(supervisor.stop_by_hand("alpha").as_deref(), Ok("alpha was asked to stop."));
    let draining = row(&supervisor, "alpha");
    assert_eq!((draining.state, draining.holders, draining.last_stop), (S::Draining, 1, Some(StopWhy::ByHand)));
    assert_eq!(supervisor.stop_by_hand("alpha").as_deref(), Ok("alpha is stopping already."));
    assert!(supervisor.0.step("alpha", Some(7), Event::Ended, Some("it ended as asked")).is_some());
    // A person stopped it: the tab that still shows the application does not start it again by itself.
    assert_eq!(restarts(&supervisor.0, "alpha", 7), None);
    let stopped = row(&supervisor, "alpha");
    assert_eq!((stopped.state, stopped.failures, stopped.restarts, stopped.last_stop), (S::Stopped, 0, 0, Some(StopWhy::ByHand)));
    assert_eq!(supervisor.stop_by_hand("alpha").as_deref(), Ok("alpha has no runtime to stop."));
}

#[test]
fn a_stop_by_hand_during_the_wait_before_a_restart_ends_the_wait_with_no_restart() {
    let mut settings = Settings::default();
    settings.restart.backoff_base = Duration::from_secs(30);
    let (supervisor, _clock, _told) = failing(settings);
    supervisor.tab_shows(1, Some("alpha"));
    assert_eq!(reaches(&supervisor, "alpha", S::Backoff).holders, 1);
    assert_eq!(supervisor.stop_by_hand("alpha").as_deref(), Ok("alpha will not be started again by itself."));
    let row = row(&supervisor, "alpha");
    assert_eq!((row.state, row.restarts, row.holders, row.backoff_ms), (S::Stopped, 0, 1, None));
}

#[test]
fn a_tab_that_shows_a_domain_whose_runtime_is_not_running_changes_only_the_holders() {
    for state in [S::Failed, S::Backoff, S::Quarantined, S::Draining] {
        let (supervisor, _clock, _told) = failing(Settings::default());
        if let Some(entry) = supervisor.0.table().get_mut("alpha") {
            entry.state = state;
            entry.run = 7;
        };
        // The tab opens and closes: the call returns at once and the runtime's state is its own thread's or a person's.
        supervisor.tab_shows(1, Some("alpha"));
        let shown = row(&supervisor, "alpha");
        assert_eq!((shown.state, shown.holders, run_of(&supervisor)), (state, 1, 7), "{state:?}");
        supervisor.tab_shows(1, None);
        let closed = row(&supervisor, "alpha");
        assert_eq!((closed.state, closed.holders, run_of(&supervisor)), (state, 0, 7), "{state:?}");
    }
}

/// The tab and the runtime are apart in the source too: the supervisor names nothing of a tab or a webview, so no end
/// of a runtime can close or blank one; and the tabs speak to the supervisor only to say what a tab shows.
#[test]
fn the_supervisor_reaches_no_tab_and_the_tabs_only_tell_it_what_they_show() {
    let supervisor = [include_str!("mod.rs"), include_str!("policy.rs"), include_str!("config.rs"), include_str!("os.rs")];
    for (source, forbidden) in
        supervisor.iter().flat_map(|source| ["tabs::", "Webview", "AppHandle", "WebviewWindow"].map(|word| (source, word)))
    {
        assert!(!source.contains(forbidden), "the supervisor's source names `{forbidden}`");
    }
    let tabs = include_str!("../tabs.rs");
    let calls = tabs.matches("supervisor.").count();
    assert!(calls > 0, "the tabs tell the supervisor what they show");
    assert_eq!(calls, tabs.matches("supervisor.tab_shows(").count(), "the tabs call nothing of the supervisor but `tab_shows`");
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_nothing_holds_is_drained_after_its_idle_time_and_started_again_by_a_tab() {
    let settings = Settings { idle: Duration::from_millis(300), ..Settings::default() };
    let supervisor = with_the_built_worker(settings);
    supervisor.tab_shows(1, Some("alpha"));
    let first = reaches(&supervisor, "alpha", S::Ready);
    assert_eq!((first.state, first.holders, first.idle_ms), (S::Ready, 1, None));
    let pid = first.pid.expect("a ready runtime has a process");
    // The tab closes: the runtime goes on, counting its idle time.
    supervisor.tab_shows(1, None);
    let idle = row(&supervisor, "alpha");
    assert!(matches!(idle.state, S::Ready | S::Draining | S::Stopped), "{:?}", idle.state);
    let stopped = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((stopped.state, stopped.pid, stopped.last_stop), (S::Stopped, None, Some(StopWhy::Idle)));
    assert_eq!((stopped.failures, stopped.restarts, stopped.last_failure), (0, 0, None));
    // A tab shows the application again: a start, a new process, still no restart counted.
    supervisor.tab_shows(2, Some("alpha"));
    let again = reaches(&supervisor, "alpha", S::Ready);
    assert_eq!((again.state, again.restarts, again.failures, again.last_stop), (S::Ready, 0, 0, None));
    assert!(again.pid.is_some_and(|new| new != pid), "{:?} after {pid}", again.pid);
    supervisor.shutdown();
    let quit = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((quit.state, quit.last_stop), (S::Stopped, Some(StopWhy::Quit)));
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_whose_holder_comes_back_before_the_idle_time_is_over_is_the_same_process() {
    let settings = Settings { idle: Duration::from_secs(30), ..Settings::default() };
    let supervisor = with_the_built_worker(settings);
    supervisor.tab_shows(1, Some("alpha"));
    let pid = reaches(&supervisor, "alpha", S::Ready).pid.expect("a ready runtime has a process");
    supervisor.tab_shows(1, None);
    let idle = row(&supervisor, "alpha");
    assert_eq!((idle.state, idle.holders, idle.pid), (S::Ready, 0, Some(pid)));
    assert!(idle.idle_ms.is_some_and(|left| left > 0 && left <= 30_000), "{:?}", idle.idle_ms);
    std::thread::sleep(Duration::from_millis(200));
    supervisor.tab_shows(1, Some("alpha"));
    let held = row(&supervisor, "alpha");
    assert_eq!((held.state, held.holders, held.pid, held.idle_ms, held.restarts), (S::Ready, 1, Some(pid), None, 0));
    // By hand: the drain is asked now, the worker answers and ends.
    assert_eq!(supervisor.stop_by_hand("alpha").as_deref(), Ok("alpha was asked to stop."));
    let stopped = reaches(&supervisor, "alpha", S::Stopped);
    assert_eq!((stopped.state, stopped.last_stop, stopped.failures, stopped.last_failure), (S::Stopped, Some(StopWhy::ByHand), 0, None));
    supervisor.shutdown();
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_real_worker_under_its_limit_keeps_running() {
    let mut settings = Settings { allow_debug: true, ..Settings::default() };
    settings.domain_memory_limit.insert("alpha".to_owned(), 64 * BYTES_PER_MIB);
    let supervisor = with_the_built_worker(settings);
    supervisor.tab_shows(1, Some("alpha"));
    let pid = reaches(&supervisor, "alpha", S::Ready).pid.expect("a ready runtime has a process");
    supervisor.stress("alpha", 8).expect("the runtime is asked");
    let grown = becomes(&supervisor, "alpha", |row| row.private_bytes.is_some_and(|bytes| bytes >= 8 * BYTES_PER_MIB));
    assert_eq!((grown.state, grown.pid, grown.restarts, grown.last_failure.clone()), (S::Ready, Some(pid), 0, None));
    assert!(grown.private_bytes.is_some_and(|bytes| bytes >= 8 * BYTES_PER_MIB), "{:?}", grown.private_bytes);
    supervisor.shutdown();
}

// ---- requests of the shell, and what a runtime asks back (slice P3a) ----

const LIST: &str = "postings.saved.list";

fn code_of(outcome: Result<serde_json::Value, ErrorBody>) -> Code {
    outcome.expect_err("a refusal").code
}

#[test]
fn a_request_to_a_domain_nobody_registered_is_not_found() {
    let outcome = supervisor().request("beta", LIST, serde_json::Value::Null, "ep-1", Duration::from_millis(50));
    assert_eq!(code_of(outcome), Code::NotFound);
}

#[test]
fn a_request_starts_the_domain_and_ends_at_its_deadline_when_no_runtime_gets_ready() {
    // The worker's file is not there: the start fails and the wait before the restart never ends on a clock nobody moves.
    let (supervisor, _clock, _told) = failing(Settings::default());
    let started = Instant::now();
    let outcome = supervisor.request("alpha", LIST, serde_json::Value::Null, "ep-1", Duration::from_millis(150));
    let refused = outcome.expect_err("no runtime, no answer");
    assert_eq!((refused.code, refused.retryable), (Code::Deadline, true));
    assert!(started.elapsed() >= Duration::from_millis(150), "it gave up before its deadline: {:?}", started.elapsed());
    assert_ne!(row(&supervisor, "alpha").state, S::Registered, "the request activated the domain");
    assert!(supervisor.0.pending().is_empty(), "nothing is left waiting");
}

#[test]
fn a_request_while_the_shell_quits_is_refused_and_starts_nothing() {
    let supervisor = supervisor();
    supervisor.shutdown();
    let outcome = supervisor.request("alpha", LIST, serde_json::Value::Null, "ep-1", Duration::from_secs(5));
    assert_eq!(code_of(outcome), Code::Disconnected);
    assert_eq!(row(&supervisor, "alpha").state, S::Registered);
}

#[test]
fn an_answer_goes_to_the_request_of_its_own_domain_only_and_an_ended_run_fails_what_waited() {
    let supervisor = supervisor();
    let inner = &supervisor.0;
    let waiting = |id: u64, domain: &'static str| {
        let (to, answer) = mpsc::channel();
        inner.pending().insert(id, Pending { domain, to });
        answer
    };
    let (first, second, third) = (waiting(7, "alpha"), waiting(8, "alpha"), waiting(9, "jobs"));
    let response = Envelope { body: serde_json::json!({ "n": 1 }), ..Envelope::new(Kind::Response, 7) };
    // Another domain's runtime names the id: nothing is taken.
    assert!(!inner.answered("jobs", &response));
    assert!(first.try_recv().is_err());
    assert!(inner.answered("alpha", &response));
    assert_eq!(first.try_recv().unwrap(), Ok(serde_json::json!({ "n": 1 })));
    assert!(!inner.answered("alpha", &response), "an answer is taken once");
    let no = ErrorBody { code: Code::Invalid, retryable: false, detail: "no".into() };
    assert!(inner.answered("alpha", &Envelope { body: serde_json::to_value(&no).unwrap(), ..Envelope::new(Kind::Error, 8) }));
    assert_eq!(second.try_recv().unwrap(), Err(no));
    // The run of jobs ends with a request unanswered.
    inner.fail_pending("alpha");
    assert!(third.try_recv().is_err(), "another domain's end fails nothing here");
    inner.fail_pending("jobs");
    let failed = third.try_recv().unwrap().unwrap_err();
    assert_eq!((failed.code, failed.retryable), (Code::Disconnected, true));
    assert!(inner.pending().is_empty());
}

#[test]
fn what_a_runtime_asks_is_unsupported_until_someone_answers_and_then_carries_the_pipe_s_domain() {
    let supervisor = supervisor();
    let asked = Envelope { name: Some("store".into()), corr: Some("ep-3".into()), ..Envelope::new(Kind::Request, 4) };
    let none = supervisor.0.answer("alpha", &asked);
    assert_eq!((none.kind, none.id, none.body["code"].as_str()), (Kind::Error, 4, Some("unsupported")));
    supervisor.answer_with(Box::new(|domain, frame| match frame.corr.as_deref() {
        Some(corr) => Ok(serde_json::json!({ "domain": domain, "corr": corr })),
        None => Err(ErrorBody { code: Code::Unrecorded, retryable: false, detail: "no cause".into() }),
    }));
    let answer = supervisor.0.answer("alpha", &asked);
    assert_eq!((answer.kind, answer.id), (Kind::Response, 4));
    assert_eq!(answer.body, serde_json::json!({ "domain": "alpha", "corr": "ep-3" }));
    let refused = supervisor.0.answer("alpha", &Envelope { corr: None, ..asked });
    assert_eq!((refused.kind, refused.id, refused.body["code"].as_str()), (Kind::Error, 4, Some("unrecorded")));
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_request_reaches_the_real_jobs_runtime_and_its_question_comes_back_with_the_cause() {
    type Seen = Arc<Mutex<Vec<(&'static str, Option<String>, Option<String>, serde_json::Value)>>>;
    let supervisor = with_the_built_worker_of(&["alpha", "jobs"], Settings::default());
    let seen = Seen::default();
    let sink = Arc::clone(&seen);
    supervisor.answer_with(Box::new(move |domain, frame| {
        sink.lock().unwrap().push((domain, frame.name.clone(), frame.corr.clone(), frame.body.clone()));
        match frame.corr.as_deref() {
            Some("ep-9") => Ok(serde_json::json!({ "postings": [], "total": 0 })),
            _ => Err(ErrorBody { code: Code::Unrecorded, retryable: false, detail: "no recorded cause".into() }),
        }
    }));
    // No tab, no start by hand: the request starts the runtime.
    assert_eq!(row(&supervisor, "jobs").state, S::Registered);
    let page =
        supervisor.request("jobs", LIST, serde_json::json!({ "limit": 3 }), "ep-9", Duration::from_secs(10)).expect("the list is answered");
    assert_eq!(page, serde_json::json!({ "postings": [], "total": 0 }));
    let question = serde_json::json!({ "operation": "saved_postings.page", "params": { "limit": 3 } });
    assert_eq!(*seen.lock().unwrap(), vec![("jobs", Some("store".to_owned()), Some("ep-9".to_owned()), question)]);
    assert_eq!(row(&supervisor, "alpha").state, S::Registered, "the other domain was not started");
    // The shell's refusal of the question is the request's refusal.
    assert_eq!(code_of(supervisor.request("jobs", LIST, serde_json::Value::Null, "ep-other", Duration::from_secs(10))), Code::Unrecorded);
    // The other domain's runtime has no such request and asks the shell nothing.
    assert_eq!(code_of(supervisor.request("alpha", LIST, serde_json::Value::Null, "ep-9", Duration::from_secs(10))), Code::Unsupported);
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert!(supervisor.0.pending().is_empty());
    supervisor.shutdown();
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_request_over_the_bound_of_requests_in_flight_is_busy() {
    let settings = Settings { requests_in_flight: 0, ..Settings::default() };
    let supervisor = with_the_built_worker_of(&["jobs"], settings);
    let refused =
        supervisor.request("jobs", LIST, serde_json::Value::Null, "ep-9", Duration::from_secs(10)).expect_err("the bound is zero");
    assert_eq!((refused.code, refused.retryable), (Code::Busy, true));
    assert_eq!(row(&supervisor, "jobs").state, S::Ready, "the runtime is there; the request was not sent");
    supervisor.shutdown();
}

#[test]
fn a_tool_call_holds_its_domain_beside_a_tab_and_its_idle_time_starts_when_the_call_ends() {
    let (supervisor, _clock) = ready_on_a_moved_clock(Settings::default());
    assert_eq!(row(&supervisor, "alpha").holders, 0);
    let call = supervisor.call_begins("alpha").expect("the domain is registered");
    let held = row(&supervisor, "alpha");
    assert_eq!((held.holders, held.holder_kinds.clone(), held.idle_ms), (1, vec!["tool call"], None), "no tab, and the call holds it");
    // A second call and a tab are holders of their own.
    let other = supervisor.call_begins("alpha").unwrap();
    supervisor.tab_shows(4, Some("alpha"));
    assert_ne!(call, other);
    assert_eq!((row(&supervisor, "alpha").holders, row(&supervisor, "alpha").holder_kinds), (3, vec!["tab", "tool call"]));
    supervisor.call_ends("alpha", call);
    supervisor.tab_shows(4, None);
    assert_eq!((row(&supervisor, "alpha").holders, row(&supervisor, "alpha").idle_ms), (1, None), "one call is still in flight");
    // The last call ends: the whole idle time is counted from now. Ending it twice changes nothing.
    supervisor.call_ends("alpha", other);
    supervisor.call_ends("alpha", other);
    let idle = row(&supervisor, "alpha");
    assert_eq!((idle.state, idle.holders, idle.holder_kinds.is_empty(), idle.idle_ms), (S::Ready, 0, true, Some(IDLE_MS)));
    assert_eq!(run_of(&supervisor), 7, "the same run: holding and letting go asked nothing of the runtime");
}

#[test]
fn a_tool_call_to_a_domain_nobody_registered_holds_nothing() {
    let supervisor = supervisor();
    assert_eq!(supervisor.call_begins("beta"), None);
    supervisor.call_ends("beta", 1);
    assert_eq!(row(&supervisor, "alpha").holders, 0);
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_routed_tool_call_starts_the_real_runtime_with_no_tab_and_leaves_it_idle_and_one_that_dies_mid_call_is_disconnected() {
    use crate::tools::Runtimes;
    let supervisor = with_the_built_worker_of(&["jobs"], Settings::default());
    let folder = crate::stores::TestFolder::new("tool-call");
    let broker = Arc::new(crate::stores::broker_in(folder.0.join("data")));
    // The shell's part of the runtime's question, as the application answers it. The second call's question ends the
    // runtime's process before it is answered.
    let (answering, killer, kill) = (Arc::clone(&broker), supervisor.clone(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let armed = Arc::clone(&kill);
    supervisor.answer_with(Box::new(move |domain, frame| {
        if armed.load(Ordering::SeqCst) {
            let pid = killer.list().into_iter().find(|r| r.domain == domain).and_then(|r| r.pid).expect("a process");
            let _ = std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
            std::thread::sleep(Duration::from_millis(300));
        }
        crate::stores::answer(&answering, domain, frame)
    }));
    assert_eq!(row(&supervisor, "jobs").state, S::Registered);
    let domains = crate::registry::Domains::of_app();
    let page = crate::tools::routed(
        &domains,
        &broker,
        &supervisor as &dyn Runtimes,
        jobs_contract::SAVED_LIST_TOOL,
        &serde_json::json!({ "limit": 3 }),
        "st-1",
    )
    .expect("the tool is answered");
    assert_eq!(page, serde_json::json!({ "postings": [], "total": 0 }));
    let after = row(&supervisor, "jobs");
    assert_eq!((after.state, after.holders), (S::Ready, 0), "started with no tab, and nothing holds it now");
    assert!(after.idle_ms.is_some(), "its idle time runs");
    let audit = broker.audit("jobs").unwrap();
    assert_eq!((audit.len(), audit[0].corr.as_str()), (1, "st-1"));
    // The runtime dies while the call waits: the call ends `disconnected`, holds nothing and leaves no id admitted.
    kill.store(true, Ordering::SeqCst);
    let died = crate::tools::routed(
        &domains,
        &broker,
        &supervisor as &dyn Runtimes,
        jobs_contract::SAVED_LIST_TOOL,
        &serde_json::Value::Null,
        "st-2",
    )
    .expect_err("the runtime ended first");
    assert_eq!(died.code, Code::Disconnected);
    assert_eq!(row(&supervisor, "jobs").holders, 0);
    assert_eq!(broker.ask("jobs", Some("st-2"), "saved_postings.page", &serde_json::Value::Null).unwrap_err().code, Code::Unrecorded);
    assert!(supervisor.0.pending().is_empty());
    supervisor.shutdown();
}

/// The pages of the test below: Job Search has one open, and nothing else is ever asked for.
struct JobsPage;

impl crate::page_host::Pages for JobsPage {
    fn read(&self, applications: &[&'static str]) -> crate::page_host::Read {
        if applications == ["jobs"] {
            crate::page_host::Read::Page { url: "https://example.test/jobs/".into(), title: "Jobs".into() }
        } else {
            crate::page_host::Read::None
        }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "starts the real worker: build it first with `cargo build -p casement-worker`"]
fn a_routed_page_read_goes_through_the_real_runtime_to_the_page_host_and_one_whose_runtime_dies_mid_call_is_disconnected() {
    use crate::tools::Runtimes;
    let supervisor = with_the_built_worker_of(&["jobs"], Settings::default());
    let folder = crate::stores::TestFolder::new("page-call");
    let broker = Arc::new(crate::stores::broker_in(folder.0.join("data")));
    let domains = crate::registry::Domains::of_app();
    // The shell's part of the runtime's question, as the application answers it, over played pages. The second
    // call's question ends the runtime's process before it is answered.
    let (answering, asks, killer, kill) =
        (Arc::clone(&broker), domains.clone(), supervisor.clone(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let armed = Arc::clone(&kill);
    supervisor.answer_with(Box::new(move |domain, frame| {
        if armed.load(Ordering::SeqCst) {
            let pid = killer.list().into_iter().find(|r| r.domain == domain).and_then(|r| r.pid).expect("a process");
            let _ = std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
            std::thread::sleep(Duration::from_millis(300));
        }
        crate::page_host::asked(&asks, &answering, &JobsPage, &crate::pack_host::PackHost::of_app(), domain, frame)
    }));
    assert_eq!(row(&supervisor, "jobs").state, S::Registered);
    let read = crate::tools::routed(
        &domains,
        &broker,
        &supervisor as &dyn Runtimes,
        jobs_contract::PAGE_OPEN_TOOL,
        &serde_json::Value::Null,
        "st-1",
    )
    .expect("the page is read");
    assert_eq!(read, serde_json::json!({ "pages": [{ "url": "https://example.test/jobs/", "title": "Jobs" }], "total": 1 }));
    let after = row(&supervisor, "jobs");
    assert_eq!((after.state, after.holders), (S::Ready, 0), "started with no tab, and nothing holds it now");
    assert!(!folder.0.join("data").exists(), "a page read opened no store");
    // The saved list still answers over the same door.
    let listed = crate::tools::routed(
        &domains,
        &broker,
        &supervisor as &dyn Runtimes,
        jobs_contract::SAVED_LIST_TOOL,
        &serde_json::Value::Null,
        "st-2",
    )
    .expect("the list is answered");
    assert_eq!(listed["total"], 0);
    // The runtime dies while the page question waits: the call ends `disconnected`, holds nothing, leaves no id admitted.
    kill.store(true, Ordering::SeqCst);
    let died = crate::tools::routed(
        &domains,
        &broker,
        &supervisor as &dyn Runtimes,
        jobs_contract::PAGE_OPEN_TOOL,
        &serde_json::Value::Null,
        "st-3",
    )
    .expect_err("the runtime ended first");
    assert_eq!(died.code, Code::Disconnected);
    assert_eq!(row(&supervisor, "jobs").holders, 0);
    assert_eq!(broker.caused("jobs", Some("st-3")).unwrap_err().code, Code::Unrecorded);
    assert!(supervisor.0.pending().is_empty());
    supervisor.shutdown();
}

/// How long a test waits for something another thread does.
const SEEN_WITHIN: Duration = Duration::from_secs(2);

fn seen(what: impl Fn() -> bool) -> bool {
    let until = Instant::now() + SEEN_WITHIN;
    while Instant::now() < until {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    what()
}

/// A supervisor whose `alpha` is `Ready` in run 7 with no process, and whose answer to a runtime's question waits
/// until the second value is sent to (or dropped). The first value tells that a question reached the answerer.
fn answering_when_told(settings: Settings) -> (Supervisor, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (supervisor, _clock, _told) = failing(settings);
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.state = S::Ready;
        entry.run = 7;
    };
    let (began, has_begun) = mpsc::channel::<()>();
    let (go, told) = mpsc::channel::<()>();
    let (began, told) = (Mutex::new(began), Mutex::new(told));
    supervisor.answer_with(Box::new(move |_, _| {
        let _ = began.lock().unwrap().send(());
        let _ = told.lock().unwrap().recv();
        Ok(serde_json::json!("read"))
    }));
    (supervisor, has_begun, go)
}

fn question(id: u64) -> Envelope {
    Envelope { name: Some("page".into()), corr: Some("ep-1".into()), ..Envelope::new(Kind::Request, id) }
}

/// The reader loop of run 7 of `alpha` on its own thread: what to hand it, what it sent, the heartbeats it counted.
struct Reading {
    frames: mpsc::Sender<Incoming>,
    sent: mpsc::Receiver<Envelope>,
    answered: Arc<AtomicU64>,
    thread: std::thread::JoinHandle<Result<(), String>>,
}

fn reading(supervisor: &Supervisor) -> Reading {
    let (frames, incoming) = mpsc::channel::<Incoming>();
    let (to_worker, sent) = mpsc::channel::<Envelope>();
    let answered = Arc::new(AtomicU64::new(0));
    let thread = {
        let (inner, answered) = (Arc::clone(&supervisor.0), Arc::clone(&answered));
        std::thread::spawn(move || serve(&inner, "alpha", 7, &incoming, &to_worker, &answered))
    };
    Reading { frames, sent, answered, thread }
}

#[test]
fn heartbeats_are_counted_while_a_question_of_the_runtime_waits_for_its_answer() {
    let (supervisor, has_begun, go) = answering_when_told(Settings::default());
    let reading = reading(&supervisor);
    reading.frames.send(Ok(question(1))).unwrap();
    has_begun.recv_timeout(SEEN_WITHIN).expect("the question reached its answerer");
    // The answer waits, for longer than any heartbeat period: it is not given until `go`.
    for id in [41, 42] {
        reading.frames.send(Ok(Envelope::new(Kind::Heartbeat, id))).unwrap();
    }
    assert!(seen(|| reading.answered.load(Ordering::SeqCst) == 42), "the heartbeats answered meanwhile were counted");
    go.send(()).unwrap();
    drop(reading.frames);
    assert_eq!(reading.thread.join().expect("the reader ends"), Ok(()));
    // Run 7 has no pipe in the table, so the answer was dropped: only the health request was sent.
    assert!(reading.sent.try_iter().all(|frame| frame.kind == Kind::Request));
}

#[test]
fn the_end_of_a_cancelled_request_is_handed_on_while_a_question_of_the_runtime_waits() {
    let (supervisor, has_begun, go) = answering_when_told(Settings::default());
    let (to, outcome) = mpsc::channel();
    supervisor.0.pending().insert(50, Pending { domain: "alpha", to });
    let reading = reading(&supervisor);
    reading.frames.send(Ok(question(1))).unwrap();
    has_begun.recv_timeout(SEEN_WITHIN).expect("the question reached its answerer");
    // The shell cancelled request 50 (its deadline passed); the runtime ends it `cancelled` while its question waits.
    let cancelled = ErrorBody { code: Code::Cancelled, retryable: false, detail: "cancelled".into() };
    reading.frames.send(Ok(Envelope { body: serde_json::to_value(&cancelled).unwrap(), ..Envelope::new(Kind::Error, 50) })).unwrap();
    assert_eq!(outcome.recv_timeout(SEEN_WITHIN).expect("the request's end was handed on"), Err(cancelled));
    go.send(()).unwrap();
    drop(reading.frames);
    assert_eq!(reading.thread.join().expect("the reader ends"), Ok(()));
}

#[test]
fn a_question_over_the_bound_is_refused_busy_at_once_and_one_after_an_answer_is_taken() {
    let settings = Settings { requests_in_flight: 1, ..Settings::default() };
    let (supervisor, has_begun, go) = answering_when_told(settings);
    let asking = Arc::new(AtomicUsize::new(0));
    assert!(answer_aside(&supervisor.0, "alpha", 7, question(1), &asking).is_none());
    has_begun.recv_timeout(SEEN_WITHIN).expect("the question reached its answerer");
    let refused = answer_aside(&supervisor.0, "alpha", 7, question(2), &asking).expect("the second is refused");
    assert_eq!(
        (refused.kind, refused.id, refused.body["code"].as_str(), refused.body["retryable"].as_bool()),
        (Kind::Error, 2, Some("busy"), Some(true))
    );
    assert_eq!(asking.load(Ordering::SeqCst), 1, "the refused one is not counted");
    go.send(()).unwrap();
    assert!(seen(|| asking.load(Ordering::SeqCst) == 0));
    assert!(answer_aside(&supervisor.0, "alpha", 7, question(3), &asking).is_none());
    drop(go);
    assert!(seen(|| asking.load(Ordering::SeqCst) == 0));
}

/// Gives run `run` of `alpha` a pipe, as a started process has one; the receiver is what that process would read.
#[cfg(windows)]
fn piped(supervisor: &Supervisor, run: u64) -> mpsc::Receiver<Envelope> {
    let (job, _watch) = os::Job::new(64 * BYTES_PER_MIB).expect("a job object");
    let (to_worker, pipe) = mpsc::channel::<Envelope>();
    if let Some(entry) = supervisor.0.table().get_mut("alpha") {
        entry.run = run;
        entry.live = Some(Live { job, to_worker, wake: None });
    };
    pipe
}

#[cfg(windows)]
#[test]
fn an_answer_goes_to_the_pipe_of_the_run_that_asked_and_one_for_an_ended_run_reaches_no_pipe() {
    let (supervisor, has_begun, go) = answering_when_told(Settings::default());
    let asking = Arc::new(AtomicUsize::new(0));
    // Run 7 asks and is still run 7 when the answer comes: it gets it.
    let of_run_7 = piped(&supervisor, 7);
    assert!(answer_aside(&supervisor.0, "alpha", 7, question(1), &asking).is_none());
    has_begun.recv_timeout(SEEN_WITHIN).expect("the question reached its answerer");
    go.send(()).unwrap();
    let answer = of_run_7.recv_timeout(SEEN_WITHIN).expect("the answer was sent to run 7");
    assert_eq!((answer.kind, answer.id, answer.body), (Kind::Response, 1, serde_json::json!("read")));
    assert!(seen(|| asking.load(Ordering::SeqCst) == 0));
    // Run 7 asks again, ends, and run 8 has the domain's pipe when the answer comes: nobody gets it.
    assert!(answer_aside(&supervisor.0, "alpha", 7, question(2), &asking).is_none());
    has_begun.recv_timeout(SEEN_WITHIN).expect("the question reached its answerer");
    let of_run_8 = piped(&supervisor, 8);
    go.send(()).unwrap();
    assert!(seen(|| asking.load(Ordering::SeqCst) == 0), "the answer was sent or dropped");
    assert!(of_run_8.try_recv().is_err(), "run 8 was sent the answer to a question of run 7");
    assert!(of_run_7.try_recv().is_err());
}

#[cfg(windows)]
#[test]
fn a_quit_while_a_question_waits_returns_within_the_drain_wait_and_the_late_answer_is_dropped() {
    let settings = Settings { drain_wait: Duration::from_millis(300), ..Settings::default() };
    let (supervisor, has_begun, go) = answering_when_told(settings);
    let pipe = piped(&supervisor, 7);
    let asking = Arc::new(AtomicUsize::new(0));
    assert!(answer_aside(&supervisor.0, "alpha", 7, question(1), &asking).is_none());
    has_begun.recv_timeout(SEEN_WITHIN).expect("the question reached its answerer");
    let began = Instant::now();
    supervisor.shutdown();
    let took = began.elapsed();
    // No process answers the drain, so the quit waits its whole drain wait, and nothing for the question.
    assert!(took < Duration::from_millis(300) + Duration::from_secs(1), "the quit took {took:?}");
    assert_eq!(asking.load(Ordering::SeqCst), 1, "the question still waits for its answer");
    go.send(()).unwrap();
    assert!(seen(|| asking.load(Ordering::SeqCst) == 0));
    assert!(pipe.try_iter().all(|frame| frame.kind != Kind::Response), "an answer was sent after the quit");
}
