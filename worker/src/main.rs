//! The runtime of one Casement domain (`docs/designs/platform-architecture.md`, "Processes"; ADR 0001): a process
//! with no window that the shell starts as `casement-worker --domain=<id>`.
//!
//! It serves the shell over its standard input and output (`ipc::runtime::serve`; ADR 0004) and writes diagnostics to
//! standard error only, which the shell keeps in a log file per domain. A request other than `health` goes to the
//! domain crate that `--domain` names; a domain with no crate yet (`alpha`) answers `unsupported`.

// No console window in release, as the shell's own entry does.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ipc::runtime::{serve, End, Handler, Shell, DEBUG_ALLOCATE};
use ipc::serde_json::{json, Value};
use ipc::{Code, ErrorBody};

/// The argument that makes this runtime answer the development requests.
const ALLOW_DEBUG: &str = "--allow-debug";
const BYTES_PER_MIB: usize = 1024 * 1024;

/// The exit code of a start with arguments this program does not take.
const USAGE: u8 = 2;
/// The exit code when the shell's `hello` was refused or never came.
const NOT_GREETED: u8 = 3;
/// The exit code when a frame from the shell could not be read.
const BAD_FRAME: u8 = 4;

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
struct Start {
    domain: String,
    /// How long to wait for the shell's `hello`. The supervisor passes its own setting; a start by hand gets the
    /// protocol's default.
    hello_wait: Duration,
    /// The development requests are answered (`--allow-debug`). The shell passes it in a debug build only.
    allow_debug: bool,
}

/// Reads the arguments after the program's name: `--domain=<id>`, once, with an id of lower case letters, digits and
/// dashes; optionally `--hello-wait-ms=<n>`, once, a positive number; optionally `--allow-debug`.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Start, String> {
    let mut domain = None;
    let mut hello_wait = None;
    let mut allow_debug = false;
    for arg in args {
        if arg == ALLOW_DEBUG {
            allow_debug = true;
        } else if let Some(id) = arg.strip_prefix("--domain=") {
            match id {
                _ if domain.is_some() => return Err("--domain was given twice".into()),
                id if is_id(id) => domain = Some(id.to_owned()),
                id => return Err(format!("`{id}` is not a domain id")),
            }
        } else if let Some(ms) = arg.strip_prefix("--hello-wait-ms=") {
            match ms.parse::<u64>() {
                _ if hello_wait.is_some() => return Err("--hello-wait-ms was given twice".into()),
                Ok(ms) if ms > 0 => hello_wait = Some(Duration::from_millis(ms)),
                _ => return Err(format!("`{ms}` is not a wait in milliseconds")),
            }
        } else {
            return Err(format!("unknown argument `{arg}`"));
        }
    }
    let domain = domain.ok_or_else(|| "--domain=<id> is missing".to_owned())?;
    Ok(Start { domain, hello_wait: hello_wait.unwrap_or(ipc::DEFAULT_HELLO_WAIT), allow_debug })
}

fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The domain's side of the loop: it marks that the shell greeted this runtime, answers the development request when
/// the start allowed it, and hands every other request to the crate of the domain this process was started for.
struct Domain {
    /// The id `--domain` gave.
    id: String,
    greeted: Arc<AtomicBool>,
    allow_debug: bool,
    /// What `debug.allocate` took and keeps.
    held: Vec<Vec<u8>>,
}

impl Domain {
    /// Takes `mib` more mebibytes, one at a time, writes to every byte so each is really the process's, and keeps them.
    /// When the system refuses one, everything taken is given back and the refusal is the answer: the runtime stays
    /// able to answer, and what follows is the shell's decision (its job object told it the limit was met).
    fn allocate(&mut self, mib: u64) -> Result<Value, ErrorBody> {
        let refused = |taken: u64| ErrorBody {
            code: Code::Internal,
            retryable: false,
            detail: format!("the system refused more memory after {taken} MiB"),
        };
        for taken in 0..mib {
            let mut block: Vec<u8> = Vec::new();
            if block.try_reserve_exact(BYTES_PER_MIB).is_err() || self.held.try_reserve(1).is_err() {
                self.held = Vec::new();
                return Err(refused(taken));
            }
            block.resize(BYTES_PER_MIB, 1);
            self.held.push(block);
        }
        Ok(json!({ "held_mib": self.held.len() }))
    }
}

impl Handler for Domain {
    fn greeted(&mut self) {
        self.greeted.store(true, Ordering::SeqCst);
    }

    fn request(&mut self, name: &str, body: &Value) -> Result<Value, ErrorBody> {
        if name == DEBUG_ALLOCATE && self.allow_debug {
            return match body["mib"].as_u64() {
                Some(mib) => self.allocate(mib),
                None => Err(ErrorBody {
                    code: Code::Invalid,
                    retryable: false,
                    detail: format!("`{DEBUG_ALLOCATE}` needs a whole number `mib`"),
                }),
            };
        }
        Err(ErrorBody { code: Code::Unsupported, retryable: false, detail: format!("no request named `{name}`") })
    }

    /// One process serves one domain: the id picks the crate, and a request never reaches another domain's.
    fn request_with(&mut self, name: &str, body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
        if name == DEBUG_ALLOCATE {
            return self.request(name, body);
        }
        match self.id.as_str() {
            jobs::DOMAIN => jobs::request(name, body, shell),
            _ => self.request(name, body),
        }
    }
}

/// Serves the shell until it drains this runtime or closes the pipe.
fn run(start: Start) -> ExitCode {
    let greeted = Arc::new(AtomicBool::new(false));
    // A worker started by hand has a console, or nothing, on its standard input and would wait for ever. With no
    // `hello` inside the wait it ends itself; the read below cannot be interrupted, so the whole process exits.
    let seen = Arc::clone(&greeted);
    let wait = start.hello_wait;
    let watch = std::thread::Builder::new().name("hello-wait".into()).spawn(move || {
        std::thread::sleep(wait);
        if !seen.load(Ordering::SeqCst) {
            eprintln!("casement-worker: no hello from the shell within {} ms; ending", wait.as_millis());
            std::process::exit(i32::from(NOT_GREETED));
        }
    });
    if let Err(e) = watch {
        eprintln!("casement-worker: the hello wait could not start: {e}");
        return ExitCode::from(NOT_GREETED);
    }
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut domain = Domain { id: start.domain.clone(), greeted, allow_debug: start.allow_debug, held: Vec::new() };
    match serve(&mut input, &mut output, &start.domain, ipc::DEFAULT_MAX_FRAME, &mut domain) {
        Ok(End::Drained | End::Closed) => ExitCode::SUCCESS,
        Ok(End::Refused(why)) => {
            eprintln!("casement-worker: hello refused: {why}");
            ExitCode::from(NOT_GREETED)
        }
        Err(e) => {
            eprintln!("casement-worker: {e}");
            ExitCode::from(BAD_FRAME)
        }
    }
}

fn main() -> ExitCode {
    match parse(std::env::args().skip(1)) {
        Ok(start) => run(start),
        Err(why) => {
            eprintln!("casement-worker: {why}; usage: casement-worker --domain=<id> [--hello-wait-ms=<n>] [--allow-debug]");
            ExitCode::from(USAGE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_domain_is_read() {
        assert_eq!(
            parse(args(&["--domain=alpha"])),
            Ok(Start { domain: "alpha".into(), hello_wait: ipc::DEFAULT_HELLO_WAIT, allow_debug: false })
        );
    }

    #[test]
    fn the_development_requests_are_off_unless_asked_for() {
        assert!(parse(args(&["--domain=alpha", "--allow-debug"])).unwrap().allow_debug);
        assert!(parse(args(&["--domain=alpha", "--allow-debug=yes"])).is_err());
        let mut domain = Domain { id: "alpha".into(), greeted: Arc::default(), allow_debug: false, held: Vec::new() };
        assert_eq!(domain.request(DEBUG_ALLOCATE, &json!({ "mib": 1 })).unwrap_err().code, Code::Unsupported);
        assert!(domain.held.is_empty());
        domain.allow_debug = true;
        assert_eq!(domain.request(DEBUG_ALLOCATE, &json!({ "mib": 2 })).unwrap(), json!({ "held_mib": 2 }));
        assert_eq!(domain.request(DEBUG_ALLOCATE, &json!({ "mib": "two" })).unwrap_err().code, Code::Invalid);
        assert_eq!(domain.request("postings.list", &Value::Null).unwrap_err().code, Code::Unsupported);
    }

    #[test]
    fn a_hello_wait_is_read() {
        let start = parse(args(&["--hello-wait-ms=250", "--domain=alpha"])).unwrap();
        assert_eq!(start.hello_wait, Duration::from_millis(250));
        for bad in ["--hello-wait-ms=0", "--hello-wait-ms=", "--hello-wait-ms=soon", "--hello-wait-ms=-1"] {
            assert!(parse(args(&["--domain=alpha", bad])).is_err(), "{bad}");
        }
        assert!(parse(args(&["--domain=alpha", "--hello-wait-ms=1", "--hello-wait-ms=2"])).is_err());
    }

    #[test]
    fn a_start_with_no_domain_is_refused() {
        assert!(parse(args(&[])).is_err());
        assert!(parse(args(&["--hello-wait-ms=250"])).is_err());
    }

    #[test]
    fn an_unknown_argument_is_refused() {
        assert!(parse(args(&["--domain=alpha", "--verbose"])).is_err());
        assert!(parse(args(&["--mode=shell"])).is_err());
        assert!(parse(args(&["alpha"])).is_err());
    }

    #[test]
    fn an_id_that_is_not_one_is_refused() {
        for bad in ["--domain=", "--domain=Alpha", "--domain=a b", r"--domain=..\x"] {
            assert!(parse(args(&[bad])).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_domain_given_twice_is_refused() {
        assert!(parse(args(&["--domain=alpha", "--domain=beta"])).is_err());
    }
}
