//! One Casement serves, every other start is its client (BACKLOG B-150; operator, 2026-12-24).
//!
//! `casement serve` is the command that starts the window. The Casement that serves listens on a named pipe of this user
//! and answers each connection with one health line. A start that carries a command (`--lumi <line>`) is a client: before
//! anything else it asks that pipe whether a Casement serves; when none does, it starts `casement serve`, waits until
//! the pipe answers, says so on standard error, and goes on, so its command reaches the instance it started. The command
//! itself still travels as before (the single-instance hand-over in `lib.rs`); the pipe carries the health answer only.
//!
//! The pipe answers from the moment the first instance is set up, with "starting" until the start is over, so a client
//! can tell a Casement that is starting from none (BUGS `B-client-says-none-serves-while-one-starts`).
//!
//! Two clients that find no server may both start one: the second `casement serve` hands itself to the first and ends
//! (the single-instance plugin), so one instance remains.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The word that starts the window: `casement serve`.
pub(crate) const SERVE_WORD: &str = "serve";

/// What the serving Casement writes to each connection once its start is over.
const HEALTH: &[u8] = b"casement serve ok\n";

/// What it writes before that. A client of an earlier version takes only [`HEALTH`], so for it nothing changes.
const STARTING: &[u8] = b"casement starting\n";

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

/// Reads one line, 64 bytes at most, from the pipe.
#[cfg(any(windows, test))]
fn read_health(pipe: impl std::io::Read) -> Health {
    use std::io::{BufRead as _, Read as _};
    let mut line = Vec::new();
    match std::io::BufReader::new(pipe.take(64)).read_until(b'\n', &mut line) {
        Ok(_) if line == HEALTH => Health::Serving,
        Ok(_) if line == STARTING => Health::Starting,
        _ => Health::Silent,
    }
}

/// How long a client waits for the Casement it started to answer.
#[cfg(windows)]
const START_WAIT: Duration = Duration::from_secs(90);

/// The pause between two looks at the pipe.
#[cfg(windows)]
const LOOK_EVERY: Duration = Duration::from_millis(300);

/// Windows' "all pipe instances are busy": a server is there and is answering another client.
#[cfg(windows)]
const PIPE_BUSY: i32 = 231;

/// The pipe of this user's serving Casement. The user's name is kept to letters and digits, 40 at most.
pub(crate) fn pipe_name() -> String {
    let user: String = std::env::var("USERNAME").unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).take(40).collect();
    format!(r"\\.\pipe\casement-serve-{user}")
}

/// The serving side: answers every connection on the pipe with [`health_line`], for as long as Casement runs. A pipe that
/// cannot be made is said once; Casement runs on, and clients then find no server to ask.
#[cfg(windows)]
pub(crate) fn listen() {
    tauri::async_runtime::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = pipe_name();
        let mut first = true;
        loop {
            let mut pipe = match ServerOptions::new().first_pipe_instance(first).create(&name) {
                Ok(pipe) => pipe,
                Err(e) => {
                    eprintln!("serve: the health pipe could not be made, clients will not find this Casement: {e}");
                    return;
                }
            };
            first = false;
            if pipe.connect().await.is_err() {
                continue;
            }
            if pipe.write_all(health_line(STARTED.load(Ordering::SeqCst))).await.is_ok() {
                // The client closes after it read; waiting for that (briefly) keeps the line from being thrown away with
                // the pipe.
                let mut end = [0_u8; 1];
                let _ = tokio::time::timeout(Duration::from_secs(2), pipe.read(&mut end)).await;
            }
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn listen() {}

/// What the pipe says now.
#[cfg(windows)]
fn health() -> Health {
    match std::fs::File::open(pipe_name()) {
        Ok(pipe) => read_health(pipe),
        Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => Health::Serving,
        Err(_) => Health::Silent,
    }
}

/// The client's first step, before any window: for a start that carries a command, makes sure a Casement serves. `None`
/// when the start goes on (no command; a server answers; one was starting or was started, and answers; or a Casement
/// without the pipe took the start, as before this existed). `Some(code)` when the Casement it started never answered:
/// the process ends with that code.
#[cfg(windows)]
pub(crate) fn ensure(args: impl Iterator<Item = String>) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    /// Windows' `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`: the server outlives the client and its console.
    const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;

    let args: Vec<String> = args.collect();
    crate::agent_lumi::asked(args.iter())?;
    let mut server = match health() {
        Health::Serving => return None,
        // One is on its way: no second one is started.
        Health::Starting => None,
        Health::Silent => {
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
            Some(child)
        }
    };
    let began = Instant::now();
    let mut said_starting = false;
    loop {
        match health() {
            Health::Serving => {
                eprintln!("casement: Casement serves now ({} s)", began.elapsed().as_secs());
                return None;
            }
            Health::Starting if !said_starting => {
                said_starting = true;
                eprintln!("casement: Casement is starting; waiting for it");
            }
            Health::Starting => {}
            // The one that was starting is gone and this client started none: the hand-over in `lib.rs` says what is there.
            Health::Silent if server.is_none() => return None,
            Health::Silent => {}
        }
        if let Some(Ok(Some(ended))) = server.as_mut().map(std::process::Child::try_wait) {
            // Looked at once more after a pause: between two answers the pipe is not there for a moment.
            std::thread::sleep(LOOK_EVERY);
            if health() == Health::Silent {
                // The start ended by itself and no pipe answers: a Casement that has no health pipe was already running
                // and took it. The command goes to that one, as before.
                if ended.success() {
                    eprintln!("casement: an earlier version of Casement is open and does not tell whether it took the line");
                }
                return None;
            }
        }
        if began.elapsed() >= START_WAIT {
            break;
        }
        std::thread::sleep(LOOK_EVERY);
    }
    if said_starting {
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
        assert_eq!(read_health(health_line(false)), Health::Starting);
        assert_eq!(read_health(health_line(true)), Health::Serving);
        for other in [&b""[..], b"casement serve ok", b"casement start", b"something else\n"] {
            assert_eq!(read_health(other), Health::Silent, "{other:?}");
        }
    }
}
