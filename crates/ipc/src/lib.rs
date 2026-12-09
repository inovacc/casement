//! The protocol between Casement's shell and a domain's runtime, version 1
//! (`docs/designs/platform-architecture.md`, "IPC, version 1"; ADR 0004).
//!
//! This crate holds the envelope and its frames, and the loop a runtime serves the shell with ([`runtime`]). A frame is
//! a 4-byte little-endian length followed by one JSON envelope. Nothing here opens a pipe or starts a thread: the
//! shell's supervisor and the worker's entry give the loop its two ends.

use std::io::{self, Read, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub mod runtime;

/// The JSON values of a frame's body, for the packages that build or read one and depend on this crate only.
pub use serde_json;

/// The protocol version both sides must hold. The shell and the worker ship together, so the rule of `hello` is
/// equality.
pub const PROTOCOL_VERSION: u32 = 1;

/// The largest frame either side takes unless it is told another: the default of the supervisor's settings, and what a
/// worker uses, since it reads its first frame before anything could tell it a number.
pub const DEFAULT_MAX_FRAME: u32 = 1024 * 1024;

/// How long a worker waits for the shell's `hello` when its command line names no other wait: the default of the
/// supervisor's settings.
pub const DEFAULT_HELLO_WAIT: Duration = Duration::from_secs(10);

/// What a frame is. `Chunk` and `Credit` are reserved for the first read too large for one frame; no side sends them
/// in version 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Hello,
    Init,
    Ready,
    Request,
    Response,
    Event,
    Progress,
    Cancel,
    Error,
    Heartbeat,
    Drain,
    Drained,
    Chunk,
    Credit,
}

/// One message. No field names the domain: the shell knows it from the pipe the frame arrived on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    /// The protocol version, [`PROTOCOL_VERSION`].
    pub v: u32,
    pub kind: Kind,
    /// Unique per sender. A response, an error and a cancel carry the id of the request they answer or name.
    pub id: u64,
    /// The episode, step or job that caused this message, issued by the shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corr: Option<String>,
    /// The command, event or stored operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A duration from receipt: the receiver stops work at it, the sender stops waiting at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub body: serde_json::Value,
}

impl Envelope {
    /// An envelope of this protocol version with no correlation, name, deadline or body.
    pub fn new(kind: Kind, id: u64) -> Self {
        Self { v: PROTOCOL_VERSION, kind, id, corr: None, name: None, deadline_ms: None, body: serde_json::Value::Null }
    }
}

/// The closed list of error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Unsupported,
    Unauthorized,
    Busy,
    Cancelled,
    Deadline,
    Invalid,
    NotFound,
    Conflict,
    Unrecorded,
    Disconnected,
    Internal,
}

/// The body of a frame of kind [`Kind::Error`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBody {
    pub code: Code,
    pub retryable: bool,
    pub detail: String,
}

/// Why a frame was not written or read.
#[derive(Debug)]
pub enum FrameError {
    /// The other end closed before the first byte of a frame: an orderly end, not a fault.
    Closed,
    /// The stream ended inside a frame.
    Truncated,
    /// The frame's length is over the maximum the caller allows. Nothing of it was read or written.
    TooLarge {
        len: u64,
        max: u32,
    },
    /// The bytes are not an envelope of this protocol (bad JSON, an unknown kind, an unknown field).
    Malformed(String),
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => write!(f, "the other end closed"),
            Self::Truncated => write!(f, "the stream ended inside a frame"),
            Self::TooLarge { len, max } => write!(f, "a frame of {len} bytes is over the maximum of {max}"),
            Self::Malformed(why) => write!(f, "not an envelope: {why}"),
            Self::Io(e) => write!(f, "input or output failed: {e}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Writes one frame. An envelope whose JSON is over `max` bytes is refused before anything is written.
pub fn write_frame(out: &mut impl Write, envelope: &Envelope, max: u32) -> Result<(), FrameError> {
    let json = serde_json::to_vec(envelope).map_err(|e| FrameError::Malformed(e.to_string()))?;
    if json.len() as u64 > u64::from(max) {
        return Err(FrameError::TooLarge { len: json.len() as u64, max });
    }
    // The check above bounds the length by a u32.
    out.write_all(&(json.len() as u32).to_le_bytes()).map_err(FrameError::Io)?;
    out.write_all(&json).map_err(FrameError::Io)?;
    out.flush().map_err(FrameError::Io)
}

/// Reads one frame. A length over `max` is refused before the body is read or any buffer of that size is made.
pub fn read_frame(input: &mut impl Read, max: u32) -> Result<Envelope, FrameError> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < len.len() {
        match input.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Err(FrameError::Closed),
            Ok(0) => return Err(FrameError::Truncated),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FrameError::Io(e)),
        }
    }
    let len = u32::from_le_bytes(len);
    if len > max {
        return Err(FrameError::TooLarge { len: u64::from(len), max });
    }
    let mut body = vec![0u8; len as usize];
    input.read_exact(&mut body).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => FrameError::Truncated,
        _ => FrameError::Io(e),
    })?;
    serde_json::from_slice(&body).map_err(|e| FrameError::Malformed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u32 = 64 * 1024;

    fn request() -> Envelope {
        Envelope {
            corr: Some("ep-1".into()),
            name: Some("health".into()),
            deadline_ms: Some(2_000),
            body: serde_json::json!({ "probe": true }),
            ..Envelope::new(Kind::Request, 7)
        }
    }

    fn framed(json: &str) -> Vec<u8> {
        let mut bytes = (json.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(json.as_bytes());
        bytes
    }

    #[test]
    fn a_frame_written_is_the_frame_read() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &request(), MAX).unwrap();
        write_frame(&mut wire, &Envelope::new(Kind::Heartbeat, 8), MAX).unwrap();
        let mut input = wire.as_slice();
        assert_eq!(read_frame(&mut input, MAX).unwrap(), request());
        assert_eq!(read_frame(&mut input, MAX).unwrap(), Envelope::new(Kind::Heartbeat, 8));
        assert!(matches!(read_frame(&mut input, MAX), Err(FrameError::Closed)));
    }

    #[test]
    fn the_length_is_four_bytes_little_endian_and_the_kind_is_a_lower_case_word() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Envelope::new(Kind::Hello, 1), MAX).unwrap();
        let json = br#"{"v":1,"kind":"hello","id":1}"#;
        assert_eq!(&wire[..4], &(json.len() as u32).to_le_bytes());
        assert_eq!(&wire[4..], json);
    }

    #[test]
    fn a_frame_over_the_maximum_is_refused_on_both_sides() {
        let mut wire = Vec::new();
        let big = Envelope { body: serde_json::json!("x".repeat(200)), ..Envelope::new(Kind::Response, 1) };
        assert!(matches!(write_frame(&mut wire, &big, 100), Err(FrameError::TooLarge { max: 100, .. })));
        assert!(wire.is_empty(), "nothing of a refused frame is written");

        // A length of 4 GiB less one, with no body behind it: refused on the length alone.
        let mut input: &[u8] = &u32::MAX.to_le_bytes();
        assert!(matches!(read_frame(&mut input, MAX), Err(FrameError::TooLarge { len, max: MAX }) if len == u64::from(u32::MAX)));
    }

    #[test]
    fn a_stream_that_ends_inside_a_frame_is_truncated() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &request(), MAX).unwrap();
        let mut in_the_body = &wire[..wire.len() - 1];
        assert!(matches!(read_frame(&mut in_the_body, MAX), Err(FrameError::Truncated)));
        let mut in_the_length = &wire[..2];
        assert!(matches!(read_frame(&mut in_the_length, MAX), Err(FrameError::Truncated)));
    }

    #[test]
    fn an_unknown_kind_or_field_is_malformed() {
        let mut unknown_kind = framed(r#"{"v":1,"kind":"shout","id":1}"#);
        assert!(matches!(read_frame(&mut unknown_kind.as_slice(), MAX), Err(FrameError::Malformed(_))));
        unknown_kind = framed(r#"{"v":1,"kind":"hello","id":1,"context":"alpha"}"#);
        assert!(matches!(read_frame(&mut unknown_kind.as_slice(), MAX), Err(FrameError::Malformed(_))));
    }

    #[test]
    fn an_error_body_carries_a_code_of_the_closed_list() {
        let body = ErrorBody { code: Code::NotFound, retryable: false, detail: "no such operation".into() };
        let json = serde_json::to_string(&body).unwrap();
        assert_eq!(json, r#"{"code":"not_found","retryable":false,"detail":"no such operation"}"#);
        assert_eq!(serde_json::from_str::<ErrorBody>(&json).unwrap(), body);
        assert!(serde_json::from_str::<ErrorBody>(r#"{"code":"tired","retryable":false,"detail":""}"#).is_err());
    }
}
