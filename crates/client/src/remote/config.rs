//! The values that describe a remote: where `ssh` goes, the daemon's home
//! there, and its HTTPS listener.
//!
//! Each value that reaches `ssh` or the remote shell is checked when it is
//! made, so it can never be read as an option of `ssh` (a destination and
//! its host part never start with `-`) or be read as anything but itself
//! inside the single quotes it travels in (a home has no single quote, no
//! backslash, no exclamation mark and no line break).

use std::net::IpAddr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The characters of a destination, and of an address with `@` too.
fn destination_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '@' | ':' | '%' | '[' | ']' | '-')
}

/// What cannot travel inside single quotes: a single quote ends them, a
/// backslash is an escape there for a `fish` login shell, an exclamation
/// mark is a history event there for `csh` and `tcsh` (`'[!0-9]'` is "0:
/// Event not found.", and nothing runs), a line break ends the command line
/// for `csh`, and a NUL cannot be passed in an argument at all. Without
/// these, POSIX shells, `csh`, `tcsh` and `fish` read the same word.
pub(super) const fn unquotable(c: char) -> bool {
    matches!(c, '\'' | '\\' | '!' | '\n' | '\r' | '\0')
}

/// Why a destination, a home or an address was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRemote {
    #[error("it is empty")]
    Empty,
    #[error("it has a character that is not allowed there")]
    Characters,
    #[error("it is too long")]
    TooLong,
    #[error("it is not an absolute path, nor one that starts with ~/")]
    NotAbsolute,
}

/// What the owner types after `ssh`: `user@host`, or a Host of their SSH
/// configuration. 1 to 255 of `A-Z a-z 0-9 . _ @ : % [ ] -`, not starting
/// with `-`. With an `@`, the user (before the last one) and the host (after
/// it) are not empty, and the host does not start with `-` either: an older
/// `ssh` puts it in the owner's `ProxyCommand` as `%h`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Destination(String);

impl Destination {
    pub fn parse(text: &str) -> Result<Self, InvalidRemote> {
        check_host(text, destination_char, 255)?;
        if let Some((user, host)) = text.rsplit_once('@') {
            if user.is_empty() || host.is_empty() || host.starts_with('-') {
                return Err(InvalidRemote::Characters);
            }
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Destination {
    type Error = InvalidRemote;

    fn try_from(text: String) -> Result<Self, InvalidRemote> {
        Self::parse(&text)
    }
}

impl From<Destination> for String {
    fn from(destination: Destination) -> Self {
        destination.0
    }
}

/// The daemon's home on the remote: absolute or starting with `~/` (which
/// the remote expands), at most 1024 characters, no single quote, no
/// backslash, no exclamation mark, no line break (nor a NUL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RemoteHome(String);

impl RemoteHome {
    pub fn parse(text: &str) -> Result<Self, InvalidRemote> {
        if text.is_empty() {
            return Err(InvalidRemote::Empty);
        }
        if text.chars().any(unquotable) {
            return Err(InvalidRemote::Characters);
        }
        if !(text.starts_with('/') || text.starts_with("~/")) {
            return Err(InvalidRemote::NotAbsolute);
        }
        if text.chars().count() > 1024 {
            return Err(InvalidRemote::TooLong);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RemoteHome {
    type Error = InvalidRemote;

    fn try_from(text: String) -> Result<Self, InvalidRemote> {
        Self::parse(&text)
    }
}

impl From<RemoteHome> for String {
    fn from(home: RemoteHome) -> Self {
        home.0
    }
}

/// A host name or an IP address, where this computer connects for HTTPS:
/// 1 to 255 of a destination's characters but `@`, not starting with `-`.
/// Square brackets are permitted only around a valid IPv6 literal (with an
/// optional non-empty `%zone`).
pub fn parse_address(text: &str) -> Result<String, InvalidRemote> {
    check_host(text, |c| c != '@' && destination_char(c), 255)?;
    if text.contains('[') || text.contains(']') {
        let inner = text
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or(InvalidRemote::Characters)?;
        if inner.contains(['[', ']']) {
            return Err(InvalidRemote::Characters);
        }
        let (addr, scope) = match inner.split_once('%') {
            Some((a, s)) => (a, Some(s)),
            None => (inner, None),
        };
        addr.parse::<std::net::Ipv6Addr>()
            .map_err(|_| InvalidRemote::Characters)?;
        if let Some(s) = scope {
            if s.is_empty() || s.contains('%') {
                return Err(InvalidRemote::Characters);
            }
        }
    }
    Ok(text.to_owned())
}

/// 1 to `max` characters, each `allowed`, the first not `-`.
fn check_host(text: &str, allowed: fn(char) -> bool, max: usize) -> Result<(), InvalidRemote> {
    if text.is_empty() {
        return Err(InvalidRemote::Empty);
    }
    if text.starts_with('-') || !text.chars().all(allowed) {
        return Err(InvalidRemote::Characters);
    }
    // ASCII only, by now: a byte is a character.
    if text.len() > max {
        return Err(InvalidRemote::TooLong);
    }
    Ok(())
}

/// The address the daemon's HTTPS listener binds on the remote. Port 0: the
/// system picks it (for tests; a runtime keeps 1 to 65535).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpsListen {
    pub ip: IpAddr,
    pub port: u16,
}

/// Everything the client needs to reach a daemon on another machine. It
/// holds no credential: the token and the fingerprint are read over SSH at
/// each connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteConfig {
    /// The `ssh` program to run. There is no default here: the app names it.
    pub ssh_program: PathBuf,
    pub destination: Destination,
    /// `-p`; None: SSH decides.
    pub ssh_port: Option<u16>,
    pub home: RemoteHome,
    /// None: always the port-forward; the daemon opens no network port.
    pub https: Option<HttpsListen>,
    /// Where this computer connects for HTTPS; None: `ssh -G`'s hostname.
    pub https_address: Option<String>,
}
