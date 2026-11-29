//! Daemon discovery: the lockfile that tells clients how to reach it.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the lockfile says of the running daemon. Its `Debug` prints
/// `token: "<redacted>"` (see [`DaemonToken`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaemonInfo {
    pub pid: u32,
    pub port: u16,
    pub token: DaemonToken,
    pub version: String,
}

/// The secret a client proves itself to the daemon with.
///
/// Its `Debug` prints `"<redacted>"` and it has no `Display`, so a log line,
/// an error or a panic message cannot carry it by accident, whatever struct
/// or tuple holds it. The only way to its text is [`DaemonToken::expose`].
/// On the wire and in the lockfile it is the plain string.
///
/// `==` is not constant-time: it is for a client telling its own tokens
/// apart. The daemon checks a request's token with a constant-time compare.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DaemonToken(String);

impl DaemonToken {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// The secret itself: for the `Authorization` header and for the page a
    /// tab boots with. Never for a log or a message.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DaemonToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"<redacted>\"")
    }
}

impl From<String> for DaemonToken {
    fn from(secret: String) -> Self {
        Self(secret)
    }
}

impl From<&str> for DaemonToken {
    fn from(secret: &str) -> Self {
        Self(secret.to_owned())
    }
}

/// The version and protocol a daemon build says with `smithagentsd
/// --version`: one line, `smithagentsd <version> protocol <n>`. A client
/// reads it before it reaches the daemon at all, to know whether that build
/// is one it can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonVersion {
    pub version: String,
    pub protocol: u32,
}

impl DaemonVersion {
    /// [`crate::VERSION`] and [`crate::PROTOCOL`].
    pub fn this_build() -> Self {
        Self {
            version: crate::VERSION.to_owned(),
            protocol: crate::PROTOCOL,
        }
    }

    /// `smithagentsd <version> protocol <n>`
    pub fn line(&self) -> String {
        format!("smithagentsd {} protocol {}", self.version, self.protocol)
    }

    /// The line `--version` prints, with or without its line break, else
    /// `None`: a daemon from before `--version` prints its usage instead.
    pub fn parse_line(text: &str) -> Option<Self> {
        let line = text.trim_end_matches(['\n', '\r']);
        let mut words = line.split(' ');
        let (Some("smithagentsd"), Some(version), Some("protocol"), Some(protocol), None) = (
            words.next(),
            words.next(),
            words.next(),
            words.next(),
            words.next(),
        ) else {
            return None;
        };
        if version.is_empty() || !protocol.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            version: version.to_owned(),
            protocol: protocol.parse().ok()?,
        })
    }
}

/// The machine a daemon runs on, as its health answer says it: Rust's
/// names for the system and the processor (`macos`, `linux`; `x86_64`,
/// `aarch64`) and the home of the user it runs as, a path on that machine.
/// `user_home` is `null` when unknown.
///
/// The home names a user: it goes only to a client that holds the token,
/// and is never logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    pub os: String,
    pub arch: String,
    pub user_home: Option<String>,
}

impl HostInfo {
    /// `std::env::consts::{OS, ARCH}`; the user's home when it is known and
    /// UTF-8.
    pub fn this_machine() -> Self {
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            user_home: std::env::home_dir().and_then(|dir| dir.into_os_string().into_string().ok()),
        }
    }
}

/// The SmithAgents home (the daemon's state root) from the environment:
/// `SMITHAGENTS_HOME` when set and non-empty, else `~/.smithagents`. The one
/// rule shared by the daemon and its clients.
pub fn home_from_env() -> PathBuf {
    resolve_home(std::env::var_os("SMITHAGENTS_HOME"), std::env::home_dir())
}

/// [`home_from_env`] with its inputs given: `override_home` when non-empty,
/// else `user_home/.smithagents` (a relative `.smithagents` when no user home
/// is known).
pub fn resolve_home(override_home: Option<OsString>, user_home: Option<PathBuf>) -> PathBuf {
    match override_home {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => user_home.unwrap_or_default().join(".smithagents"),
    }
}

/// Location of the daemon lockfile: `<home>/run/daemon.json`.
pub fn lockfile_path(home: &Path) -> PathBuf {
    home.join("run").join("daemon.json")
}

/// Reads the lockfile; `Ok(None)` when it does not exist.
pub fn read_lockfile(home: &Path) -> io::Result<Option<DaemonInfo>> {
    match std::fs::read_to_string(lockfile_path(home)) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_line_round_trips() {
        let v = DaemonVersion {
            version: "0.1.0".into(),
            protocol: 2,
        };
        assert_eq!(v.line(), "smithagentsd 0.1.0 protocol 2");
        assert_eq!(
            DaemonVersion::parse_line("smithagentsd 0.1.0 protocol 2\n"),
            Some(v.clone())
        );
        assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));
        for bad in [
            "",
            "smithagentsd 0.1.0",
            "smithagentsd  protocol 2",
            "other 0.1.0 protocol 2",
            "smithagentsd 0.1.0 protocol x",
            "smithagentsd 0.1.0 protocol +2",
            "smithagentsd 0.1.0 protocol 2 more",
            "smithagentsd 0.1.0 protocol 2\nmore",
            "usage: smithagentsd [--home <dir>]",
        ] {
            assert_eq!(DaemonVersion::parse_line(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn this_build_is_this_crates_version_and_protocol() {
        let v = DaemonVersion::this_build();
        assert_eq!(v.version, crate::VERSION);
        assert_eq!(v.protocol, crate::PROTOCOL);
        assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));
    }

    #[test]
    fn a_host_without_a_known_home_says_null() {
        let host = HostInfo {
            os: "linux".into(),
            arch: "x86_64".into(),
            user_home: None,
        };
        let json = serde_json::to_value(&host).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"os": "linux", "arch": "x86_64", "user_home": null})
        );
        assert_eq!(serde_json::from_value::<HostInfo>(json).unwrap(), host);
        let here = HostInfo::this_machine();
        assert_eq!(
            (here.os.as_str(), here.arch.as_str()),
            (std::env::consts::OS, std::env::consts::ARCH)
        );
    }

    #[test]
    fn a_token_is_redacted_whatever_holds_it() {
        let token = DaemonToken::from("s3cr3t-t0ken-value");
        assert_eq!(format!("{token:?}"), r#""<redacted>""#);
        // A tuple, an option, a pretty print: nothing has to remember to hide it.
        let held = (4123u16, token.clone());
        for shown in [
            format!("{held:?}"),
            format!("{held:#?}"),
            format!("{:?}", Some(&token)),
        ] {
            assert!(!shown.contains("s3cr3t"), "{shown}");
            assert!(shown.contains("<redacted>"), "{shown}");
        }
        // Its text is there for the one who asks for it by name.
        assert_eq!(token.expose(), "s3cr3t-t0ken-value");
        assert_eq!(token, DaemonToken::new(String::from("s3cr3t-t0ken-value")));
    }

    #[test]
    fn a_token_is_a_plain_string_in_the_lockfile() {
        let info = DaemonInfo {
            pid: 1,
            port: 2,
            token: "tok".into(),
            version: "v".into(),
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["token"], "tok");
        assert_eq!(serde_json::from_value::<DaemonInfo>(json).unwrap(), info);
    }

    #[test]
    fn debug_output_redacts_the_token() {
        let info = DaemonInfo {
            pid: 42,
            port: 7777,
            token: "s3cr3t-t0ken-value".into(),
            version: "0.1.0".into(),
        };
        let shown = format!("{info:?}");
        assert!(!shown.contains("s3cr3t-t0ken-value"), "{shown}");
        assert!(shown.contains(r#"token: "<redacted>""#), "{shown}");
        assert!(
            shown.contains("pid: 42") && shown.contains("port: 7777"),
            "{shown}"
        );
        assert!(shown.contains(r#"version: "0.1.0""#), "{shown}");
        let pretty = format!("{info:#?}");
        assert!(!pretty.contains("s3cr3t-t0ken-value"), "{pretty}");
    }

    #[test]
    fn home_resolution() {
        let user = Some(PathBuf::from("/users/me"));
        assert_eq!(
            resolve_home(None, user.clone()),
            PathBuf::from("/users/me/.smithagents")
        );
        assert_eq!(
            resolve_home(Some("".into()), user.clone()),
            PathBuf::from("/users/me/.smithagents"),
            "an empty override is ignored"
        );
        assert_eq!(
            resolve_home(Some("/state".into()), user),
            PathBuf::from("/state")
        );
        assert_eq!(resolve_home(None, None), PathBuf::from(".smithagents"));
    }

    #[test]
    fn read_lockfile_absent_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_lockfile(dir.path()).unwrap(), None);
    }

    #[test]
    fn read_lockfile_parses_present_file() {
        let dir = tempfile::tempdir().unwrap();
        let info = DaemonInfo {
            pid: 42,
            port: 7777,
            token: "tok".into(),
            version: "0.1.0".into(),
        };
        let path = lockfile_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string(&info).unwrap()).unwrap();
        assert_eq!(read_lockfile(dir.path()).unwrap(), Some(info));
        assert_eq!(path, dir.path().join("run").join("daemon.json"));
    }
}
