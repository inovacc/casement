//! The runtime's side of the protocol: one loop that reads frames from the shell and answers them
//! (`docs/designs/platform-architecture.md`, "IPC, version 1", "Life of a runtime").
//!
//! The loop runs on the calling thread and starts none. It answers `hello`, `init`, `heartbeat`, `drain` and the
//! request `health` itself; every other request goes to the domain's [`Handler`].

use std::io::{Read, Write};
use std::time::Instant;

use serde_json::{json, Value};

use crate::{read_frame, write_frame, Code, Envelope, ErrorBody, FrameError, Kind, PROTOCOL_VERSION};

/// The one request every runtime answers without its domain: `{domain, pid, uptime_ms}`.
pub const HEALTH: &str = "health";

/// A development request, body `{mib}`: the runtime takes and keeps that much memory, so its memory limit can be seen
/// to act. A runtime answers it only when it was started with `--allow-debug`, which the shell passes in a debug build.
pub const DEBUG_ALLOCATE: &str = "debug.allocate";

/// How the loop ended.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The shell asked for a drain and `drained` was sent.
    Drained,
    /// The shell closed the pipe, or died: an orderly end.
    Closed,
    /// The first frame was not a `hello` of this protocol version. The reason was sent as an error.
    Refused(String),
}

/// What a runtime asks the shell for a stored operation of its own domain with. The request's body is
/// `{operation, params}`; the shell's broker runs it and refuses anything else.
pub const STORE: &str = "store";

/// What a runtime asks the shell for a page with (slice P5a): the address and the title of the page open in a tab of
/// one of its own domain's applications. The request's body is `{}` or `{application}`; the shell's page host is the
/// only code that touches the webview, and the answer is `{url, title}`.
pub const PAGE: &str = "page";

/// What a runtime asks the shell to run a pack's script with (slice P5b-1): one script of a pack one of its own
/// domain's applications names, in the page that application has open. The request's body is `{pack, script}` or
/// `{pack, script, application}`; the shell's pack host holds the script's text and is the only code that evaluates
/// it, and the answer is `{pack, version, script, output, value}`. A runtime never sends a script's text.
pub const SCRIPT: &str = "script";

/// What a handler asks the shell with while it serves one request. The question carries the `corr` of the request
/// being served, which is what lets the shell tie it to a recorded cause.
pub trait Shell {
    /// Sends `name` with `body` to the shell and waits for its answer. While it waits a heartbeat is answered, another
    /// request is refused `busy`, and a `cancel` of the request being served ends the wait with `cancelled`.
    fn ask(&mut self, name: &str, body: Value) -> Result<Value, ErrorBody>;
}

/// What a domain gives the loop.
pub trait Handler {
    /// Called once, when the shell's `hello` was accepted.
    fn greeted(&mut self) {}

    /// A request other than [`HEALTH`]. A domain that has none answers `unsupported`.
    fn request(&mut self, name: &str, _body: &Value) -> Result<Value, ErrorBody> {
        Err(ErrorBody { code: Code::Unsupported, retryable: false, detail: format!("no request named `{name}`") })
    }

    /// The same request, for a handler that asks the shell while it serves it. A handler that asks nothing leaves this
    /// as it is.
    fn request_with(&mut self, name: &str, body: &Value, _shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
        self.request(name, body)
    }
}

fn refused(code: Code, retryable: bool, detail: impl Into<String>) -> ErrorBody {
    ErrorBody { code, retryable, detail: detail.into() }
}

/// The loop's side of [`Shell`], alive for one request.
struct Asking<'a, R: Read, W: Write> {
    input: &'a mut R,
    output: &'a mut W,
    max_frame: u32,
    /// The id of the request being served: what a `cancel` names in its body, `{id}`.
    serving: u64,
    corr: Option<String>,
    /// When the request being served must stop.
    until: Option<Instant>,
    /// The ids of this runtime's own frames.
    next_id: &'a mut u64,
    cancelled: bool,
    /// The id of a `drain` read while waiting: answered when the request being served has its answer.
    drain: Option<u64>,
    /// The shell closed the pipe while this waited.
    closed: bool,
    /// A frame could not be read or written while this waited; the loop ends with it.
    failed: Option<FrameError>,
}

impl<R: Read, W: Write> Asking<'_, R, W> {
    fn write(&mut self, frame: &Envelope) -> Result<(), ErrorBody> {
        write_frame(self.output, frame, self.max_frame).map_err(|e| {
            self.failed = Some(e);
            refused(Code::Disconnected, true, "the shell could not be written to")
        })
    }
}

impl<R: Read, W: Write> Shell for Asking<'_, R, W> {
    fn ask(&mut self, name: &str, body: Value) -> Result<Value, ErrorBody> {
        if self.cancelled {
            return Err(refused(Code::Cancelled, false, "the request was cancelled"));
        }
        if self.closed || self.failed.is_some() || self.drain.is_some() {
            return Err(refused(Code::Disconnected, true, "the shell is not listening any more"));
        }
        if self.until.is_some_and(|until| Instant::now() >= until) {
            return Err(refused(Code::Deadline, true, "the request's deadline passed before the shell was asked"));
        }
        let id = *self.next_id;
        *self.next_id += 1;
        let asked = Envelope { corr: self.corr.clone(), name: Some(name.to_owned()), body, ..Envelope::new(Kind::Request, id) };
        self.write(&asked)?;
        loop {
            let frame = match read_frame(self.input, self.max_frame) {
                Ok(frame) => frame,
                Err(FrameError::Closed) => {
                    self.closed = true;
                    return Err(refused(Code::Disconnected, true, "the shell closed the pipe before it answered"));
                }
                Err(e) => {
                    self.failed = Some(e);
                    return Err(refused(Code::Disconnected, true, "the shell's answer could not be read"));
                }
            };
            match frame.kind {
                Kind::Response if frame.id == id => return Ok(frame.body),
                Kind::Error if frame.id == id => {
                    return Err(serde_json::from_value(frame.body)
                        .unwrap_or_else(|_| refused(Code::Internal, false, "the shell's refusal could not be read")));
                }
                Kind::Heartbeat => self.write(&Envelope::new(Kind::Heartbeat, frame.id))?,
                Kind::Cancel if frame.body["id"].as_u64() == Some(self.serving) => {
                    self.cancelled = true;
                    return Err(refused(Code::Cancelled, false, "the request was cancelled"));
                }
                Kind::Cancel => self.write(&error(&frame, Code::NotFound, "no such request is in flight".into()))?,
                // One request at a time: this runtime's bound of requests in flight.
                Kind::Request => {
                    let busy =
                        serde_json::to_value(refused(Code::Busy, true, "this runtime serves one request at a time")).unwrap_or(Value::Null);
                    self.write(&Envelope { body: busy, ..Envelope::new(Kind::Error, frame.id) })?;
                }
                Kind::Drain => {
                    self.drain = Some(frame.id);
                    return Err(refused(Code::Disconnected, true, "the shell asked this runtime to drain"));
                }
                // An answer to a question this runtime stopped waiting for, or a frame it has no use for.
                _ => {}
            }
        }
    }
}

/// A domain with no request of its own.
pub struct NoRequests;

impl Handler for NoRequests {}

fn error(to: &Envelope, code: Code, detail: String) -> Envelope {
    let body = serde_json::to_value(ErrorBody { code, retryable: false, detail }).unwrap_or(Value::Null);
    Envelope { body, ..Envelope::new(Kind::Error, to.id) }
}

/// Serves the shell until it drains this runtime or closes the pipe. Every answer carries the id of the frame it
/// answers. A frame that cannot be read (too large, cut, not an envelope) ends the loop with that error.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    domain: &str,
    max_frame: u32,
    handler: &mut dyn Handler,
) -> Result<End, FrameError> {
    let started = Instant::now();
    let mut greeted = false;
    // The ids of the frames this runtime sends of its own accord: unique per sender.
    let mut next_id = 1u64;
    loop {
        let frame = match read_frame(input, max_frame) {
            Ok(frame) => frame,
            Err(FrameError::Closed) => return Ok(End::Closed),
            Err(e) => return Err(e),
        };
        if frame.v != PROTOCOL_VERSION {
            let why = format!("protocol version {} was sent; this runtime speaks {PROTOCOL_VERSION}", frame.v);
            write_frame(output, &error(&frame, Code::Unsupported, why.clone()), max_frame)?;
            if !greeted {
                return Ok(End::Refused(why));
            }
            continue;
        }
        if !greeted {
            if frame.kind != Kind::Hello {
                let why = "the first frame must be hello".to_owned();
                write_frame(output, &error(&frame, Code::Invalid, why.clone()), max_frame)?;
                return Ok(End::Refused(why));
            }
            greeted = true;
            handler.greeted();
            let body = json!({ "protocol": PROTOCOL_VERSION, "domain": domain, "pid": std::process::id() });
            write_frame(output, &Envelope { body, ..Envelope::new(Kind::Hello, frame.id) }, max_frame)?;
            continue;
        }
        let answer = match frame.kind {
            Kind::Init => Envelope::new(Kind::Ready, frame.id),
            Kind::Heartbeat => Envelope::new(Kind::Heartbeat, frame.id),
            Kind::Drain => {
                write_frame(output, &Envelope::new(Kind::Drained, frame.id), max_frame)?;
                return Ok(End::Drained);
            }
            Kind::Request => match frame.name.as_deref() {
                Some(HEALTH) => {
                    let body = json!({ "domain": domain, "pid": std::process::id(), "uptime_ms": started.elapsed().as_millis() as u64 });
                    Envelope { body, ..Envelope::new(Kind::Response, frame.id) }
                }
                Some(name) => {
                    let mut shell = Asking {
                        input: &mut *input,
                        output: &mut *output,
                        max_frame,
                        serving: frame.id,
                        corr: frame.corr.clone(),
                        until: frame.deadline_ms.map(|ms| Instant::now() + std::time::Duration::from_millis(ms)),
                        next_id: &mut next_id,
                        cancelled: false,
                        drain: None,
                        closed: false,
                        failed: None,
                    };
                    let outcome = handler.request_with(name, &frame.body, &mut shell);
                    let (cancelled, drain, closed, failed) = (shell.cancelled, shell.drain, shell.closed, shell.failed);
                    if let Some(e) = failed {
                        return Err(e);
                    }
                    if closed {
                        return Ok(End::Closed);
                    }
                    // A cancelled request is answered `cancelled` whatever its handler made of the refusal.
                    let outcome = if cancelled { Err(refused(Code::Cancelled, false, "the request was cancelled")) } else { outcome };
                    let answer = match outcome {
                        Ok(body) => Envelope { body, ..Envelope::new(Kind::Response, frame.id) },
                        Err(e) => Envelope { body: serde_json::to_value(e).unwrap_or(Value::Null), ..Envelope::new(Kind::Error, frame.id) },
                    };
                    if let Some(drain) = drain {
                        write_frame(output, &answer, max_frame)?;
                        write_frame(output, &Envelope::new(Kind::Drained, drain), max_frame)?;
                        return Ok(End::Drained);
                    }
                    answer
                }
                None => error(&frame, Code::Invalid, "a request needs a name".into()),
            },
            // Requests are served one at a time, so none is in flight when a cancel is read here.
            Kind::Cancel => error(&frame, Code::NotFound, "no request is in flight".into()),
            // The shell's answer to a question this runtime stopped waiting for (a cancel, a drain): nothing to say.
            Kind::Response | Kind::Error => continue,
            Kind::Hello => error(&frame, Code::Invalid, "hello was already answered".into()),
            other => error(&frame, Code::Unsupported, format!("a runtime does not take a frame of kind {other:?}")),
        };
        write_frame(output, &answer, max_frame)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u32 = 64 * 1024;

    fn wire(frames: &[Envelope]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for frame in frames {
            write_frame(&mut bytes, frame, MAX).unwrap();
        }
        bytes
    }

    fn request(id: u64, name: &str) -> Envelope {
        Envelope { name: Some(name.into()), ..Envelope::new(Kind::Request, id) }
    }

    /// Runs the loop over `frames` and returns how it ended with every frame it wrote.
    fn run(frames: &[Envelope], handler: &mut dyn Handler) -> (Result<End, FrameError>, Vec<Envelope>) {
        let input = wire(frames);
        let mut output = Vec::new();
        let end = serve(&mut input.as_slice(), &mut output, "alpha", MAX, handler);
        let mut written = Vec::new();
        let mut rest = output.as_slice();
        while let Ok(frame) = read_frame(&mut rest, MAX) {
            written.push(frame);
        }
        (end, written)
    }

    fn code(frame: &Envelope) -> Code {
        assert_eq!(frame.kind, Kind::Error, "{frame:?}");
        serde_json::from_value::<ErrorBody>(frame.body.clone()).unwrap().code
    }

    struct Counting(u32);
    impl Handler for Counting {
        fn greeted(&mut self) {
            self.0 += 1;
        }
    }

    #[test]
    fn hello_is_answered_with_the_domain_and_the_handler_is_told_once() {
        let mut handler = Counting(0);
        let (end, out) = run(&[Envelope::new(Kind::Hello, 1)], &mut handler);
        assert_eq!(end.unwrap(), End::Closed);
        assert_eq!(handler.0, 1);
        assert_eq!((out[0].kind, out[0].id), (Kind::Hello, 1));
        assert_eq!(out[0].body["protocol"], PROTOCOL_VERSION);
        assert_eq!(out[0].body["domain"], "alpha");
        assert_eq!(out[0].body["pid"], std::process::id());
    }

    #[test]
    fn a_hello_of_another_version_is_refused_with_an_error() {
        let other = Envelope { v: PROTOCOL_VERSION + 1, ..Envelope::new(Kind::Hello, 1) };
        let mut handler = Counting(0);
        let (end, out) = run(&[other, Envelope::new(Kind::Init, 2)], &mut handler);
        assert!(matches!(end.unwrap(), End::Refused(_)));
        assert_eq!(handler.0, 0, "a refused hello greets nobody");
        assert_eq!(out.len(), 1, "nothing after the refusal is answered");
        assert_eq!(code(&out[0]), Code::Unsupported);
    }

    #[test]
    fn a_first_frame_that_is_not_hello_is_refused() {
        let (end, out) = run(&[Envelope::new(Kind::Init, 1)], &mut NoRequests);
        assert!(matches!(end.unwrap(), End::Refused(_)));
        assert_eq!(code(&out[0]), Code::Invalid);
    }

    #[test]
    fn init_is_answered_ready_and_a_heartbeat_with_a_heartbeat() {
        let (_, out) =
            run(&[Envelope::new(Kind::Hello, 1), Envelope::new(Kind::Init, 2), Envelope::new(Kind::Heartbeat, 3)], &mut NoRequests);
        assert_eq!((out[1].kind, out[1].id), (Kind::Ready, 2));
        assert_eq!((out[2].kind, out[2].id), (Kind::Heartbeat, 3));
    }

    #[test]
    fn health_answers_domain_pid_and_uptime() {
        let (_, out) = run(&[Envelope::new(Kind::Hello, 1), request(2, HEALTH)], &mut NoRequests);
        assert_eq!((out[1].kind, out[1].id), (Kind::Response, 2));
        assert_eq!(out[1].body["domain"], "alpha");
        assert_eq!(out[1].body["pid"], std::process::id());
        assert!(out[1].body["uptime_ms"].is_u64());
    }

    #[test]
    fn any_other_request_is_unsupported_until_a_domain_takes_it() {
        let (_, out) = run(&[Envelope::new(Kind::Hello, 1), request(2, "postings.list")], &mut NoRequests);
        assert_eq!(out[1].id, 2);
        assert_eq!(code(&out[1]), Code::Unsupported);

        struct Echo;
        impl Handler for Echo {
            fn request(&mut self, name: &str, body: &Value) -> Result<Value, ErrorBody> {
                Ok(json!({ "name": name, "body": body }))
            }
        }
        let asked = Envelope { body: json!(7), ..request(3, "echo") };
        let (_, out) = run(&[Envelope::new(Kind::Hello, 1), asked], &mut Echo);
        assert_eq!(out[1].kind, Kind::Response);
        assert_eq!(out[1].body, json!({ "name": "echo", "body": 7 }));
    }

    #[test]
    fn drain_is_answered_drained_and_ends_the_loop() {
        let (end, out) = run(&[Envelope::new(Kind::Hello, 1), Envelope::new(Kind::Drain, 2), request(3, HEALTH)], &mut NoRequests);
        assert_eq!(end.unwrap(), End::Drained);
        assert_eq!(out.len(), 2, "nothing after the drain is read");
        assert_eq!((out[1].kind, out[1].id), (Kind::Drained, 2));
    }

    #[test]
    fn the_end_of_input_is_an_orderly_end() {
        let (end, out) = run(&[], &mut NoRequests);
        assert_eq!(end.unwrap(), End::Closed);
        assert!(out.is_empty());
        let (end, _) = run(&[Envelope::new(Kind::Hello, 1), Envelope::new(Kind::Init, 2)], &mut NoRequests);
        assert_eq!(end.unwrap(), End::Closed);
    }

    #[test]
    fn a_frame_cut_short_ends_the_loop_with_the_error() {
        let mut input = wire(&[Envelope::new(Kind::Hello, 1), Envelope::new(Kind::Init, 2)]);
        input.pop();
        let mut output = Vec::new();
        let end = serve(&mut input.as_slice(), &mut output, "alpha", MAX, &mut NoRequests);
        assert!(matches!(end, Err(FrameError::Truncated)));
    }

    /// A handler that asks the shell for one stored operation and hands back what it was given.
    struct Asks;
    impl Handler for Asks {
        fn request_with(&mut self, name: &str, _body: &Value, shell: &mut dyn Shell) -> Result<Value, ErrorBody> {
            shell.ask(STORE, json!({ "operation": name }))
        }
    }

    fn caused(id: u64, corr: &str) -> Envelope {
        Envelope { corr: Some(corr.into()), ..request(id, "list") }
    }

    fn answer(id: u64, body: Value) -> Envelope {
        Envelope { body, ..Envelope::new(Kind::Response, id) }
    }

    #[test]
    fn a_handler_asks_the_shell_with_the_request_s_cause_and_gets_its_answer() {
        let (end, out) = run(&[Envelope::new(Kind::Hello, 1), caused(2, "ep-7"), answer(1, json!({ "rows": 3 }))], &mut Asks);
        assert_eq!(end.unwrap(), End::Closed);
        assert_eq!((out[1].kind, out[1].id, out[1].name.as_deref(), out[1].corr.as_deref()), (Kind::Request, 1, Some(STORE), Some("ep-7")));
        assert_eq!(out[1].body, json!({ "operation": "list" }));
        assert_eq!((out[2].kind, out[2].id), (Kind::Response, 2));
        assert_eq!(out[2].body, json!({ "rows": 3 }));
    }

    #[test]
    fn the_shell_s_refusal_is_the_handler_s_error_and_a_second_question_has_a_new_id() {
        let refusal =
            Envelope { body: serde_json::to_value(refused(Code::Unrecorded, false, "no cause")).unwrap(), ..Envelope::new(Kind::Error, 1) };
        let (_, out) =
            run(&[Envelope::new(Kind::Hello, 1), request(2, "list"), refusal, caused(3, "ep-8"), answer(2, json!(1))], &mut Asks);
        assert_eq!(out[1].corr, None, "a request with no cause is passed on with none");
        assert_eq!(out[2].id, 2);
        assert_eq!(code(&out[2]), Code::Unrecorded);
        assert_eq!((out[3].kind, out[3].id), (Kind::Request, 2));
        assert_eq!((out[4].kind, out[4].id), (Kind::Response, 3));
    }

    #[test]
    fn a_cancel_while_the_shell_is_asked_ends_the_request_cancelled_and_the_late_answer_is_dropped() {
        let cancel = Envelope { body: json!({ "id": 2 }), ..Envelope::new(Kind::Cancel, 9) };
        let (end, out) =
            run(&[Envelope::new(Kind::Hello, 1), caused(2, "ep-7"), cancel, answer(1, json!("late")), request(3, HEALTH)], &mut Asks);
        assert_eq!(end.unwrap(), End::Closed);
        assert_eq!(out.len(), 4, "{out:?}");
        assert_eq!(out[2].id, 2);
        assert_eq!(code(&out[2]), Code::Cancelled);
        assert_eq!((out[3].kind, out[3].id), (Kind::Response, 3), "the late answer got no frame back");
    }

    #[test]
    fn a_cancel_of_another_request_is_not_found_and_the_wait_goes_on() {
        let other = Envelope { body: json!({ "id": 77 }), ..Envelope::new(Kind::Cancel, 9) };
        let (_, out) = run(&[Envelope::new(Kind::Hello, 1), caused(2, "ep-7"), other, answer(1, json!("kept"))], &mut Asks);
        assert_eq!(out[2].id, 9);
        assert_eq!(code(&out[2]), Code::NotFound);
        assert_eq!((out[3].kind, out[3].id, &out[3].body), (Kind::Response, 2, &json!("kept")));
    }

    #[test]
    fn while_the_shell_is_asked_a_heartbeat_is_answered_and_a_second_request_is_busy() {
        let frames = [
            Envelope::new(Kind::Hello, 1),
            caused(2, "ep-7"),
            Envelope::new(Kind::Heartbeat, 3),
            request(4, "list"),
            answer(1, json!("done")),
        ];
        let (_, out) = run(&frames, &mut Asks);
        assert_eq!((out[2].kind, out[2].id), (Kind::Heartbeat, 3));
        assert_eq!(out[3].id, 4);
        assert_eq!(code(&out[3]), Code::Busy);
        assert!(serde_json::from_value::<ErrorBody>(out[3].body.clone()).unwrap().retryable);
        assert_eq!((out[4].kind, out[4].id), (Kind::Response, 2));
    }

    #[test]
    fn a_drain_while_the_shell_is_asked_fails_the_request_as_retryable_and_then_drains() {
        let (end, out) =
            run(&[Envelope::new(Kind::Hello, 1), caused(2, "ep-7"), Envelope::new(Kind::Drain, 5), request(6, HEALTH)], &mut Asks);
        assert_eq!(end.unwrap(), End::Drained);
        assert_eq!(out.len(), 4);
        assert_eq!(out[2].id, 2);
        let body: ErrorBody = serde_json::from_value(out[2].body.clone()).unwrap();
        assert_eq!((body.code, body.retryable), (Code::Disconnected, true));
        assert_eq!((out[3].kind, out[3].id), (Kind::Drained, 5));
    }

    #[test]
    fn a_pipe_closed_while_the_shell_is_asked_is_an_orderly_end() {
        let (end, out) = run(&[Envelope::new(Kind::Hello, 1), caused(2, "ep-7")], &mut Asks);
        assert_eq!(end.unwrap(), End::Closed);
        assert_eq!(out.len(), 2, "the question was written and nothing after it");
    }

    #[test]
    fn a_request_past_its_deadline_does_not_ask_the_shell() {
        let late = Envelope { deadline_ms: Some(0), ..caused(2, "ep-7") };
        let (_, out) = run(&[Envelope::new(Kind::Hello, 1), late], &mut Asks);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].id, 2);
        assert_eq!(code(&out[1]), Code::Deadline);
    }
}
