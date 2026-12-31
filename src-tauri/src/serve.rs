//! One Casement serves, every other start is its client (BACKLOG B-150; operator, 2026-12-24).
//!
//! `casement serve` is the command that starts the window. The Casement that serves listens on a named pipe of this user
//! and answers each connection with one health line. A start that carries a command (`--lumi <line>`) is a client: before
//! anything else it asks that pipe whether a Casement serves; when none does, it starts `casement serve`, waits until
//! the pipe answers, and says so on standard error. The command travels through the pipe too, and the Casement that serves
//! answers that it has it: the single-instance hand-over (`lib.rs`) ends with 0 whether the first instance heard it or not
//! (BUGS `B-line-sent-while-casement-starts-ends-in-0-with-no-answer`). That hand-over stays for a Casement of an earlier
//! version, whose pipe carries the health answer only.
//!
//! The pipe answers from the moment the first instance is set up, with "starting" until the start is over, so a client
//! can tell a Casement that is starting from none (BUGS `B-client-says-none-serves-while-one-starts`).
//!
//! One of the clients that find no server starts it: whoever starts one holds a mark ([`Mark`]) until the pipe is there, and the others wait
//! for that pipe (BUGS `B-every-line-of-a-cold-start-starts-a-casement`). Should two start all the same, the second `casement serve` hands
//! itself to the first and ends (the single-instance plugin), so one instance remains.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The word that starts the window: `casement serve`.
pub(crate) const SERVE_WORD: &str = "serve";

/// What the serving Casement writes to each connection once its start is over.
const HEALTH: &[u8] = b"casement serve ok\n";

/// What it writes before that. A client of an earlier version takes only [`HEALTH`], so for it nothing changes.
const STARTING: &[u8] = b"casement starting\n";

/// Follows either line, written with it: this Casement takes a command through the pipe. A client of an earlier version reads
/// the first line only.
const TAKES: &[u8] = b"casement takes lines\n";

/// What it writes when it has the command.
const TAKEN: &[u8] = b"casement took the line\n";

/// The longest command, in bytes as it travels: a line of 4096 bytes can grow six times as JSON.
#[cfg(windows)]
const REQUEST_MAX: usize = 64 * 1024;

/// Set once, when the start is over.
static STARTED: AtomicBool = AtomicBool::new(false);

/// The start is over: the pipe answers "healthy" from here.
pub(crate) fn started() {
    STARTED.store(true, Ordering::SeqCst);
}

/// The line the serving side writes.
fn health_line(started: bool) -> &'static [u8] {
    if started {
        HEALTH
    } else {
        STARTING
    }
}

/// What a client learns from the pipe.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum Health {
    /// A Casement serves, or its pipe is busy answering someone else.
    Serving,
    Starting,
    /// No pipe, or one that says neither line.
    Silent,
}

/// What the pipe says first, and whether it takes a command. An earlier version says no second line and closes the pipe after two
/// seconds, which ends the wait for it.
#[cfg(any(windows, test))]
fn read_hello(pipe: impl std::io::Read) -> (Health, bool) {
    use std::io::BufRead as _;
    let mut heard = std::io::BufReader::new(pipe.take(128));
    let mut line = || {
        let mut line = Vec::new();
        let _ = heard.read_until(b'\n', &mut line);
        line
    };
    let health = match line() {
        said if said == HEALTH => Health::Serving,
        said if said == STARTING => Health::Starting,
        _ => return (Health::Silent, false),
    };
    (health, line() == TAKES)
}

/// How long a client waits for the Casement it started to answer.
#[cfg(windows)]
const START_WAIT: Duration = Duration::from_secs(90);

/// How long one exchange on the pipe may take.
#[cfg(windows)]
const ANSWER_WAIT: Duration = Duration::from_secs(20);

/// The pause between two looks at the pipe.
#[cfg(windows)]
const LOOK_EVERY: Duration = Duration::from_millis(300);

/// The pause before a busy pipe is tried again.
#[cfg(windows)]
const BUSY_PAUSE: Duration = Duration::from_millis(20);

/// Windows' "all pipe instances are busy": a server is there and is answering another client.
#[cfg(windows)]
const PIPE_BUSY: i32 = 231;

/// The user's name as it goes in the names below: its letters and digits, 40 at most.
fn user() -> String {
    std::env::var("USERNAME").unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).take(40).collect()
}

/// The pipe of this user's serving Casement.
pub(crate) fn pipe_name() -> String {
    format!(r"\\.\pipe\casement-serve-{}", user())
}

/// A start under way: a named object of this Windows session, there for as long as a program holds it, so it goes with a start that dies.
#[cfg(windows)]
pub(crate) type Mark = std::os::windows::io::OwnedHandle;
#[cfg(not(windows))]
pub(crate) type Mark = ();

#[cfg(windows)]
fn mark_name() -> String {
    format!(r"Local\casement-start-{}", user())
}

/// The mark `name`, and whether another program had it before. `None` when Windows gives none.
#[cfg(windows)]
#[allow(unsafe_code)]
fn mark(name: &str) -> Option<(Mark, bool)> {
    use std::os::windows::io::FromRawHandle as _;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    let name = HSTRING::from(name);
    // SAFETY: the name is alive for the call; the handle that comes back is this program's own, and only the mark holds it.
    unsafe {
        let handle = CreateMutexW(None, false, &name).ok()?;
        let before = GetLastError() == ERROR_ALREADY_EXISTS;
        Some((Mark::from_raw_handle(handle.0), before))
    }
}

/// Whether a Casement runs, by the name the single-instance plugin holds (its `platform_impl/windows.rs`): the identifier and `-sim`. The name
/// is opened and never made: a `casement serve` that starts now would take this client for the first instance and end. Anything but
/// "there is no such name" counts as one that runs.
#[cfg(windows)]
fn open_without_pipe() -> bool {
    [crate::identity::PERMANENT, crate::identity::DEVELOPMENT].iter().any(|identifier| held(&format!("{identifier}-sim")))
}

/// Whether some program holds the mutex `name`.
#[cfg(windows)]
#[allow(unsafe_code)]
fn held(name: &str) -> bool {
    use std::os::windows::io::FromRawHandle as _;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    let name = HSTRING::from(name);
    // SAFETY: the name is alive for the call; the handle that comes back is this program's own, and dropping it here closes it.
    let opened = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name).map(|handle| drop(Mark::from_raw_handle(handle.0))) };
    opened.map_or_else(|e| e.code() != ERROR_FILE_NOT_FOUND.to_hresult(), |()| true)
}

/// Marks this start, unless it is a client's. [`listen`] lets the mark go once its pipe is there.
#[cfg(windows)]
pub(crate) fn starting(args: impl Iterator<Item = String>) -> Option<Mark> {
    if crate::agent_lumi::asked(args).is_some() {
        return None;
    }
    mark(&mark_name()).map(|(mark, _)| mark)
}

#[cfg(not(windows))]
pub(crate) fn starting(_args: impl Iterator<Item = String>) -> Option<Mark> {
    None
}

/// The serving side: answers every connection on the pipe, for as long as Casement runs, and gives `take` the arguments a client
/// hands over; `take` says whether Casement has them. A pipe that cannot be made is said once; Casement runs on, and clients
/// then find no server to ask.
#[cfg(windows)]
pub(crate) fn listen(mark: Option<Mark>, take: impl Fn(Vec<String>) -> bool + Send + Sync + 'static) {
    tauri::async_runtime::spawn(answer_clients(pipe_name(), mark, std::sync::Arc::new(take)));
}

#[cfg(not(windows))]
pub(crate) fn listen(_mark: Option<Mark>, _take: impl Fn(Vec<String>) -> bool + Send + Sync + 'static) {}

/// Each client is answered on its own, so a slow one keeps no other waiting.
#[cfg(windows)]
async fn answer_clients(name: String, mark: Option<Mark>, take: std::sync::Arc<impl Fn(Vec<String>) -> bool + Send + Sync + 'static>) {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut free = match ServerOptions::new().first_pipe_instance(true).create(&name) {
        Ok(pipe) => pipe,
        Err(e) => {
            eprintln!("serve: the health pipe could not be made, clients will not find this Casement: {e}");
            return;
        }
    };
    drop(mark);
    loop {
        let came = free.connect().await;
        // The next one is there before this client is answered and gone: with none, a client would read that no Casement is open.
        let next = loop {
            match ServerOptions::new().create(&name) {
                Ok(next) => break next,
                Err(e) => {
                    eprintln!("serve: the pipe could not be made for the next client: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        };
        let pipe = std::mem::replace(&mut free, next);
        if came.is_err() {
            continue;
        }
        let take = std::sync::Arc::clone(&take);
        tauri::async_runtime::spawn(async move {
            let _ = tokio::time::timeout(ANSWER_WAIT, answer(pipe, &*take)).await;
        });
    }
}

/// One client: the health lines, then, when it hands a command over, the word that Casement has it.
#[cfg(windows)]
async fn answer(
    mut pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    take: &(impl Fn(Vec<String>) -> bool + Sync),
) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    pipe.write_all(&[health_line(STARTED.load(Ordering::SeqCst)), TAKES].concat()).await?;
    let mut size = [0_u8; 4];
    // One that only asked closes the pipe here.
    pipe.read_exact(&mut size).await?;
    let size = u32::from_le_bytes(size) as usize;
    if size > REQUEST_MAX {
        return Ok(());
    }
    let mut body = vec![0; size];
    pipe.read_exact(&mut body).await?;
    let args: Vec<String> = serde_json::from_slice(&body)?;
    // Only a line for Lumi comes this way; every other start is handed over as before.
    if crate::agent_lumi::asked(args.iter()).is_some() && take(args) {
        pipe.write_all(TAKEN).await?;
        // The client closes after it read; waiting for that keeps the word from being thrown away with the pipe.
        let _ = pipe.read(&mut [0_u8; 1]).await;
    }
    Ok(())
}

/// A command as it travels: its length in bytes, then its arguments as JSON.
#[cfg(windows)]
fn request(args: &[String]) -> Vec<u8> {
    let body = serde_json::to_vec(args).unwrap_or_default();
    let mut out = u32::try_from(body.len()).unwrap_or(u32::MAX).to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

/// What came of offering a command to the pipe.
#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum Handed {
    /// Casement has it.
    Taken,
    /// It was sent, and no word came back: Casement may have it.
    Unknown,
    /// It was not sent: no Casement, or one of an earlier version, with what its pipe says.
    Not(Health),
}

/// Offers `args` to the Casement behind the pipe `name`. On a thread of its own, with a limit: a pipe that says nothing must not
/// hold this client for ever.
#[cfg(windows)]
fn hand_over(name: &str, args: &[String]) -> Handed {
    // Taken once: by the thread when it starts to send, or by this one when it stops waiting, so a command that is then handed
    // over the other way is never sent here too.
    let sending = std::sync::Arc::new(AtomicBool::new(false));
    let (said, hear) = std::sync::mpsc::channel();
    let (name, request, mark) = (name.to_owned(), request(args), std::sync::Arc::clone(&sending));
    std::thread::spawn(move || drop(said.send(offer(&name, &request, &mark))));
    match hear.recv_timeout(ANSWER_WAIT) {
        Ok(handed) => handed,
        Err(_) if sending.swap(true, Ordering::SeqCst) => Handed::Unknown,
        Err(_) => Handed::Not(Health::Serving),
    }
}

#[cfg(windows)]
fn offer(name: &str, request: &[u8], sending: &AtomicBool) -> Handed {
    use std::io::{Read as _, Write as _};
    use std::os::windows::fs::OpenOptionsExt as _;
    /// Windows' `SECURITY_IDENTIFICATION`: the other side may see who asks and cannot act as them.
    const IDENTIFICATION: u32 = 0x0001_0000;

    let began = Instant::now();
    let mut pipe = loop {
        match std::fs::OpenOptions::new().read(true).write(true).security_qos_flags(IDENTIFICATION).open(name) {
            Ok(pipe) => break pipe,
            // Another client came first: the next place on the pipe is made in a moment. Given up, the line would go the older way,
            // which does not say whether Casement has it.
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) && began.elapsed() < ANSWER_WAIT => std::thread::sleep(BUSY_PAUSE),
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => return Handed::Not(Health::Serving),
            Err(_) => return Handed::Not(Health::Silent),
        }
    };
    if !of_this_session(&pipe) {
        return Handed::Not(Health::Silent);
    }
    let (health, takes) = read_hello(&mut pipe);
    if !takes || sending.swap(true, Ordering::SeqCst) {
        return Handed::Not(health);
    }
    let mut word = [0_u8; TAKEN.len()];
    match pipe.write_all(request).and_then(|()| pipe.read_exact(&mut word)) {
        Ok(()) if word == TAKEN => Handed::Taken,
        _ => Handed::Unknown,
    }
}

/// Whether the program behind the pipe runs in this Windows session: a pipe of this name made by another user of the computer is
/// not given a line.
#[cfg(windows)]
#[allow(unsafe_code)]
fn of_this_session(pipe: &std::fs::File) -> bool {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let (mut server, mut theirs, mut mine) = (0_u32, 0_u32, 0_u32);
    // SAFETY: the handle is the open pipe's, alive for this call; each call writes one number to a live variable.
    unsafe {
        GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut server).is_ok()
            && ProcessIdToSessionId(server, &mut theirs).is_ok()
            && ProcessIdToSessionId(std::process::id(), &mut mine).is_ok()
            && theirs == mine
    }
}

/// The code this client ends with once its command left it, or what the pipe says while the command is still here.
#[cfg(windows)]
fn handed(args: &[String]) -> Result<i32, Health> {
    match hand_over(&pipe_name(), args) {
        Handed::Taken => Ok(0),
        Handed::Unknown => {
            eprintln!("casement: Casement did not say that it has the line; it may have it (/agent status lists the lines it owes)");
            Ok(4)
        }
        Handed::Not(health) => Err(health),
    }
}

/// The client's first step, before any window: a start that carries a command hands it to the Casement that serves, and starts
/// one when none does. `Some(code)` ends the process: 0 when Casement has the command, 4 when it was sent and Casement did not
/// say so, 3 when the Casement it started never answered. `None` when the start goes on: it carries no command, or the Casement
/// that is open is of an earlier version and takes it as before this existed (`lib.rs`).
#[cfg(windows)]
pub(crate) fn ensure(args: impl Iterator<Item = String>) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    /// Windows' `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`: the server outlives the client and its console.
    const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;

    let args: Vec<String> = args.collect();
    let (line, _) = crate::agent_lumi::asked(args.iter())?;
    let began = Instant::now();
    // The Casement this client started, and the mark of that start, held until this client ends.
    let (mut server, mut ours) = (None, None);
    let (mut seen, mut told) = (false, false);
    loop {
        match handed(&args) {
            Ok(code) => {
                if code == 0 && told {
                    eprintln!("casement: Casement has the line ({} s)", began.elapsed().as_secs());
                }
                return Some(code);
            }
            Err(Health::Serving) => return None,
            Err(Health::Starting) => {
                if !seen {
                    eprintln!("casement: Casement is starting; waiting for it");
                }
                (seen, told) = (true, true);
            }
            Err(Health::Silent) if server.is_some() => {}
            // The one that was starting is gone and this client started none: the hand-over in `lib.rs` says what is there.
            Err(Health::Silent) if seen => return None,
            // Nothing is started to be closed. One that is open and has no pipe takes the line through the hand-over in `lib.rs`.
            Err(Health::Silent) if crate::agent_lumi::asks_quit(&line) => {
                return if open_without_pipe() { None } else { crate::agent_lumi::no_instance(args.into_iter()) };
            }
            Err(Health::Silent) if ours.is_none() => match mark(&mark_name()) {
                // Another program is starting one, and its pipe is not there yet.
                Some((_, true)) => {
                    if !told {
                        eprintln!("casement: another start of Casement is under way; waiting for it");
                    }
                    told = true;
                }
                Some((mark, false)) => {
                    // Looked at once more: a start may have ended between the look and the mark.
                    ours = Some(mark);
                    continue;
                }
                None => return None,
            },
            Err(Health::Silent) => {
                let exe = std::env::current_exe().ok()?;
                keep_std_handles();
                let child = Command::new(exe)
                    .arg(SERVE_WORD)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(DETACHED)
                    .spawn()
                    .map_err(|e| eprintln!("casement: `casement serve` could not be started: {e}"))
                    .ok()?;
                eprintln!("casement: no Casement was serving; started `casement serve`, waiting for it");
                server = Some(child);
                told = true;
            }
        }
        if let Some(Ok(Some(ended))) = server.as_mut().map(std::process::Child::try_wait) {
            // Looked at once more after a pause: between two answers the pipe is not there for a moment.
            std::thread::sleep(LOOK_EVERY);
            match handed(&args) {
                Ok(code) => return Some(code),
                Err(Health::Silent) => {
                    // The start ended by itself and no pipe answers: a Casement that has no health pipe was already running
                    // and took it. The command goes to that one, as before.
                    if ended.success() {
                        eprintln!("casement: an earlier version of Casement is open and does not tell whether it took the line");
                    }
                    return None;
                }
                Err(_) => {}
            }
        }
        if began.elapsed() >= START_WAIT {
            break;
        }
        std::thread::sleep(LOOK_EVERY);
    }
    if seen {
        // It is there and takes a line while it starts: handed over, not refused.
        eprintln!("casement: Casement is still starting after {} s; handing it the line", START_WAIT.as_secs());
        return None;
    }
    eprintln!("casement: the Casement that was started did not answer in {} s", START_WAIT.as_secs());
    crate::agent_lumi::no_instance(args.into_iter())
}

/// Takes this process's own standard handles out of what a child inherits. Without it the Casement that is started holds
/// the pipe a shell gave this client, and the shell waits for the server to end instead of for the client (seen 2026-12-24:
/// a `casement --lumi` whose output was piped did not come back for 15 minutes, though its answer was written).
#[cfg(windows)]
fn keep_std_handles() {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT};
    for raw in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
        if !raw.is_null() {
            // SAFETY: the handle is this process's own standard handle, alive for the whole process; the call only clears a flag.
            let _ = unsafe { SetHandleInformation(HANDLE(raw), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn ensure(_args: impl Iterator<Item = String>) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pipe_is_named_for_this_user_with_letters_and_digits_only() {
        let name = pipe_name();
        let user = name.strip_prefix(r"\\.\pipe\casement-serve-").expect("the pipe prefix");
        assert!(user.len() <= 40 && user.chars().all(|c| c.is_ascii_alphanumeric()), "{user}");
    }

    #[test]
    fn a_start_with_no_command_is_not_a_client() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>().into_iter();
        assert_eq!(ensure(args(&[])), None);
        assert_eq!(ensure(args(&[SERVE_WORD])), None);
        assert_eq!(ensure(args(&["--hidden"])), None);
        assert_eq!(ensure(args(&["--lumi-reply", "r1"])), None);
    }

    #[test]
    fn each_health_line_is_one_line() {
        for line in [HEALTH, STARTING] {
            assert!(line.ends_with(b"\n") && line.iter().filter(|b| **b == b'\n').count() == 1);
        }
    }

    #[test]
    fn a_casement_that_is_starting_is_never_read_as_healthy() {
        assert_eq!(health_line(false), b"casement starting\n");
        assert_eq!(health_line(true), b"casement serve ok\n");
        assert_eq!(read_hello(health_line(false)), (Health::Starting, false));
        assert_eq!(read_hello(&[STARTING, TAKES].concat()[..]), (Health::Starting, true));
        assert_eq!(read_hello(health_line(true)), (Health::Serving, false));
        assert_eq!(read_hello(&[HEALTH, TAKES].concat()[..]), (Health::Serving, true));
        for other in [&b""[..], b"casement serve ok", b"casement start", b"something else\n"] {
            assert_eq!(read_hello(other), (Health::Silent, false), "{other:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_start_is_marked_until_its_pipe_is_there() {
        let name = format!(r"Local\casement-test-start-{}", std::process::id());
        let (first, before) = mark(&name).unwrap();
        assert!(!before);
        assert!(held(&name) && !held(&format!("{name}-other")));
        assert!(mark(&name).unwrap().1, "a second start does not see the first");
        let pipe = pipe_of("mark");
        tauri::async_runtime::spawn(answer_clients(pipe.clone(), Some(first), std::sync::Arc::new(|_: Vec<String>| true)));
        assert_eq!(offered(&pipe, &["--lumi".to_owned(), "/tab url".to_owned()]), Handed::Taken);
        assert!(!mark(&name).unwrap().1, "the mark outlived the start");
    }

    #[test]
    fn a_client_marks_no_start() {
        assert!(starting(["--lumi".to_owned(), "/tab url".to_owned()].into_iter()).is_none());
    }

    #[cfg(windows)]
    fn pipe_of(test: &str) -> String {
        format!(r"\\.\pipe\casement-test-{test}-{}", std::process::id())
    }

    /// [`hand_over`], once the pipe that a task makes is there.
    #[cfg(windows)]
    fn offered(name: &str, args: &[String]) -> Handed {
        for _ in 0..200 {
            match hand_over(name, args) {
                Handed::Not(Health::Silent) => std::thread::sleep(Duration::from_millis(20)),
                other => return other,
            }
        }
        Handed::Not(Health::Silent)
    }

    #[cfg(windows)]
    #[test]
    fn a_line_handed_over_is_told_as_taken_and_arrives_once_and_whole() {
        let name = pipe_of("taken");
        let (tell, told) = std::sync::mpsc::channel();
        let tell = std::sync::Mutex::new(tell);
        tauri::async_runtime::spawn(answer_clients(
            name.clone(),
            None,
            std::sync::Arc::new(move |args: Vec<String>| tell.lock().unwrap().send(args).is_ok()),
        ));
        // The longest line there is, with characters that grow as JSON.
        let line = format!("ação \"{}\"", "\u{1}".repeat(4000));
        let args: Vec<String> = ["--lumi", &line, "--lumi-reply", "r1"].map(str::to_owned).to_vec();
        assert_eq!(offered(&name, &args), Handed::Taken);
        assert_eq!(told.recv_timeout(Duration::from_secs(5)).unwrap(), args);
        // Several clients at once: each is told, and none is handed over twice.
        let clients: Vec<_> = (0..8)
            .map(|n| {
                let (name, args) = (name.clone(), vec!["--lumi".to_owned(), format!("/tab url {n}")]);
                std::thread::spawn(move || offered(&name, &args))
            })
            .collect();
        let ended: Vec<_> = clients.into_iter().map(|c| c.join().unwrap()).collect();
        assert!(ended.iter().all(|e| *e == Handed::Taken), "{ended:?}");
        let mut lines: Vec<String> = told.try_iter().map(|args| args[1].clone()).collect();
        lines.sort();
        assert_eq!(lines, (0..8).map(|n| format!("/tab url {n}")).collect::<Vec<_>>());
        // What is not a line for Lumi does not come this way.
        assert_eq!(offered(&name, &["--hidden".to_owned()]), Handed::Unknown);
        assert!(told.try_iter().next().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_line_that_casement_could_not_keep_is_not_told_as_taken() {
        let name = pipe_of("refused");
        tauri::async_runtime::spawn(answer_clients(name.clone(), None, std::sync::Arc::new(|_: Vec<String>| false)));
        assert_eq!(offered(&name, &["--lumi".to_owned(), "/tab url".to_owned()]), Handed::Unknown);
    }

    #[cfg(windows)]
    #[test]
    fn an_earlier_casement_is_sent_nothing_and_no_casement_is_silent() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let args = ["--lumi".to_owned(), "/tab url".to_owned()];
        assert_eq!(hand_over(&pipe_of("none"), &args), Handed::Not(Health::Silent));
        let name = pipe_of("earlier");
        let mut pipe = tauri::async_runtime::block_on(async {
            tokio::net::windows::named_pipe::ServerOptions::new().first_pipe_instance(true).create(&name).unwrap()
        });
        let heard = tauri::async_runtime::spawn(async move {
            pipe.connect().await.unwrap();
            pipe.write_all(HEALTH).await.unwrap();
            // As that version does, for a shorter time.
            tokio::time::timeout(Duration::from_millis(200), pipe.read(&mut [0_u8; 1])).await.map_or(0, |read| read.unwrap_or(0))
        });
        assert_eq!(hand_over(&name, &args), Handed::Not(Health::Serving));
        assert_eq!(tauri::async_runtime::block_on(heard).unwrap(), 0, "bytes the earlier Casement was sent");
    }
}
