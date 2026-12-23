//! The confidentiality seam of the turn (L15, R-04.5): one verdict per outbound part, before anything leaves the machine. Ported from
//! the earlier application (`crates/lumi/src/seams.rs`, `HostTextSeam`).
//!
//! What differs from the earlier application: its seam scans with its own `detect` module over the shared `sieve` filter crate; here
//! the scan is the library's own `lumi::host::secret_filter::Filter`, with that crate as one of its rules (`secret_rules.rs`).
//! `redact_outbound` and `check_attachment` are the R-10.62 operations, and it is the same filter the composer uses (`lib.rs`,
//! `composer_screen`). The verdicts are the earlier application's: a text with a
//! finding is not passed but redacted with the library's fixed mark in the bytes that leave (the kinds are named, never a value); a
//! text with none passes; an attachment (a `Bytes` part) is refused, since nothing in this application attaches one; and a filter
//! that cannot run fails the seam (`transport.seam_unavailable`), so nothing leaves unchecked.

use lumi::host::secret_filter::Filter;
use lumi::transport::{Part, Payload, Seam, SeamFailure, SeamVerdict};

/// The seam over the application's one secret filter.
#[derive(Debug)]
pub struct FilterSeam {
    filter: Filter,
}

impl Default for FilterSeam {
    fn default() -> Self {
        Self { filter: crate::secret_rules::filter() }
    }
}

impl Seam for FilterSeam {
    fn judge(&mut self, parts: &[Part]) -> Result<Vec<SeamVerdict>, SeamFailure> {
        let mut verdicts = Vec::with_capacity(parts.len());
        for p in parts {
            verdicts.push(match &p.payload {
                Payload::Bytes(_) => SeamVerdict::refuse(&p.name),
                Payload::Text(text) => {
                    let redacted = self.filter.redact_outbound(text).map_err(|_| SeamFailure)?;
                    if redacted.kinds.is_empty() {
                        SeamVerdict::pass(&p.name)
                    } else {
                        let kinds: Vec<&str> = redacted.kinds.iter().map(|k| k.as_str()).collect();
                        SeamVerdict::redact(&p.name, &redacted.text, &kinds)
                    }
                }
            });
        }
        Ok(verdicts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Built at run time: no credential-shaped literal in the source (as `lib.rs` `composer_tests`).
    fn card() -> String {
        format!("4{}", "1".repeat(15))
    }

    #[test]
    fn clean_text_passes_and_an_attachment_is_refused() {
        let parts = [Part::text("message", "hello", &[]), Part::attachment("shot", b"x", &[])];
        let v = FilterSeam::default().judge(&parts).expect("answers");
        assert_eq!((v[0].verdict.as_str(), v[1].verdict.as_str()), ("pass", "refuse"));
    }

    #[test]
    fn a_finding_in_a_part_is_redacted_in_the_bytes_that_leave_and_never_passed() {
        let response = format!("{{\"result\": \"the page shows {} and ends\"}}", card());
        let parts = [Part::text("function_response:page_read", &response, &[])];
        let v = FilterSeam::default().judge(&parts).expect("answers");
        assert_eq!(v[0].verdict, "redact");
        let replacement = v[0].replacement.as_deref().expect("replacement");
        assert!(!replacement.contains(&card()), "the value must not leave");
    }
}
