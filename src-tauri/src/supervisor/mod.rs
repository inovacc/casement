//! The supervisor of the domains' runtimes (`docs/designs/platform-architecture.md`, "Life of a runtime", "Supervision and
//! limits"; ADR 0002, 0004, 0006). The shell is the parent: when an application of a domain opens, it starts
//! `casement-worker --domain=<id>` from the folder of its own executable, puts it in a job object that ends it when the
//! shell ends, and speaks the `ipc` protocol with it over the child's standard input and output.
//!
//! Slice P1b: start, `hello`, `init`, `ready`, one `health` request, drain at quit, `/runtimes`. Slice P1c: a heartbeat
//! on the pipe, the holders of a domain (an open tab is the only kind yet), restart with a doubling wait, quarantine
//! after too many failures, `/runtimes start <domain>`. The decisions are in `policy.rs`. Slice P2a: the numbers come
//! from the configuration file (`config.rs`), and the job object holds a memory limit whose notification ends the
//! runtime. Slice P2b: a ready runtime that nothing holds is asked to drain when its idle time is over, and stops; a
//! holder that comes back first keeps the same process; `/runtimes stop <domain>` asks for the drain by hand. A tab
//! and a runtime are apart: a tab only adds or removes a holder, and nothing here reaches a tab.
//!
//! Five threads per running runtime and no async runtime: one that owns its life across restarts (`runtime-<domain>`),
//! one that reads its frames, one that writes them, one that sends its heartbeat, one that hears its job object's
//! memory limit. The heartbeat thread also carries the idle time and the drain wait: it is the one that already wakes
//! by the clock. Nothing here panics: every failure is a state, a reason in `/runtimes` and a log line.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use ipc::runtime::{DEBUG_ALLOCATE, HEALTH};
use ipc::{read_frame, write_frame, Code, Envelope, ErrorBody, FrameError, Kind, PROTOCOL_VERSION};
use serde::Serialize;

use policy::{Beat, Clock, Failures, Heartbeat, HeartbeatRule, RestartRule, SystemClock, Verdict};

/// The worker's file name, beside the shell's own executable.
const WORKER_EXE: &str = "casement-worker.exe";
/// The reason kept when that file is not there.
pub(crate) const WORKER_NOT_FOUND: &str = "worker executable not found";

/// How long the shell waits, at quit, for a runtime to answer `drained` and end, before the job object ends it.
const DEFAULT_DRAIN_WAIT: Duration = Duration::from_secs(3);
/// How many requests the shell keeps in flight to one runtime before it answers `busy`.
const DEFAULT_REQUESTS_IN_FLIGHT: u32 = 16;
/// The time between two heartbeats sent to a ready runtime.
const DEFAULT_HEARTBEAT_PERIOD: Duration = Duration::from_secs(5);
/// How many heartbeats in a row may go unanswered before the runtime is ended.
const DEFAULT_HEARTBEAT_MISSES: u32 = 3;
/// A heartbeat tick more than this many periods late means the machine was suspended; it counts no miss.
const DEFAULT_SUSPEND_GAP_PERIODS: u32 = 3;
/// The wait before the first restart; it doubles with each restart in a row, until a run stays ready for a whole window.
const DEFAULT_BACKOFF_BASE: Duration = Duration::from_secs(1);
/// The longest wait before a restart.
const DEFAULT_BACKOFF_CAP: Duration = Duration::from_secs(30);
/// This many failures inside the window put a domain in quarantine.
const DEFAULT_FAILURE_LIMIT: u32 = 5;
const DEFAULT_FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The memory the processes of one runtime may commit together, unless the configuration file says another.
const DEFAULT_MEMORY_LIMIT_MIB: u64 = 512;
pub(crate) const BYTES_PER_MIB: u64 = 1024 * 1024;
/// How long a ready runtime that nothing holds keeps running before it is asked to drain.
const DEFAULT_IDLE: Duration = Duration::from_secs(60);
/// The reason kept when the heartbeat ended a runtime.
pub(crate) const HEARTBEAT_LOST: &str = "heartbeat lost";
/// The reason kept, before its detail, when a runtime asked for more memory than its limit and was ended.
pub(crate) const MEMORY_LIMIT: &str = "memory limit";
/// The argument that makes a worker answer the development requests.
const ALLOW_DEBUG: &str = "--allow-debug";
/// The event Lumi's panel hears when a domain enters or leaves quarantine; its payload is the domain.
pub(crate) const QUARANTINE_EVENT: &str = "runtime-quarantine";

/// The supervisor's numbers, in one place. The defaults are compiled in; the configuration file loads over them
/// (`config.rs`). The hello wait and the maximum frame have their defaults in the `ipc` crate because a worker started
/// by hand needs the same two before any shell could tell it.
#[derive(Debug, Clone)]
pub(crate) struct Settings {
    /// The bytes the processes of one runtime may commit together: the job object's limit.
    pub memory_limit: u64,
    /// The same, for the domains that have a limit of their own.
    pub domain_memory_limit: BTreeMap<String, u64>,
    /// The worker is started answering the development requests (`/runtimes stress`). Not in the file: a debug build
    /// has it, a release build does not.
    pub allow_debug: bool,
    /// The wait for the worker's answer to `hello`, and then to `init`. The worker is told the same number.
    pub hello_wait: Duration,
    pub drain_wait: Duration,
    /// How long a ready runtime that nothing holds keeps running before it is asked to drain. Zero: never asked.
    pub idle: Duration,
    /// The same, for the domains that have an idle time of their own.
    pub domain_idle: BTreeMap<String, Duration>,
    /// The domains that are never stopped for being idle, whatever the idle time says.
    pub keep_alive: BTreeSet<String>,
    /// The largest frame taken or sent.
    pub max_frame: u32,
    /// How many requests of the shell one runtime may have unanswered; one more is refused `busy`.
    pub requests_in_flight: u32,
    pub heartbeat: HeartbeatRule,
    pub restart: RestartRule,
    /// The `[shell]` table of the same file, carried here because the file has one reader (`config.rs`).
    pub shell: crate::shell::ShellSettings,
}

impl Settings {
    /// The memory limit of a domain's runtime: its own, or the one every domain shares.
    pub(crate) fn memory_limit_of(&self, domain: &str) -> u64 {
        self.domain_memory_limit.get(domain).copied().unwrap_or(self.memory_limit)
    }

    /// The idle time of a domain's runtime: its own, or the one every domain shares. `None`: the domain is never
    /// stopped for being idle (it is kept alive, or its idle time is zero).
    pub(crate) fn idle_of(&self, domain: &str) -> Option<Duration> {
        if self.keep_alive.contains(domain) {
            return None;
        }
        Some(self.domain_idle.get(domain).copied().unwrap_or(self.idle)).filter(|idle| !idle.is_zero())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            memory_limit: DEFAULT_MEMORY_LIMIT_MIB * BYTES_PER_MIB,
            domain_memory_limit: BTreeMap::new(),
            allow_debug: cfg!(debug_assertions),
            hello_wait: ipc::DEFAULT_HELLO_WAIT,
            drain_wait: DEFAULT_DRAIN_WAIT,
            idle: DEFAULT_IDLE,
            domain_idle: BTreeMap::new(),
            keep_alive: BTreeSet::new(),
            max_frame: ipc::DEFAULT_MAX_FRAME,
            requests_in_flight: DEFAULT_REQUESTS_IN_FLIGHT,
            heartbeat: HeartbeatRule {
                period: DEFAULT_HEARTBEAT_PERIOD,
                misses: DEFAULT_HEARTBEAT_MISSES,
                suspend_gap_periods: DEFAULT_SUSPEND_GAP_PERIODS,
            },
            restart: RestartRule {
                backoff_base: DEFAULT_BACKOFF_BASE,
                backoff_cap: DEFAULT_BACKOFF_CAP,
                failure_limit: DEFAULT_FAILURE_LIMIT,
                failure_window: DEFAULT_FAILURE_WINDOW,
            },
            shell: crate::shell::ShellSettings::default(),
        }
    }
}

/// Where a runtime is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RuntimeState {
    /// Known from the applications' list; no process.
    Registered,
    /// The process is being started and `hello` is on its way.
    Starting,
    /// `hello` was answered with the same protocol version; `init` is on its way.
    Initializing,
    Ready,
    /// `drain` was sent.
    Draining,
    /// It ended because it was asked to.
    Stopped,
    /// It did not start, was refused, lost its heartbeat or ended without being asked. The reason is kept. The state
    /// lasts only until the runtime's own thread decides what follows: a wait, a stop or quarantine.
    Failed,
    /// It failed, something holds its domain, and it starts again when the wait is over.
    Backoff,
    /// It failed too many times inside the window. Only a person starts it again (`/runtimes start <domain>`).
    Quarantined,
}

/// What holds a domain: while a domain has a holder, its runtime is started again after a failure and is not stopped
/// for being idle. An open tab of one of the domain's applications and a tool call in flight are the kinds yet; a
/// running job, a due schedule, a task of Lumi and a domain a person pinned come as further variants with the slices
/// that bring them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Holder {
    /// The tab with this id shows an application of the domain.
    Tab(u32),
    /// A tool call routed to the domain is in flight (slice P4); the number tells one call from another.
    Call(u64),
}

impl Holder {
    /// The kind, as `/runtimes` names it.
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Holder::Tab(_) => "tab",
            Holder::Call(_) => "tool call",
        }
    }
}

/// The holders of one domain. Whatever the kind, the supervisor asks only two things of them: whether there is one,
/// and how many.
#[derive(Debug, Default)]
pub(crate) struct Holders(BTreeSet<Holder>);

impl Holders {
    /// Returns whether the holder was not there before.
    pub(crate) fn hold(&mut self, holder: Holder) -> bool {
        self.0.insert(holder)
    }

    /// Returns whether the holder was there.
    pub(crate) fn release(&mut self, holder: Holder) -> bool {
        self.0.remove(&holder)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// The kinds of the holders, each once, in the order of the variants.
    pub(crate) fn kinds(&self) -> Vec<&'static str> {
        let mut kinds: Vec<&'static str> = self.0.iter().map(|h| h.kind()).collect();
        kinds.dedup();
        kinds
    }
}

/// Why a runtime was asked to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum StopWhy {
    /// Nothing held its domain for the whole idle time.
    #[serde(rename = "idle")]
    Idle,
    /// The shell was quitting.
    #[serde(rename = "quit")]
    Quit,
    /// A person asked (`/runtimes stop <domain>`).
    #[serde(rename = "by hand")]
    ByHand,
}

impl StopWhy {
    fn reason(self) -> &'static str {
        match self {
            Self::Idle => "idle: nothing held the domain for its idle time",
            Self::Quit => "Casement is closing",
            Self::ByHand => "stopped by hand",
        }
    }
}

/// What happens to a runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    /// An application of the domain opened.
    Activate,
    /// A person asked for the start (`/runtimes start <domain>`).
    StartByHand,
    /// It failed, something holds the domain and the failures are under the limit.
    Retry,
    /// The wait before a restart is over and something still holds the domain.
    BackoffOver,
    /// It failed, or its wait ended, and nothing holds the domain; or the shell is quitting.
    Unheld,
    /// It failed too many times inside the window.
    TooMany,
    /// `hello` was answered, versions equal.
    Greeted,
    /// `ready` arrived.
    Ready,
    /// The idle time is over with no holder, a person asked for the stop, or the shell is quitting.
    DrainAsked,
    /// The process ended.
    Ended,
    /// The start failed, an answer did not come in its wait, or a frame could not be read.
    Fault,
}

/// The transition table of this slice. `None`: the event means nothing in that state and changes nothing.
fn next(state: RuntimeState, event: Event) -> Option<RuntimeState> {
    use RuntimeState as S;
    match (state, event) {
        // A tab does not start a domain that is failed, waiting or in quarantine: the first two are the runtime's own
        // thread's to move, the third a person's.
        (S::Registered | S::Stopped, Event::Activate) => Some(S::Starting),
        (S::Registered | S::Stopped | S::Quarantined, Event::StartByHand) => Some(S::Starting),
        (S::Failed, Event::Retry) => Some(S::Backoff),
        (S::Failed | S::Backoff, Event::Unheld) => Some(S::Stopped),
        (S::Failed, Event::TooMany) => Some(S::Quarantined),
        (S::Backoff, Event::BackoffOver) => Some(S::Starting),
        (S::Starting, Event::Greeted) => Some(S::Initializing),
        (S::Initializing, Event::Ready) => Some(S::Ready),
        (S::Ready, Event::DrainAsked) => Some(S::Draining),
        // A runtime asked to drain ended as asked, however it ended.
        (S::Draining, Event::Ended | Event::Fault) => Some(S::Stopped),
        (S::Starting | S::Initializing | S::Ready, Event::Ended | Event::Fault) => Some(S::Failed),
        _ => None,
    }
}

/// What the shell holds of a running process: the job object that ends it and the way to write to it.
struct Live {
    /// Dropped to end whatever is left of the runtime.
    job: os::Job,
    to_worker: mpsc::Sender<Envelope>,
    /// Makes the run's heartbeat thread look again at the idle time and the drain wait. Set once that thread's channel
    /// exists.
    wake: Option<mpsc::Sender<()>>,
}

struct Entry {
    state: RuntimeState,
    pid: Option<u32>,
    /// Restarts made by the supervisor itself, after a wait.
    restarts: u32,
    last_failure: Option<String>,
    /// When the last failure was seen, as RFC 3339 in UTC.
    last_failure_at: Option<String>,
    /// The failures still inside the window.
    failures: Failures,
    /// The clock's time at which the wait before the restart ends, while the state is `Backoff`.
    backoff_until: Option<Duration>,
    /// The clock's time at which a ready runtime that nothing holds is asked to drain.
    idle_until: Option<Duration>,
    /// The clock's time at which a draining runtime that has not ended has its job object closed.
    drain_until: Option<Duration>,
    /// Why this run was asked to stop; forgotten at the next start.
    last_stop: Option<StopWhy>,
    holders: Holders,
    live: Option<Live>,
    /// The number of the run the state belongs to; it grows at every move to `Starting`. A thread of an earlier run
    /// carries an older number, and what it reports changes nothing.
    run: u64,
    /// The heartbeat was lost just after the machine resumed: the failure that follows is not counted.
    forgiven: bool,
    /// Restarts in a row with no run that stayed ready for a whole failure window; the wait doubles with each.
    in_a_row: u32,
    /// The clock's time at which this run became ready.
    ready_at: Option<Duration>,
}

impl Entry {
    fn registered() -> Self {
        Self {
            state: RuntimeState::Registered,
            pid: None,
            restarts: 0,
            last_failure: None,
            last_failure_at: None,
            failures: Failures::default(),
            backoff_until: None,
            idle_until: None,
            drain_until: None,
            last_stop: None,
            holders: Holders::default(),
            live: None,
            run: 0,
            forgiven: false,
            in_a_row: 0,
            ready_at: None,
        }
    }
}

/// One line of `/runtimes`.
#[derive(Debug, Serialize)]
pub(crate) struct RuntimeRow {
    pub domain: &'static str,
    pub state: RuntimeState,
    pub pid: Option<u32>,
    /// The process's private bytes, sampled when asked.
    pub private_bytes: Option<u64>,
    /// Kernel and user time together.
    pub cpu_ms: Option<u64>,
    pub restarts: u32,
    pub last_failure: Option<String>,
    /// When the last failure was seen, as RFC 3339 in UTC.
    pub last_failure_at: Option<String>,
    /// The failures inside the window now.
    pub failures: u32,
    /// What is left of the wait before the restart, while the state is `backoff`.
    pub backoff_ms: Option<u64>,
    /// What is left before a ready runtime that nothing holds is asked to drain.
    pub idle_ms: Option<u64>,
    /// Why the runtime was last asked to stop, until its next start.
    pub last_stop: Option<StopWhy>,
    pub holders: usize,
    /// The kinds of what holds the domain now: `tab`, `tool call`.
    pub holder_kinds: Vec<&'static str>,
    /// The bytes the runtime's processes may commit together.
    pub memory_limit_bytes: u64,
    /// The most they held committed since this run started, while it has a process.
    pub peak_job_bytes: Option<u64>,
}

/// Told that a domain entered or left quarantine. The shell passes it on to Lumi's panel.
pub(crate) type QuarantineChanged = Box<dyn Fn(&'static str) + Send + Sync>;

/// Who answers what a runtime asks the shell: the domain is the one of the pipe the frame came on, never a member of
/// the frame. The shell gives the broker's door (`stores.rs`); the supervisor knows nothing of what is asked.
pub(crate) type Answers = Box<dyn Fn(&'static str, &Envelope) -> Result<serde_json::Value, ErrorBody> + Send + Sync>;

/// A request the shell sent to a runtime and that waits for its answer.
struct Pending {
    domain: &'static str,
    to: mpsc::Sender<Result<serde_json::Value, ErrorBody>>,
}

fn refusal(code: Code, retryable: bool, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable, detail: detail.into() }
}

struct Inner {
    clock: Arc<dyn Clock>,
    on_quarantine: QuarantineChanged,
    /// The shell is quitting: nothing is started again.
    quitting: AtomicBool,
    settings: Settings,
    /// The worker's executable.
    worker: PathBuf,
    /// The folder of `worker-<domain>.log` and `supervisor.log`.
    logs: PathBuf,
    table: Mutex<BTreeMap<&'static str, Entry>>,
    /// Signalled at every change of state.
    changed: Condvar,
    /// The ids of the frames the shell sends, unique across runtimes.
    ids: AtomicU64,
    /// What was wrong in the configuration file, for the panel's note.
    warnings: Mutex<Vec<String>>,
    /// The requests the shell sent that wait for their answer, by the id of their frame.
    pending: Mutex<BTreeMap<u64, Pending>>,
    /// Set once, at start. Until then whatever a runtime asks is `unsupported`.
    answers: OnceLock<Answers>,
}

/// The shell's handle on every runtime. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Supervisor(Arc<Inner>);

impl Inner {
    /// The table, also after a thread died holding it: its data are states and are still right.
    fn table(&self) -> MutexGuard<'_, BTreeMap<&'static str, Entry>> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn id(&self) -> u64 {
        self.ids.fetch_add(1, Ordering::Relaxed)
    }

    fn pending(&self) -> MutexGuard<'_, BTreeMap<u64, Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A `response` or `error` of `domain`'s runtime: handed to the request of the shell it answers. `false` when no
    /// request of that domain waits under that id.
    fn answered(&self, domain: &str, frame: &Envelope) -> bool {
        let waiting = {
            let mut pending = self.pending();
            match pending.get(&frame.id) {
                Some(p) if p.domain == domain => pending.remove(&frame.id),
                _ => None,
            }
        };
        let Some(waiting) = waiting else { return false };
        let outcome = match frame.kind {
            Kind::Response => Ok(frame.body.clone()),
            _ => Err(serde_json::from_value(frame.body.clone())
                .unwrap_or_else(|_| refusal(Code::Internal, false, format!("{domain} refused in a form that could not be read")))),
        };
        // Nobody waits any more when the request's deadline passed first.
        let _ = waiting.to.send(outcome);
        true
    }

    /// The run of `domain` ended: every request that waited for it is failed, as one that may be asked again.
    fn fail_pending(&self, domain: &str) {
        let gone: Vec<Pending> = {
            let mut pending = self.pending();
            let ids: Vec<u64> = pending.iter().filter(|(_, p)| p.domain == domain).map(|(id, _)| *id).collect();
            ids.into_iter().filter_map(|id| pending.remove(&id)).collect()
        };
        for waiting in gone {
            let _ = waiting.to.send(Err(refusal(Code::Disconnected, true, format!("the runtime of {domain} ended before it answered"))));
        }
    }

    /// The frame that answers what `domain`'s runtime asked the shell.
    fn answer(&self, domain: &'static str, frame: &Envelope) -> Envelope {
        let outcome = match self.answers.get() {
            Some(answers) => answers(domain, frame),
            None => Err(refusal(Code::Unsupported, false, "the shell answers no request of a runtime")),
        };
        match outcome {
            Ok(body) => Envelope { body, ..Envelope::new(Kind::Response, frame.id) },
            Err(e) => Envelope { body: serde_json::to_value(e).unwrap_or(serde_json::Value::Null), ..Envelope::new(Kind::Error, frame.id) },
        }
    }

    /// Sends run `run` of `domain` the answer to what it asked, through the pipe the table holds for that run and no
    /// other: the answer was worked out on a thread of its own (`answer_aside`) and the run may have ended meanwhile.
    /// One for a run that ended, or that another run replaced, is dropped; it never reaches the next run's pipe.
    /// `false` when it was dropped. The table's lock is given back before the frame is sent.
    fn reply(&self, domain: &str, run: u64, frame: Envelope) -> bool {
        let to_worker = self.table().get(domain).filter(|e| e.run == run).and_then(|e| e.live.as_ref()).map(|live| live.to_worker.clone());
        match to_worker {
            Some(to_worker) => to_worker.send(frame).is_ok(),
            None => {
                self.log(domain, &format!("the answer to frame {} came after run {run} ended: dropped", frame.id));
                false
            }
        }
    }

    /// One line to the shell's standard error and to `supervisor.log`. A log that cannot be written stops nothing.
    fn log(&self, domain: &str, line: &str) {
        let line = format!("{} supervisor: {domain}: {line}", chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        let _ = writeln!(std::io::stderr(), "{line}");
        let _ = std::fs::create_dir_all(&self.logs);
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(self.logs.join("supervisor.log")) {
            let _ = writeln!(file, "{line}");
        }
    }

    /// Applies an event to a domain's state, whatever run it is in. Returns whether the state changed.
    fn apply(&self, domain: &'static str, event: Event, reason: Option<&str>) -> bool {
        self.step(domain, None, event, reason).is_some()
    }

    /// Applies an event to a domain's state. With `run`, only when the domain is still in that run: a thread of an
    /// earlier run changes nothing. Once the shell is quitting nothing moves to `Starting`. Returns the domain's run
    /// after the change, or `None` when nothing changed.
    fn step(&self, domain: &'static str, run: Option<u64>, event: Event, reason: Option<&str>) -> Option<u64> {
        let moved = {
            let mut table = self.table();
            let entry = table.get_mut(domain)?;
            if run.is_some_and(|run| run != entry.run) {
                return None;
            }
            self.moved(domain, entry, event, reason)?
        };
        self.announce(domain, moved, reason);
        Some(moved.2)
    }

    /// Moves one domain's entry by an event, under the table's lock, which the caller holds. Returns the state it left,
    /// the state it reached and its run, or `None` when the event means nothing in its state. The caller announces it
    /// once the lock is given up.
    fn moved(&self, domain: &str, entry: &mut Entry, event: Event, reason: Option<&str>) -> Option<(RuntimeState, RuntimeState, u64)> {
        let to = next(entry.state, event)?;
        // Read under the table's lock, where `shutdown` sets it: no start slips in after the jobs were closed.
        if to == RuntimeState::Starting && self.quitting.load(Ordering::SeqCst) {
            return None;
        }
        let from = entry.state;
        entry.state = to;
        match to {
            RuntimeState::Failed => {
                entry.last_failure = Some(reason.unwrap_or("it failed").to_owned());
                entry.last_failure_at = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
            }
            RuntimeState::Starting => {
                entry.pid = None;
                entry.run += 1;
                entry.forgiven = false;
                entry.ready_at = None;
                entry.last_stop = None;
            }
            RuntimeState::Ready => entry.ready_at = Some(self.clock.now()),
            _ => {}
        }
        if to != RuntimeState::Backoff {
            entry.backoff_until = None;
        }
        // A runtime that became ready with nothing holding its domain (a start by hand) begins its idle time now.
        entry.idle_until = match to {
            RuntimeState::Ready => policy::idle_until(self.clock.now(), !entry.holders.is_empty(), self.settings.idle_of(domain), None),
            _ => None,
        };
        if to != RuntimeState::Draining {
            entry.drain_until = None;
        }
        if matches!(to, RuntimeState::Failed | RuntimeState::Stopped) {
            entry.pid = None;
            // Closing the job object ends whatever is left of the runtime.
            entry.live = None;
        }
        Some((from, to, entry.run))
    }

    /// Tells the threads that wait on a change and writes the log line of a move `moved` made.
    fn announce(&self, domain: &str, moved: (RuntimeState, RuntimeState, u64), reason: Option<&str>) {
        self.changed.notify_all();
        match reason {
            Some(reason) => self.log(domain, &format!("{:?} -> {:?}: {reason}", moved.0, moved.1)),
            None => self.log(domain, &format!("{:?} -> {:?}", moved.0, moved.1)),
        }
    }

    /// Asks a ready runtime to drain. With `run`, only when the domain is still in that run. With `only_if_idle`, only
    /// when nothing holds the domain and its idle time is over, both read under the same lock that makes the move: a
    /// holder that came back a moment before keeps its runtime. From here the run's heartbeat thread closes the job
    /// object when the drain wait is over (`idle_step`). Returns whether the runtime was asked.
    fn drain(&self, domain: &'static str, run: Option<u64>, why: StopWhy, only_if_idle: bool) -> bool {
        let (moved, to_worker, wake) = {
            let mut table = self.table();
            let Some(entry) = table.get_mut(domain) else { return false };
            if run.is_some_and(|run| run != entry.run) {
                return false;
            }
            let now = self.clock.now();
            if only_if_idle && (!entry.holders.is_empty() || entry.idle_until.is_none_or(|until| policy::left(now, until).is_some())) {
                return false;
            }
            let Some(moved) = self.moved(domain, entry, Event::DrainAsked, Some(why.reason())) else { return false };
            entry.last_stop = Some(why);
            entry.drain_until = Some(now + self.settings.drain_wait);
            let live = entry.live.as_ref();
            (moved, live.map(|l| l.to_worker.clone()), live.and_then(|l| l.wake.clone()))
        };
        self.announce(domain, moved, Some(why.reason()));
        if let Some(to_worker) = to_worker {
            let _ = to_worker.send(Envelope::new(Kind::Drain, self.id()));
        }
        // The heartbeat thread now has a drain wait to keep.
        if let Some(wake) = wake {
            let _ = wake.send(());
        }
        true
    }

    /// The idle time and the drain wait of run `run`, looked at by its heartbeat thread: a ready runtime that nothing
    /// held for its idle time is asked to drain, and a draining one that did not end inside the drain wait has its job
    /// object closed, which is still the stop that was asked for. Returns what is left before the next of the two is
    /// due, or `None` when neither is counting.
    fn idle_step(&self, domain: &'static str, run: u64) -> Option<Duration> {
        enum Due {
            In(Duration),
            Drain,
            Close,
        }
        let due = {
            let table = self.table();
            let entry = table.get(domain).filter(|e| e.run == run)?;
            let now = self.clock.now();
            match entry.state {
                RuntimeState::Ready if entry.holders.is_empty() => policy::left(now, entry.idle_until?).map_or(Due::Drain, Due::In),
                RuntimeState::Draining => policy::left(now, entry.drain_until?).map_or(Due::Close, Due::In),
                _ => return None,
            }
        };
        match due {
            Due::In(left) => Some(left),
            Due::Drain => self.drain(domain, Some(run), StopWhy::Idle, true).then_some(self.settings.drain_wait),
            Due::Close => {
                self.step(domain, Some(run), Event::Fault, Some("it did not end inside the drain wait: its job object was closed"));
                None
            }
        }
    }
}

impl Supervisor {
    /// A supervisor that knows `domains` and has started none. `worker` is the worker's executable, `logs` the folder
    /// its logs go to.
    pub(crate) fn new(
        domains: impl IntoIterator<Item = &'static str>,
        worker: PathBuf,
        logs: PathBuf,
        settings: Settings,
        clock: Arc<dyn Clock>,
        on_quarantine: QuarantineChanged,
    ) -> Self {
        let table = domains.into_iter().map(|d| (d, Entry::registered())).collect();
        Self(Arc::new(Inner {
            clock,
            on_quarantine,
            quitting: AtomicBool::new(false),
            settings,
            worker,
            logs,
            table: Mutex::new(table),
            changed: Condvar::new(),
            ids: AtomicU64::new(1),
            warnings: Mutex::new(Vec::new()),
            pending: Mutex::new(BTreeMap::new()),
            answers: OnceLock::new(),
        }))
    }

    /// Who answers what a runtime asks the shell. The first call decides; a later one changes nothing.
    pub(crate) fn answer_with(&self, answers: Answers) {
        let _ = self.0.answers.set(answers);
    }

    /// One request of the shell to a domain's runtime, and its answer. `corr` is the episode or job that caused it: the
    /// runtime sends it back with whatever it asks the shell while it serves the request. A domain with no process is
    /// started; the wait for it, and for the answer, ends at `deadline`.
    ///
    /// # Errors
    /// `not_found` for a domain nobody registered; `disconnected` when the shell is quitting, the domain is in
    /// quarantine or its runtime ended first; `busy` over the bound of requests in flight; `deadline`, after which the
    /// runtime is sent a `cancel`; or the runtime's own refusal.
    pub(crate) fn request(
        &self,
        name_of_domain: &str,
        name: &str,
        body: serde_json::Value,
        corr: &str,
        deadline: Duration,
    ) -> Result<serde_json::Value, ErrorBody> {
        let inner = &self.0;
        let until = Instant::now() + deadline;
        let Some(domain) = inner.table().keys().copied().find(|d| *d == name_of_domain) else {
            return Err(refusal(Code::NotFound, false, format!("no domain is named {name_of_domain}")));
        };
        self.activate(domain);
        let to_worker = {
            let mut table = inner.table();
            loop {
                if inner.quitting.load(Ordering::SeqCst) {
                    return Err(refusal(Code::Disconnected, false, "the application is quitting"));
                }
                let Some(entry) = table.get(domain) else {
                    return Err(refusal(Code::NotFound, false, format!("no domain is named {domain}")));
                };
                match (entry.state, entry.live.as_ref()) {
                    (RuntimeState::Ready, Some(live)) => break live.to_worker.clone(),
                    (RuntimeState::Quarantined, _) => {
                        return Err(refusal(
                            Code::Disconnected,
                            false,
                            format!("the runtime of {domain} is in quarantine; /runtimes start {domain} starts it"),
                        ));
                    }
                    _ => {}
                }
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(refusal(Code::Deadline, true, format!("the runtime of {domain} was not ready in time")));
                }
                table = inner.changed.wait_timeout(table, left).map(|(guard, _)| guard).unwrap_or_else(|e| e.into_inner().0);
            }
        };
        let id = inner.id();
        let (to, answer) = mpsc::channel();
        {
            let mut pending = inner.pending();
            let in_flight = pending.values().filter(|p| p.domain == domain).count();
            if in_flight >= inner.settings.requests_in_flight as usize {
                return Err(refusal(Code::Busy, true, format!("{domain} already has {in_flight} request(s) in flight")));
            }
            pending.insert(id, Pending { domain, to });
        }
        let left = until.saturating_duration_since(Instant::now());
        let frame = Envelope {
            corr: Some(corr.to_owned()),
            name: Some(name.to_owned()),
            deadline_ms: Some(u64::try_from(left.as_millis()).unwrap_or(u64::MAX)),
            body,
            ..Envelope::new(Kind::Request, id)
        };
        if to_worker.send(frame).is_err() {
            inner.pending().remove(&id);
            return Err(refusal(Code::Disconnected, true, format!("{domain} could not be asked: its pipe is closed")));
        }
        match answer.recv_timeout(left) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) => {
                inner.pending().remove(&id);
                let _ = to_worker.send(Envelope { body: serde_json::json!({ "id": id }), ..Envelope::new(Kind::Cancel, inner.id()) });
                Err(refusal(Code::Deadline, true, format!("{domain} did not answer `{name}` in time")))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(refusal(Code::Disconnected, true, format!("the runtime of {domain} ended before it answered")))
            }
        }
    }

    /// The supervisor of this application: the domains of the applications' list, the worker beside the shell's own
    /// executable, the logs in `<app local data>/logs`, the machine's clock, and the numbers of the configuration file
    /// at `config` (`config.rs`). What was wrong in that file is logged and kept for the panel's note.
    pub(crate) fn for_app(logs: PathBuf, config: &Path, on_quarantine: QuarantineChanged) -> Self {
        let worker = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join(WORKER_EXE)))
            .unwrap_or_else(|| PathBuf::from(WORKER_EXE));
        let domains = crate::apps::APPS.iter().filter_map(|a| a.domain);
        let (settings, warnings) = config::load(config);
        let supervisor = Self::new(domains, worker, logs, settings, Arc::new(SystemClock::new()), on_quarantine);
        for warning in &warnings {
            supervisor.0.log("configuration", warning);
        }
        *supervisor.0.warnings.lock().unwrap_or_else(|e| e.into_inner()) = warnings;
        supervisor
    }

    /// The `[shell]` table the configuration file gave at start.
    pub(crate) fn shell(&self) -> crate::shell::ShellSettings {
        self.0.settings.shell
    }

    /// What was wrong in the configuration file when it was read at start; empty when nothing was.
    pub(crate) fn warnings(&self) -> Vec<String> {
        self.0.warnings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// `/runtimes stress <domain> <mib>`, a development command: asks a ready runtime to take and keep that much
    /// memory, so its memory limit can be seen to act. The answer is one line for the person.
    pub(crate) fn stress(&self, name: &str, mib: u64) -> Result<String, String> {
        if !self.0.settings.allow_debug {
            return Err("/runtimes stress is a development command: this build does not have it.".to_owned());
        }
        let table = self.0.table();
        let Some((domain, entry)) = table.iter().find(|(d, _)| **d == name) else {
            return Err(no_domain(name, table.keys().copied()));
        };
        let Some(live) = entry.live.as_ref().filter(|_| entry.state == RuntimeState::Ready) else {
            return Err(format!("{domain} has no ready runtime to ask."));
        };
        let asked = Envelope {
            name: Some(DEBUG_ALLOCATE.to_owned()),
            body: serde_json::json!({ "mib": mib }),
            ..Envelope::new(Kind::Request, self.0.id())
        };
        live.to_worker.send(asked).map_err(|_| format!("{domain} could not be asked: its pipe is closed."))?;
        let limit = self.0.settings.memory_limit_of(domain) / BYTES_PER_MIB;
        Ok(format!("{domain} was asked to take {mib} MiB; its limit is {limit} MiB. /runtimes shows what followed."))
    }

    /// Starts a domain's runtime when it has no process and is not waiting for a restart or in quarantine. It returns
    /// at once: the start runs on a thread of its own and its outcome is the domain's state.
    pub(crate) fn activate(&self, domain: &'static str) {
        if let Some(run) = self.0.step(domain, None, Event::Activate, None) {
            self.run(domain, run);
        }
    }

    /// The thread that owns a domain's runtime from this start on, restarts included. `run` is the run that begins.
    fn run(&self, domain: &'static str, run: u64) {
        let inner = Arc::clone(&self.0);
        let spawned = std::thread::Builder::new().name(format!("runtime-{domain}")).spawn(move || life(&inner, domain, run));
        if let Err(e) = spawned {
            // No thread of its own will decide what follows, so this one does, without the wait.
            self.0.step(domain, Some(run), Event::Fault, Some(&format!("its thread could not start: {e}")));
            self.0.step(domain, Some(run), Event::Unheld, None);
        }
    }

    /// A tab now shows an application of `domain`, or of none (it closed, or shows Home): the tab stops holding every
    /// other domain and holds this one, and the domain's runtime is started as `activate` does. A tab that stops
    /// holding a domain ends nothing by itself: a ready runtime that lost its last holder begins its idle time, and a
    /// holder that comes back before it is over keeps the same process.
    pub(crate) fn tab_shows(&self, tab: u32, domain: Option<&'static str>) {
        let mut idle: Vec<(&'static str, Duration)> = Vec::new();
        let mut wakes: Vec<mpsc::Sender<()>> = Vec::new();
        {
            let now = self.0.clock.now();
            let mut table = self.0.table();
            for (name, entry) in table.iter_mut() {
                let changed =
                    if Some(*name) == domain { entry.holders.hold(Holder::Tab(tab)) } else { entry.holders.release(Holder::Tab(tab)) };
                if !changed || entry.state != RuntimeState::Ready {
                    continue;
                }
                let before = entry.idle_until;
                entry.idle_until = policy::idle_until(now, !entry.holders.is_empty(), self.0.settings.idle_of(name), before);
                if entry.idle_until == before {
                    continue;
                }
                if let Some(left) = entry.idle_until.and_then(|until| policy::left(now, until)) {
                    idle.push((*name, left));
                }
                // The run's heartbeat thread keeps the idle time: it looks again.
                wakes.extend(entry.live.as_ref().and_then(|live| live.wake.clone()));
            }
        }
        for wake in wakes {
            let _ = wake.send(());
        }
        for (name, left) in idle {
            self.0.log(name, &format!("nothing holds the domain: it is asked to stop in {} s unless something does", left.as_secs()));
        }
        // A wait before a restart ends when its domain lost its last holder.
        self.0.changed.notify_all();
        if let Some(domain) = domain {
            self.activate(domain);
        }
    }

    /// A tool call routed to `domain` begins: the call holds the domain until [`Supervisor::call_ends`], so its runtime
    /// is not stopped for being idle under it and is started again if it fails meanwhile. No tab is needed. Returns the
    /// holder's number, or `None` for a domain nobody registered. It starts nothing by itself: the request that follows
    /// activates the domain.
    pub(crate) fn call_begins(&self, domain: &str) -> Option<u64> {
        let id = self.0.id();
        self.held(domain, Holder::Call(id), true).then_some(id)
    }

    /// The tool call with this number is over, whatever its outcome: it stops holding the domain. A ready runtime that
    /// lost its last holder begins its idle time, as when its last tab closes.
    pub(crate) fn call_ends(&self, domain: &str, id: u64) {
        self.held(domain, Holder::Call(id), false);
    }

    /// One holder of one domain taken (`on`) or given up, with the idle time of a ready runtime set again. Returns
    /// whether the domain exists.
    fn held(&self, domain: &str, holder: Holder, on: bool) -> bool {
        let mut idle: Option<(&'static str, Duration)> = None;
        let mut wake: Option<mpsc::Sender<()>> = None;
        let known = {
            let now = self.0.clock.now();
            let mut table = self.0.table();
            match table.iter_mut().find(|(name, _)| **name == domain) {
                None => false,
                Some((name, entry)) => {
                    let changed = if on { entry.holders.hold(holder) } else { entry.holders.release(holder) };
                    if changed && entry.state == RuntimeState::Ready {
                        let before = entry.idle_until;
                        entry.idle_until = policy::idle_until(now, !entry.holders.is_empty(), self.0.settings.idle_of(name), before);
                        if entry.idle_until != before {
                            idle = entry.idle_until.and_then(|until| policy::left(now, until)).map(|left| (*name, left));
                            // The run's heartbeat thread keeps the idle time: it looks again.
                            wake = entry.live.as_ref().and_then(|live| live.wake.clone());
                        }
                    }
                    true
                }
            }
        };
        if let Some(wake) = wake {
            let _ = wake.send(());
        }
        if let Some((name, left)) = idle {
            self.0.log(name, &format!("nothing holds the domain: it is asked to stop in {} s unless something does", left.as_secs()));
        }
        // A wait before a restart ends when its domain lost its last holder.
        self.0.changed.notify_all();
        known
    }

    /// `/runtimes stop <domain>`: a person asks a domain's runtime to drain now, whatever holds it. It starts again
    /// at the next activation (an application of the domain opened, or `/runtimes start`). The answer is one line for
    /// the person; an error is a domain nobody registered.
    pub(crate) fn stop_by_hand(&self, name: &str) -> Result<String, String> {
        let (domain, state) = {
            let table = self.0.table();
            let Some((domain, entry)) = table.iter().find(|(d, _)| **d == name) else {
                return Err(no_domain(name, table.keys().copied()));
            };
            (*domain, entry.state)
        };
        Ok(match state {
            RuntimeState::Ready if self.0.drain(domain, None, StopWhy::ByHand, false) => format!("{domain} was asked to stop."),
            // The wait before a restart is the runtime's own thread's; taking the state from it ends the wait unused.
            RuntimeState::Backoff if self.0.apply(domain, Event::Unheld, Some(StopWhy::ByHand.reason())) => {
                format!("{domain} will not be started again by itself.")
            }
            RuntimeState::Starting | RuntimeState::Initializing => format!("{domain} is starting: ask again when it is ready."),
            RuntimeState::Draining => format!("{domain} is stopping already."),
            _ => format!("{domain} has no runtime to stop."),
        })
    }

    /// `/runtimes start <domain>`: a person starts a domain. Its failures are forgotten, which ends a quarantine. The
    /// answer is one line for the person; an error is a domain nobody registered.
    pub(crate) fn start_by_hand(&self, name: &str) -> Result<String, String> {
        let (domain, before) = {
            let mut table = self.0.table();
            let Some((domain, entry)) = table.iter_mut().find(|(d, _)| **d == name) else {
                return Err(no_domain(name, table.keys().copied()));
            };
            entry.failures.clear();
            entry.in_a_row = 0;
            (*domain, entry.state)
        };
        let Some(run) = self.0.step(domain, None, Event::StartByHand, Some("started by hand")) else {
            return Ok(match before {
                RuntimeState::Backoff | RuntimeState::Failed => {
                    format!("{domain} is waiting to start again by itself; its failures were forgotten.")
                }
                RuntimeState::Registered | RuntimeState::Stopped | RuntimeState::Quarantined => {
                    format!("{domain} is not started: Casement is closing.")
                }
                _ => format!("{domain} has a runtime already; its failures were forgotten."),
            });
        };
        if before == RuntimeState::Quarantined {
            (self.0.on_quarantine)(domain);
        }
        self.run(domain, run);
        Ok(match before {
            RuntimeState::Quarantined => format!("{domain} left quarantine and is starting."),
            _ => format!("{domain} is starting."),
        })
    }

    /// Every domain, with its process's memory and time sampled now.
    pub(crate) fn list(&self) -> Vec<RuntimeRow> {
        let now = self.0.clock.now();
        let window = self.0.settings.restart.failure_window;
        let rows: Vec<RuntimeRow> = self
            .0
            .table()
            .iter_mut()
            .map(|(domain, e)| RuntimeRow {
                domain,
                state: e.state,
                pid: e.pid,
                private_bytes: None,
                cpu_ms: None,
                restarts: e.restarts,
                last_failure: e.last_failure.clone(),
                last_failure_at: e.last_failure_at.clone(),
                failures: e.failures.count(now, window),
                backoff_ms: e.backoff_until.map(|until| u64::try_from(until.saturating_sub(now).as_millis()).unwrap_or(u64::MAX)),
                idle_ms: e
                    .idle_until
                    .filter(|_| e.state == RuntimeState::Ready)
                    .map(|until| u64::try_from(until.saturating_sub(now).as_millis()).unwrap_or(u64::MAX)),
                last_stop: e.last_stop,
                holders: e.holders.len(),
                holder_kinds: e.holders.kinds(),
                memory_limit_bytes: self.0.settings.memory_limit_of(domain),
                // Asked of the shell's own handle on the job: it waits for nothing.
                peak_job_bytes: e.live.as_ref().and_then(|live| live.job.peak_bytes()),
            })
            .collect();
        // Sampled outside the table's lock: asking the system about a process must not hold a runtime's life back.
        rows.into_iter()
            .map(|mut row| {
                if let Some(usage) = row.pid.and_then(os::usage) {
                    row.private_bytes = Some(usage.private_bytes);
                    row.cpu_ms = Some(usage.cpu_ms);
                }
                row
            })
            .collect()
    }

    /// The shell is quitting: asks every ready runtime to drain, waits the drain wait for them to end, then closes every
    /// job object, which ends whatever is left.
    pub(crate) fn shutdown(&self) {
        let inner = &self.0;
        // From here on a failure is followed by no restart, nothing moves to `Starting`, and a wait before a restart ends
        // now. Set under the table's lock: whoever reads it there either saw it or is already waiting to be told.
        {
            let _table = inner.table();
            inner.quitting.store(true, Ordering::SeqCst);
        }
        inner.changed.notify_all();
        let draining: Vec<&'static str> = inner.table().iter().filter(|(_, e)| e.state == RuntimeState::Ready).map(|(d, _)| *d).collect();
        for domain in draining {
            inner.drain(domain, None, StopWhy::Quit, false);
        }
        let until = Instant::now() + inner.settings.drain_wait;
        let mut table = inner.table();
        while table.values().any(|e| e.state == RuntimeState::Draining) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            table = inner.changed.wait_timeout(table, left).map(|(guard, _)| guard).unwrap_or_else(|e| e.into_inner().0);
        }
        let late: Vec<&'static str> = table.iter().filter(|(_, e)| e.live.is_some()).map(|(d, _)| *d).collect();
        for entry in table.values_mut() {
            entry.live = None;
        }
        drop(table);
        for domain in late {
            inner.log(domain, "its job object was closed at quit before it ended by itself");
        }
    }
}

/// The answer to a domain's name nobody registered.
fn no_domain(name: &str, known: impl Iterator<Item = &'static str>) -> String {
    format!("No domain is named {name}. The domains: {}.", known.collect::<Vec<_>>().join(", "))
}

/// `/runtimes stress <domain> <mib>`: a development command, refused in a release build.
#[tauri::command]
pub(crate) fn runtimes_stress(domain: String, mib: u64, supervisor: tauri::State<'_, Supervisor>) -> Result<String, String> {
    supervisor.stress(&domain, mib)
}

/// What was wrong in the configuration file at start, for the note Lumi's panel shows; empty when nothing was.
#[tauri::command]
pub(crate) fn runtimes_warnings(supervisor: tauri::State<'_, Supervisor>) -> Vec<String> {
    supervisor.warnings()
}

/// `/runtimes`: every domain with its state, process id, private memory, processor time, restarts and last failure.
#[tauri::command]
pub(crate) fn runtimes_list(supervisor: tauri::State<'_, Supervisor>) -> Vec<RuntimeRow> {
    supervisor.list()
}

/// `/runtimes stop <domain>`: asks a domain's runtime to drain now.
#[tauri::command]
pub(crate) fn runtimes_stop(domain: String, supervisor: tauri::State<'_, Supervisor>) -> Result<String, String> {
    supervisor.stop_by_hand(&domain)
}

/// `/runtimes start <domain>`: starts a domain by hand and forgets its failures, which ends a quarantine.
#[tauri::command]
pub(crate) fn runtimes_start(domain: String, supervisor: tauri::State<'_, Supervisor>) -> Result<String, String> {
    supervisor.start_by_hand(&domain)
}

/// What the reader thread hands the runtime's own thread: a frame, or why no more will come.
type Incoming = Result<Envelope, FrameError>;

/// A started process with its two pipe threads.
struct Started {
    child: Child,
    incoming: mpsc::Receiver<Incoming>,
    to_worker: mpsc::Sender<Envelope>,
}

/// The whole life of a domain's runtime from one start on, on its own thread: a run, and after a failure the wait and
/// the next run, until it stops, is quarantined or the shell quits.
fn life(inner: &Arc<Inner>, domain: &'static str, mut run: u64) {
    loop {
        one_run(inner, domain, run);
        match restarts(inner, domain, run) {
            Some(next) => run = next,
            None => return,
        }
    }
}

/// After run `run` ended: decides what follows a failure and, when that is a restart, waits for it. `Some`: the state
/// is `Starting` again and the run with that number begins. A run that ended as asked, or that another run has
/// replaced, is followed by nothing.
fn restarts(inner: &Arc<Inner>, domain: &'static str, run: u64) -> Option<u64> {
    let rule = inner.settings.restart;
    // A runtime stopped for being idle while a holder came back during its drain starts again: the holder asked for it
    // when the runtime could not be kept. It is a start, not a restart: nothing failed.
    let held_again = inner
        .table()
        .get(domain)
        .is_some_and(|e| e.run == run && e.state == RuntimeState::Stopped && e.last_stop == Some(StopWhy::Idle) && !e.holders.is_empty());
    if held_again {
        return inner.step(domain, Some(run), Event::Activate, Some("something holds the domain again: it starts"));
    }
    let verdict = {
        let mut table = inner.table();
        let entry = table.get_mut(domain)?;
        if entry.run != run || entry.state != RuntimeState::Failed {
            return None;
        }
        let now = inner.clock.now();
        // A run that stayed ready for a whole window was a good one: the doubling starts again.
        if entry.ready_at.take().is_some_and(|at| policy::steady(now.saturating_sub(at), &rule)) {
            entry.in_a_row = 0;
        }
        // A heartbeat lost just after the machine resumed is not held against the domain.
        let failures = if std::mem::take(&mut entry.forgiven) {
            entry.failures.count(now, rule.failure_window)
        } else {
            entry.failures.record(now, rule.failure_window)
        };
        if inner.quitting.load(Ordering::SeqCst) {
            Verdict::Stop
        } else {
            let verdict = policy::after_failure(failures, entry.in_a_row, !entry.holders.is_empty(), &rule);
            if let Verdict::Backoff(wait) = verdict {
                entry.backoff_until = Some(now + wait);
            }
            verdict
        }
    };
    let wait = match verdict {
        Verdict::Stop => {
            inner.step(domain, Some(run), Event::Unheld, Some("nothing holds the domain: no restart"));
            return None;
        }
        Verdict::Quarantine => {
            let why = format!("{} failures inside {} s: quarantine", rule.failure_limit, rule.failure_window.as_secs());
            if inner.step(domain, Some(run), Event::TooMany, Some(&why)).is_some() {
                (inner.on_quarantine)(domain);
            }
            return None;
        }
        Verdict::Backoff(wait) => wait,
    };
    // `step` clears the wait's end when the state is not `Backoff`; here it is, so the end set above stays.
    inner.step(domain, Some(run), Event::Retry, Some(&format!("it starts again in {} ms", wait.as_millis())))?;
    let until = Instant::now() + wait;
    // The wait ends early when the shell quits or the domain loses its last holder; both are read under the lock the
    // wait gives up, so neither is missed.
    let go_on = {
        let mut table = inner.table();
        loop {
            // Still this run's wait: a stop by hand takes the state from it.
            let held = table.get(domain).is_some_and(|e| e.run == run && e.state == RuntimeState::Backoff && !e.holders.is_empty());
            let quitting = inner.quitting.load(Ordering::SeqCst);
            let left = until.saturating_duration_since(Instant::now());
            if !held || quitting {
                break false;
            }
            if left.is_zero() {
                break true;
            }
            table = inner.changed.wait_timeout(table, left).map(|(guard, _)| guard).unwrap_or_else(|e| e.into_inner().0);
        }
    };
    let next = if go_on { inner.step(domain, Some(run), Event::BackoffOver, None) } else { None };
    let Some(next) = next else {
        // Nothing holds it, the shell is quitting, or the quit came between the wait and the start.
        inner.step(domain, Some(run), Event::Unheld, Some("nothing holds the domain any more, or Casement is closing: no restart"));
        return None;
    };
    if let Some(entry) = inner.table().get_mut(domain) {
        if entry.run == next {
            entry.restarts += 1;
            entry.in_a_row = entry.in_a_row.saturating_add(1);
        }
    }
    Some(next)
}

/// The heartbeat of run `run`, on its own thread: every period it looks whether the last heartbeat was answered and
/// sends the next. Too many unanswered in a row end the runtime. Between two heartbeats it also keeps the run's idle
/// time and drain wait (`Inner::idle_step`), waking early when one of them is due or when `stop` carries a word that
/// they changed. It ends when the run does (`stop` loses its senders).
fn beat(
    inner: &Arc<Inner>,
    domain: &'static str,
    run: u64,
    to_worker: &mpsc::Sender<Envelope>,
    answered: &AtomicU64,
    stop: &mpsc::Receiver<()>,
) {
    let rule = inner.settings.heartbeat;
    let mut heartbeat = Heartbeat::new(inner.clock.now());
    let mut sent: Option<u64> = None;
    // The machine resumed and no heartbeat was answered since.
    let mut resumed = false;
    let mut next_beat = Instant::now() + rule.period;
    loop {
        let to_beat = next_beat.saturating_duration_since(Instant::now());
        let wait = inner.idle_step(domain, run).map_or(to_beat, |due| due.min(to_beat));
        match stop.recv_timeout(wait) {
            // The holders changed, or a drain was asked: look again.
            Ok(()) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() < next_beat {
            continue;
        }
        next_beat = Instant::now() + rule.period;
        // Ids only grow, so the last one sent was answered when the highest one answered has reached it.
        let was_answered = sent.is_none_or(|id| answered.load(Ordering::SeqCst) >= id);
        if was_answered && sent.is_some() {
            resumed = false;
        }
        match heartbeat.tick(inner.clock.now(), was_answered, &rule) {
            Beat::Lost => {
                if resumed {
                    if let Some(entry) = inner.table().get_mut(domain) {
                        if entry.run == run {
                            entry.forgiven = true;
                        }
                    };
                }
                // The state leaves the job object, which ends the process; the run's own thread then decides what follows.
                inner.step(domain, Some(run), Event::Fault, Some(HEARTBEAT_LOST));
                return;
            }
            Beat::Resumed => {
                resumed = true;
                inner.log(domain, "the machine was suspended, or too busy to count: the heartbeat count starts again");
            }
            Beat::Send => {}
        }
        let id = inner.id();
        sent = Some(id);
        if to_worker.send(Envelope::new(Kind::Heartbeat, id)).is_err() {
            return;
        }
    }
}

/// Run `run` of a domain's runtime: start, greet, serve, end. It leaves the state `Failed` or `Stopped`, unless another
/// run has replaced it meanwhile.
fn one_run(inner: &Arc<Inner>, domain: &'static str, run: u64) {
    let mut started = match start(inner, domain, run) {
        Ok(started) => started,
        Err(reason) => {
            inner.step(domain, Some(run), Event::Fault, Some(&reason));
            return;
        }
    };
    let answered = Arc::new(AtomicU64::new(0));
    let (run_ended, stop) = mpsc::channel::<()>();
    // Whoever changes the run's idle time or asks for its drain tells the heartbeat thread through the table.
    if let Some(live) = inner.table().get_mut(domain).filter(|e| e.run == run).and_then(|e| e.live.as_mut()) {
        live.wake = Some(run_ended.clone());
    };
    let fault = greet(inner, domain, run, &started)
        .and_then(|()| {
            let (inner, to_worker, answered) = (Arc::clone(inner), started.to_worker.clone(), Arc::clone(&answered));
            std::thread::Builder::new()
                .name(format!("runtime-{domain}-beat"))
                .spawn(move || beat(&inner, domain, run, &to_worker, &answered, &stop))
                .map(drop)
                .map_err(|e| format!("its heartbeat thread could not start: {e}"))
        })
        .and_then(|()| serve(inner, domain, run, &started.incoming, &started.to_worker, &answered))
        .err();
    drop(run_ended);
    // Whatever the shell asked this run and has no answer to will get none.
    inner.fail_pending(domain);
    if let Some(reason) = &fault {
        // The state leaves the job object, which ends the process; the wait below then returns.
        inner.step(domain, Some(run), Event::Fault, Some(reason));
    }
    drop(started.to_worker);
    let status = started.child.wait();
    if fault.is_none() {
        let asked = inner.table().get(domain).is_some_and(|e| e.run == run && e.state == RuntimeState::Draining);
        let how = if asked { "it ended as asked" } else { "it ended without being asked" };
        let how = match status {
            Ok(status) => format!("{how} ({status})"),
            Err(e) => format!("{how} (its exit could not be read: {e})"),
        };
        inner.step(domain, Some(run), Event::Ended, Some(&how));
    }
}

/// Starts the process, puts it in its job object and starts the two pipe threads. The child reads nothing until `hello`
/// is written, and `hello` is written only after this returns, so the job holds it before it does anything.
fn start(inner: &Arc<Inner>, domain: &'static str, run: u64) -> Result<Started, String> {
    if !inner.worker.is_file() {
        inner.log(domain, &format!("no file at {}", inner.worker.display()));
        return Err(WORKER_NOT_FOUND.to_owned());
    }
    let log = worker_log(&inner.logs, domain)?;
    let mut command = Command::new(&inner.worker);
    command
        .arg(format!("--domain={domain}"))
        .arg(format!("--hello-wait-ms={}", inner.settings.hello_wait.as_millis()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(log));
    if inner.settings.allow_debug {
        command.arg(ALLOW_DEBUG);
    }
    os::no_window(&mut command);
    let mut child = command.spawn().map_err(|e| format!("the worker could not be started: {e}"))?;
    let limit = inner.settings.memory_limit_of(domain);
    let (job, watch) = match os::Job::new(limit).and_then(|(job, watch)| job.assign(&child).map(|()| (job, watch))) {
        Ok(made) => made,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the worker could not be put in a job object: {e}"));
        }
    };
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        drop(job);
        let _ = child.wait();
        return Err("the worker's pipes were not made".to_owned());
    };
    let (to_worker, frames) = mpsc::channel::<Envelope>();
    let (from_worker, incoming) = mpsc::channel::<Incoming>();
    let max = inner.settings.max_frame;
    let threads = std::thread::Builder::new()
        .name(format!("runtime-{domain}-write"))
        .spawn(move || write_all(input, frames, max))
        .and_then(|_| std::thread::Builder::new().name(format!("runtime-{domain}-read")).spawn(move || read_all(output, from_worker, max)))
        .and_then(|_| {
            let inner = Arc::clone(inner);
            std::thread::Builder::new()
                .name(format!("runtime-{domain}-limit"))
                .spawn(move || limit_watch(&inner, domain, run, limit, &watch))
        });
    if let Err(e) = threads {
        // Closing the job ends the process and, through the job's port, the limit thread if it was started.
        drop(job);
        let _ = child.wait();
        return Err(format!("a thread of the runtime could not start: {e}"));
    }
    // The job is handed to the table only while this run is still the domain's and the shell is not quitting, both read
    // under the lock `shutdown` closes the jobs under: a job stored here is one `shutdown` will still see.
    let mut job = Some(job);
    {
        let mut table = inner.table();
        let quitting = inner.quitting.load(Ordering::SeqCst);
        if let Some(entry) = table.get_mut(domain) {
            if entry.run == run && !quitting {
                if let Some(job) = job.take() {
                    entry.pid = Some(child.id());
                    entry.live = Some(Live { job, to_worker: to_worker.clone(), wake: None });
                }
            }
        }
    }
    if let Some(job) = job {
        // Closing the job object ends the process just started.
        drop(job);
        let _ = child.wait();
        return Err("it was not started: Casement is closing, or another start replaced this one".to_owned());
    }
    inner.log(domain, &format!("started as process {}", child.id()));
    Ok(Started { child, incoming, to_worker })
}

/// The memory limit of run `run`, on its own thread: the job object's limit makes an allocation fail and ends nothing,
/// so when the job says a process asked for more than `limit`, the runtime is ended here, as a lost heartbeat ends it:
/// the state leaves the job object, and the run's own thread decides what follows (a restart, a stop, quarantine). The
/// thread ends when the job is closed, which every end of a run and the shell's quit do.
fn limit_watch(inner: &Arc<Inner>, domain: &'static str, run: u64, limit: u64, watch: &os::Watch) {
    while watch.hear() == os::Heard::MemoryLimit {
        let why = format!("{MEMORY_LIMIT}: it asked for more than its {} MiB", limit / BYTES_PER_MIB);
        inner.step(domain, Some(run), Event::Fault, Some(&why));
    }
}

/// The domain's log file, opened to append: the worker's standard error goes there.
fn worker_log(logs: &Path, domain: &str) -> Result<File, String> {
    std::fs::create_dir_all(logs)
        .and_then(|()| OpenOptions::new().create(true).append(true).open(logs.join(format!("worker-{domain}.log"))))
        .map_err(|e| format!("the worker's log file could not be opened: {e}"))
}

/// The writer thread: every frame the shell sends this runtime. It ends, and closes the worker's input, when the last
/// sender is gone or a write fails.
fn write_all(mut input: ChildStdin, frames: mpsc::Receiver<Envelope>, max: u32) {
    for frame in frames {
        if write_frame(&mut input, &frame, max).is_err() {
            break;
        }
    }
}

/// The reader thread: every frame the runtime sends, then why no more will come.
fn read_all(mut output: ChildStdout, to: mpsc::Sender<Incoming>, max: u32) {
    loop {
        let frame = read_frame(&mut output, max);
        let last = frame.is_err();
        if to.send(frame).is_err() || last {
            break;
        }
    }
}

/// Sends a frame and waits `wait` for the answer to it.
fn ask(started: &Started, frame: Envelope, wait: Duration, what: &str) -> Result<Envelope, String> {
    let id = frame.id;
    started.to_worker.send(frame).map_err(|_| format!("{what} could not be sent"))?;
    match started.incoming.recv_timeout(wait) {
        Ok(Ok(answer)) if answer.id == id => Ok(answer),
        Ok(Ok(answer)) => Err(format!("{what} was answered out of turn ({:?} for frame {})", answer.kind, answer.id)),
        Ok(Err(FrameError::Closed)) | Err(RecvTimeoutError::Disconnected) => Err(format!("it ended before answering {what}")),
        Ok(Err(e)) => Err(format!("its answer to {what} could not be read: {e}")),
        Err(RecvTimeoutError::Timeout) => Err(format!("no answer to {what} within {} ms", wait.as_millis())),
    }
}

/// `hello`, then `init`, each inside the hello wait. The rule of `hello` is equality of the protocol version.
fn greet(inner: &Arc<Inner>, domain: &'static str, run: u64, started: &Started) -> Result<(), String> {
    let wait = inner.settings.hello_wait;
    let hello = Envelope { body: serde_json::json!({ "protocol": PROTOCOL_VERSION }), ..Envelope::new(Kind::Hello, inner.id()) };
    let answer = ask(started, hello, wait, "hello")?;
    if answer.kind != Kind::Hello || answer.v != PROTOCOL_VERSION || answer.body["protocol"] != PROTOCOL_VERSION {
        return Err(format!(
            "hello was refused ({:?}, protocol {} in the frame, {} in its body)",
            answer.kind, answer.v, answer.body["protocol"]
        ));
    }
    inner.step(domain, Some(run), Event::Greeted, None);
    let answer = ask(started, Envelope::new(Kind::Init, inner.id()), wait, "init")?;
    if answer.kind != Kind::Ready {
        return Err(format!("init was answered with {:?}", answer.kind));
    }
    inner.step(domain, Some(run), Event::Ready, None);
    Ok(())
}

/// A ready runtime: one `health` request, then its frames until it ends. `Ok` is the end of its output, which is how a
/// process that ended is seen.
///
/// This loop only reads and hands on: it runs nothing that can wait. What the runtime asks the shell (a store
/// operation, a page) is answered on a thread of its own, so the heartbeats and the answers of the runtime are read
/// while a webview or a database is waited for (independent review of P5a).
fn serve(
    inner: &Arc<Inner>,
    domain: &'static str,
    run: u64,
    incoming: &mpsc::Receiver<Incoming>,
    to_worker: &mpsc::Sender<Envelope>,
    answered: &AtomicU64,
) -> Result<(), String> {
    let health = Envelope { name: Some(HEALTH.to_owned()), ..Envelope::new(Kind::Request, inner.id()) };
    let asked = health.id;
    let _ = to_worker.send(health);
    // How many questions of this run are being answered now.
    let asking = Arc::new(AtomicUsize::new(0));
    loop {
        match incoming.recv() {
            Ok(Ok(frame)) if frame.kind == Kind::Response && frame.id == asked => inner.log(domain, &format!("health: {}", frame.body)),
            // The answer to a heartbeat carries the heartbeat's id; the heartbeat thread reads the highest one answered.
            Ok(Ok(frame)) if frame.kind == Kind::Heartbeat => {
                answered.fetch_max(frame.id, Ordering::SeqCst);
            }
            Ok(Ok(frame)) if frame.kind == Kind::Drained => inner.log(domain, "drained"),
            // The answer to a request of the shell goes to whoever waits for it. One nobody waits for (its deadline passed,
            // or it answers the development request) is noted by its kind and id; its body is not written anywhere.
            Ok(Ok(frame)) if matches!(frame.kind, Kind::Response | Kind::Error) => {
                if !inner.answered(domain, &frame) {
                    inner.log(domain, &format!("{:?} to frame {}, which nothing waits for", frame.kind, frame.id));
                }
            }
            // What the runtime asks the shell is answered aside; this thread reads the next frame at once.
            Ok(Ok(frame)) if frame.kind == Kind::Request => {
                if let Some(refused) = answer_aside(inner, domain, run, frame, &asking) {
                    let _ = to_worker.send(refused);
                }
            }
            Ok(Ok(frame)) => inner.log(domain, &format!("a frame nothing waits for: {:?} {}", frame.kind, frame.id)),
            Ok(Err(FrameError::Closed)) | Err(mpsc::RecvError) => return Ok(()),
            Ok(Err(e)) => return Err(format!("a frame could not be read: {e}")),
        }
    }
}

/// One fewer question being answered, on every way out of the thread that answers it.
struct Asking(Arc<AtomicUsize>);

impl Drop for Asking {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Answers, on a thread of its own, what run `run` of `domain` asked the shell; the answer goes back through
/// `Inner::reply`, which drops it when the run is over. `Some` is a refusal the caller sends at once: the run already
/// has as many questions being answered as it may have requests in flight (a runtime asks while it serves a request,
/// one question at a time for each), or the thread could not start.
///
/// A thread for each question and no queue: a runtime waits for the answer by the id of its frame
/// (`ipc::runtime::Shell::ask`), so no order between two answers is relied on, and the bound above keeps the threads
/// few. The thread is not joined: it lives as long as its answer takes (a page waits for its webview at most the page
/// host's own wait, a store operation for its database), holds no lock of the supervisor meanwhile, and after a quit
/// its answer finds no run and is dropped.
fn answer_aside(inner: &Arc<Inner>, domain: &'static str, run: u64, frame: Envelope, asking: &Arc<AtomicUsize>) -> Option<Envelope> {
    let refuse = |code: Code, retryable: bool, detail: String, id: u64| Envelope {
        body: serde_json::to_value(refusal(code, retryable, detail)).unwrap_or(serde_json::Value::Null),
        ..Envelope::new(Kind::Error, id)
    };
    let id = frame.id;
    let bound = inner.settings.requests_in_flight as usize;
    if asking.fetch_add(1, Ordering::SeqCst) >= bound {
        asking.fetch_sub(1, Ordering::SeqCst);
        return Some(refuse(Code::Busy, true, format!("the shell is already answering {bound} question(s) of {domain}"), id));
    }
    let counted = Asking(Arc::clone(asking));
    let inner_of_thread = Arc::clone(inner);
    let spawned = std::thread::Builder::new().name(format!("runtime-{domain}-answer")).spawn(move || {
        let counted = counted;
        let inner = inner_of_thread;
        // An answerer that panics still answers: the runtime is not left waiting for its deadline.
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.answer(domain, &frame))).unwrap_or_else(|_| Envelope {
            body: serde_json::to_value(refusal(Code::Internal, false, "the shell could not answer")).unwrap_or(serde_json::Value::Null),
            ..Envelope::new(Kind::Error, frame.id)
        });
        inner.reply(domain, run, answer);
        // Counted until its answer was sent or dropped.
        drop(counted);
    });
    match spawned {
        Ok(_) => None,
        // The closure, and the count it held, were dropped with the failed start.
        Err(e) => Some(refuse(Code::Internal, true, format!("the shell could not start answering: {e}"), id)),
    }
}

pub(crate) mod config;
mod policy;

#[cfg(windows)]
mod os;

#[cfg(not(windows))]
mod os {
    //! Deferred: Windows first. A runtime is not started on another system.

    use std::process::{Child, Command};

    pub(super) fn no_window(_command: &mut Command) {}

    pub(super) struct Job;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Heard {
        #[allow(dead_code)]
        MemoryLimit,
        End,
    }

    pub(super) struct Watch;

    impl Watch {
        pub(super) fn hear(&self) -> Heard {
            Heard::End
        }
    }

    impl Job {
        pub(super) fn new(_memory_limit: u64) -> Result<(Self, Watch), String> {
            Err("runtimes are started on Windows only".to_owned())
        }

        pub(super) fn assign(&self, _child: &Child) -> Result<(), String> {
            Ok(())
        }

        pub(super) fn peak_bytes(&self) -> Option<u64> {
            None
        }
    }

    pub(super) struct Usage {
        pub private_bytes: u64,
        pub cpu_ms: u64,
    }

    pub(super) fn usage(_pid: u32) -> Option<Usage> {
        None
    }
}

/// A process's private memory now, for the shell's own number in `/measure`; none when it cannot be read.
pub(crate) fn private_bytes_of(pid: u32) -> Option<u64> {
    os::usage(pid).map(|usage| usage.private_bytes)
}

#[cfg(test)]
mod tests;
