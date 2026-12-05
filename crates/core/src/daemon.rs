//! Daemon discovery: the lockfile that tells clients how to reach it.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the lockfile says of the running daemon. Its `Debug` prints
/// `token: "<redacted>"` (see [`DaemonToken`]) and hides the fingerprint
/// (see [`Fingerprint`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DaemonInfo {
    pub pid: u32,
    pub port: u16,
    pub token: DaemonToken,
    pub version: String,
    /// The HTTPS listener of a daemon started with `--listen`; absent
    /// otherwise. A client from before it ignores the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<TlsEndpoint>,
}

/// Where a daemon started with `--listen` serves HTTPS: the port it really
/// bound and the fingerprint of the certificate it made at its start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TlsEndpoint {
    pub port: u16,
    pub fingerprint: Fingerprint,
}

/// The SHA-256 of a certificate's DER bytes: `sha256:` and 64 lowercase hex
/// digits. A client that read it over SSH, with the token, trusts the
/// certificate whose fingerprint it is and no other.
///
/// It is kept as close as the token: its `Debug` prints
/// `Fingerprint(<redacted>)` and it has no `Display`, so a log line, an
/// error or a panic message cannot carry it by accident. The only way to its
/// text is [`Fingerprint::as_str`]. In the lockfile it is the plain string.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "String"))]
#[serde(try_from = "String", into = "String")]
pub struct Fingerprint(String);

const FINGERPRINT_PREFIX: &str = "sha256:";
const FINGERPRINT_DIGITS: usize = 64;

impl Fingerprint {
    /// The fingerprint of the certificate whose DER bytes are `der`.
    pub fn of_der(der: &[u8]) -> Self {
        use fmt::Write as _;
        use sha2::Digest as _;

        let digest = sha2::Sha256::digest(der);
        let mut text = String::with_capacity(FINGERPRINT_PREFIX.len() + FINGERPRINT_DIGITS);
        text.push_str(FINGERPRINT_PREFIX);
        for byte in digest {
            let _ = write!(text, "{byte:02x}");
        }
        Self(text)
    }

    /// `text` when it is `sha256:` and exactly 64 lowercase hex digits,
    /// else `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix(FINGERPRINT_PREFIX)?;
        let valid = digits.len() == FINGERPRINT_DIGITS
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        valid.then(|| Self(text.to_owned()))
    }

    /// The text itself: for comparing and for the lockfile. Never for a log
    /// or a message.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(<redacted>)")
    }
}

/// A string that is not a fingerprint. Its message does not repeat the
/// string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAFingerprint;

impl fmt::Display for NotAFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a fingerprint (sha256: and 64 lowercase hex digits)")
    }
}

impl std::error::Error for NotAFingerprint {}

impl TryFrom<String> for Fingerprint {
    type Error = NotAFingerprint;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or(NotAFingerprint)
    }
}

impl From<Fingerprint> for String {
    fn from(fingerprint: Fingerprint) -> Self {
        fingerprint.0
    }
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
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "String"))]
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
    pub schema_hash: Option<String>,
}

impl DaemonVersion {
    /// [`crate::VERSION`], [`crate::PROTOCOL`], and [`crate::WIRE_SCHEMA_HASH`].
    pub fn this_build() -> Self {
        Self {
            version: crate::VERSION.to_owned(),
            protocol: crate::PROTOCOL,
            schema_hash: Some(crate::WIRE_SCHEMA_HASH.to_owned()),
        }
    }

    /// `smithagentsd <version> protocol <n> schema <hash>` (or without `schema <hash>`
    /// when `schema_hash` is `None`).
    pub fn line(&self) -> String {
        match &self.schema_hash {
            Some(hash) => format!(
                "smithagentsd {} protocol {} schema {}",
                self.version, self.protocol, hash
            ),
            None => format!("smithagentsd {} protocol {}", self.version, self.protocol),
        }
    }

    /// The line `--version` prints, with or without its line break, else
    /// `None`: a daemon from before `--version` prints its usage instead.
    /// A version that is not one ([`DaemonVersion::is_version`]) is `None`
    /// too.
    pub fn parse_line(text: &str) -> Option<Self> {
        let line = text.trim_end_matches(['\n', '\r']);
        let mut words = line.split(' ');
        let (Some("smithagentsd"), Some(version), Some("protocol"), Some(protocol)) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return None;
        };
        if !Self::is_version(version) || !protocol.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let protocol = protocol.parse().ok()?;
        let schema_hash = match (words.next(), words.next(), words.next()) {
            (None, None, None) => None,
            (Some("schema"), Some(hash), None) if Self::is_schema_hash(hash) => {
                Some(hash.to_owned())
            }
            _ => return None,
        };
        Some(Self {
            version: version.to_owned(),
            protocol,
            schema_hash,
        })
    }

    /// Whether `text` can be a daemon's wire schema hash: 1 to
    /// [`MAX_VERSION_CHARS`] ASCII alphanumeric characters.
    pub fn is_schema_hash(text: &str) -> bool {
        (1..=MAX_VERSION_CHARS).contains(&text.len())
            && text.bytes().all(|b| b.is_ascii_alphanumeric())
    }

    /// Whether `text` can be a daemon's version: 1 to [`MAX_VERSION_CHARS`]
    /// characters, each an ASCII letter or digit, `.`, `+` or `-`. A version
    /// comes from the daemon (the check's line, health's answer), possibly
    /// on another machine, and is shown and logged: anything else is no
    /// version, so no control, direction or line-break character and no
    /// long text reaches a sentence or a log line through it.
    pub fn is_version(text: &str) -> bool {
        (1..=MAX_VERSION_CHARS).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
    }
}

/// The most characters a daemon's version has ([`DaemonVersion::is_version`]).
pub const MAX_VERSION_CHARS: usize = 64;

/// What the daemon's line says, before the system's own reason, when its
/// `--listen` address is already in use: `smithagentsd: could not listen on
/// <ip>:<port>: address in use: <reason>`. The daemon exits 4 whenever that
/// address cannot be bound; a client tells "in use" from any other reason by
/// this word, never by the system's sentence after it.
pub const LISTEN_IN_USE: &str = "address in use";

/// The machine a daemon runs on, as its health answer says it: Rust's
/// names for the system and the processor (`macos`, `linux`; `x86_64`,
/// `aarch64`) and the home of the user it runs as, a path on that machine.
/// `user_home` is `null` when unknown.
///
/// The home names a user: it goes only to a client that holds the token,
/// and is never logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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

/// `GET /v1/health`.
///
/// Fields added after the first version are defaulted when absent, so the
/// answer of a daemon of another version still decodes and is reported as a
/// version mismatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Health {
    pub version: String,
    /// The wire protocol the daemon speaks (`smithagents_core::PROTOCOL` of
    /// its build); 0 from a daemon built before it reported one.
    #[serde(default)]
    pub protocol: u32,
    /// Truncated SHA-256 of the wire schema (`smithagents_core::WIRE_SCHEMA_HASH`);
    /// `None` from a daemon built before schema hashes were reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_hash: Option<String>,
    pub pid: u32,
    /// Identifies this daemon process. It changes when the daemon restarts,
    /// and with it the event sequence: seqs seen before are then void.
    #[serde(default)]
    pub instance_id: String,
    /// Seq of the latest event this daemon published (0 before the first).
    #[serde(default)]
    pub latest_seq: u64,
    pub running_agents: usize,
    pub ws_clients: usize,
    /// Whether the daemon could run git the last time something asked for
    /// git (adding or switching a repository); `None` until then, since the
    /// daemon runs no git before it is asked to.
    #[serde(default)]
    pub git: Option<bool>,
    /// The machine the daemon runs on; `None` from a daemon built before it
    /// said so. Its `user_home` is a path on that machine.
    #[serde(default)]
    pub host: Option<HostInfo>,
}

/// JSON error `{ "error": <code>, "message": <text> }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ErrorBody {
    pub error: String,
    pub message: String,
}

/// Query parameters for `GET /v1/identify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IdentifyQuery {
    pub nonce: String,
}

/// Response of `GET /v1/identify?nonce=<32-hex>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IdentifyResponse {
    pub pid: u32,
    pub hmac: String,
}

/// Query parameters for `GET /v1/events`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EventsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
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
            schema_hash: None,
        };
        assert_eq!(v.line(), "smithagentsd 0.1.0 protocol 2");
        assert_eq!(
            DaemonVersion::parse_line("smithagentsd 0.1.0 protocol 2\n"),
            Some(v.clone())
        );
        assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));

        let with_schema = DaemonVersion {
            version: "0.1.0".into(),
            protocol: 9,
            schema_hash: Some("0123456789abcdef".into()),
        };
        assert_eq!(
            with_schema.line(),
            "smithagentsd 0.1.0 protocol 9 schema 0123456789abcdef"
        );
        assert_eq!(
            DaemonVersion::parse_line(&with_schema.line()),
            Some(with_schema)
        );

        for bad in [
            "",
            "smithagentsd 0.1.0",
            "smithagentsd  protocol 2",
            "other 0.1.0 protocol 2",
            "smithagentsd 0.1.0 protocol x",
            "smithagentsd 0.1.0 protocol +2",
            "smithagentsd 0.1.0 protocol 2 more",
            "smithagentsd 0.1.0 protocol 2 schema",
            "smithagentsd 0.1.0 protocol 2 schema bad_hash",
            "smithagentsd 0.1.0 protocol 2 schema abc extra",
            "smithagentsd 0.1.0 protocol 2\nmore",
            "usage: smithagentsd [--home <dir>]",
        ] {
            assert_eq!(DaemonVersion::parse_line(bad), None, "{bad:?}");
        }
    }

    /// A version comes from another machine (the check's line, health's
    /// answer) and is shown and logged: 1 to 64 of `0-9 A-Z a-z . + -`,
    /// else no version.
    #[test]
    fn a_version_is_short_and_of_plain_characters() {
        for good in [
            "0.1.0",
            "0.3.0-beta.1+build.5",
            "v2",
            "X",
            &"9".repeat(MAX_VERSION_CHARS),
        ] {
            assert!(DaemonVersion::is_version(good), "{good:?}");
            assert_eq!(
                DaemonVersion::parse_line(&format!("smithagentsd {good} protocol 5")),
                Some(DaemonVersion {
                    version: good.to_owned(),
                    protocol: 5,
                    schema_hash: None,
                })
            );
        }
        let mebibyte = "1".repeat(1024 * 1024);
        for bad in [
            "",
            &"9".repeat(MAX_VERSION_CHARS + 1),
            &mebibyte,
            "0.1.0\u{1b}[31m",
            "0.1.0\u{202E}",
            "0.1.0\nmore",
            "0.1.0\r",
            "0.1.0\t",
            "0.1_0",
            "0.1.0/x",
            "\u{e9}1.0",
            "\u{ff10}.1.0",
        ] {
            assert!(!DaemonVersion::is_version(bad), "{bad:?}");
            assert_eq!(
                DaemonVersion::parse_line(&format!("smithagentsd {bad} protocol 5")),
                None,
                "{bad:?}"
            );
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
    fn a_fingerprint_is_the_sha256_of_the_der_and_never_printed() {
        let f = Fingerprint::of_der(b"abc");
        assert_eq!(
            f.as_str(),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(Fingerprint::parse(f.as_str()), Some(f.clone()));
        let digits = &f.as_str()["sha256:".len()..];
        let upper = format!("sha256:{}", digits.to_ascii_uppercase());
        let short = format!("sha256:{}", &digits[1..]);
        let long = format!("sha256:{digits}0");
        let other_hash = format!("sha1:{digits}");
        let not_hex = format!("sha256:{}g", &digits[1..]);
        let spaced = format!(" {}", f.as_str());
        for bad in [
            "",
            "sha256:",
            &upper,
            &short,
            &long,
            &other_hash,
            &not_hex,
            &spaced,
            digits,
        ] {
            assert_eq!(Fingerprint::parse(bad), None, "{bad:?}");
        }
        assert_eq!(format!("{f:?}"), "Fingerprint(<redacted>)");
        assert!(!format!("{f:#?}").contains("ba7816bf"));
        let endpoint = TlsEndpoint {
            port: 7443,
            fingerprint: f.clone(),
        };
        for shown in [format!("{endpoint:?}"), format!("{endpoint:#?}")] {
            assert!(!shown.contains("ba7816bf"), "{shown}");
            assert!(shown.contains("7443"), "{shown}");
        }

        // On the wire it is the plain string, and a string that is not one
        // is refused without being repeated.
        let json = serde_json::to_value(&endpoint).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"port": 7443, "fingerprint": f.as_str()})
        );
        assert_eq!(
            serde_json::from_value::<TlsEndpoint>(json).unwrap(),
            endpoint
        );
        let err = serde_json::from_value::<Fingerprint>(serde_json::json!(upper)).unwrap_err();
        assert!(!err.to_string().contains("BA7816BF"), "{err}");
    }

    #[test]
    fn a_lockfile_without_tls_reads_and_one_with_tls_reads_in_an_older_shape() {
        let without = serde_json::json!({"pid": 1, "port": 2, "token": "t", "version": "v"});
        let info: DaemonInfo = serde_json::from_value(without.clone()).unwrap();
        assert_eq!(info.tls, None);
        assert_eq!(
            serde_json::to_value(&info).unwrap(),
            without,
            "no \"tls\" key"
        );

        let with = DaemonInfo {
            tls: Some(TlsEndpoint {
                port: 7443,
                fingerprint: Fingerprint::of_der(b"abc"),
            }),
            ..info
        };
        let text = serde_json::to_string(&with).unwrap();
        assert_eq!(serde_json::from_str::<DaemonInfo>(&text).unwrap(), with);
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["tls"]["port"], 7443);
        assert_eq!(
            json["tls"]["fingerprint"],
            with.tls.unwrap().fingerprint.as_str()
        );

        // A client from before `tls` reads the new lockfile.
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Older {
            pid: u32,
            port: u16,
            token: String,
            version: String,
        }
        let older: Older = serde_json::from_str(&text).unwrap();
        assert_eq!((older.pid, older.port), (1, 2));
    }

    #[test]
    fn a_token_is_a_plain_string_in_the_lockfile() {
        let info = DaemonInfo {
            pid: 1,
            port: 2,
            token: "tok".into(),
            version: "v".into(),
            tls: None,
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
            tls: None,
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
            tls: None,
        };
        let path = lockfile_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string(&info).unwrap()).unwrap();
        assert_eq!(read_lockfile(dir.path()).unwrap(), Some(info));
        assert_eq!(path, dir.path().join("run").join("daemon.json"));
    }
}
