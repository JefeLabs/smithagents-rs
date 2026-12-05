//! What the check prints ([`super::CHECK_SCRIPT`]), read: the machine, the
//! daemon put in its home, and the lockfile of the one running there.
//!
//! What a remote prints is not trusted: a login script prints what it
//! likes, and a machine may not be what it claims. The answer is at most the
//! runner's 1 MiB and is read once, line by line; a line of that size is
//! held as text like any other. Nothing of it is quoted in an error: the
//! lockfile's line holds the daemon's token and its certificate's
//! fingerprint.

use std::cmp::Ordering;

use smithagents_core::daemon::{DaemonInfo, DaemonVersion};

use super::error::RemoteError;

/// The line the check prints before its keys; every line before it (a
/// login script's) is ignored.
const MARKER: &str = "smithagents_check=1";

/// What is in the daemon home's `bin/smithagentsd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonFound {
    /// Nothing there.
    Missing,
    /// It is there, but it cannot run, or does not say its version as a
    /// daemon of this app does.
    Unusable,
    Found(DaemonVersion),
}

/// What the check found. Its `Debug` shows no token and no fingerprint
/// ([`DaemonInfo`]'s hides both).
#[derive(Debug, Clone, PartialEq)]
pub struct CheckReport {
    /// Rust's names: "linux", "macos" (from `uname -s`), "x86_64", "aarch64" (from `uname -m`).
    pub os: String,
    pub arch: String,
    /// `$HOME` there; None when it is empty.
    pub user_home: Option<String>,
    /// The daemon home, `~/` expanded there.
    pub home: String,
    pub daemon: DaemonFound,
    /// The running daemon's lockfile; only when its pid is alive and named smithagentsd.
    pub running: Option<DaemonInfo>,
}

/// Lines before `smithagents_check=1` are ignored; without it, NoCheck. Unknown keys are
/// ignored. A `lock=` that is not a lockfile is BadAnswer.
///
#[derive(serde::Deserialize)]
struct StatusJson {
    running: bool,
    #[serde(default)]
    lock: Option<DaemonInfo>,
}

/// Extract a sentinel-framed check report and parse it.
pub fn parse_check_framed(stdout: &str, nonce: &str) -> Result<CheckReport, RemoteError> {
    let framed = super::scripts::extract_framed(stdout, nonce)
        .map_err(|_| RemoteError::NoCheck)?
        .join("\n");
    parse_check(&framed)
}

/// A key given twice keeps its first value (see `Keys`). The homes are kept
/// as text, a quote or a control character included: nothing of a report
/// is passed back to a script here. An `os` or `arch` this app does not
/// know is kept in lower case. A check that ran prints `os`, `arch`,
/// `home`, `daemon` and `running` (or `status_json`); one that leaves any out,
/// or prints an empty home, is BadAnswer.
pub fn parse_check(stdout: &str) -> Result<CheckReport, RemoteError> {
    if let Some(err) = stdout.lines().find_map(|line| line.strip_prefix("error=")) {
        return Err(RemoteError::BadAnswer(err.to_owned()));
    }
    let mut lines = stdout.lines();
    if !lines.by_ref().any(|line| line == MARKER) {
        return Err(RemoteError::NoCheck);
    }
    let mut os = None;
    let mut arch = None;
    let mut user_home = None;
    let mut home = None;
    let mut daemon = None;
    let mut running = None;
    let mut lock = None;
    let mut status_json = None;
    for line in lines {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let slot = match key {
            "os" => &mut os,
            "arch" => &mut arch,
            "user_home" => &mut user_home,
            "home" => &mut home,
            "daemon" => &mut daemon,
            "running" => &mut running,
            "lock" => &mut lock,
            "status_json" => &mut status_json,
            _ => continue,
        };
        slot.get_or_insert(value);
    }
    let missing = |key: &str| RemoteError::BadAnswer(format!("the check printed no {key}"));
    let home = home.filter(|home| !home.is_empty());
    let running_info = if let Some(raw_json) = status_json {
        let parsed: StatusJson = serde_json::from_str(raw_json).map_err(|_| {
            RemoteError::BadAnswer("the check's status_json is not valid JSON".to_owned())
        })?;
        if parsed.running {
            Some(parsed.lock.ok_or_else(|| {
                RemoteError::BadAnswer("a running daemon came without its lockfile".to_owned())
            })?)
        } else {
            None
        }
    } else {
        match running.ok_or_else(|| missing("running"))? {
            "0" => None,
            "1" => Some(read_lock(lock)?),
            _ => {
                return Err(RemoteError::BadAnswer(
                    "the check's running is neither 0 nor 1".to_owned(),
                ))
            }
        }
    };
    let report = CheckReport {
        os: rust_os(os.ok_or_else(|| missing("os"))?),
        arch: rust_arch(arch.ok_or_else(|| missing("arch"))?),
        user_home: user_home.filter(|home| !home.is_empty()).map(str::to_owned),
        home: home.ok_or_else(|| missing("home"))?.to_owned(),
        daemon: daemon_found(daemon.ok_or_else(|| missing("daemon"))?),
        running: running_info,
    };
    Ok(report)
}

/// `uname -s` in Rust's words: `Darwin` is `macos`; any other, `Linux`
/// too, in lower case.
fn rust_os(uname: &str) -> String {
    match uname.to_lowercase().as_str() {
        "darwin" => "macos".to_owned(),
        other => other.to_owned(),
    }
}

/// `uname -m` in Rust's words: `arm64` (macOS) is `aarch64`, `amd64` (the
/// BSDs) is `x86_64`; any other in lower case.
fn rust_arch(uname: &str) -> String {
    match uname.to_lowercase().as_str() {
        "arm64" => "aarch64".to_owned(),
        "amd64" => "x86_64".to_owned(),
        other => other.to_owned(),
    }
}

/// `daemon=`: empty when nothing is there, `unusable` when it could not
/// say its version; a line that is not the version line cannot be used
/// either.
fn daemon_found(line: &str) -> DaemonFound {
    match line {
        "" => DaemonFound::Missing,
        "unusable" => DaemonFound::Unusable,
        line => DaemonVersion::parse_line(line).map_or(DaemonFound::Unusable, DaemonFound::Found),
    }
}

/// The running daemon's lockfile line. What was wrong is said without the
/// line, which holds the token.
pub(super) fn read_lock(lock: Option<&str>) -> Result<DaemonInfo, RemoteError> {
    let lock = lock.ok_or_else(|| {
        RemoteError::BadAnswer("a running daemon came without its lockfile".to_owned())
    })?;
    serde_json::from_str(lock).map_err(|_| {
        RemoteError::BadAnswer(
            "the running daemon's lockfile is not a daemon's lockfile".to_owned(),
        )
    })
}

/// How a daemon's version stands to the one this app needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionOrder {
    Same,
    Older,
    Newer,
}

/// The protocol first; then the version, as semver (a version that is not semver is Older).
///
/// Versions are compared as `semver` orders them, build metadata included,
/// so `Same` is the same version. Two versions that are not semver are the
/// same only when their texts are.
pub fn version_order(running: &DaemonVersion, needed: &DaemonVersion) -> VersionOrder {
    let order = match running.protocol.cmp(&needed.protocol) {
        Ordering::Equal => match (
            semver::Version::parse(&running.version),
            semver::Version::parse(&needed.version),
        ) {
            (Ok(running), Ok(needed)) => running.cmp(&needed),
            (Err(_), Ok(_)) => Ordering::Less,
            (Ok(_), Err(_)) => Ordering::Greater,
            (Err(_), Err(_)) if running.version == needed.version => Ordering::Equal,
            (Err(_), Err(_)) => Ordering::Less,
        },
        protocol => protocol,
    };
    let order = match order {
        Ordering::Equal
            if matches!(
                (&running.schema_hash, &needed.schema_hash),
                (Some(r), Some(n)) if r != n
            ) =>
        {
            Ordering::Less
        }
        other => other,
    };
    match order {
        Ordering::Less => VersionOrder::Older,
        Ordering::Equal => VersionOrder::Same,
        Ordering::Greater => VersionOrder::Newer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{
        ACTIVATE_SCRIPT, CHECK_SCRIPT, COPY_SCRIPT, LOG_SCRIPT, MACHINE_SCRIPT,
        OWN_CONNECTION_SCRIPT, START_SCRIPT, STOP_SCRIPT, TOOLS_SCRIPT,
    };
    use smithagents_core::daemon::{Fingerprint, TlsEndpoint};

    /// A check's answer as the script prints it, each line replaced by the
    /// one given for its key, or left out when that is `None`.
    fn answer(changes: &[(&str, Option<&str>)]) -> String {
        let lines = [
            ("smithagents_check", "smithagents_check=1"),
            ("os", "os=Linux"),
            ("arch", "arch=x86_64"),
            ("user_home", "user_home=/path/to/home"),
            ("home", "home=/path/to/home/.smithagents"),
            ("daemon", "daemon=smithagentsd 0.1.0 protocol 2"),
            ("running", "running=0"),
        ];
        let mut out = String::new();
        for (key, line) in lines {
            match changes.iter().find(|(k, _)| *k == key) {
                Some((_, Some(changed))) => out.push_str(changed),
                Some((_, None)) => continue,
                None => out.push_str(line),
            }
            out.push('\n');
        }
        for (key, line) in changes {
            if let (false, Some(extra)) = (lines.iter().any(|(k, _)| k == key), line) {
                out.push_str(extra);
                out.push('\n');
            }
        }
        out
    }

    fn lock_line(info: &DaemonInfo) -> String {
        format!("lock={}", serde_json::to_string(info).unwrap())
    }

    fn running_daemon() -> DaemonInfo {
        DaemonInfo {
            pid: 4242,
            port: 50123,
            token: "s3cr3t-t0ken-value".into(),
            version: "0.1.0".into(),
            tls: Some(TlsEndpoint {
                port: 7443,
                fingerprint: Fingerprint::of_der(b"abc"),
            }),
        }
    }

    #[test]
    fn noise_before_the_marker_is_ignored() {
        let out = "Welcome to the box\nsmithagents_check=1\nos=Linux\narch=x86_64\nuser_home=/path/to/home\n\
                   home=/path/to/home/.smithagents\ndaemon=smithagentsd 0.1.0 protocol 2\nrunning=0\nfuture=1\n";
        let r = parse_check(out).unwrap();
        assert_eq!((r.os.as_str(), r.arch.as_str()), ("linux", "x86_64"));
        assert_eq!(
            r.daemon,
            DaemonFound::Found(DaemonVersion {
                version: "0.1.0".into(),
                protocol: 2,
                schema_hash: None,
            })
        );
        assert_eq!(r.running, None);
        assert_eq!(r.user_home.as_deref(), Some("/path/to/home"));
        assert_eq!(r.home, "/path/to/home/.smithagents");
        assert_eq!(
            parse_check("bash: sh: not found\n").unwrap_err(),
            RemoteError::NoCheck
        );
        assert_eq!(parse_check("").unwrap_err(), RemoteError::NoCheck);
        // The marker is a whole line of its own.
        assert_eq!(
            parse_check("echo smithagents_check=1\nos=Linux\n").unwrap_err(),
            RemoteError::NoCheck
        );

        // Noise before the marker that looks like keys, a line of a whole
        // mebibyte, and lines after the version line that are no key, or a
        // key this app does not know, change nothing.
        let long = "x".repeat(1024 * 1024);
        let noisy = format!(
            "daemon=unusable\nrunning=1\n{long}\n{}",
            answer(&[(
                "daemon",
                Some("daemon=smithagentsd 0.1.0 protocol 2\nLast login: never\n=\nclaude=/path/to/claude")
            )])
        );
        assert_eq!(parse_check(&noisy).unwrap(), r);
        // Lines that end in CR LF read the same.
        assert_eq!(parse_check(&answer(&[]).replace('\n', "\r\n")).unwrap(), r);
    }

    #[test]
    fn what_the_daemon_line_says() {
        let found = |line: &str| {
            parse_check(&answer(&[("daemon", Some(line))]))
                .unwrap()
                .daemon
        };
        assert_eq!(found("daemon="), DaemonFound::Missing);
        assert_eq!(found("daemon=unusable"), DaemonFound::Unusable);
        assert_eq!(
            found("daemon=smithagentsd 0.3.0-beta.1 protocol 9"),
            DaemonFound::Found(DaemonVersion {
                version: "0.3.0-beta.1".into(),
                protocol: 9,
                schema_hash: None,
            })
        );
        // A line that is not the version line: a daemon this app cannot use.
        for line in [
            "daemon=usage: smithagentsd [--home <dir>]",
            "daemon=smithagentsd 0.1.0",
            "daemon=smithagentsd 0.1.0 protocol 2 more",
            "daemon= smithagentsd 0.1.0 protocol 2",
        ] {
            assert_eq!(found(line), DaemonFound::Unusable, "{line}");
        }
        // A version that is not 1 to 64 of 0-9 A-Z a-z . + -: no version,
        // so nothing of it is shown or logged.
        let mebibyte = "1".repeat(1024 * 1024);
        for version in [
            mebibyte.as_str(),
            "0.1.0\u{1b}[31m",
            "0.1.0\u{202E}",
            &"9".repeat(65),
        ] {
            let line = format!("daemon=smithagentsd {version} protocol 2");
            assert_eq!(found(&line), DaemonFound::Unusable, "{version:?}");
        }
    }

    #[test]
    fn the_system_and_the_processor_have_rusts_names() {
        let host = |os: &str, arch: &str| {
            let r = parse_check(&answer(&[("os", Some(os)), ("arch", Some(arch))])).unwrap();
            (r.os, r.arch)
        };
        let names = |os: &str, arch: &str| (os.to_owned(), arch.to_owned());
        assert_eq!(host("os=Darwin", "arch=arm64"), names("macos", "aarch64"));
        assert_eq!(host("os=Linux", "arch=aarch64"), names("linux", "aarch64"));
        assert_eq!(host("os=Linux", "arch=x86_64"), names("linux", "x86_64"));
        assert_eq!(host("os=FreeBSD", "arch=amd64"), names("freebsd", "x86_64"));
        // One this app does not know is kept, in lower case: the installer
        // decides what it can do there.
        assert_eq!(host("os=SunOS", "arch=RISCV64"), names("sunos", "riscv64"));
        assert_eq!(host("os=", "arch="), names("", ""));
    }

    #[test]
    fn a_running_daemon_comes_with_its_lockfile() {
        let info = running_daemon();
        let r = parse_check(&answer(&[
            ("running", Some("running=1")),
            ("lock", Some(&lock_line(&info))),
        ]))
        .unwrap();
        assert_eq!(r.running, Some(info.clone()));

        // A lockfile given without running=1 is not the daemon's.
        let r = parse_check(&answer(&[("lock", Some(&lock_line(&info)))])).unwrap();
        assert_eq!(r.running, None);

        let without_tls = DaemonInfo {
            tls: None,
            ..info.clone()
        };
        let r = parse_check(&answer(&[
            ("running", Some("running=1")),
            ("lock", Some(&lock_line(&without_tls))),
        ]))
        .unwrap();
        assert_eq!(r.running, Some(without_tls));

        let bad = |changes: &[(&str, Option<&str>)]| match parse_check(&answer(changes)) {
            Err(RemoteError::BadAnswer(text)) => text,
            other => panic!("not a bad answer: {other:?}"),
        };
        for lock in [
            "lock={not json",
            "lock=",
            // JSON, but not a lockfile.
            "lock={\"a\":1}",
            "lock=[4242]",
            "lock={\"pid\":4242,\"port\":50123,\"version\":\"0.1.0\"}",
            // A lockfile with a fingerprint that is not one.
            "lock={\"pid\":4242,\"port\":1,\"token\":\"t\",\"version\":\"v\",\"tls\":{\"port\":7443,\"fingerprint\":\"sha1:x\"}}",
        ] {
            bad(&[("running", Some("running=1")), ("lock", Some(lock))]);
        }
        bad(&[("running", Some("running=1"))]);
        bad(&[("running", Some("running=yes"))]);
        // What is wrong is said without what was answered: a token in a
        // place a number should be stays out of the text.
        let text = bad(&[
            ("running", Some("running=1")),
            (
                "lock",
                Some("lock={\"pid\":\"s3cr3t-t0ken-value\",\"token\":\"s3cr3t-t0ken-value\"}"),
            ),
        ]);
        assert!(!text.contains("s3cr3t"), "{text}");
    }

    #[test]
    fn a_key_given_twice_keeps_its_first_value() {
        // What the check printed itself comes before anything a value it
        // printed could carry on a line of its own.
        let info = running_daemon();
        let lock = lock_line(&info);
        let r = parse_check(&answer(&[
            (
                "daemon",
                Some("daemon=smithagentsd 0.1.0 protocol 2\ndaemon=unusable"),
            ),
            ("running", Some("running=0\nrunning=1")),
            ("lock", Some(&lock)),
        ]))
        .unwrap();
        assert_eq!(
            r.daemon,
            DaemonFound::Found(DaemonVersion {
                version: "0.1.0".into(),
                protocol: 2,
                schema_hash: None,
            })
        );
        assert_eq!(r.running, None);
        let other = DaemonInfo {
            pid: 1,
            ..info.clone()
        };
        let r = parse_check(&answer(&[
            ("running", Some("running=1")),
            ("lock", Some(&format!("{lock}\n{}", lock_line(&other)))),
        ]))
        .unwrap();
        assert_eq!(r.running.map(|i| i.pid), Some(4242));
    }

    #[test]
    fn the_homes_are_kept_as_they_were_printed() {
        // A quote or a control character is kept as text here; nothing of
        // the report is passed back to a script.
        let r = parse_check(&answer(&[
            ("user_home", Some("user_home=/path/to/it's\u{7}")),
            ("home", Some("home=/path/to/it's\u{7}/a=b \"$HOME\" *")),
        ]))
        .unwrap();
        assert_eq!(r.user_home.as_deref(), Some("/path/to/it's\u{7}"));
        assert_eq!(r.home, "/path/to/it's\u{7}/a=b \"$HOME\" *");
        // No home known there.
        let r = parse_check(&answer(&[("user_home", Some("user_home="))])).unwrap();
        assert_eq!(r.user_home, None);
        let r = parse_check(&answer(&[("user_home", None)])).unwrap();
        assert_eq!(r.user_home, None);
        // What the check always prints must be there.
        for key in ["os", "arch", "home", "daemon", "running"] {
            assert!(
                matches!(
                    parse_check(&answer(&[(key, None)])),
                    Err(RemoteError::BadAnswer(_))
                ),
                "{key}"
            );
        }
        assert!(matches!(
            parse_check(&answer(&[("home", Some("home="))])),
            Err(RemoteError::BadAnswer(_))
        ));
    }

    #[test]
    fn a_report_shows_no_token_and_no_fingerprint() {
        let info = running_daemon();
        let digits = &info.tls.as_ref().unwrap().fingerprint.as_str()["sha256:".len()..];
        let r = parse_check(&answer(&[
            ("running", Some("running=1")),
            ("lock", Some(&lock_line(&info))),
        ]))
        .unwrap();
        for shown in [format!("{r:?}"), format!("{r:#?}")] {
            assert!(!shown.contains("s3cr3t-t0ken-value"), "{shown}");
            assert!(!shown.contains(digits), "{shown}");
            assert!(shown.contains("4242"), "{shown}");
        }
    }

    #[test]
    fn versions_compare_by_protocol_then_version() {
        let v = |version: &str, protocol| DaemonVersion {
            version: version.into(),
            protocol,
            schema_hash: None,
        };
        let vs = |version: &str, protocol, hash: Option<&str>| DaemonVersion {
            version: version.into(),
            protocol,
            schema_hash: hash.map(str::to_owned),
        };
        assert_eq!(
            version_order(&vs("0.1.0", 2, Some("aaa")), &vs("0.1.0", 2, Some("bbb"))),
            VersionOrder::Older
        );
        assert_eq!(
            version_order(&vs("0.1.0", 2, Some("aaa")), &vs("0.1.0", 2, Some("aaa"))),
            VersionOrder::Same
        );
        assert_eq!(
            version_order(&vs("0.1.0", 2, None), &vs("0.1.0", 2, Some("aaa"))),
            VersionOrder::Same
        );
        assert_eq!(
            version_order(&v("0.1.0", 2), &v("0.1.0", 2)),
            VersionOrder::Same
        );
        assert_eq!(
            version_order(&v("0.9.0", 1), &v("0.1.0", 2)),
            VersionOrder::Older
        );
        assert_eq!(
            version_order(&v("0.1.0", 2), &v("0.2.0", 2)),
            VersionOrder::Older
        );
        assert_eq!(
            version_order(&v("0.3.0", 2), &v("0.2.0", 2)),
            VersionOrder::Newer
        );
        assert_eq!(
            version_order(&v("0.1.0", 3), &v("0.9.0", 2)),
            VersionOrder::Newer
        );
        // As semver: numbers, not text, and a pre-release before its release.
        assert_eq!(
            version_order(&v("0.10.0", 2), &v("0.9.0", 2)),
            VersionOrder::Newer
        );
        assert_eq!(
            version_order(&v("0.2.0-beta.1", 2), &v("0.2.0", 2)),
            VersionOrder::Older
        );
        // A version that is not semver is older than one that is.
        assert_eq!(
            version_order(&v("dev", 2), &v("0.1.0", 2)),
            VersionOrder::Older
        );
        assert_eq!(
            version_order(&v("9.9", 2), &v("0.1.0", 2)),
            VersionOrder::Older
        );
        assert_eq!(
            version_order(&v("0.1.0", 2), &v("dev", 2)),
            VersionOrder::Newer
        );
        assert_eq!(
            version_order(&v("dev", 2), &v("dev", 2)),
            VersionOrder::Same
        );
        assert_eq!(
            version_order(&v("dev", 2), &v("main", 2)),
            VersionOrder::Older
        );
    }

    #[test]
    fn the_scripts_travel_in_single_quotes() {
        // `copy_unpack_command` travels over `sh -c '...'` because stdin carries the
        // binary tar stream; it must remain single-line and single-quote-safe.
        let collapsed = super::super::copy_unpack_command();
        assert!(super::super::ssh::ShellWord::new(collapsed).is_ok());
        assert!(!collapsed.contains(['\'', '\\', '!', '\n', '\r']));
        // All other scripts are delivered via stdin (`sh -s -- <args>`), so they
        // remain non-empty POSIX shell scripts without NUL bytes.
        for script in [
            CHECK_SCRIPT,
            START_SCRIPT,
            COPY_SCRIPT,
            ACTIVATE_SCRIPT,
            STOP_SCRIPT,
            LOG_SCRIPT,
            MACHINE_SCRIPT,
            TOOLS_SCRIPT,
            OWN_CONNECTION_SCRIPT,
        ] {
            assert!(!script.as_str().is_empty());
            assert!(!script.as_str().contains('\0'));
        }
    }
}
