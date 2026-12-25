//! One Casement serves, every other start is its client (BACKLOG B-150; operator, 2026-12-24).
//!
//! `casement serve` is the command that starts the window. The Casement that serves listens on a named pipe of this user
//! and answers each connection with one health line. A start that carries a command (`--lumi <line>`) is a client: before
//! anything else it asks that pipe whether a Casement serves; when none does, it starts `casement serve`, waits until
//! the pipe answers, says so on standard error, and goes on, so its command reaches the instance it started. The command
//! itself still travels as before (the single-instance hand-over in `lib.rs`); the pipe carries the health answer only.
//!
//! Two clients that find no server may both start one: the second `casement serve` hands itself to the first and ends
//! (the single-instance plugin), so one instance remains.

use std::time::{Duration, Instant};

/// The word that starts the window: `casement serve`.
pub(crate) const SERVE_WORD: &str = "serve";

/// What the serving Casement writes to each connection.
const HEALTH: &[u8] = b"casement serve ok\n";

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

/// The serving side: answers every connection on the pipe with the health line, for as long as Casement runs. A pipe that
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
            if pipe.write_all(HEALTH).await.is_ok() {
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

/// Whether a Casement serves now: its pipe answers with the health line, or is busy answering someone else.
#[cfg(windows)]
fn alive() -> bool {
    match std::fs::File::open(pipe_name()) {
        Ok(mut pipe) => {
            let mut line = [0_u8; HEALTH.len()];
            std::io::Read::read_exact(&mut pipe, &mut line).is_ok() && line == *HEALTH
        }
        Err(e) => e.raw_os_error() == Some(PIPE_BUSY),
    }
}

/// The client's first step, before any window: for a start that carries a command, makes sure a Casement serves. `None`
/// when the start goes on (no command; a server answers; one was started and answers; or a Casement without the pipe
/// took the start, as before this existed). `Some(code)` when the Casement it started never answered: the process ends
/// with that code.
#[cfg(windows)]
pub(crate) fn ensure(args: impl Iterator<Item = String>) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    /// Windows' `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`: the server outlives the client and its console.
    const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;

    let args: Vec<String> = args.collect();
    crate::agent_lumi::asked(args.iter())?;
    if alive() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    keep_std_handles();
    let mut server = Command::new(exe)
        .arg(SERVE_WORD)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED)
        .spawn()
        .map_err(|e| eprintln!("casement: `casement serve` could not be started: {e}"))
        .ok()?;
    eprintln!("casement: no Casement was serving; started `casement serve`, waiting for it");
    let began = Instant::now();
    while began.elapsed() < START_WAIT {
        std::thread::sleep(LOOK_EVERY);
        if alive() {
            eprintln!("casement: Casement serves now ({} s)", began.elapsed().as_secs());
            return None;
        }
        // The start ended by itself and no pipe answers: a Casement that has no health pipe was already running and took
        // it. The command goes to that one, as before.
        if matches!(server.try_wait(), Ok(Some(_))) {
            return None;
        }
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
    fn the_health_line_is_one_line() {
        assert!(HEALTH.ends_with(b"\n") && HEALTH.iter().filter(|b| **b == b'\n').count() == 1);
    }
}
