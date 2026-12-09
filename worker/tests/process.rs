//! The real `casement-worker` executable, started the way the shell starts it: pipes on its standard input and output,
//! frames of the `ipc` crate on them.

use std::io::Read;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use ipc::runtime::{DEBUG_ALLOCATE, HEALTH};
use ipc::serde_json::json;
use ipc::{read_frame, write_frame, Envelope, Kind, DEFAULT_MAX_FRAME as MAX};

fn spawn(args: &[&str]) -> (Child, ChildStdin, ChildStdout) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_casement-worker"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the worker starts");
    let input = child.stdin.take().expect("its input is a pipe");
    let output = child.stdout.take().expect("its output is a pipe");
    (child, input, output)
}

/// Waits for the child to end; a child still running at the limit is killed and the test fails.
fn exit_code(child: &mut Child, limit: Duration) -> i32 {
    let until = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().expect("the child can be asked") {
            return status.code().expect("an exit code");
        }
        if Instant::now() > until {
            let _ = child.kill();
            panic!("the worker was still running after {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ask(input: &mut ChildStdin, output: &mut ChildStdout, frame: Envelope) -> Envelope {
    write_frame(input, &frame, MAX).expect("the frame is written");
    read_frame(output, MAX).expect("an answer comes")
}

#[test]
fn hello_init_health_and_drain_then_it_ends_with_zero() {
    let (mut child, mut input, mut output) = spawn(&["--domain=alpha"]);

    let hello = ask(&mut input, &mut output, Envelope::new(Kind::Hello, 1));
    assert_eq!((hello.kind, hello.id), (Kind::Hello, 1));
    assert_eq!(hello.body["domain"], "alpha");
    assert_eq!(hello.body["pid"], child.id());

    let ready = ask(&mut input, &mut output, Envelope::new(Kind::Init, 2));
    assert_eq!((ready.kind, ready.id), (Kind::Ready, 2));

    let health = ask(&mut input, &mut output, Envelope { name: Some(HEALTH.into()), ..Envelope::new(Kind::Request, 3) });
    assert_eq!((health.kind, health.id), (Kind::Response, 3));
    assert_eq!(health.body["domain"], "alpha");
    assert_eq!(health.body["pid"], child.id());
    assert!(health.body["uptime_ms"].is_u64());

    let other = ask(&mut input, &mut output, Envelope { name: Some("postings.list".into()), ..Envelope::new(Kind::Request, 4) });
    assert_eq!(other.kind, Kind::Error);
    assert_eq!(other.body["code"], "unsupported");

    let drained = ask(&mut input, &mut output, Envelope::new(Kind::Drain, 5));
    assert_eq!((drained.kind, drained.id), (Kind::Drained, 5));
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 0);

    // Its standard output carried frames only: nothing is left after the last one.
    let mut rest = Vec::new();
    output.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty(), "{rest:?}");
}

#[test]
fn a_closed_input_after_ready_ends_it() {
    let (mut child, mut input, mut output) = spawn(&["--domain=alpha"]);
    ask(&mut input, &mut output, Envelope::new(Kind::Hello, 1));
    let ready = ask(&mut input, &mut output, Envelope::new(Kind::Init, 2));
    assert_eq!(ready.kind, Kind::Ready);
    // The shell died, or closed its end.
    drop(input);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 0);
}

#[test]
fn with_no_hello_inside_the_wait_it_ends_with_three() {
    // The input stays open and silent, as a console would.
    let (mut child, _input, _output) = spawn(&["--domain=alpha", "--hello-wait-ms=300"]);
    let started = Instant::now();
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 3);
    assert!(started.elapsed() >= Duration::from_millis(300), "it ended before its wait: {:?}", started.elapsed());
}

#[test]
fn a_first_frame_that_is_not_hello_ends_it_with_three() {
    let (mut child, mut input, mut output) = spawn(&["--domain=alpha"]);
    let refused = ask(&mut input, &mut output, Envelope::new(Kind::Init, 1));
    assert_eq!(refused.kind, Kind::Error);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 3);
}

/// Greets a worker started with `args`, asks it to take one mebibyte and returns its answer.
fn asked_to_allocate(args: &[&str]) -> Envelope {
    let (mut child, mut input, mut output) = spawn(args);
    ask(&mut input, &mut output, Envelope::new(Kind::Hello, 1));
    ask(&mut input, &mut output, Envelope::new(Kind::Init, 2));
    let asked = Envelope { name: Some(DEBUG_ALLOCATE.into()), body: json!({ "mib": 1 }), ..Envelope::new(Kind::Request, 3) };
    let answer = ask(&mut input, &mut output, asked);
    drop(input);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 0);
    answer
}

#[test]
fn the_development_request_is_unsupported_without_the_flag() {
    let answer = asked_to_allocate(&["--domain=alpha"]);
    assert_eq!((answer.kind, answer.id), (Kind::Error, 3));
    assert_eq!(answer.body["code"], "unsupported");
}

#[test]
fn the_development_request_is_answered_with_the_flag() {
    let answer = asked_to_allocate(&["--domain=alpha", "--allow-debug"]);
    assert_eq!((answer.kind, answer.id), (Kind::Response, 3));
    assert_eq!(answer.body["held_mib"], 1);
}

/// The names on the wire, written out: this test is the shell's side of the pipe and shares no code with the worker.
const SAVED_LIST: &str = "postings.saved.list";
const STORE: &str = "store";
const SAVED_PAGE: &str = "saved_postings.page";

fn greeted(domain: &str) -> (Child, ChildStdin, ChildStdout) {
    let (child, mut input, mut output) = spawn(&[domain]);
    ask(&mut input, &mut output, Envelope::new(Kind::Hello, 1));
    assert_eq!(ask(&mut input, &mut output, Envelope::new(Kind::Init, 2)).kind, Kind::Ready);
    (child, input, output)
}

fn list(id: u64, corr: Option<&str>) -> Envelope {
    Envelope {
        name: Some(SAVED_LIST.into()),
        corr: corr.map(str::to_owned),
        body: json!({ "limit": 2 }),
        ..Envelope::new(Kind::Request, id)
    }
}

#[test]
fn the_jobs_runtime_asks_the_broker_for_the_saved_postings_and_passes_the_page_on() {
    let (mut child, mut input, mut output) = greeted("--domain=jobs");

    // The worker's answer to the list is a question to the shell: the stored operation, by name, with the request's cause.
    let question = ask(&mut input, &mut output, list(3, Some("ep-41")));
    assert_eq!((question.kind, question.name.as_deref(), question.corr.as_deref()), (Kind::Request, Some(STORE), Some("ep-41")));
    assert_eq!(question.body, json!({ "operation": SAVED_PAGE, "params": { "limit": 2 } }));

    // This test is the broker: it answers with a page, and the worker answers the list with that page.
    let page = json!({ "postings": [{ "title": "T", "company": "C", "place": null, "saved_at": 5, "link": "https://example.test/1" }], "next": { "saved_at": 5, "row": 1 }, "total": 9 });
    let answer = ask(&mut input, &mut output, Envelope { body: page.clone(), ..Envelope::new(Kind::Response, question.id) });
    assert_eq!((answer.kind, answer.id), (Kind::Response, 3));
    assert_eq!(answer.body, page);

    // The broker's refusal is the list's refusal.
    let question = ask(&mut input, &mut output, list(4, None));
    assert_eq!(question.corr, None);
    let no = json!({ "code": "unrecorded", "retryable": false, "detail": "no recorded cause" });
    let answer = ask(&mut input, &mut output, Envelope { body: no.clone(), ..Envelope::new(Kind::Error, question.id) });
    assert_eq!((answer.kind, answer.id), (Kind::Error, 4));
    assert_eq!(answer.body, no);

    // A request the contract does not have asks the broker nothing.
    let other = ask(&mut input, &mut output, Envelope { name: Some("postings.delete".into()), ..Envelope::new(Kind::Request, 5) });
    assert_eq!((other.kind, other.id), (Kind::Error, 5));
    assert_eq!(other.body["code"], "unsupported");

    drop(input);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 0);
}

#[test]
fn a_cancel_while_the_broker_is_asked_ends_the_list_cancelled() {
    let (mut child, mut input, mut output) = greeted("--domain=jobs");
    let question = ask(&mut input, &mut output, list(3, Some("ep-41")));
    assert_eq!(question.name.as_deref(), Some(STORE));
    let cancelled = ask(&mut input, &mut output, Envelope { body: json!({ "id": 3 }), ..Envelope::new(Kind::Cancel, 4) });
    assert_eq!((cancelled.kind, cancelled.id), (Kind::Error, 3));
    assert_eq!(cancelled.body["code"], "cancelled");
    // The broker's late answer gets no frame back; the runtime still serves.
    write_frame(&mut input, &Envelope { body: json!({ "postings": [], "total": 0 }), ..Envelope::new(Kind::Response, question.id) }, MAX)
        .unwrap();
    let health = ask(&mut input, &mut output, Envelope { name: Some(HEALTH.into()), ..Envelope::new(Kind::Request, 5) });
    assert_eq!((health.kind, health.id), (Kind::Response, 5));
    drop(input);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 0);
}

#[test]
fn the_alpha_runtime_has_no_request_of_jobs() {
    let (mut child, mut input, mut output) = greeted("--domain=alpha");
    let answer = ask(&mut input, &mut output, list(3, Some("ep-41")));
    assert_eq!((answer.kind, answer.id), (Kind::Error, 3), "it asked the shell nothing");
    assert_eq!(answer.body["code"], "unsupported");
    drop(input);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 0);
}

#[test]
fn bad_arguments_end_it_with_two() {
    let (mut child, _input, _output) = spawn(&["--mode=shell"]);
    assert_eq!(exit_code(&mut child, Duration::from_secs(5)), 2);
}
