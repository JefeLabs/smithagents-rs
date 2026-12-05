//! What can go wrong on the way to a remote daemon.
//!
//! The app's sentences (with the runtime's name and the destination) are
//! made from these by the app; the `Display` texts here are for logs. No
//! variant carries the daemon's token, a fingerprint, or what `ssh` printed
//! on its standard output.

use smithagents_core::daemon::DaemonVersion;

/// Why reaching a remote daemon failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoteError {
    /// The `ssh` program could not be started.
    #[error("the ssh program could not be started")]
    SshMissing,
    /// `ssh` exited 255 (it could not connect, or the remote's shell could
    /// not run the command), or was ended by a signal: the last line it
    /// printed on stderr, cleaned and bounded (see [`super::Ssh::run`]).
    #[error("ssh failed: {last_line}")]
    SshFailed { last_line: String },
    /// No answer within the call's limit; the call was killed.
    #[error("ssh did not answer in time")]
    SshTimedOut,
    /// The machine answered, but not with the check's marker: it has no
    /// POSIX sh to run it.
    #[error("the check could not run on that machine")]
    NoCheck,
    /// No daemon in the home there.
    #[error("the daemon is not installed there")]
    NotInstalled,
    /// A daemon is there, but it cannot run or say its version.
    #[error("the daemon there cannot be used")]
    Unusable,
    #[error("the daemon there is older ({} protocol {})", .running.version, .running.protocol)]
    Older {
        running: DaemonVersion,
        needed: DaemonVersion,
    },
    #[error("the daemon there is newer ({} protocol {})", .running.version, .running.protocol)]
    Newer {
        running: DaemonVersion,
        needed: DaemonVersion,
    },
    /// No daemon started: the exit code of what ended, and the log's last
    /// lines (cleaned and bounded). What ended is the daemon, before it
    /// wrote its lockfile, or the command that could not prepare its folder
    /// (its own message is then the last line). `exit` is None only when no
    /// lockfile came within the start's 10 s and the daemon had not ended:
    /// one still starting, which a later start finds.
    #[error("the daemon did not start")]
    DidNotStart { exit: Option<i32>, log: Vec<String> },
    /// The daemon exited 4: its HTTPS port is taken there.
    #[error("port {port} is already in use there")]
    PortInUse { port: u16 },
    /// Health failed on both paths, this many times in a row.
    #[error("the daemon is not answering ({in_a_row} in a row)")]
    NotAnswering { in_a_row: u32 },
    /// The port-forward's `ssh` ended, or was not ready in time: the last
    /// line it printed, as for [`RemoteError::SshFailed`].
    #[error("the SSH port-forward failed: {last_line}")]
    ForwardFailed { last_line: String },
    /// An answer that does not read as the contract says (a lock line that
    /// is not JSON). The text says what was wrong, never what was answered:
    /// an answer can hold the token.
    #[error("the answer could not be read: {0}")]
    BadAnswer(String),
    /// The daemon's bundle could not be copied there, or put in the daemon's
    /// place: the last line of what failed (a command there, `ssh`, or what
    /// was sent), cleaned and bounded as `ssh`'s last line is. It can name a
    /// folder of either machine, so the `Display` leaves it out.
    #[error("the daemon could not be copied there")]
    CopyFailed { last_line: String },
    /// The daemon copied from the bundle in `folder` (on this computer)
    /// printed `got` for its `--version` there, cleaned and bounded (None
    /// when it printed nothing: not a program that machine can run), not
    /// this app's `needed`. The copy was removed there.
    #[error("the daemon copied there is not the one this app needs")]
    WrongBundle {
        folder: std::path::PathBuf,
        got: Option<String>,
        needed: DaemonVersion,
    },
    /// The daemon there was still running 2 s after its SIGKILL.
    #[error("the daemon there did not stop")]
    DidNotStop,
    /// The machine has no `tar` to unpack the daemon's bundle with.
    #[error("tar is not installed there")]
    NoTar,
    /// No bundle on this computer for the kind of machine `os` and `arch`
    /// name (the other machine's own words, as the check read them: shown
    /// only bounded and cleaned). `folder`: where a bundle would go; None
    /// when the kind's names cannot name a folder.
    #[error("there is no daemon on this computer for that kind of machine")]
    NoBundle {
        os: String,
        arch: String,
        folder: Option<std::path::PathBuf>,
    },
    /// The bundle in `path` (on this computer) cannot be copied: `reason`
    /// is `<the file, relative to it>: <what is wrong>`, each part cleaned
    /// and bounded as `ssh`'s last line is.
    #[error("the daemon's bundle on this computer cannot be copied")]
    BadBundle {
        path: std::path::PathBuf,
        reason: String,
    },
    /// The daemon's folder there, or the folder it would be made in, cannot
    /// be written.
    #[error("the daemon's folder there cannot be written")]
    NotWritable,
    /// Less free there, in bytes, than the bundle and 100 MB.
    #[error("not enough free space there ({free} bytes free, {needed} needed)")]
    NoRoom { free: u64, needed: u64 },
    /// The daemon's folder there has a `bin` that is not SmithAgents' own
    /// ([`super::BinFolder::NotOurs`]: a folder holding other files, a
    /// link, a file, a folder with something mounted at it or below it),
    /// which a copy and an activation would replace: no install goes there.
    /// A real folder that could be listed, has nothing mounted in it and
    /// holds the daemon's program as a plain file is
    /// [`RemoteError::StrayInBin`] instead ([`super::Machine::bin_refusal`]).
    #[error("the daemon's folder there has a bin folder that is not SmithAgents' own")]
    ForeignBin,
    /// The daemon's own `bin` there also holds entries that are not SmithAgents' own: `names` (up to
    /// five, cleaned and cut) of `count` in all. Nothing is removed for the owner (decision 95). Not
    /// retried; the `Display` names none of them.
    #[error("the daemon's bin folder there holds entries that are not SmithAgents' own")]
    StrayInBin { names: Vec<String>, count: u64 },
    /// What is mounted in the daemon's folder there cannot be told: neither its mount table,
    /// nor `df`, nor `stat` there can say it (the machine check's `mounts=unknown`, read as
    /// [`super::Machine::mounts_known`]). The copy and the activation would then read every
    /// folder they meet there as not SmithAgents' own, so no copy is sent. Not retried; the
    /// `Display` names no folder.
    #[error("what is mounted in the daemon's folder there cannot be told")]
    CannotTellMounts,
    /// An install found a daemon running whose program file there is missing or cannot be used:
    /// an install stops no daemon. Not retried.
    #[error("a daemon runs there whose program is missing or cannot be used")]
    RunsWithoutProgram,
    /// A daemon runs there and did not answer what it is, and the run would have stopped it. Not
    /// retried.
    #[error("the daemon there did not answer")]
    DidNotAnswer,
    /// The relay that carries a question to the daemon there could not be opened on this
    /// computer (its loopback listener): nothing was asked there. Not retried; the `Display`
    /// names no port and no path.
    #[error("the relay on this computer could not be opened")]
    NoLocalRelay,
    /// A daemon runs there, and the owner's question said that nothing ran there
    /// ([`super::Asked::nothing_runs`]): the run ended at the check, before that daemon was
    /// asked anything and before anything was copied or stopped. Not retried.
    #[error("a daemon runs there")]
    RunsThere,
    /// Another remote daemon lifecycle operation (`start`, `copy`, `activate`, `stop`)
    /// is already holding the remote control lock for this daemon home. Not retried
    /// automatically by the link.
    #[error("another remote daemon operation is already in progress")]
    OperationInProgress,
}

/// Classification of an OpenSSH stderr line for non-retryable failure detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SshFailureKind {
    HostKey,
    AuthRefused,
    Other,
}

/// How the last line of `ssh` begins when the remote's host key is not the
/// one in the owner's known hosts, or is not known at all. OpenSSH prints
/// `Host key verification failed.` as its last line in both cases; the
/// banner `@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @`
/// comes before it, and is the last line only of an output cut short.
const HOST_KEY_FAILURES: [&str; 2] = [
    "Host key verification failed",
    "REMOTE HOST IDENTIFICATION HAS CHANGED",
];

/// How the last line of `ssh` begins when no key or method was accepted:
/// `<user>@<host>: Permission denied (publickey).` (an older OpenSSH leaves
/// out `<user>@<host>: `). The methods in parentheses tell it from a remote
/// command's own `<path>: Permission denied`.
const PERMISSION_FAILURE: &str = "Permission denied (";

/// Classify one cleaned OpenSSH stderr line.
pub(super) fn classify_ssh_line(line: &str) -> SshFailureKind {
    let msg = message(line);
    if HOST_KEY_FAILURES.iter().any(|text| msg.starts_with(text)) {
        SshFailureKind::HostKey
    } else if msg.starts_with(PERMISSION_FAILURE) {
        SshFailureKind::AuthRefused
    } else {
        SshFailureKind::Other
    }
}

impl RemoteError {
    /// Whether the link tries again with backoff: a transient failure of SSH,
    /// of the forward, or of the answer may pass; host-key, auth-refusal,
    /// lock-busy, and owner-action failures stop immediately.
    pub fn retried(&self) -> bool {
        if self.host_key_failure() || self.permission_failure() {
            return false;
        }
        matches!(
            self,
            Self::SshFailed { .. }
                | Self::SshTimedOut
                | Self::NotAnswering { .. }
                | Self::ForwardFailed { .. }
                | Self::BadAnswer(_)
        )
    }

    /// An [`RemoteError::SshFailed`] or [`RemoteError::ForwardFailed`]
    /// whose line begins, after any `<word>: ` lead, with one of
    /// [`HOST_KEY_FAILURES`].
    pub fn host_key_failure(&self) -> bool {
        self.ssh_raw_line()
            .is_some_and(|line| classify_ssh_line(line) == SshFailureKind::HostKey)
    }

    /// An [`RemoteError::SshFailed`] or [`RemoteError::ForwardFailed`]
    /// whose line begins, after any `<word>: ` lead, with
    /// [`PERMISSION_FAILURE`].
    pub fn permission_failure(&self) -> bool {
        self.ssh_raw_line()
            .is_some_and(|line| classify_ssh_line(line) == SshFailureKind::AuthRefused)
    }

    /// The raw error line `ssh` printed: of a call, or of the
    /// port-forward, which signs in on a connection of its own.
    fn ssh_raw_line(&self) -> Option<&str> {
        match self {
            Self::SshFailed { last_line } | Self::ForwardFailed { last_line } => Some(last_line),
            _ => None,
        }
    }
}

/// The message of one of `ssh`'s lines: without the `@` and spaces of a
/// banner around it, and without one lead such as `ssh: `,
/// `dev@build.example: ` or `WARNING: ` (a word, then a colon and a space).
fn message(line: &str) -> &str {
    let line = line.trim_matches(|c: char| c == '@' || c.is_whitespace());
    match line.split_once(": ") {
        Some((lead, rest)) if !lead.is_empty() && !lead.contains(char::is_whitespace) => {
            rest.trim_start()
        }
        _ => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(line: &str) -> RemoteError {
        RemoteError::SshFailed {
            last_line: line.into(),
        }
    }

    // The lines below are the texts OpenSSH prints, quoted from its sources
    // and documentation, not from a run of ssh.

    #[test]
    fn a_host_key_failure_is_known_by_its_line() {
        for line in [
            "Host key verification failed.",
            "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @",
        ] {
            let e = failed(line);
            assert!(e.host_key_failure() && !e.permission_failure(), "{line}");
        }
    }

    #[test]
    fn a_permission_failure_is_known_by_its_line() {
        for line in [
            "dev@build.example: Permission denied (publickey).",
            "dev@build.example: Permission denied (publickey,password,keyboard-interactive).",
            "dev@[2001:db8::1]: Permission denied (publickey).",
            "Permission denied (publickey).",
        ] {
            let e = failed(line);
            assert!(e.permission_failure() && !e.host_key_failure(), "{line}");
        }
    }

    #[test]
    fn other_lines_are_neither() {
        for line in [
            "ssh: connect to host build.example port 22: Connection refused",
            "ssh: connect to host build.example port 22: Operation timed out",
            "ssh: Could not resolve hostname build.example: nodename nor servname provided, or not known",
            "Connection closed by 192.0.2.1 port 22",
            "kex_exchange_identification: read: Connection reset by peer",
            "/path/to/home/.smithagents/run: Permission denied",
            "sh: line 1: Permission denied (publickey): command not found",
            "the words Host key verification failed later in a line",
            "",
        ] {
            let e = failed(line);
            assert!(!e.host_key_failure() && !e.permission_failure(), "{line}");
        }
    }

    /// The port-forward signs in on a connection of its own: a key refused
    /// there, or a host key not known, is read as on any other SSH call. Its
    /// own failures are neither.
    #[test]
    fn a_refused_port_forward_is_read_as_a_refused_call() {
        let forward = |line: &str| RemoteError::ForwardFailed {
            last_line: line.into(),
        };
        assert!(forward("dev@build.example: Permission denied (publickey).").permission_failure());
        assert!(forward("Host key verification failed.").host_key_failure());
        for line in [
            "Could not request local forwarding.",
            "the port-forward's socket was answered by another user's program",
            "the temporary folder cannot be trusted: another user owns it or can write in it",
        ] {
            assert!(
                !forward(line).permission_failure() && !forward(line).host_key_failure(),
                "{line}"
            );
        }
    }

    #[test]
    fn transient_failures_are_retried_and_the_owners_are_not() {
        let v = DaemonVersion {
            version: "0.1.0".into(),
            protocol: 4,
            schema_hash: None,
        };
        for e in [
            failed("x"),
            RemoteError::SshTimedOut,
            RemoteError::NotAnswering { in_a_row: 3 },
            RemoteError::ForwardFailed {
                last_line: "x".into(),
            },
            RemoteError::BadAnswer("x".into()),
        ] {
            assert!(e.retried(), "{e:?}");
        }
        for e in [
            RemoteError::SshMissing,
            RemoteError::NoCheck,
            RemoteError::NotInstalled,
            RemoteError::Unusable,
            RemoteError::Older {
                running: v.clone(),
                needed: v.clone(),
            },
            RemoteError::Newer {
                running: v.clone(),
                needed: v,
            },
            RemoteError::DidNotStart {
                exit: Some(1),
                log: vec![],
            },
            RemoteError::PortInUse { port: 7443 },
            RemoteError::CopyFailed {
                last_line: "x".into(),
            },
            RemoteError::WrongBundle {
                folder: "/path/to/daemons/linux-x86_64".into(),
                got: None,
                needed: DaemonVersion::this_build(),
            },
            RemoteError::DidNotStop,
            RemoteError::NoTar,
            RemoteError::NoBundle {
                os: "linux".into(),
                arch: "x86_64".into(),
                folder: None,
            },
            RemoteError::BadBundle {
                path: "/path/to/daemons/linux-x86_64".into(),
                reason: "plugins/x: is a link or a special file".into(),
            },
            RemoteError::NotWritable,
            RemoteError::NoRoom {
                free: 120_000_000,
                needed: 148_000_000,
            },
            RemoteError::ForeignBin,
            RemoteError::StrayInBin {
                names: vec![".DS_Store".into()],
                count: 1,
            },
            RemoteError::CannotTellMounts,
            RemoteError::RunsWithoutProgram,
            RemoteError::DidNotAnswer,
            RemoteError::NoLocalRelay,
            RemoteError::RunsThere,
            RemoteError::OperationInProgress,
            failed("Host key verification failed."),
            failed("@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @"),
            failed("dev@build.example: Permission denied (publickey)."),
            RemoteError::ForwardFailed {
                last_line: "Host key verification failed.".into(),
            },
            RemoteError::ForwardFailed {
                last_line: "Permission denied (publickey).".into(),
            },
        ] {
            assert!(!e.retried(), "{e:?}");
        }
    }

    /// What a copy says can name a folder there or here: its `Display`, the
    /// text for logs, names none.
    #[test]
    fn a_copy_failure_logs_no_path() {
        for e in [
            RemoteError::CopyFailed {
                last_line: "mkdir: /path/to/home/.smithagents: Permission denied".into(),
            },
            RemoteError::WrongBundle {
                folder: "/path/to/daemons/linux-x86_64".into(),
                got: Some("/path/to/home: not a version".into()),
                needed: DaemonVersion::this_build(),
            },
        ] {
            let text = e.to_string();
            assert!(!text.contains("/path"), "{text}");
        }
    }

    /// What stops an install names, for logs, no folder of either machine
    /// and none of the other machine's words for its kind.
    #[test]
    fn what_stops_an_install_logs_no_path_and_no_kind_of_machine() {
        for e in [
            RemoteError::NoTar,
            RemoteError::NoBundle {
                os: "linux".into(),
                arch: "x86_64".into(),
                folder: Some("/path/to/daemons/linux-x86_64".into()),
            },
            RemoteError::BadBundle {
                path: "/path/to/daemons/linux-x86_64".into(),
                reason: "plugins/x: is a link or a special file".into(),
            },
            RemoteError::NotWritable,
            RemoteError::NoRoom {
                free: 120_000_000,
                needed: 148_000_000,
            },
            RemoteError::ForeignBin,
            RemoteError::StrayInBin {
                names: vec!["logged-entry".into()],
                count: 1,
            },
            RemoteError::CannotTellMounts,
            RemoteError::RunsWithoutProgram,
            RemoteError::DidNotAnswer,
            RemoteError::NoLocalRelay,
            RemoteError::RunsThere,
            RemoteError::OperationInProgress,
            failed("Host key verification failed."),
            failed("@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @"),
            failed("dev@build.example: Permission denied (publickey)."),
            RemoteError::ForwardFailed {
                last_line: "Host key verification failed.".into(),
            },
            RemoteError::ForwardFailed {
                last_line: "Permission denied (publickey).".into(),
            },
        ] {
            let text = e.to_string();
            for word in ["/path", "plugins", "linux", "x86_64", "logged-entry"] {
                assert!(!text.contains(word), "{word} in {text}");
            }
        }
    }
}
