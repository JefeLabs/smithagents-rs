//! The name of an agent's sandbox.

use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use sha2::{Digest, Sha256};
use smithagents_core::ids::AgentId;

use crate::sandbox::strands_box::profile::id12;

/// How many hex digits of the home's hash the name holds.
const HOME_DIGITS: usize = 6;

/// The agent's sandbox: `sa-<h6>-<id12>`, `<h6>` the first 6 hex digits of
/// the SHA-256 of the daemon's home path as bytes (so two daemons on one
/// machine never name one sandbox) and `<id12>` the first 12 hex digits of
/// the agent's id.
#[must_use]
pub fn sandbox_name(home: &Path, id: AgentId) -> String {
    let hash = Sha256::digest(home.as_os_str().as_bytes());
    let mut digits = String::with_capacity(HOME_DIGITS);
    for byte in hash.iter().take(HOME_DIGITS / 2) {
        // Writing to a string cannot fail.
        let _ = write!(digits, "{byte:02x}");
    }
    format!("sa-{digits}-{}", id12(id))
}

/// Whether `text` has the shape of a sandbox's name: `sa-`, 6 lowercase hex
/// digits, `-`, 12 lowercase hex digits.
#[must_use]
pub fn is_sandbox_name(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("sa-") else {
        return false;
    };
    let Some((home, id)) = rest.split_once('-') else {
        return false;
    };
    let hex = |part: &str, len: usize| {
        part.len() == len && part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    hex(home, HOME_DIGITS) && hex(id, 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn an_id() -> AgentId {
        "01234567-89ab-cdef-0123-456789abcdef"
            .parse()
            .unwrap_or_else(|e| panic!("not an id: {e}"))
    }

    #[test]
    fn a_sandbox_is_named_for_the_home_and_the_agent() {
        // The first 6 hex digits of the SHA-256 of the home's bytes, then the
        // agent id's first 12.
        assert_eq!(
            sandbox_name(Path::new("/path/to/home"), an_id()),
            "sa-b54ddc-0123456789ab"
        );
        // Another home, another name for the same agent.
        assert_ne!(
            sandbox_name(Path::new("/path/to/other"), an_id()),
            sandbox_name(Path::new("/path/to/home"), an_id())
        );
        assert!(is_sandbox_name(&sandbox_name(
            Path::new("/path/to/other"),
            an_id()
        )));
    }

    #[test]
    fn only_a_name_of_that_shape_is_a_sandbox_name() {
        assert!(is_sandbox_name("sa-b54ddc-0123456789ab"));
        for text in [
            "",
            "sa-b54ddc-0123456789a",
            "sa-b54ddc-0123456789abc",
            "sa-b54dd-0123456789ab",
            "sa-B54DDC-0123456789ab",
            "sa-b54ddc-0123456789AB",
            "sa-b54ddg-0123456789ab",
            "sb-b54ddc-0123456789ab",
            "sa-b54ddc_0123456789ab",
            " sa-b54ddc-0123456789ab",
            "sa-b54ddc-0123456789ab\n",
            "sa-b54ddc-0123456789ab/x",
        ] {
            assert!(!is_sandbox_name(text), "{text:?}");
        }
    }
}
