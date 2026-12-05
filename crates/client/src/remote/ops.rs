//! What the app does on the daemon's machine: [`Remote`], the seam the link
//! takes, and [`SshRemote`], which does it over the system's `ssh`.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use smithagents_core::daemon::{DaemonInfo, DaemonVersion, LISTEN_IN_USE};
use smithagents_core::text;

use super::bundle::{write_tar, Bundle};
use super::check::{parse_check_framed, read_lock, CheckReport};
use super::config::RemoteConfig;
use super::connect::Connector;
use super::error::RemoteError;
use super::machine::{
    parse_machine_framed, parse_own_connection_framed, parse_tools_framed, MachineCheck,
};
use super::scripts::{
    copy_unpack_command, extract_framed, new_nonce, ACTIVATE_SCRIPT, CHECK_SCRIPT, LOG_SCRIPT,
    MACHINE_SCRIPT, OWN_CONNECTION_SCRIPT, START_SCRIPT, STOP_SCRIPT, TOOLS_SCRIPT,
};
use super::ssh::{clean, Forward, Route, ShellWord, Ssh};

/// The two fixed folders the daemon's own finder searches after the login `PATH` and mise's
/// shims (`CommandFinder::default`), which the tools script is given as its two arguments.
pub const FINDER_FIXED_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// The mount table the scripts that test a folder there as SmithAgents' own read (MACHINE,
/// COPY and ACTIVATE take it as their last argument): the table of the shell `ssh` starts
/// there, as the daemon there sees its folder.
const MOUNT_TABLE: &str = "/proc/self/mountinfo";

/// [`MOUNT_TABLE`] as an argument: an absolute path of plain characters, always a word.
fn mount_table() -> ShellWord {
    ShellWord::new(MOUNT_TABLE).expect("the mount table's path is a shell word")
}

/// How long the check gets, `ssh` included.
const CHECK_LIMIT: Duration = Duration::from_secs(20);
/// How long the machine check's first call gets, `ssh` included. It can
/// spend: `ssh`'s own connection (`ConnectTimeout=10`); the check's own
/// reads (`uname`, the lockfile, and the daemon's `--version`, which has
/// no limit of its own there, as in the link's check); the usable-`timeout`
/// test twice (`timeout -k 1 3 true`, which ends at once); logind's two
/// questions and the user manager's, each up to 4 s (3 s, then the SIGKILL
/// 1 s later), and about 10 s together, since an answer counts only inside
/// 3 s and one cut is followed by no other (7 s when the second is cut, 10 s
/// when two answer and the third is cut); and `df` and the read of
/// `/proc`. Those take milliseconds on most machines, but `df` of a folder
/// that does not answer (a hung network mount) has no limit of its own,
/// and the `/proc/net/tcp` read is a `read` loop, which `dash` does one
/// byte per system call: a host with tens of thousands of sockets takes
/// seconds there. About 20 s before `df` and that read.
const MACHINE_LIMIT: Duration = Duration::from_secs(30);
/// How long the tools' call gets, `ssh` included. It can spend: `ssh`'s own
/// connection (`ConnectTimeout=10`); the owner's own login script, read for
/// its `PATH`, which has no limit; the usable-`timeout` test, or `perl -e
/// "exit 0"`, which end at once; and five `--version`s, each up to 6 s
/// through `timeout -k 1 5` or the `perl` watch (SIGTERM at 5 s, SIGKILL 1
/// s later), 30 s together. 40 s at most before the login script.
///
/// A tool's line is read up to the status line the script prints once
/// that tool's bounded call ended, never to the end of its output: a
/// process the tool started that still holds its output open costs the
/// call nothing more, and the other tools are read all the same.
///
/// When a bound fires, coreutils' `timeout` and the `perl` watch signal the
/// tool's whole process group, and busybox's `timeout` (Alpine's, and the
/// one a busybox `sh` runs) signals the tool's own process alone. Under any
/// bound, a process the tool started can stay on that machine: a child left
/// by a tool that ended by itself within its bound (no bound fires then), a
/// child that left the tool's process group (`setsid`), and, under
/// coreutils' `timeout`, a child that ignores SIGTERM when the tool itself
/// died of it (it sends no SIGKILL to the group once its own child is
/// reaped); under busybox's `timeout`, any child still there when it fires.
/// On a machine with no bound (neither a usable `timeout` nor a usable
/// `perl`), a tool that never ends stays, with its children and the
/// tools' script's own shells, `dd` and reader, since ending `ssh` on this
/// side does not end them: the call's limit on this side is all that ends
/// the wait.
///
/// There, a `--version` that never ends makes this call fail at its 45 s,
/// and the check keeps the machine's and the daemon's lines.
const TOOLS_LIMIT: Duration = Duration::from_secs(45);
/// How long the check of a connection of its own gets, `ssh` included: a
/// new connection (`ConnectTimeout=10`) and its sign-in, which shares
/// nothing with the owner's own connection, then an `echo`; nothing in the
/// script waits.
const OWN_CONNECTION_LIMIT: Duration = Duration::from_secs(20);
/// How long the start gets, `ssh` included. It can spend: `ssh`'s own
/// connection (`ConnectTimeout=10`); the two questions before the launch,
/// each up to 4 s, and about 7 s together since the second is not asked
/// when the first is cut; the script's wait of up to 10 s for the
/// lockfile; and the owner's own login script, read for its `PATH`, which
/// has no limit.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long a copy goes on without `ssh` taking a byte of the bundle. The
/// copy has no limit as a whole: a large bundle on a slow link takes as
/// long as it takes.
const COPY_STALL: Duration = Duration::from_secs(60);
/// How long a copy waits for its answer once the whole bundle was sent: the
/// other machine's `tar` writing the last of it, the count of what it
/// unpacked, and the copied daemon's `--version`, which has 5 s there (6 s
/// with the kill) where the machine has a usable `timeout`, and no limit of
/// its own only where it has none.
const COPY_FINISH: Duration = Duration::from_secs(60);
/// How long an activation gets, `ssh` included. It can spend: `ssh`'s own
/// connection (`ConnectTimeout=10`); the stop, up to 17 s (15 s after
/// SIGTERM, then 2 s after SIGKILL) and, where the machine has no `/proc`,
/// up to 3 s more of looks that each start a `ps` (see [`STOP_LIMIT`]); the
/// moves of `bin`, `bin.new` and `bin.old`, renames in one folder; and all
/// of the start's body, as [`START_LIMIT`] says it: the two questions,
/// about 7 s together, the wait of up to 10 s for the lockfile, and the
/// owner's own login script, read for its `PATH`, which has no limit. About
/// 44 s before that script, 47 s where each look starts a `ps`.
const ACTIVATE_LIMIT: Duration = Duration::from_secs(60);
/// How long a stop gets, `ssh` included. It can spend: `ssh`'s own
/// connection (`ConnectTimeout=10`), then up to 15 s after SIGTERM and 2 s
/// after SIGKILL, in 85 ticks of 0.2 s (`sleep` itself started each time
/// where it is no builtin), each followed by a look at the process:
/// `kill -0` and its name, read from `/proc` where there is one and from a
/// `ps` started for each look where there is none (macOS), about 1 to 3 s
/// in all there. 27 s, and up to 3 s of looks: 30 s, with 5 s to spare.
const STOP_LIMIT: Duration = Duration::from_secs(35);
/// How long the log's read gets, `ssh` included: `ssh`'s own connection
/// (`ConnectTimeout=10`) and the read of at most 256 KiB of the log there;
/// nothing in it waits.
const LOG_LIMIT: Duration = Duration::from_secs(20);
/// The most lines of the daemon's log a start that failed reports.
const LOG_LINES: usize = 20;
/// The most lines of the daemon's log the log's read keeps.
const SHOWN_LOG_LINES: usize = 200;
/// The most characters of each line of the log the log's read keeps.
const SHOWN_LOG_CHARS: usize = 1000;
/// The shortest run of hex digits a line of the log never shows: a token's
/// and a fingerprint's length.
const HIDDEN_HEX_RUN: usize = 64;
/// What such a run is shown as.
const HIDDEN: &str = "[hidden]";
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
    /// Into <home>/bin.new, checked against `expected`'s line (stall 60 s, finish 60 s).
    fn copy<'a>(
        &'a self,
        bundle: &'a Bundle,
        expected: &'a DaemonVersion,
        progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>>;
    /// Stops the daemon there, puts bin.new in bin's place, starts the daemon as start does
    /// (ACTIVATE_LIMIT, 60 s; its doc names what it can spend: the connection, stop's 17 s, the
    /// moves, the two questions' 7 s, the 10 s wait, the owner's login script).
    ///
    /// No start of the same home may run from before the copy until the activation has ended:
    /// the caller holds its link to that daemon off (see [`super::run_install`]). A daemon still
    /// starting has no lockfile yet, so the stop does not see it, and a start between the stop's
    /// last look and the moves launches the old `bin`; the activation then answers Ok with the
    /// old program running.
    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;
    /// STOP_LIMIT, 35 s (the connection, 15 s for SIGTERM, 2 s after SIGKILL, the looks between
    /// its ticks).
    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>>;
    /// LOG_LIMIT, 20 s.
    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>>;
    /// MACHINE_SCRIPT (home, the HTTPS port or empty, the mount table; MACHINE_LIMIT 30 s), then
    /// TOOLS_SCRIPT (the two FINDER_FIXED_DIRS; TOOLS_LIMIT 45 s), then OWN_CONNECTION_SCRIPT on
    /// a connection of its own (OWN_CONNECTION_LIMIT 20 s). Err: the first call's failure (SSH,
    /// NoCheck, BadAnswer), and nothing more is run.
    ///
    /// `connected` is called once, when the first call (MACHINE_SCRIPT) answered and was read,
    /// before the tools' call and the connection of its own. Never called when that call fails.
    fn check_machine<'a>(
        &'a self,
        connected: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>>;
    /// What the daemon the lockfile `info` names says it is: one health request (5 s) over a path
    /// of its own (the whole question can take about 50 seconds: a route 10 s, then a pinned
    /// connection 5 s with its handshake 10 s, or a port-forward ready within 15 s, and one health
    /// request of 5 s), HTTPS pinned to `info`'s fingerprint where this runtime has HTTPS and the
    /// daemon listens, else an SSH port-forward to its loopback port. Its version and protocol,
    /// whatever they are. Err: it could not be reached, another pid answered, or no version
    /// (`NotAnswering { in_a_row: 1 }`), or SSH's own failure, or `NoLocalRelay` (the relay for
    /// it could not open on this computer). Changes nothing there; nothing of it is kept or
    /// logged.
    fn ask_running<'a>(
        &'a self,
        info: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>>;
}

/// The end of run/daemon.log there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonLog {
    /// At most the last 200 lines of its last 256 KiB, each with every run of 64 or more ASCII
    /// hex digits replaced by "[hidden]", then text::line(line, 1000); blank ones dropped.
    pub lines: Vec<String>,
    /// The whole file's size; None when it was not read.
    pub bytes: Option<u64>,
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

    /// The home and the listen address (empty for none), as the start and
    /// the activation take them.
    fn start_args(&self) -> [ShellWord; 2] {
        let listen = self.config.https.map_or_else(ShellWord::default, |https| {
            ShellWord::from(SocketAddr::new(https.ip, https.port))
        });
        [ShellWord::from(&self.config.home), listen]
    }

    /// The start's arguments and the mount table ([`MOUNT_TABLE`]), as the
    /// activation takes them.
    fn activate_args(&self) -> [ShellWord; 3] {
        let [home, listen] = self.start_args();
        [home, listen, mount_table()]
    }
}

fn nonce_word(nonce: &str) -> Result<ShellWord, RemoteError> {
    ShellWord::new(nonce).map_err(|e| RemoteError::BadAnswer(format!("invalid framing nonce: {e}")))
}

fn extract_frame_str(stdout: &str, nonce: &str) -> Result<String, RemoteError> {
    extract_framed(stdout, nonce)
        .map(|lines| lines.join("\n"))
        .map_err(|e| RemoteError::BadAnswer(e.to_owned()))
}

impl Remote for SshRemote {
    fn config(&self) -> &RemoteConfig {
        &self.config
    }

    /// [`CHECK_SCRIPT`] with the home, within 20 s.
    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
        Box::pin(async move {
            let nonce = new_nonce();
            let home = ShellWord::from(&self.config.home);
            let out = self
                .ssh
                .run_stdin_script(&CHECK_SCRIPT, &[nonce_word(&nonce)?, home], CHECK_LIMIT)
                .await?;
            parse_check_framed(&out.stdout, &nonce)
        })
    }

    /// [`START_SCRIPT`] with the home and the listen address (empty for
    /// none), within 30 s. Exit 4 from the daemon, with its line saying the
    /// address is in use: PortInUse with the configured port; any other
    /// end: DidNotStart.
    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        Box::pin(async move {
            let nonce = new_nonce();
            let [home, listen] = self.start_args();
            let out = self
                .ssh
                .run_stdin_script(
                    &START_SCRIPT,
                    &[nonce_word(&nonce)?, home, listen],
                    START_LIMIT,
                )
                .await?;
            let framed = extract_frame_str(&out.stdout, &nonce)?;
            parse_start(&framed, self.config.https.map(|https| https.port))
        })
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        Box::pin(self.ssh.route())
    }

    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        Box::pin(self.ssh.forward(remote_port))
    }

    /// [`copy_unpack_command`] with nonce, home, `expected`'s line, how many
    /// entries the bundle's tar stream holds and the mount table ([`MOUNT_TABLE`]),
    /// that stream as its standard input ([`write_tar`]).
    fn copy<'a>(
        &'a self,
        bundle: &'a Bundle,
        expected: &'a DaemonVersion,
        progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>> {
        Box::pin(async move {
            let line = ShellWord::new(&expected.line()).map_err(|_| RemoteError::CopyFailed {
                last_line: "this app's version line cannot be sent there".to_owned(),
            })?;
            // Digits: always a word.
            let entries =
                ShellWord::new(&bundle.files.len().to_string()).expect("a number is a shell word");
            let nonce = new_nonce();
            let args = [
                nonce_word(&nonce)?,
                ShellWord::from(&self.config.home),
                line,
                entries,
                mount_table(),
            ];
            let stream = bundle.clone();
            let out = self
                .ssh
                .run_with_input_command(
                    copy_unpack_command(),
                    &args,
                    move |pipe| write_tar(&stream, pipe),
                    progress,
                    COPY_STALL,
                    COPY_FINISH,
                )
                .await
                .map_err(|e| match e {
                    RemoteError::SshFailed { last_line } => RemoteError::CopyFailed { last_line },
                    RemoteError::SshTimedOut => RemoteError::CopyFailed {
                        last_line: "no answer in time".to_owned(),
                    },
                    RemoteError::BadAnswer(what) => RemoteError::CopyFailed {
                        last_line: clean(&what),
                    },
                    other => other,
                })?;
            let framed = extract_framed(&out.stdout, &nonce)
                .map(|lines| lines.join("\n"))
                .map_err(|e| RemoteError::CopyFailed {
                    last_line: e.to_owned(),
                })?;
            parse_copy(&framed, &bundle.folder, expected)
        })
    }

    /// [`ACTIVATE_SCRIPT`] with nonce, home, listen address, and mount table
    /// ([`MOUNT_TABLE`]), within [`ACTIVATE_LIMIT`].
    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        Box::pin(async move {
            let nonce = new_nonce();
            let [home, listen, table] = self.activate_args();
            let out = self
                .ssh
                .run_stdin_script(
                    &ACTIVATE_SCRIPT,
                    &[nonce_word(&nonce)?, home, listen, table],
                    ACTIVATE_LIMIT,
                )
                .await?;
            let framed = extract_frame_str(&out.stdout, &nonce)?;
            parse_activate(&framed, self.config.https.map(|https| https.port))
        })
    }

    /// [`STOP_SCRIPT`] with nonce and home, within [`STOP_LIMIT`].
    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>> {
        Box::pin(async move {
            let nonce = new_nonce();
            let home = ShellWord::from(&self.config.home);
            let out = self
                .ssh
                .run_stdin_script(&STOP_SCRIPT, &[nonce_word(&nonce)?, home], STOP_LIMIT)
                .await?;
            let framed = extract_frame_str(&out.stdout, &nonce)?;
            parse_stop(&framed)
        })
    }

    /// [`LOG_SCRIPT`] with nonce and home, within [`LOG_LIMIT`].
    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>> {
        Box::pin(async move {
            let nonce = new_nonce();
            let home = ShellWord::from(&self.config.home);
            let out = self
                .ssh
                .run_stdin_script(&LOG_SCRIPT, &[nonce_word(&nonce)?, home], LOG_LIMIT)
                .await?;
            let framed = extract_frame_str(&out.stdout, &nonce)?;
            parse_log(&framed)
        })
    }

    /// [`MACHINE_SCRIPT`], [`TOOLS_SCRIPT`], and [`OWN_CONNECTION_SCRIPT`].
    fn check_machine<'a>(
        &'a self,
        connected: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>> {
        Box::pin(async move {
            let port = self
                .config
                .https
                .map_or_else(ShellWord::default, |https| ShellWord::from(https.port));
            let m_nonce = new_nonce();
            let m_args = [
                nonce_word(&m_nonce)?,
                ShellWord::from(&self.config.home),
                port,
                mount_table(),
            ];
            let out = self
                .ssh
                .run_stdin_script(&MACHINE_SCRIPT, &m_args, MACHINE_LIMIT)
                .await?;
            let (check, machine) = parse_machine_framed(&out.stdout, &m_nonce)?;
            connected();
            // Absolute paths of plain characters: always words.
            let fixed = FINDER_FIXED_DIRS
                .map(|dir| ShellWord::new(dir).expect("a fixed folder is a shell word"));
            let t_nonce = new_nonce();
            let t_args = [
                nonce_word(&t_nonce)?,
                fixed[0].clone(),
                fixed[1].clone(),
                ShellWord::from(&self.config.home),
            ];
            let tools = self
                .ssh
                .run_stdin_script(&TOOLS_SCRIPT, &t_args, TOOLS_LIMIT)
                .await
                .and_then(|out| parse_tools_framed(&out.stdout, &t_nonce));
            let o_nonce = new_nonce();
            let own_connection = self
                .ssh
                .run_stdin_script_on_own_connection(
                    &OWN_CONNECTION_SCRIPT,
                    &[nonce_word(&o_nonce)?],
                    OWN_CONNECTION_LIMIT,
                )
                .await
                .and_then(|out| parse_own_connection_framed(&out.stdout, &o_nonce));
            Ok(MachineCheck {
                check,
                machine,
                tools,
                own_connection,
            })
        })
    }

    /// [`Connector::ask`] on a [`Connector`] of its own, over
    /// `SshRemote::new(self.config.clone())`: its relay, its forward (an
    /// `ssh` of its own) and its connections go when this ends, whatever the
    /// ending, its future dropped half way included. The bounds are its
    /// path's (a route 10 s, a pinned connection 5 s and its handshake 10 s,
    /// a forward ready within 15 s) and one health request of 5 s, again over
    /// a forward when HTTPS fails. A relay that cannot start on this
    /// computer is `NoLocalRelay` ([`relay_started`]): nothing was asked.
    fn ask_running<'a>(
        &'a self,
        info: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        Box::pin(async move {
            let own: Arc<dyn Remote> = Arc::new(SshRemote::new(self.config.clone()));
            let mut connector =
                relay_started(Connector::start(own, DaemonVersion::this_build()).await)?;
            connector.ask(info).await
        })
    }
}

/// The question's [`Connector`], or `NoLocalRelay` when its relay could not
/// start on this computer: a failure here, never one of the daemon there.
/// The error's own text (a local socket's) is not kept; its kind is logged.
fn relay_started(started: std::io::Result<Connector>) -> Result<Connector, RemoteError> {
    started.map_err(|e| {
        tracing::debug!(kind = ?e.kind(), "the relay for the question could not be opened");
        RemoteError::NoLocalRelay
    })
}

/// What [`COPY_SCRIPT`] printed, after any login script's noise: from
/// `copied=` on. `copied=1` is Ok; after `copied=0`, the first `failed=`
/// is CopyFailed and the first `got=` WrongBundle, each line cleaned as
/// `ssh`'s last line is (`got` None when nothing is left of it), and the
/// first `not_ours=` is CopyFailed with the line of [`not_ours`].
#[derive(serde::Deserialize)]
struct VerifyCopyJson {
    copied: bool,
    #[serde(default)]
    failed: Option<String>,
    #[serde(default)]
    got: Option<String>,
    #[serde(default)]
    not_ours: Option<String>,
    #[serde(default)]
    operation_in_progress: Option<bool>,
}

#[derive(serde::Deserialize)]
struct ActivateJson {
    #[serde(default)]
    stopped: Option<bool>,
    #[serde(default)]
    moved: Option<bool>,
    #[serde(default)]
    not_ours: Option<String>,
    #[serde(default)]
    failed: Option<String>,
    #[serde(default)]
    started: Option<bool>,
    #[serde(default)]
    lock: Option<DaemonInfo>,
    #[serde(default)]
    exit: Option<Option<i32>>,
    #[serde(default)]
    log: Option<Vec<String>>,
    #[serde(default)]
    operation_in_progress: Option<bool>,
}

#[derive(serde::Deserialize)]
struct StopJson {
    #[serde(default)]
    stopped: Option<bool>,
    #[serde(default)]
    operation_in_progress: Option<bool>,
}

#[derive(serde::Deserialize)]
struct LogJson {
    bytes: u64,
    lines: Vec<String>,
}

#[derive(serde::Deserialize)]
struct StartJson {
    #[serde(default)]
    started: Option<bool>,
    #[serde(default)]
    lock: Option<DaemonInfo>,
    #[serde(default)]
    exit: Option<Option<i32>>,
    #[serde(default)]
    log: Option<Vec<String>>,
    #[serde(default)]
    operation_in_progress: Option<bool>,
}

pub fn parse_copy(stdout: &str, folder: &Path, needed: &DaemonVersion) -> Result<(), RemoteError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        let resp: VerifyCopyJson = serde_json::from_str(trimmed)
            .map_err(|_| RemoteError::BadAnswer("the copy printed invalid JSON".to_owned()))?;
        if resp.operation_in_progress == Some(true) {
            return Err(RemoteError::OperationInProgress);
        }
        if resp.copied {
            return Ok(());
        }
        if let Some(not_ours_folder) = resp.not_ours {
            return Err(not_ours(&not_ours_folder));
        }
        if let Some(failed) = resp.failed {
            return Err(RemoteError::CopyFailed {
                last_line: clean(&failed),
            });
        }
        if let Some(got) = resp.got {
            let got = clean(&got);
            return Err(RemoteError::WrongBundle {
                folder: folder.to_path_buf(),
                got: (!got.is_empty()).then_some(got),
                needed: needed.clone(),
            });
        }
        return Err(RemoteError::BadAnswer(
            "the copy printed neither failed, not_ours nor got".to_owned(),
        ));
    }
    if stdout.lines().any(|line| line == "operation_in_progress=1") {
        return Err(RemoteError::OperationInProgress);
    }
    let mut lines = stdout
        .lines()
        .skip_while(|line| !line.starts_with("copied="));
    match lines.next() {
        Some("copied=1") => Ok(()),
        Some("copied=0") => {
            for line in lines {
                if let Some(failed) = line.strip_prefix("failed=") {
                    return Err(RemoteError::CopyFailed {
                        last_line: clean(failed),
                    });
                }
                if let Some(folder) = line.strip_prefix("not_ours=") {
                    return Err(not_ours(folder));
                }
                if let Some(got) = line.strip_prefix("got=") {
                    let got = clean(got);
                    return Err(RemoteError::WrongBundle {
                        folder: folder.to_path_buf(),
                        got: (!got.is_empty()).then_some(got),
                        needed: needed.clone(),
                    });
                }
            }
            Err(RemoteError::BadAnswer(
                "the copy printed neither failed=, not_ours= nor got=".to_owned(),
            ))
        }
        _ => Err(RemoteError::BadAnswer(
            "the copy printed neither copied=1 nor copied=0".to_owned(),
        )),
    }
}

pub fn parse_activate(stdout: &str, https_port: Option<u16>) -> Result<DaemonInfo, RemoteError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        let resp: ActivateJson = serde_json::from_str(trimmed).map_err(|_| {
            RemoteError::BadAnswer("the activation printed invalid JSON".to_owned())
        })?;
        if resp.operation_in_progress == Some(true) {
            return Err(RemoteError::OperationInProgress);
        }
        if resp.stopped == Some(false) {
            return Err(RemoteError::DidNotStop);
        }
        if let Some(not_ours_folder) = resp.not_ours {
            return Err(not_ours(&not_ours_folder));
        }
        if resp.moved == Some(false) {
            return Err(RemoteError::CopyFailed {
                last_line: resp.failed.map_or_else(String::new, |f| clean(&f)),
            });
        }
        if resp.moved == Some(true) {
            return parse_start_json_fields(
                resp.started,
                resp.lock,
                resp.exit,
                resp.log,
                https_port,
            );
        }
        return Err(RemoteError::BadAnswer(
            "the activation printed neither moved=1 nor moved=0".to_owned(),
        ));
    }
    if let Some(err) = stdout.lines().find_map(|line| line.strip_prefix("error=")) {
        return Err(RemoteError::BadAnswer(err.to_owned()));
    }
    if stdout.lines().any(|line| line == "operation_in_progress=1") {
        return Err(RemoteError::OperationInProgress);
    }
    let mut lines = stdout
        .lines()
        .skip_while(|line| !line.starts_with("stopped=") && !line.starts_with("moved="));
    let mut first = lines.next();
    match first {
        Some("stopped=1") => first = lines.next(),
        Some("stopped=0") => return Err(RemoteError::DidNotStop),
        _ => {}
    }
    match first {
        Some("moved=1") => {
            let rest: String = lines.flat_map(|line| [line, "\n"]).collect();
            parse_start(&rest, https_port)
        }
        Some("moved=0") => {
            for line in lines {
                if let Some(folder) = line.strip_prefix("not_ours=") {
                    return Err(not_ours(folder));
                }
                if let Some(failed) = line.strip_prefix("failed=") {
                    return Err(RemoteError::CopyFailed {
                        last_line: clean(failed),
                    });
                }
            }
            Err(RemoteError::CopyFailed {
                last_line: String::new(),
            })
        }
        _ => Err(RemoteError::BadAnswer(
            "the activation printed neither moved=1 nor moved=0".to_owned(),
        )),
    }
}

/// The folders a copy or an activation may refuse to touch, as their
/// `not_ours=` names them.
const NOT_OURS_FOLDERS: [&str; 4] = ["bin", "bin.new", "bin.old", "bin.part"];

/// What a copy or an activation that refused to touch `folder` there (a
/// `not_ours=` line: it is not SmithAgents' own, see [`COPY_SCRIPT`]) fails
/// with: CopyFailed with the line `the folder <folder> there is not a
/// SmithAgents daemon's, and was left as it is`, which the app reads after
/// "Copying the daemon to <name> failed: ". A script cannot print it
/// itself: a script holds no `'`. A name that is not one of
/// [`NOT_OURS_FOLDERS`] is BadAnswer.
fn not_ours(folder: &str) -> RemoteError {
    match NOT_OURS_FOLDERS.iter().find(|name| **name == folder) {
        Some(name) => RemoteError::CopyFailed {
            last_line: format!(
                "the folder {name} there is not a SmithAgents daemon's, and was left as it is"
            ),
        },
        None => RemoteError::BadAnswer("the folder left as it is has no known name".to_owned()),
    }
}

/// What [`STOP_SCRIPT`] printed, after any login script's noise:
/// `stopped=1` is Ok, `stopped=0` DidNotStop.
pub fn parse_stop(stdout: &str) -> Result<(), RemoteError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        let resp: StopJson = serde_json::from_str(trimmed)
            .map_err(|_| RemoteError::BadAnswer("the stop printed invalid JSON".to_owned()))?;
        if resp.operation_in_progress == Some(true) {
            return Err(RemoteError::OperationInProgress);
        }
        return match resp.stopped {
            Some(true) => Ok(()),
            Some(false) => Err(RemoteError::DidNotStop),
            None => Err(RemoteError::BadAnswer(
                "the stop printed neither stopped=1 nor stopped=0".to_owned(),
            )),
        };
    }
    if let Some(err) = stdout.lines().find_map(|line| line.strip_prefix("error=")) {
        return Err(RemoteError::BadAnswer(err.to_owned()));
    }
    if stdout.lines().any(|line| line == "operation_in_progress=1") {
        return Err(RemoteError::OperationInProgress);
    }
    match stdout.lines().find(|line| line.starts_with("stopped=")) {
        Some("stopped=1") => Ok(()),
        Some("stopped=0") => Err(RemoteError::DidNotStop),
        _ => Err(RemoteError::BadAnswer(
            "the stop printed neither stopped=1 nor stopped=0".to_owned(),
        )),
    }
}

/// What [`LOG_SCRIPT`] printed, after any login script's noise: either JSON
/// from `smithagentsd log` or `log_bytes=` / `log_begin=1`.
pub fn parse_log(stdout: &str) -> Result<DaemonLog, RemoteError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        let resp: LogJson = serde_json::from_str(trimmed).map_err(|_| {
            RemoteError::BadAnswer("the log's read printed invalid JSON".to_owned())
        })?;
        let mut shown: Vec<String> = resp
            .lines
            .iter()
            .map(|line| text::line(&hide_hex_runs(line), SHOWN_LOG_CHARS))
            .filter(|line| !line.is_empty())
            .collect();
        shown.drain(..shown.len().saturating_sub(SHOWN_LOG_LINES));
        return Ok(DaemonLog {
            lines: shown,
            bytes: Some(resp.bytes),
        });
    }
    if let Some(first_line) = stdout.lines().find(|line| !line.is_empty()) {
        if let Some(err) = first_line.strip_prefix("error=") {
            return Err(RemoteError::BadAnswer(err.to_owned()));
        }
    }
    let mut lines = stdout
        .lines()
        .skip_while(|line| !line.starts_with("log_bytes="));
    let bytes = lines
        .next()
        .and_then(|line| line.strip_prefix("log_bytes="))
        .map(str::trim)
        .filter(|size| !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|size| size.parse().ok());
    if lines.next() != Some("log_begin=1") {
        return Err(RemoteError::BadAnswer(
            "the log's read printed no log_bytes= and log_begin=1".to_owned(),
        ));
    }
    let mut shown: Vec<String> = lines
        .map(|line| text::line(&hide_hex_runs(line), SHOWN_LOG_CHARS))
        .filter(|line| !line.is_empty())
        .collect();
    shown.drain(..shown.len().saturating_sub(SHOWN_LOG_LINES));
    Ok(DaemonLog {
        lines: shown,
        bytes,
    })
}

/// `line` with each run of [`HIDDEN_HEX_RUN`] or more ASCII hex digits
/// replaced by [`HIDDEN`]: a token or a fingerprint is never shown.
fn hide_hex_runs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut run = String::new();
    for c in line.chars() {
        if c.is_ascii_hexdigit() {
            run.push(c);
            continue;
        }
        push_run(&mut out, &mut run);
        out.push(c);
    }
    push_run(&mut out, &mut run);
    out
}

/// Ends a run of hex digits into `out`: [`HIDDEN`] in its place when it is
/// long enough to be a secret.
fn push_run(out: &mut String, run: &mut String) {
    if run.len() >= HIDDEN_HEX_RUN {
        out.push_str(HIDDEN);
    } else {
        out.push_str(run);
    }
    run.clear();
}

/// What [`START_SCRIPT`] printed, after any login script's noise:
/// `started=1` and the first `lock=` after it is the daemon's lockfile;
/// `started=0`, its `exit=` (empty: no code, the daemon did not end in
/// time) and, after `log_begin=1`, the log's lines, which are shown in a
/// sentence: each run of 64 or more hex digits hidden as the log's read
/// hides it ([`parse_log`]), then cleaned and bounded as `ssh`'s last line
/// is, blank ones dropped, the last [`LOG_LINES`] kept. `https_port` is the port the
/// daemon was given with `--listen`, if any.
fn parse_start_json_fields(
    started: Option<bool>,
    lock: Option<DaemonInfo>,
    exit: Option<Option<i32>>,
    log: Option<Vec<String>>,
    https_port: Option<u16>,
) -> Result<DaemonInfo, RemoteError> {
    match started {
        Some(true) => lock.ok_or_else(|| {
            RemoteError::BadAnswer("a running daemon came without its lockfile".to_owned())
        }),
        Some(false) => {
            let exit = exit.flatten();
            let mut sanitized: Vec<String> = log
                .unwrap_or_default()
                .into_iter()
                .map(|line| clean(&hide_hex_runs(&line)))
                .filter(|line| !line.is_empty())
                .collect();
            sanitized.drain(..sanitized.len().saturating_sub(LOG_LINES));
            match (exit, https_port) {
                (Some(4), Some(port)) if sanitized.last().is_some_and(|line| in_use(line)) => {
                    Err(RemoteError::PortInUse { port })
                }
                _ => Err(RemoteError::DidNotStart {
                    exit,
                    log: sanitized,
                }),
            }
        }
        None => Err(RemoteError::BadAnswer(
            "the start printed neither started=1 nor started=0".to_owned(),
        )),
    }
}

pub fn parse_start(stdout: &str, https_port: Option<u16>) -> Result<DaemonInfo, RemoteError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        let resp: StartJson = serde_json::from_str(trimmed)
            .map_err(|_| RemoteError::BadAnswer("the start printed invalid JSON".to_owned()))?;
        if resp.operation_in_progress == Some(true) {
            return Err(RemoteError::OperationInProgress);
        }
        return parse_start_json_fields(resp.started, resp.lock, resp.exit, resp.log, https_port);
    }
    if let Some(err) = stdout.lines().find_map(|line| line.strip_prefix("error=")) {
        return Err(RemoteError::BadAnswer(err.to_owned()));
    }
    if stdout.lines().any(|line| line == "operation_in_progress=1") {
        return Err(RemoteError::OperationInProgress);
    }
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
            let mut log: Vec<String> = lines
                .map(|line| clean(&hide_hex_runs(line)))
                .filter(|line| !line.is_empty())
                .collect();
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

    /// A relay that cannot start on this computer is said as such, never as
    /// a daemon there that did not answer.
    #[test]
    fn a_relay_that_cannot_open_here_is_no_local_relay() {
        for kind in [
            std::io::ErrorKind::AddrNotAvailable,
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::Other,
        ] {
            let started = relay_started(Err(std::io::Error::from(kind)));
            assert_eq!(started.unwrap_err(), RemoteError::NoLocalRelay, "{kind:?}");
        }
    }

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
        // A run of 64 hex digits (a token's, a fingerprint's) is hidden, as
        // the log's read hides it.
        let token = "0123456789abcdef".repeat(4);
        let out = not_started("1", &[&format!("token={token} at start")]);
        let RemoteError::DidNotStart { log, .. } = parse_start(&out, None).unwrap_err() else {
            panic!("not DidNotStart")
        };
        assert_eq!(log, ["token=[hidden] at start"]);
    }

    #[test]
    fn a_copy_is_its_answer() {
        let folder = Path::new("/path/to/daemons/linux-x86_64");
        let needed = DaemonVersion::this_build();
        let copy = |out: &str| parse_copy(out, folder, &needed);
        assert_eq!(copy("copied=1\n"), Ok(()));
        // After a login script's noise, which may look like an answer.
        assert_eq!(copy("got=x\nfailed=y\ncopied=1\n"), Ok(()));
        assert_eq!(
            copy("copied=0\nfailed=tar: write error\n"),
            Err(RemoteError::CopyFailed {
                last_line: "tar: write error".into()
            })
        );
        // A stream cut between two entries, which tar took whole.
        assert_eq!(
            copy("copied=0\nfailed=the copy was cut short\n"),
            Err(RemoteError::CopyFailed {
                last_line: "the copy was cut short".into()
            })
        );
        // Cleaned as ssh's last line is: no escape reaches a sentence.
        assert_eq!(
            copy("copied=0\nfailed=\u{1b}[31mmkdir: no\u{202e}\n"),
            Err(RemoteError::CopyFailed {
                last_line: "[31mmkdir: no".into()
            })
        );
        assert_eq!(
            copy("copied=0\ngot=smithagentsd 0.1.0 protocol 99\n"),
            Err(RemoteError::WrongBundle {
                folder: folder.to_path_buf(),
                got: Some("smithagentsd 0.1.0 protocol 99".into()),
                needed: needed.clone()
            })
        );
        for nothing in ["copied=0\ngot=\n", "copied=0\ngot= \u{7}\n"] {
            assert_eq!(
                copy(nothing),
                Err(RemoteError::WrongBundle {
                    folder: folder.to_path_buf(),
                    got: None,
                    needed: needed.clone()
                }),
                "{nothing:?}"
            );
        }
        let long = format!("copied=0\ngot={}\n", "x".repeat(4096));
        let Err(RemoteError::WrongBundle { got: Some(got), .. }) = copy(&long) else {
            panic!("not WrongBundle");
        };
        assert_eq!(got.chars().count(), 256);
        for bad in [
            "",
            "Welcome\n",
            "copied=2\n",
            "copied=0\n",
            "copied=0\nnoise\n",
        ] {
            assert!(
                matches!(copy(bad), Err(RemoteError::BadAnswer(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn an_activation_stops_moves_then_starts() {
        let info = daemon();
        let lock = serde_json::to_string(&info).unwrap();
        assert_eq!(
            parse_activate(
                &format!("Welcome\nstopped=1\nmoved=1\nstarted=1\nlock={lock}\n"),
                None
            ),
            Ok(info.clone())
        );
        // The start's answer after the move is read as the start's: a
        // started=1 of a login script before it is not the start's.
        assert_eq!(
            parse_activate(
                &format!("started=1\nlock={{}}\nstopped=1\nmoved=1\nstarted=1\nlock={lock}\n"),
                None
            ),
            Ok(info)
        );
        assert_eq!(
            parse_activate("stopped=0\n", None),
            Err(RemoteError::DidNotStop)
        );
        assert_eq!(
            parse_activate("moved=0\nfailed=nothing was copied there\n", None),
            Err(RemoteError::CopyFailed {
                last_line: "nothing was copied there".into()
            })
        );
        // A move that failed: the old daemon was started again, and the
        // answer is the failed move all the same.
        assert_eq!(
            parse_activate(
                "stopped=1\nmoved=0\nfailed=mv: rename bin.new to bin: Permission denied\n\
                 started=1\nlock={}\n",
                None
            ),
            Err(RemoteError::CopyFailed {
                last_line: "mv: rename bin.new to bin: Permission denied".into()
            })
        );
        assert_eq!(
            parse_activate(
                &format!(
                    "stopped=1\nmoved=1\nstarted=0\nexit=4\nlog_begin=1\n\
                     smithagentsd: could not listen on 0.0.0.0:7443: {LISTEN_IN_USE}: in use\n"
                ),
                Some(7443)
            ),
            Err(RemoteError::PortInUse { port: 7443 })
        );
        assert_eq!(
            parse_activate(
                "stopped=1\nmoved=1\nstarted=0\nexit=7\nlog_begin=1\nboom\n",
                None
            ),
            Err(RemoteError::DidNotStart {
                exit: Some(7),
                log: vec!["boom".into()]
            })
        );
        for bad in [
            "",
            "stopped=1\n",
            "stopped=2\nmoved=1\n",
            "stopped=1\nmoved=1\n",
        ] {
            assert!(
                matches!(parse_activate(bad, None), Err(RemoteError::BadAnswer(_))),
                "{bad:?}"
            );
        }
    }

    /// A copy or an activation that refused to touch a folder there names
    /// it by `not_ours=`: the line the app shows is made here, for the
    /// four folders a script tests and no other name.
    #[test]
    fn a_folder_left_as_it_is_is_its_line() {
        let needed = DaemonVersion::this_build();
        let folder = Path::new("/path/to/bundle");
        for name in ["bin", "bin.new", "bin.old", "bin.part"] {
            let line = format!(
                "the folder {name} there is not a SmithAgents daemon's, and was left as it is"
            );
            let refused = RemoteError::CopyFailed { last_line: line };
            let copy = format!("Welcome\ncopied=0\nnot_ours={name}\n");
            assert_eq!(
                parse_copy(&copy, folder, &needed),
                Err(refused.clone()),
                "{name}"
            );
            let activation = format!("moved=0\nnot_ours={name}\n");
            assert_eq!(parse_activate(&activation, None), Err(refused), "{name}");
        }
        for odd in ["", "bin/x", "/path/to/bin", "BIN", "bin "] {
            let copy = format!("copied=0\nnot_ours={odd}\n");
            assert!(
                matches!(
                    parse_copy(&copy, folder, &needed),
                    Err(RemoteError::BadAnswer(_))
                ),
                "{odd:?}"
            );
            let activation = format!("moved=0\nnot_ours={odd}\n");
            assert!(
                matches!(
                    parse_activate(&activation, None),
                    Err(RemoteError::BadAnswer(_))
                ),
                "{odd:?}"
            );
        }
        // An activation's failed= is read as before.
        assert_eq!(
            parse_activate("moved=0\nfailed=nothing was copied there\n", None),
            Err(RemoteError::CopyFailed {
                last_line: "nothing was copied there".into()
            })
        );
    }

    #[test]
    fn a_stop_is_its_answer() {
        assert_eq!(parse_stop("Welcome\nstopped=1\n"), Ok(()));
        assert_eq!(parse_stop("stopped=0\n"), Err(RemoteError::DidNotStop));
        for bad in ["", "stopped=\n", "stopped=2\n"] {
            assert!(
                matches!(parse_stop(bad), Err(RemoteError::BadAnswer(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_log_is_cleaned_bounded_and_hides_secrets() {
        let mut out = "Welcome\nlog_bytes=  34000000\nlog_begin=1\n".to_owned();
        for n in 1..=250 {
            out.push_str(&format!("line {n}\n"));
        }
        let log = parse_log(&out).unwrap();
        assert_eq!(log.bytes, Some(34_000_000));
        assert_eq!(log.lines.len(), 200);
        assert_eq!(log.lines[0], "line 51");

        let token = "0123456789abcdef".repeat(4);
        let log = parse_log(&format!(
            "log_bytes=x\nlog_begin=1\n\ntoken={token}\n{token}{token}\n\
             x{}z\n{}\n\u{1b}[1mbold\u{202e}\tend\n   \n{}\n",
            "f".repeat(63),
            "E".repeat(64),
            "y".repeat(2000)
        ))
        .unwrap();
        assert_eq!(log.bytes, None);
        assert_eq!(
            log.lines,
            [
                "token=[hidden]".to_owned(),
                "[hidden]".to_owned(),
                // 63 are not a secret's length ("x" and "z" are no hex).
                format!("x{}z", "f".repeat(63)),
                "[hidden]".to_owned(),
                "[1mbold end".to_owned(),
                format!("{}\u{2026}", "y".repeat(999)),
            ]
        );
        assert_eq!(
            parse_log("log_bytes=0\nlog_begin=1\n").unwrap(),
            DaemonLog {
                lines: Vec::new(),
                bytes: Some(0)
            }
        );
        for bad in ["", "log_bytes=1\n", "log_begin=1\nlog_bytes=1\n"] {
            assert!(
                matches!(parse_log(bad), Err(RemoteError::BadAnswer(_))),
                "{bad:?}"
            );
        }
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
