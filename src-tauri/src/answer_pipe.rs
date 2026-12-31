//! An agent line whose answer never touches the disk (BACKLOG B-154; operator, 2026-12-30, through the session that reads his
//! signed-in pages: what another session reads must not stay in clear text in the answers folder).
//!
//! `casement --lumi "<line>" --lumi-print` waits for the answer and writes it to its own standard output. It makes a named pipe with a
//! name of its own, starts `casement --lumi "<line>" --lumi-reply pipe:<id>` as its child, which hands the line to the running
//! Casement as any line, and reads the answer from the pipe. Casement writes there instead of to a file (`agent_lumi::write_reply`),
//! after the same secret filter. The pipe only takes writing from the other side, so no third program can read the answer from it.
//!
//! An answer starts with its length, so one cut short is told as cut and never printed as whole.

use std::time::Duration;

/// `--lumi-print`: print the answer here and keep no file.
pub(crate) const PRINT_ARG: &str = "--lumi-print";

/// What a reply name starts with when the answer goes to a pipe. A file's name cannot hold a colon (`agent_lumi::valid_name`).
const PIPE: &str = "pipe:";

/// How long the asking process waits. The panel gives a line up at 15 minutes and says so (`src/agent.ts`, `LINE_LIMIT_MS`), and a
/// line may wait behind others.
#[cfg(windows)]
const WAIT: Duration = Duration::from_secs(60 * 60);

/// How long Casement gives the asking process to take its answer.
const TAKEN_IN: Duration = Duration::from_secs(2);

/// How long an answer may take to arrive once Casement began to write it.
#[cfg(windows)]
const READ_IN: Duration = Duration::from_secs(30);

/// The id a reply name carries when it names a pipe: 26 lower-case letters and digits (a ULID), nothing that could name another path.
pub(crate) fn pipe_id(reply: &str) -> Option<&str> {
    reply.strip_prefix(PIPE).filter(|id| id.len() == 26 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

fn path_of(id: &str) -> String {
    format!(r"\\.\pipe\casement-answer-{id}")
}

/// `text` as it travels: its length in bytes, then its bytes.
fn framed(text: &str) -> Vec<u8> {
    let mut out = (text.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(text.as_bytes());
    out
}

/// The answer in `got`, or `None` when it did not arrive whole.
#[cfg(any(windows, test))]
fn whole(got: &[u8]) -> Option<&[u8]> {
    let (head, body) = got.split_first_chunk::<8>()?;
    (u64::from_le_bytes(*head) == body.len() as u64).then_some(body)
}

/// Gives `text` to the process that waits on the pipe `id`. Written on a thread of its own with a limit: a process that stopped reading
/// must not hold the interface thread that answers it.
pub(crate) fn give(id: &str, text: &str) -> Result<(), String> {
    let (path, bytes) = (path_of(id), framed(text));
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let written = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|mut pipe| std::io::Write::write_all(&mut pipe, &bytes))
            .map_err(|e| e.to_string());
        let _ = done.send(written);
    });
    wait.recv_timeout(TAKEN_IN).map_err(|_| "the program that asked did not take its answer".to_owned())?
}

/// Whether the arguments ask for the answer on standard output.
fn asks_print<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| a.as_ref() == PRINT_ARG)
}

/// `casement --lumi "<line>" --lumi-print`: prints the answer and ends, before any window. 0 when it printed one, 2 for a line that is
/// refused, 3 when no Casement took it (the child's own code), 4 when no whole answer came. `None` for any other arguments.
pub(crate) fn command_line(args: impl Iterator<Item = String>) -> Option<i32> {
    let args: Vec<String> = args.collect();
    if !asks_print(&args) {
        return None;
    }
    let refused = match crate::agent_lumi::asked(args.iter()) {
        None => Some(format!("{PRINT_ARG} goes with --lumi \"<line>\"")),
        Some((_, Some(_))) => Some(format!("{PRINT_ARG} and --lumi-reply are two ways to get one answer; give one")),
        Some((line, None)) => match crate::agent_lumi::refusal(&line, None) {
            None => return Some(ask(&line)),
            refused => refused,
        },
    };
    eprintln!("casement: {}", refused.unwrap_or_default());
    Some(2)
}

#[cfg(windows)]
fn ask(line: &str) -> i32 {
    match tauri::async_runtime::block_on(answer_of(line)) {
        Ok(answer) => match std::io::Write::write_all(&mut std::io::stdout(), &answer) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("casement {PRINT_ARG}: the answer could not be printed: {e}");
                4
            }
        },
        Err((code, why)) => {
            eprintln!("casement {PRINT_ARG}: {why}");
            code
        }
    }
}

#[cfg(not(windows))]
fn ask(_line: &str) -> i32 {
    eprintln!("casement {PRINT_ARG}: written for Windows only");
    4
}

/// Hands `line` over and waits for its answer.
#[cfg(windows)]
async fn answer_of(line: &str) -> Result<Vec<u8>, (i32, String)> {
    use tokio::io::AsyncReadExt;
    use tokio::net::windows::named_pipe::ServerOptions;

    let failed = |e: std::io::Error| (4, e.to_string());
    let id = ulid::Ulid::new().to_string().to_lowercase();
    // Inbound only: the other side writes and cannot read. Programs of other computers are refused (tokio's default).
    let mut pipe =
        ServerOptions::new().first_pipe_instance(true).access_outbound(false).max_instances(1).create(path_of(&id)).map_err(failed)?;
    let mut child = std::process::Command::new(std::env::current_exe().map_err(failed)?)
        .args([crate::agent_lumi::LINE_ARG, line, crate::agent_lumi::REPLY_ARG, &format!("{PIPE}{id}")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(failed)?;
    let began = std::time::Instant::now();
    loop {
        match tokio::time::timeout(Duration::from_millis(300), pipe.connect()).await {
            Ok(connected) => break connected.map_err(failed)?,
            Err(_) => {
                // The child says on standard error why the line was not taken.
                if let Ok(Some(ended)) = child.try_wait() {
                    if !ended.success() {
                        return Err((ended.code().unwrap_or(4), "the line was not handed over".to_owned()));
                    }
                }
                if began.elapsed() > WAIT {
                    return Err((4, format!("no answer in {} minutes", WAIT.as_secs() / 60)));
                }
            }
        }
    }
    let mut got = Vec::new();
    // The other side closing the pipe ends the reading, told by Windows as a broken pipe; `whole` says whether all of it came.
    match tokio::time::timeout(READ_IN, pipe.read_to_end(&mut got)).await {
        Err(_) => return Err((4, "the answer stopped arriving".to_owned())),
        Ok(Err(e)) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(failed(e)),
        Ok(_) => {}
    }
    whole(&got).map(<[u8]>::to_vec).ok_or_else(|| (4, "the answer arrived cut".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipe_is_named_by_a_ulid_and_nothing_else() {
        let id = ulid::Ulid::new().to_string().to_lowercase();
        assert_eq!(pipe_id(&format!("pipe:{id}")), Some(id.as_str()));
        for wrong in ["pipe:", "pipe:x", "ronda-01", r"pipe:..\..\..\..\..\..\..\..\abcd", "pipe:01KDXXXXXXXXXXXXXXXXXXXXXX"] {
            assert_eq!(pipe_id(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn an_answer_cut_short_is_not_taken_as_whole() {
        let sent = framed("saldo: ação");
        assert_eq!(whole(&sent), Some("saldo: ação".as_bytes()));
        assert_eq!(whole(&sent[..sent.len() - 1]), None);
        assert_eq!(whole(&sent[..7]), None);
        assert_eq!(whole(&framed("")), Some(&b""[..]));
        assert_eq!(whole(&[]), None);
    }

    #[test]
    fn a_print_that_names_no_line_or_also_a_file_is_refused() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>().into_iter();
        assert_eq!(command_line(args(&["--lumi", "/tab url"])), None);
        assert_eq!(command_line(args(&["--lumi-print"])), Some(2));
        assert_eq!(command_line(args(&["--lumi", "/tab url", "--lumi-print", "--lumi-reply", "r1"])), Some(2));
        assert_eq!(command_line(args(&["--lumi", "  ", "--lumi-print"])), Some(2));
    }

    #[cfg(windows)]
    #[test]
    fn an_answer_given_to_the_pipe_is_read_whole_and_a_pipe_nobody_made_is_an_error() {
        use tokio::io::AsyncReadExt;
        let id = ulid::Ulid::new().to_string().to_lowercase();
        assert!(give(&id, "nobody waits").is_err());
        // Longer than the pipe's own buffer, so the writer has to wait for the reader.
        let text = "linha com ação\n".repeat(20_000);
        let got = tauri::async_runtime::block_on(async {
            let mut pipe = tokio::net::windows::named_pipe::ServerOptions::new().access_outbound(false).create(path_of(&id)).unwrap();
            let (id, sent) = (id.clone(), text.clone());
            let writer = std::thread::spawn(move || give(&id, &sent));
            pipe.connect().await.unwrap();
            let mut got = Vec::new();
            let _ = pipe.read_to_end(&mut got).await;
            writer.join().unwrap().unwrap();
            got
        });
        assert_eq!(whole(&got), Some(text.as_bytes()));
    }
}
