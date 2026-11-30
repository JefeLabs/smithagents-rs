//! What the app does on the daemon's machine: [`Remote`], the seam the link
//! takes, and [`SshRemote`], which does it over the system's `ssh`.

use std::net::SocketAddr;
use std::time::Duration;

use futures::future::BoxFuture;
use smithagents_core::daemon::{DaemonInfo, LISTEN_IN_USE};

use super::check::{parse_check, read_lock, CheckReport};
use super::config::RemoteConfig;
use super::error::RemoteError;
use super::scripts::{CHECK_SCRIPT, START_SCRIPT};
use super::ssh::{clean, Forward, Route, ShellWord, Ssh};

/// How long the check gets, `ssh` included.
const CHECK_LIMIT: Duration = Duration::from_secs(20);
/// How long the start gets, `ssh` included. It can spend: `ssh`'s own
/// connection (`ConnectTimeout=10`); the two questions before the launch,
/// each up to 4 s, and about 7 s together since the second is not asked
/// when the first is cut; the script's wait of up to 10 s for the
/// lockfile; and the owner's own login script, read for its `PATH`, which
/// has no limit.
const START_LIMIT: Duration = Duration::from_secs(30);
/// The most lines of the daemon's log a start that failed reports.
const LOG_LINES: usize = 20;
/// How the daemon's line for a `--listen` address it cannot bind begins.
const CANNOT_LISTEN: &str = "smithagentsd: could not listen on ";

/// What the app does on the daemon's machine. The link and (in plan 3) the start page take
/// it; tests use a scripted one.
pub trait Remote: Send + Sync + 'static {
    fn config(&self) -> &RemoteConfig;
    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>>;
    /// Starts the daemon (always safe); the lockfile of the daemon running now.
    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;
    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>>;
    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>>;
}

/// A [`Remote`] reached with `ssh`, as its configuration says.
#[derive(Debug)]
pub struct SshRemote {
    config: RemoteConfig,
    ssh: Ssh,
}

impl SshRemote {
    pub fn new(config: RemoteConfig) -> Self {
        let ssh = Ssh::new(&config);
        Self { config, ssh }
    }
}

impl Remote for SshRemote {
    fn config(&self) -> &RemoteConfig {
        &self.config
    }

    /// [`CHECK_SCRIPT`] with the home, within 20 s.
    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
        Box::pin(async move {
            let home = ShellWord::from(&self.config.home);
            let out = self.ssh.run(&CHECK_SCRIPT, &[home], CHECK_LIMIT).await?;
            parse_check(&out.stdout)
        })
    }

    /// [`START_SCRIPT`] with the home and the listen address (empty for
    /// none), within 30 s. Exit 4 from the daemon, with its line saying the
    /// address is in use: PortInUse with the configured port; any other
    /// end: DidNotStart.
    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        Box::pin(async move {
            let https = self.config.https;
            let listen = https.map_or_else(ShellWord::default, |https| {
                ShellWord::from(SocketAddr::new(https.ip, https.port))
            });
            let args = [ShellWord::from(&self.config.home), listen];
            let out = self.ssh.run(&START_SCRIPT, &args, START_LIMIT).await?;
            parse_start(&out.stdout, https.map(|https| https.port))
        })
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        Box::pin(self.ssh.route())
    }

    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        Box::pin(self.ssh.forward(remote_port))
    }
}

/// What [`START_SCRIPT`] printed, after any login script's noise:
/// `started=1` and the first `lock=` after it is the daemon's lockfile;
/// `started=0`, its `exit=` (empty: no code, the daemon did not end in
/// time) and, after `log_begin=1`, the log's lines, which are shown in a
/// sentence: cleaned and bounded as `ssh`'s last line is, blank ones
/// dropped, the last [`LOG_LINES`] kept. `https_port` is the port the
/// daemon was given with `--listen`, if any.
pub(super) fn parse_start(
    stdout: &str,
    https_port: Option<u16>,
) -> Result<DaemonInfo, RemoteError> {
    let mut lines = stdout
        .lines()
        .skip_while(|line| !line.starts_with("started="));
    match lines.next() {
        Some("started=1") => read_lock(lines.find_map(|line| line.strip_prefix("lock="))),
        Some("started=0") => {
            let mut exit = None;
            let mut began = false;
            for line in lines.by_ref() {
                if line == "log_begin=1" {
                    began = true;
                    break;
                }
                if let Some(code) = line.strip_prefix("exit=") {
                    exit.get_or_insert(code);
                }
            }
            let (Some(exit), true) = (exit, began) else {
                return Err(RemoteError::BadAnswer(
                    "the start printed no exit code or no log".to_owned(),
                ));
            };
            let exit = match exit {
                "" => None,
                code => Some(code.parse::<i32>().map_err(|_| {
                    RemoteError::BadAnswer("the start's exit code is not a number".to_owned())
                })?),
            };
            let mut log: Vec<String> = lines.map(clean).filter(|line| !line.is_empty()).collect();
            log.drain(..log.len().saturating_sub(LOG_LINES));
            match (exit, https_port) {
                (Some(4), Some(port)) if log.last().is_some_and(|line| in_use(line)) => {
                    Err(RemoteError::PortInUse { port })
                }
                _ => Err(RemoteError::DidNotStart { exit, log }),
            }
        }
        _ => Err(RemoteError::BadAnswer(
            "the start printed neither started=1 nor started=0".to_owned(),
        )),
    }
}

/// Whether `line` is the daemon's for a `--listen` address in use:
/// `smithagentsd: could not listen on <ip>:<port>: address in use: ...`.
/// An address has no `": "` in it, IPv6 ones in brackets included.
fn in_use(line: &str) -> bool {
    line.strip_prefix(CANNOT_LISTEN)
        .and_then(|rest| rest.split_once(": "))
        .is_some_and(|(_, reason)| {
            reason
                .strip_prefix(LISTEN_IN_USE)
                .is_some_and(|rest| rest.starts_with(": "))
        })
}

#[cfg(test)]
mod tests {
    use smithagents_core::daemon::{Fingerprint, TlsEndpoint};

    use super::*;

    fn daemon() -> DaemonInfo {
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

    fn not_started(exit: &str, log: &[&str]) -> String {
        let mut out = format!("started=0\nexit={exit}\nlog_begin=1\n");
        for line in log {
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    #[test]
    fn a_started_daemon_is_its_lockfile() {
        let info = daemon();
        let lock = serde_json::to_string(&info).unwrap();
        for out in [
            format!("started=1\nlock={lock}\n"),
            // A login script's noise before the answer.
            format!("Welcome to the box\nlock={{}}\nstarted=1\nlock={lock}\n"),
            // The first lockfile line is the one.
            format!("started=1\nlock={lock}\nlock={{}}\n"),
        ] {
            assert_eq!(parse_start(&out, Some(7443)).unwrap(), info, "{out}");
        }
        for out in [
            "".to_owned(),
            "Welcome to the box\n".to_owned(),
            "started=1\n".to_owned(),
            "started=1\nlock={not json\n".to_owned(),
            "started=2\n".to_owned(),
            "started=0\n".to_owned(),
            "started=0\nexit=x\nlog_begin=1\n".to_owned(),
            "started=1\nlock={\"pid\":\"s3cr3t-t0ken-value\"}\n".to_owned(),
        ] {
            let Err(RemoteError::BadAnswer(text)) = parse_start(&out, None) else {
                panic!("not a bad answer: {out:?}");
            };
            assert!(!text.contains("s3cr3t"), "{text}");
        }
    }

    #[test]
    fn a_daemon_that_ended_says_how() {
        assert_eq!(
            parse_start(&not_started("7", &["first", "boom"]), Some(7443)).unwrap_err(),
            RemoteError::DidNotStart {
                exit: Some(7),
                log: vec!["first".into(), "boom".into()],
            }
        );
        // Still starting when the start gave up waiting: no exit code.
        assert_eq!(
            parse_start(&not_started("", &["listening soon"]), None).unwrap_err(),
            RemoteError::DidNotStart {
                exit: None,
                log: vec!["listening soon".into()],
            }
        );
        // The log's lines are shown in a sentence: cleaned of control and
        // format characters, bounded, without blank lines, the last 20.
        let mut log: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
        log.push("\u{1b}[31mred\u{1b}[0m \u{202e}rever\u{ad}sed\u{2028}\u{206b}\u{e007f}".into());
        log.push("x".repeat(1000));
        log.push("   ".into());
        let lines: Vec<&str> = log.iter().map(String::as_str).collect();
        let RemoteError::DidNotStart { exit, log } =
            parse_start(&not_started("1", &lines), None).unwrap_err()
        else {
            panic!("not DidNotStart")
        };
        assert_eq!(exit, Some(1));
        assert_eq!(log.len(), 20);
        assert_eq!(log[0], "line 13");
        assert_eq!(log[18], "[31mred[0m reversed");
        assert_eq!(log[19], "x".repeat(256));
    }

    #[test]
    fn exit_4_is_a_port_in_use_only_when_the_daemon_says_so() {
        let in_use =
            format!("smithagentsd: could not listen on 0.0.0.0:7443: {LISTEN_IN_USE}: Address already in use (os error 98)");
        let in_use_v6 = format!(
            "smithagentsd: could not listen on [::]:7443: {LISTEN_IN_USE}: Address already in use (os error 48)"
        );
        for line in [&in_use, &in_use_v6] {
            assert_eq!(
                parse_start(&not_started("4", &["earlier", line]), Some(7443)).unwrap_err(),
                RemoteError::PortInUse { port: 7443 },
                "{line}"
            );
        }
        let other = "smithagentsd: could not listen on 192.0.2.1:7443: Cannot assign requested address (os error 49)";
        for (out, https) in [
            // Any other reason to fail to listen.
            (not_started("4", &[other]), Some(7443)),
            // An older run's line is not this one's.
            (not_started("4", &[&in_use, "boom"]), Some(7443)),
            // The system's sentence alone is not the daemon's word.
            (
                not_started(
                    "4",
                    &["smithagentsd: could not listen on 0.0.0.0:7443: Address already in use (os error 98)"],
                ),
                Some(7443),
            ),
            // Without --listen there is no port to be in use.
            (not_started("4", &[&in_use]), None),
            // Another exit code with the same line.
            (not_started("1", &[&in_use]), Some(7443)),
        ] {
            assert!(
                matches!(
                    parse_start(&out, https),
                    Err(RemoteError::DidNotStart { .. })
                ),
                "{out}"
            );
        }
    }
}
