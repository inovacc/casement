//! Ported from the earlier application (`crates/lumi/src/https.rs`); only the import paths changed: the transport comes through the `lumi` entry crate here.
//! The HTTPS adapter behind `transport::Post` (L5, R-04.25, R-04.26): the one place bytes leave the machine.
//!
//! - `https://` only: an address that is not is refused before a socket is opened, whatever the flow checked earlier.
//! - TLS through rustls, the certificate validated against the operating system's trust store and the host name checked. The
//!   configuration has no member that turns validation off, and this module never builds one.
//! - No redirect is followed (a redirect would send the credential header to another address), no streaming (the whole body
//!   is read, capped), and the attempt's timeout is the one the transport hands in (`PostRequest::timeout`).
//! - The credential is read from the handle for the header and dropped with the request; it is never logged, and an error is
//!   reduced to the category `PostFailure` names before it leaves this module.

use lumi::transport::wire::{HttpReply, Method, Post, PostFailure, PostRequest};
use std::io::ErrorKind;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;

/// The largest response body read: a model round answers one JSON object.
const MAX_BODY: u64 = 8 * 1024 * 1024;

/// The real transport seam.
#[derive(Debug, Default)]
pub struct HttpsPost;

fn is_https(address: &str) -> bool {
    address.len() > 8 && address.as_bytes()[..8].eq_ignore_ascii_case(b"https://")
}

fn url_of(req: &PostRequest<'_>) -> String {
    let mut url = format!("{}{}", req.wire.address.trim_end_matches('/'), req.wire.path);
    for (i, (k, v)) in req.wire.query.iter().enumerate() {
        url.push(if i == 0 { '?' } else { '&' });
        url.push_str(&encode(k));
        url.push('=');
        url.push_str(&encode(v));
    }
    url
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What a `ureq` failure is, in the transport's four words (R-04.19: only `NotConnected` is retried).
pub(crate) fn failure_of(e: &ureq::Error) -> PostFailure {
    match e {
        ureq::Error::Timeout(_) => PostFailure::Timeout,
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => PostFailure::NotConnected,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => PostFailure::Tls,
        ureq::Error::Io(io) if io.kind() == ErrorKind::ConnectionRefused => PostFailure::NotConnected,
        ureq::Error::Io(io) if io.kind() == ErrorKind::TimedOut => PostFailure::Timeout,
        _ => PostFailure::Reset,
    }
}

fn agent(timeout: Duration) -> Agent {
    let tls = TlsConfig::builder().provider(TlsProvider::Rustls).root_certs(RootCerts::PlatformVerifier).build();
    let config = Agent::config_builder()
        .timeout_global(Some(timeout))
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .tls_config(tls)
        .build();
    Agent::new_with_config(config)
}

/// What a request to `path` is for, in the outbound collector's words (`outbound.rs`).
pub(crate) fn purpose_of(path: &str) -> String {
    let p = path.to_ascii_lowercase();
    let word = if p.contains(":generatecontent") || p.contains("/chat/completions") || p.contains("/messages") {
        "lumi.infer"
    } else if p.starts_with("/v1/run") {
        "lumi.decide"
    } else if p.starts_with("/v1/embeddings") {
        "lumi.embed"
    } else if p.starts_with("/v1/vector") {
        "lumi.index"
    } else if p.starts_with("/v1/usage") {
        "lumi.usage"
    } else {
        return format!("lumi{}", p.split('?').next().unwrap_or_default().replace('/', "."));
    };
    word.to_owned()
}

impl Post for HttpsPost {
    /// Sends, then hands the whole exchange to the outbound collector (`outbound.rs`), answered or not.
    fn post(&mut self, req: &PostRequest<'_>) -> Result<HttpReply, PostFailure> {
        let started = chrono::Utc::now();
        let clock = std::time::Instant::now();
        let answer = self.send(req);
        let mut headers: Vec<(String, String)> = req.wire.headers.clone();
        if let Some(name) = &req.wire.operation_id_header {
            headers.push((name.clone(), req.operation_id.to_owned()));
        }
        if let Some((name, prefix)) = &req.wire.credential_header {
            headers.push((name.clone(), prefix.clone()));
        }
        crate::outbound::record(&crate::outbound::Exchange {
            purpose: &purpose_of(&req.wire.path),
            method: match req.wire.method {
                Method::Post => "POST",
                Method::Get => "GET",
            },
            url: &url_of(req),
            headers,
            operation_id: Some(req.operation_id),
            request: req.body,
            started,
            elapsed: clock.elapsed(),
            status: answer.as_ref().ok().map(|r| r.status),
            response: answer.as_ref().ok().map(|r| r.body.as_slice()),
            failure: answer.as_ref().err().map(|f| format!("{f:?}")),
        });
        answer
    }
}

impl HttpsPost {
    fn send(&mut self, req: &PostRequest<'_>) -> Result<HttpReply, PostFailure> {
        // The flow refuses these at step 2; the adapter does not rely on it.
        if !is_https(&req.wire.address) || req.wire.check().is_err() {
            return Err(PostFailure::Tls);
        }
        let url = url_of(req);
        let agent = agent(req.timeout);

        let mut headers: Vec<(String, String)> = req.wire.headers.clone();
        if let Some(name) = &req.wire.operation_id_header {
            headers.push((name.clone(), req.operation_id.to_owned()));
        }
        if let Some((name, prefix)) = &req.wire.credential_header {
            let value = std::str::from_utf8(req.credential.expose()).map_err(|_| PostFailure::Reset)?;
            headers.push((name.clone(), format!("{prefix} {value}")));
        }

        let sent = match req.wire.method {
            Method::Post => {
                let mut b = agent.post(&url);
                for (k, v) in &headers {
                    b = b.header(k.as_str(), v.as_str());
                }
                b.send(req.body)
            }
            Method::Get => {
                let mut b = agent.get(&url);
                for (k, v) in &headers {
                    b = b.header(k.as_str(), v.as_str());
                }
                b.call()
            }
        };
        let mut resp = sent.map_err(|e| failure_of(&e))?;
        let status = resp.status().as_u16();
        let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_owned);
        let body = resp.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| failure_of(&e))?;
        Ok(HttpReply { status, body, retry_after })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumi::transport::wire::{CredentialHandle, Wire};
    use std::net::TcpListener;

    fn request<'a>(wire: &'a Wire, cred: &'a [u8], body: &'a [u8]) -> PostRequest<'a> {
        PostRequest {
            wire,
            credential: CredentialHandle::new(cred),
            operation_id: "op-test-0001",
            body,
            timeout: Duration::from_secs(2),
            row: None,
        }
    }

    #[test]
    fn each_path_is_named_for_the_collector() {
        assert_eq!(purpose_of("/v1/native/kb-media/models/kb-media:generateContent"), "lumi.infer");
        assert_eq!(purpose_of("/v1/run"), "lumi.decide");
        assert_eq!(purpose_of("/v1/embeddings"), "lumi.embed");
        assert_eq!(purpose_of("/v1/other/thing"), "lumi.v1.other.thing");
    }

    #[test]
    fn an_http_address_is_refused_before_any_socket_is_opened() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        listener.set_nonblocking(true).expect("non-blocking");
        let port = listener.local_addr().expect("addr").port();
        let wire = Wire::new(&format!("http://127.0.0.1:{port}"), "/v1/x");
        let out = HttpsPost.post(&request(&wire, b"made-up", b"{}"));
        assert_eq!(out.unwrap_err(), PostFailure::Tls);
        assert!(listener.accept().is_err(), "nothing connected to the plain-http port");
    }

    #[test]
    fn a_wire_that_switches_a_control_off_is_refused() {
        let mut wire = Wire::new("https://127.0.0.1:9", "/v1/x");
        wire.headers.push(("X-Firewall".into(), "off".into()));
        assert_eq!(HttpsPost.post(&request(&wire, b"made-up", b"{}")).unwrap_err(), PostFailure::Tls);
    }

    #[test]
    fn errors_reduce_to_the_transports_four_words() {
        assert_eq!(failure_of(&ureq::Error::HostNotFound), PostFailure::NotConnected);
        assert_eq!(failure_of(&ureq::Error::ConnectionFailed), PostFailure::NotConnected);
        assert_eq!(failure_of(&ureq::Error::Timeout(ureq::Timeout::Global)), PostFailure::Timeout);
        assert_eq!(failure_of(&ureq::Error::Tls("made up")), PostFailure::Tls);
        assert_eq!(failure_of(&ureq::Error::TooManyRedirects), PostFailure::Reset);
    }

    #[test]
    fn query_values_are_encoded() {
        let mut wire = Wire::new("https://example.test", "/p");
        wire.query.push(("a b".into(), "c&d".into()));
        assert_eq!(url_of(&request(&wire, b"", b"")), "https://example.test/p?a%20b=c%26d");
    }
}
