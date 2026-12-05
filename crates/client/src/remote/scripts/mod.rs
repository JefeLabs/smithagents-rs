//! External POSIX `/bin/sh` remote control scripts and sentinel framing helpers.

use std::fmt::Write as _;
use std::sync::LazyLock;

use super::ssh::Script;

/// Probe remote OS, architecture, daemon version, and running status.
pub const CHECK_SCRIPT: Script = Script::stdin(include_str!("check.sh"));
/// Inspect remote machine readiness (`check` + `tar` + `bin` + space + systemd + port + mounts).
pub const MACHINE_SCRIPT: Script = Script::stdin(include_str!("machine.sh"));
/// Discover tools matching `CommandFinder` rules (`tools_bootstrap.sh`).
pub const TOOLS_SCRIPT: Script = Script::stdin(include_str!("tools_bootstrap.sh"));
/// Verify an isolated SSH connection (`own_connection.sh`).
pub const OWN_CONNECTION_SCRIPT: Script = Script::stdin(include_str!("own_connection.sh"));
/// Start the remote daemon (`start.sh`).
pub const START_SCRIPT: Script = Script::stdin(include_str!("start.sh"));
/// Unpack a bundle tar stream into `<home>/bin.part` and verify (`copy_unpack.sh`).
pub const COPY_SCRIPT: Script = Script::stdin(include_str!("copy_unpack.sh"));
/// Atomically swap `<home>/bin.new` -> `<home>/bin` and start the daemon (`activate.sh`).
pub const ACTIVATE_SCRIPT: Script = Script::stdin(include_str!("activate.sh"));
/// Stop the remote daemon (`legacy_stop.sh`).
pub const STOP_SCRIPT: Script = Script::stdin(include_str!("legacy_stop.sh"));
/// Read the tail of the remote `daemon.log` (`legacy_log.sh`).
pub const LOG_SCRIPT: Script = Script::stdin(include_str!("legacy_log.sh"));

static COPY_UNPACK_COMMAND: LazyLock<String> = LazyLock::new(|| {
    COPY_SCRIPT
        .as_str()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
});

/// Single-line, single-quote-safe shell command collapsed from `copy_unpack.sh`
/// so stdin stays free to carry the binary tar stream.
pub fn copy_unpack_command() -> &'static str {
    &COPY_UNPACK_COMMAND
}

/// Generate a fresh random hex nonce for framing remote output (`BEGIN <nonce>` / `END <nonce>`).
pub fn new_nonce() -> String {
    let bytes: [u8; 16] = rand::random();
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Extract lines enclosed between `BEGIN <nonce>` and `END <nonce>`.
///
/// Any login-shell noise or MOTD before `BEGIN <nonce>` or after `END <nonce>`
/// is discarded.
pub fn extract_framed<'a>(stdout: &'a str, nonce: &str) -> Result<Vec<&'a str>, &'static str> {
    let begin = format!("BEGIN {nonce}");
    let end = format!("END {nonce}");
    let lines: Vec<&'a str> = stdout
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let Some(start) = lines.iter().rposition(|line| *line == begin) else {
        return Err("missing sentinel BEGIN frame");
    };
    let rest = &lines[start + 1..];
    let Some(rel_end) = rest.iter().position(|line| *line == end) else {
        return Err("missing sentinel END frame");
    };
    Ok(rest[..rel_end].to_vec())
}
