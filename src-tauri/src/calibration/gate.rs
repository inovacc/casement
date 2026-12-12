//! The loopback gate of the calibration lab: the one origin a browser may be pointed at while the lab runs, and nothing else
//! on the loopback or the private network.
//!
//! Ported from a host application's calibration lab (its gateway's `calibrate_gate.rs`, whole, with its test).
//! Deviations, named:
//! - renamed: the source's doc comment named the host's routing exception and its service; this one names the lab. The code
//!   (the static, the three functions, the test and its rows) is unchanged.
//! - in the source the host's service sets the port when its child process answers and its gateway reads it to decide which
//!   sessions may target loopback. This example has no gateway: `mod.rs` sets the port when the lab is listening and clears
//!   it when it stops, and [`allows_origin`] is kept as the pure comparison a host would call. Nothing in this example
//!   calls [`allows_origin`] or [`running_port`] yet, so both are `allow(dead_code)`.
//!
//! The port is set only by the lab's owner (`mod.rs`); nothing a page sends can set it, and [`allows_origin`] compares the whole
//! origin (scheme, host, port) against it.

use std::sync::atomic::{AtomicU16, Ordering};

/// `0` = the lab is not running.
static RUNNING_PORT: AtomicU16 = AtomicU16::new(0);

/// Record the port the lab listens on, or clear it with `None`. Called only by the lab's owner.
pub fn set_running_port(port: Option<u16>) {
    RUNNING_PORT.store(port.unwrap_or(0), Ordering::SeqCst);
}

/// The port the lab currently listens on, if any.
#[allow(dead_code)]
pub fn running_port() -> Option<u16> {
    match RUNNING_PORT.load(Ordering::SeqCst) {
        0 => None,
        p => Some(p),
    }
}

/// Whether `origin` (`scheme://authority`, lower-cased) is the lab origin for `port`: plain `http` on `127.0.0.1` or
/// `localhost` at exactly that port. `None` (nothing running) allows nothing.
#[allow(dead_code)]
pub fn allows_origin(origin: &str, port: Option<u16>) -> bool {
    let Some(port) = port else {
        return false;
    };
    origin.eq_ignore_ascii_case(&format!("http://127.0.0.1:{port}"))
        || origin.eq_ignore_ascii_case(&format!("http://localhost:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Falsification: make `allows_origin` ignore the port, or accept `None`, and the rows below
    // for another port / nothing running fail.
    #[test]
    fn only_the_running_port_on_the_two_loopback_names_is_allowed() {
        let p = Some(8530);
        assert!(allows_origin("http://127.0.0.1:8530", p));
        assert!(allows_origin("http://localhost:8530", p));
        assert!(allows_origin("HTTP://LOCALHOST:8530", p));
        for refused in [
            "http://127.0.0.1:8531",
            "http://127.0.0.1",
            "http://127.0.0.1:85300",
            "https://127.0.0.1:8530",
            "http://[::1]:8530",
            "http://10.0.0.5:8530",
            "http://127.0.0.1.evil.net:8530",
            "http://127.0.0.2:8530",
            "http://localhost.localdomain:8530",
        ] {
            assert!(!allows_origin(refused, p), "{refused}");
        }
        assert!(!allows_origin("http://127.0.0.1:8530", None));
    }
}
