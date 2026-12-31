//! The start's command line: the help, the version and the refusal of a word Casement does not know, all answered before any window
//! (BUGS `B-no-help-or-version-on-the-command-line`, `B-unknown-command-line-word-opens-a-plain-instance`); and the second starts that
//! arrive while the first is still starting, kept until it can act on them (BUGS `B-second-start-during-startup-drops-its-request`).

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::agent_lumi::{LINE_ARG, REPLY_ARG};
use crate::answer_pipe::PRINT_ARG;
use crate::credential::{EXPORT_ARG, IMPORT_ARG};
use crate::deep_links::SCHEME;
use crate::serve::SERVE_WORD;
use crate::shell::{HIDDEN_ARG, MAIL_IMPORT_ARG, OPEN_ARG};

/// The first word of `casement refine ...` (`refine.rs`).
const REFINE_WORD: &str = "refine";
/// The first word of the manifest's writer (`release_manifest.rs`).
const MANIFEST_WORD: &str = "release-manifest";

/// What the first argument of a start asks of the command line itself.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    /// Not the command line's to answer: the start goes on.
    Start,
    Help,
    Version,
    /// A bare word Casement does not know: nothing starts.
    Unknown(String),
}

/// Reads the arguments (without the program's name). Only the first one is looked at. An unknown argument that begins with `-` goes
/// on: Windows starts a program with switches of its own when a notification is pressed.
fn decide(args: &[String]) -> Asked {
    let Some(first) = args.first() else { return Asked::Start };
    match first.as_str() {
        "--help" | "-h" | "help" => Asked::Help,
        "--version" | "-V" | "version" => Asked::Version,
        SERVE_WORD | REFINE_WORD | MANIFEST_WORD => Asked::Start,
        word if word.starts_with('-') || crate::deep_links::in_args([word]).is_some() => Asked::Start,
        word => Asked::Unknown(word.to_owned()),
    }
}

/// Each way to start, one line each, and the exit codes.
fn usage() -> String {
    let ways = [
        (String::new(), "open Casement; when it is already open, show its window"),
        (SERVE_WORD.to_owned(), "start the Casement that the other starts talk to"),
        (
            format!("{LINE_ARG} \"<line>\" {REPLY_ARG} <name>"),
            "hand Lumi one line; the answer is <name>.txt in the agent folder of Casement's data root",
        ),
        (format!("{LINE_ARG} \"<line>\" {PRINT_ARG}"), "hand Lumi one line and print the answer; no file keeps it"),
        (format!("{REFINE_WORD} <file or text>"), "refine a seed in a ChatGPT project chat (--project <name>)"),
        (format!("{OPEN_ARG} <app id>"), "open that application"),
        (format!("{MAIL_IMPORT_ARG} <file>"), "read a mailbox file into the kept mail"),
        (EXPORT_ARG.to_owned(), "write the stored platform key to a pipe"),
        (IMPORT_ARG.to_owned(), "store the platform key read from a pipe"),
        (format!("{MANIFEST_WORD} --version <v> --signature <file> --out <file>"), "write the updater's manifest"),
        (format!("{SCHEME}://app/<id>"), "open a casement: link"),
        (HIDDEN_ARG.to_owned(), "start with no window, only the icon in the tray"),
        ("help | --help | -h".to_owned(), "print this text"),
        ("version | --version | -V".to_owned(), "print the version"),
    ];
    let mut text = String::from("Usage:\n");
    for (form, what) in ways {
        text.push_str(&format!("  casement {form:<62} {what}\n"));
    }
    text.push_str(
        "Exit codes: 0 done; 2 refused (a line, a name or a word); 3 no Casement took the line; 4 no word or no whole answer came.\n",
    );
    text
}

/// `--help`, `--version` and an unknown word: says it and gives the exit code, before any window and with nothing sent to a running
/// Casement. `None` for every other start.
pub(crate) fn command_line(args: impl Iterator<Item = String>) -> Option<i32> {
    let args: Vec<String> = args.collect();
    match decide(&args) {
        Asked::Start => None,
        Asked::Help => {
            say(false, &usage());
            Some(0)
        }
        Asked::Version => {
            say(false, &format!("casement {}\n", env!("CARGO_PKG_VERSION")));
            Some(0)
        }
        Asked::Unknown(word) => {
            say(true, &format!("casement: {word:?} is not a word Casement knows; nothing was started.\n{}", usage()));
            Some(2)
        }
    }
}

/// Writes `text` to standard output, or to standard error. A release build has no console of its own (`main.rs`): when the stream has
/// no handle (nothing redirects or pipes it), the text goes to the console of the terminal that started this process.
fn say(to_stderr: bool, text: &str) {
    use std::io::Write as _;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle as _;
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let raw = if to_stderr { std::io::stderr().as_raw_handle() } else { std::io::stdout().as_raw_handle() };
        // No handle is null; a handle that could not be read is -1.
        if raw.is_null() || raw as isize == -1 {
            // SAFETY: the call takes a process id by value and gives this process its parent's console; no memory is passed.
            let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
            if let Ok(mut console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                // The shell has already written its prompt: start on a line of its own.
                let _ = write!(console, "\n{text}");
            }
            return;
        }
    }
    // A reader that went away (a closed pipe) leaves nothing to say it to.
    let _ = if to_stderr { std::io::stderr().write_all(text.as_bytes()) } else { std::io::stdout().write_all(text.as_bytes()) };
}

/// The most second starts kept while the first is starting.
const KEPT_MAX: usize = 32;

/// A second start as the single-instance plugin hands it over: its arguments (the program's name first) and its working folder.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SecondStart {
    pub(crate) args: Vec<String>,
    pub(crate) folder: String,
}

/// What became of a second start that arrived.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// The start is over: act on it now.
    Now(SecondStart),
    /// Kept until the start is over.
    Kept,
    /// [`KEPT_MAX`] are kept already.
    Full,
}

#[derive(Default)]
struct Start {
    over: bool,
    kept: VecDeque<SecondStart>,
}

/// Whether the start is over, and the second starts that wait for that. One lock holds both, so no start can fall between the look
/// and the keeping.
#[derive(Default)]
pub(crate) struct Ready(Mutex<Start>);

impl Ready {
    fn start(&self) -> MutexGuard<'_, Start> {
        // A flag and a queue: neither can be left half changed by a panic elsewhere.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn over(&self) -> bool {
        self.start().over
    }

    pub(crate) fn arrive(&self, second: SecondStart) -> Arrival {
        let mut start = self.start();
        if start.over {
            Arrival::Now(second)
        } else if start.kept.len() < KEPT_MAX {
            start.kept.push_back(second);
            Arrival::Kept
        } else {
            Arrival::Full
        }
    }

    /// The oldest kept start. When none is left the start is over, under the same lock: one that arrives while the kept ones are
    /// being done joins the end of the line and keeps the order.
    pub(crate) fn next_kept(&self) -> Option<SecondStart> {
        let mut start = self.start();
        let next = start.kept.pop_front();
        start.over |= next.is_none();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn help_and_version_are_known_in_every_spelling() {
        for word in ["--help", "-h", "help"] {
            assert_eq!(decide(&args(&[word])), Asked::Help, "{word}");
        }
        for word in ["--version", "-V", "version"] {
            assert_eq!(decide(&args(&[word])), Asked::Version, "{word}");
        }
    }

    #[test]
    fn every_known_way_to_start_goes_on_and_only_a_bare_unknown_word_is_refused() {
        let known: [&[&str]; 14] = [
            &[],
            &["serve"],
            &["--lumi", "help", "--lumi-reply", "r1"],
            &["--lumi", "/tab url", "--lumi-print"],
            &["refine", "--help"],
            &["--open", "jobs"],
            &["--open=jobs"],
            &["--mail-import", "a.mbox"],
            &["--platform-key-export"],
            &["--platform-key-import"],
            &["release-manifest"],
            &["CaseMent://app/gmail"],
            &["--hidden"],
            &["-ToastActivated"],
        ];
        for start in known {
            assert_eq!(decide(&args(start)), Asked::Start, "{start:?}");
        }
        for word in ["refin", "open", "casement", "https://example.org/", ""] {
            assert_eq!(decide(&args(&[word, "x"])), Asked::Unknown(word.to_owned()), "{word:?}");
        }
    }

    /// The two words written out here are the ones their modules take.
    #[test]
    fn the_words_of_refine_and_the_manifest_are_the_ones_those_modules_take() {
        assert!(crate::refine::parse_cli([REFINE_WORD]).is_some());
        assert!(crate::release_manifest::command_line([MANIFEST_WORD.to_owned()].into_iter()).is_some());
    }

    #[test]
    fn the_usage_has_a_line_for_each_way_to_start_and_names_the_reply_file_and_the_codes() {
        let text = usage();
        for part in [
            "serve",
            "--lumi-reply <name>",
            "<name>.txt",
            "--lumi-print",
            "refine",
            "--open",
            "--mail-import",
            "--platform-key-export",
            "--platform-key-import",
            "release-manifest",
            "casement://",
            "--hidden",
            "Exit codes: 0",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(text.lines().count(), 16, "a heading, fourteen ways and the codes: {text}");
    }

    fn second(n: usize) -> SecondStart {
        SecondStart { args: args(&["casement.exe", "--open", &n.to_string()]), folder: format!("folder-{n}") }
    }

    #[test]
    fn starts_that_arrive_early_are_kept_in_order_with_their_folders_and_later_ones_are_done_at_once() {
        let ready = Ready::default();
        assert_eq!(ready.arrive(second(1)), Arrival::Kept);
        assert_eq!(ready.arrive(second(2)), Arrival::Kept);
        assert_eq!(ready.next_kept(), Some(second(1)));
        // One that arrives while the kept ones are being done waits its turn.
        assert_eq!(ready.arrive(second(3)), Arrival::Kept);
        assert!(!ready.over());
        assert_eq!(ready.next_kept(), Some(second(2)));
        assert_eq!(ready.next_kept(), Some(second(3)));
        assert_eq!(ready.next_kept(), None);
        assert!(ready.over());
        assert_eq!(ready.arrive(second(4)), Arrival::Now(second(4)));
    }

    #[test]
    fn no_more_than_the_limit_is_kept() {
        let ready = Ready::default();
        for n in 0..KEPT_MAX {
            assert_eq!(ready.arrive(second(n)), Arrival::Kept);
        }
        assert_eq!(ready.arrive(second(KEPT_MAX)), Arrival::Full);
    }
}
