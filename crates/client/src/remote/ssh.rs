//! Running commands on the remote with the system's `ssh`, at the path the
//! configuration names.
//!
//! Every call is `ssh -T -o BatchMode=yes -o ConnectTimeout=10
//! -o ServerAliveInterval=15 -o ServerAliveCountMax=3 [-p <port>] --
//! <destination> <command>` (a forward adds its own options before `--`;
//! `ssh -G` has `-p` alone). The destination is a checked [`Destination`],
//! which never starts with `-`, and is one argument after `--`. A remote
//! command is `sh -c '<script>' smithagents <arguments>`: the script is a
//! fixed text of this crate checked once ([`Script`]) and each argument one
//! checked word ([`ShellWord`]) in single quotes, so the owner's login shell
//! and then `sh` read no value as anything but itself.
//!
//! Each call has a time limit; when it passes, the call's whole process
//! group is killed. Standard output can carry the daemon's lockfile, token
//! included: it is never logged, and is read up to 1 MiB. Of standard error
//! only the last 4 KiB are kept, for its last line, which is cleaned of
//! control characters and cut to 256 characters.

use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use super::config::{
    parse_address, unquotable, Destination, InvalidRemote, RemoteConfig, RemoteHome,
};
use super::error::RemoteError;

/// The options of every call but `ssh -G`, before `-p`.
const OPTIONS: [&str; 9] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=10",
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
];
/// What a forward adds to [`OPTIONS`]: no command, and an exit when the
/// forward cannot be set up (its local port taken, say).
const FORWARD_OPTIONS: [&str; 3] = ["-N", "-o", "ExitOnForwardFailure=yes"];
/// `ssh -G` makes no connection.
const ROUTE_LIMIT: Duration = Duration::from_secs(10);
/// How long a forward gets until its local port accepts.
const FORWARD_READY: Duration = Duration::from_secs(15);
/// How often the forward's local port is tried until then.
const FORWARD_PROBE: Duration = Duration::from_millis(50);
/// The most of a call's standard output that is read.
const STDOUT_LIMIT: usize = 1024 * 1024;
/// The end of standard error that is kept.
const STDERR_TAIL: usize = 4096;
/// The most characters of the last line kept.
const LAST_LINE_CHARS: usize = 256;
/// How long the output is still read once `ssh` exited, for what it printed
/// last: a process it left behind (a ControlPersist master, say) can hold
/// its pipes open.
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(1);
/// How long a killed call is waited for, so it is not left unreaped; past
/// that tokio reaps it once it ends.
const REAP_LIMIT: Duration = Duration::from_secs(2);

/// One argument in single quotes for the owner's login shell, which reads
/// the command line `ssh` sends before `sh` does. It refuses a single quote
/// (it ends the quotes), a backslash (`fish` reads `\\` and `\'` inside
/// single quotes as escapes), a line break (`csh` refuses one inside quotes)
/// and a NUL (no argument can hold one). With none of these inside the
/// quotes, POSIX shells, `csh` and `fish` all read the same one word.
pub fn quote(arg: &str) -> Result<String, InvalidRemote> {
    ShellWord::new(arg).map(|word| in_quotes(&word.0))
}

fn in_quotes(text: &str) -> String {
    format!("'{text}'")
}

/// One word for the remote shell: no single quote, backslash, line break or
/// NUL, so [`quote`] carries it as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellWord(String);

impl ShellWord {
    pub fn new(text: &str) -> Result<Self, InvalidRemote> {
        if text.chars().any(unquotable) {
            return Err(InvalidRemote::Characters);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A home is checked for the same characters when it is made.
impl From<&RemoteHome> for ShellWord {
    fn from(home: &RemoteHome) -> Self {
        Self(home.as_str().to_owned())
    }
}

/// A script of this crate for `sh -c`, checked once for what a [`ShellWord`]
/// refuses: it is one line, with no single quote and no backslash. `new` is
/// a `const fn`, so a script constant can be checked when it is compiled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Script(&'static str);

impl Script {
    pub const fn new(text: &'static str) -> Result<Self, InvalidRemote> {
        let bytes = text.as_bytes();
        let mut at = 0;
        // Every character refused is ASCII: a byte that is one never sits
        // inside another character's bytes.
        while at < bytes.len() {
            if unquotable(bytes[at] as char) {
                return Err(InvalidRemote::Characters);
            }
            at += 1;
        }
        Ok(Self(text))
    }

    pub const fn as_str(&self) -> &'static str {
        self.0
    }
}

/// `sh -c '<script>' smithagents <args, each quoted>`.
fn remote_command(script: &Script, args: &[ShellWord]) -> String {
    let mut command = format!("sh -c {} smithagents", in_quotes(script.0));
    for arg in args {
        command.push(' ');
        command.push_str(&in_quotes(&arg.0));
    }
    command
}

/// Runs `ssh` to one destination.
#[derive(Debug, Clone)]
pub struct Ssh {
    program: PathBuf,
    destination: Destination,
    port: Option<u16>,
}

/// How a command that ran on the remote ended. Its `Debug` leaves out
/// `stdout`, which can hold the daemon's token.
pub struct SshOutput {
    /// The command's exit code (never 255: that is [`RemoteError::SshFailed`]).
    pub status: i32,
    pub stdout: String,
    pub stderr_last_line: String,
}

impl fmt::Debug for SshOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshOutput")
            .field("status", &self.status)
            .field("stdout", &format_args!("<{} bytes>", self.stdout.len()))
            .field("stderr_last_line", &self.stderr_last_line)
            .finish()
    }
}

/// How the remote is reached, as `ssh -G` resolves the destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Direct {
        host: String,
    },
    /// Through another machine (`proxyjump` or `proxycommand`): `host` may
    /// not be reachable from this computer.
    Proxied {
        host: String,
    },
}

/// A port-forward held open; dropping it ends it (the `ssh` it started is
/// killed).
pub struct Forward {
    local_port: u16,
    _guard: Box<dyn Send + Sync>,
}

impl Forward {
    /// A forward whose local end is 127.0.0.1:`local_port`, held open for as
    /// long as `guard` lives.
    pub fn new(local_port: u16, guard: impl Send + Sync + 'static) -> Self {
        Self {
            local_port,
            _guard: Box::new(guard),
        }
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl fmt::Debug for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Forward")
            .field("local_port", &self.local_port)
            .finish_non_exhaustive()
    }
}

impl Ssh {
    pub fn new(config: &RemoteConfig) -> Self {
        Self {
            program: config.ssh_program.clone(),
            destination: config.destination.clone(),
            port: config.ssh_port,
        }
    }

    /// The arguments of one call, for `command` (already quoted): the
    /// options of every call, then `--`, the destination and `command`.
    pub fn args(&self, command: &str) -> Vec<OsString> {
        let mut args = self.options();
        self.push_destination(&mut args);
        args.push(command.into());
        args
    }

    /// Runs `sh -c '<script>' smithagents <args quoted>` there, giving up
    /// after `limit` (the call's process group is killed): SshTimedOut.
    /// Exit 255 or an end by a signal: SshFailed with stderr's last line; a
    /// program that cannot be started: SshMissing; more than 1 MiB of
    /// output: BadAnswer. Any other exit is the command's, in the output.
    /// Standard output is never logged.
    pub async fn run(
        &self,
        script: &Script,
        args: &[ShellWord],
        limit: Duration,
    ) -> Result<SshOutput, RemoteError> {
        let command = remote_command(script, args);
        let ended = self.call(self.args(&command), limit).await?;
        match ended.status.code() {
            Some(255) | None => Err(RemoteError::SshFailed {
                last_line: ended.failure_line(),
            }),
            Some(status) => Ok(SshOutput {
                status,
                stdout: ended.stdout,
                stderr_last_line: ended.last_line,
            }),
        }
    }

    /// `ssh -G [-p <port>] -- <destination>` (no connection, 10 s):
    /// `hostname`, and Proxied when `proxyjump` or `proxycommand` is set to
    /// something other than `none`. A hostname that is not an address
    /// ([`parse_address`]), or none: BadAnswer.
    pub async fn route(&self) -> Result<Route, RemoteError> {
        let mut args = vec![OsString::from("-G")];
        self.push_port(&mut args);
        self.push_destination(&mut args);
        let ended = self.call(args, ROUTE_LIMIT).await?;
        if !ended.status.success() {
            return Err(RemoteError::SshFailed {
                last_line: ended.failure_line(),
            });
        }
        read_route(&ended.stdout)
    }

    /// `ssh` with the call's options plus `-N -o ExitOnForwardFailure=yes
    /// -L 127.0.0.1:<F>:127.0.0.1:<remote_port>`, held open; ready once
    /// 127.0.0.1:<F> accepts (15 s), else ForwardFailed with the last line
    /// it printed. `F` is a port the system picked a moment before.
    pub async fn forward(&self, remote_port: u16) -> Result<Forward, RemoteError> {
        let local_port = free_local_port().map_err(|e| RemoteError::ForwardFailed {
            last_line: format!("no port is free on 127.0.0.1: {e}"),
        })?;
        let mut args = self.options();
        args.extend(FORWARD_OPTIONS.map(OsString::from));
        args.push("-L".into());
        args.push(format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}").into());
        self.push_destination(&mut args);
        let options = options_of(&args);

        let mut child = self.spawn(&args, Stdio::null())?;
        let stderr = child.stderr.take().expect("stderr is piped");
        let tail = Arc::new(Mutex::new(Tail::default()));
        let drain = tokio::spawn({
            let tail = Arc::clone(&tail);
            // Read for as long as it runs: a pipe left full would stall it.
            async move {
                let _ = read_chunks(stderr, |bytes| {
                    lock(&tail).push(bytes);
                    Ok(())
                })
                .await;
            }
        });
        let mut process = SshProcess { child, drain };

        let ready = tokio::time::timeout(FORWARD_READY, async {
            loop {
                if let Some(status) = process.child.try_wait().map_err(NotReady::Lost)? {
                    return Err(NotReady::Exited(status));
                }
                if TcpStream::connect((Ipv4Addr::LOCALHOST, local_port))
                    .await
                    .is_ok()
                {
                    return Ok(());
                }
                tokio::select! {
                    status = process.child.wait() => {
                        return Err(status.map_or_else(NotReady::Lost, NotReady::Exited));
                    }
                    () = tokio::time::sleep(FORWARD_PROBE) => {}
                }
            }
        })
        .await;
        let failed = match ready {
            Ok(Ok(())) => {
                tracing::debug!(?options, "the SSH port-forward is ready");
                return Ok(Forward::new(local_port, process));
            }
            Ok(Err(not_ready)) => not_ready,
            Err(_) => NotReady::TimedOut,
        };
        // One that exited was reaped, and is not signalled again.
        kill(&mut process.child);
        let last_line = process.last_line(&tail).await;
        reap(&mut process.child).await;
        let status = match &failed {
            NotReady::Exited(status) => status.code(),
            NotReady::Lost(_) | NotReady::TimedOut => None,
        };
        tracing::debug!(?options, ?status, "the SSH port-forward did not start");
        let last_line = match failed {
            _ if !last_line.is_empty() => last_line,
            NotReady::Exited(status) => describe(status),
            NotReady::Lost(e) => format!("ssh could not be waited for: {e}"),
            NotReady::TimedOut => format!(
                "the port-forward was not ready within {} s",
                FORWARD_READY.as_secs()
            ),
        };
        Err(RemoteError::ForwardFailed { last_line })
    }

    fn options(&self) -> Vec<OsString> {
        let mut options: Vec<OsString> = OPTIONS.map(OsString::from).into();
        self.push_port(&mut options);
        options
    }

    fn push_port(&self, args: &mut Vec<OsString>) {
        if let Some(port) = self.port {
            args.push("-p".into());
            args.push(port.to_string().into());
        }
    }

    fn push_destination(&self, args: &mut Vec<OsString>) {
        args.push("--".into());
        args.push(self.destination.as_str().into());
    }

    /// Starts `ssh` with `args`: stdin null, stderr piped, in a process group
    /// of its own, which is killed when the handle is dropped before `ssh`
    /// was reaped. A program that is not there is SshMissing; one that could
    /// not be started otherwise (not executable, too many open files, no
    /// process left) is SshFailed with the system's reason, which names no
    /// path, so the link tries again.
    fn spawn(&self, args: &[OsString], stdout: Stdio) -> Result<Running, RemoteError> {
        let mut cmd = Command::new(&self.program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.spawn().map(Running).map_err(|e| {
            tracing::debug!("the ssh program could not be started: {e}");
            if e.kind() == io::ErrorKind::NotFound {
                RemoteError::SshMissing
            } else {
                RemoteError::SshFailed {
                    last_line: clean(&format!("ssh could not be started: {e}")),
                }
            }
        })
    }

    /// One call of `ssh` with `args`, its output read as it comes, within
    /// `limit`. Logs (at debug) only the options and how it ended.
    async fn call(&self, args: Vec<OsString>, limit: Duration) -> Result<Ended, RemoteError> {
        let options = options_of(&args);
        let mut child = self.spawn(&args, Stdio::piped())?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");
        let (mut out, mut tail) = (Vec::new(), Tail::default());
        let reading = async {
            tokio::try_join!(
                read_chunks(stdout, |bytes| {
                    if out.len() + bytes.len() > STDOUT_LIMIT {
                        return Err(Lost::TooMuch);
                    }
                    out.extend_from_slice(bytes);
                    Ok(())
                }),
                read_chunks(stderr, |bytes| {
                    tail.push(bytes);
                    Ok(())
                }),
            )
            .map(|_| ())
        };
        let ended = tokio::time::timeout(limit, until_ended(&mut child, reading)).await;
        let status = match ended {
            Ok(Ok(status)) => status,
            Ok(Err(lost)) => {
                kill(&mut child);
                reap(&mut child).await;
                tracing::debug!(?options, "the output of ssh could not be read");
                return Err(lost.into());
            }
            Err(_) => {
                kill(&mut child);
                reap(&mut child).await;
                tracing::debug!(?options, "ssh did not answer in time");
                return Err(RemoteError::SshTimedOut);
            }
        };
        tracing::debug!(?options, status = ?status.code(), "ssh ended");
        Ok(Ended {
            status,
            stdout: String::from_utf8_lossy(&out).into_owned(),
            last_line: tail.last_line(),
        })
    }
}

/// The arguments before `--`: what a call logs.
fn options_of(args: &[OsString]) -> Vec<OsString> {
    args.iter()
        .take_while(|arg| *arg != "--")
        .cloned()
        .collect()
}

/// Reads the output and waits for `child`: the output until it ends, or
/// for [`DRAIN_AFTER_EXIT`] once the child exited.
async fn until_ended(
    child: &mut Child,
    reading: impl Future<Output = Result<(), Lost>>,
) -> Result<ExitStatus, Lost> {
    tokio::pin!(reading);
    tokio::select! {
        read = &mut reading => {
            read?;
            child.wait().await.map_err(Lost::Wait)
        }
        status = child.wait() => {
            let status = status.map_err(Lost::Wait)?;
            match tokio::time::timeout(DRAIN_AFTER_EXIT, &mut reading).await {
                Ok(read) => read?,
                Err(_) => tracing::debug!("ssh exited, and something still holds its output open"),
            }
            Ok(status)
        }
    }
}

/// A started `ssh`. Dropped before it was reaped (a call given up, or its
/// future dropped in the middle), it is killed with its whole process
/// group, so nothing it started is left running.
struct Running(Child);

impl std::ops::Deref for Running {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Running {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        kill(&mut self.0);
    }
}

/// Kills `child` with its process group, unless it was reaped already:
/// then its pid, the group's id, may be another process's by now.
fn kill(child: &mut Child) {
    kill_group(child.id());
    let _ = child.start_kill();
}

/// Waits for a killed child, a little.
async fn reap(child: &mut Child) {
    let _ = tokio::time::timeout(REAP_LIMIT, child.wait()).await;
}

/// Kills the process group led by `leader`. It may be gone already.
#[cfg(unix)]
fn kill_group(leader: Option<u32>) {
    use rustix::process::{kill_process_group, Pid, Signal};
    let Some(pid) = leader
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw)
    else {
        return;
    };
    if let Err(e) = kill_process_group(pid, Signal::KILL) {
        tracing::debug!("cannot kill ssh's process group: {e}");
    }
}

/// Without process groups only `ssh` itself is killed.
#[cfg(not(unix))]
fn kill_group(_leader: Option<u32>) {}

/// How a call of `ssh` ended.
struct Ended {
    status: ExitStatus,
    stdout: String,
    last_line: String,
}

impl Ended {
    /// The last line, or how `ssh` ended when it printed none.
    fn failure_line(self) -> String {
        if self.last_line.is_empty() {
            describe(self.status)
        } else {
            self.last_line
        }
    }
}

fn describe(status: ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("ssh was ended by signal {signal}");
        }
    }
    match status.code() {
        Some(code) => format!("ssh exited with code {code}"),
        None => "ssh ended".to_owned(),
    }
}

/// Why a call's output was not read to its end.
enum Lost {
    TooMuch,
    Read(io::Error),
    Wait(io::Error),
}

impl From<Lost> for RemoteError {
    fn from(lost: Lost) -> Self {
        Self::BadAnswer(match lost {
            Lost::TooMuch => format!("ssh printed more than {STDOUT_LIMIT} bytes"),
            Lost::Read(e) => format!("the output of ssh could not be read: {e}"),
            Lost::Wait(e) => format!("ssh could not be waited for: {e}"),
        })
    }
}

/// Why a forward did not become ready.
enum NotReady {
    Exited(ExitStatus),
    Lost(io::Error),
    TimedOut,
}

/// Hands each chunk read from `pipe` to `each`, until the pipe ends.
async fn read_chunks(
    mut pipe: impl AsyncRead + Unpin,
    mut each: impl FnMut(&[u8]) -> Result<(), Lost>,
) -> Result<(), Lost> {
    let mut buf = [0u8; 8192];
    loop {
        let n = pipe.read(&mut buf).await.map_err(Lost::Read)?;
        if n == 0 {
            return Ok(());
        }
        each(&buf[..n])?;
    }
}

/// The last [`STDERR_TAIL`] bytes of a stream.
#[derive(Default)]
struct Tail(Vec<u8>);

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
        let over = self.0.len().saturating_sub(STDERR_TAIL);
        self.0.drain(..over);
    }

    /// The last line that is not blank: control characters, bidirectional
    /// controls and zero-width characters removed (a tab becomes a space),
    /// trimmed, at most [`LAST_LINE_CHARS`] characters.
    fn last_line(&self) -> String {
        String::from_utf8_lossy(&self.0)
            .lines()
            .rev()
            .map(clean)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
    }
}

fn clean(line: &str) -> String {
    let line: String = line
        .chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            c if c.is_control() || unseen(c) => None,
            c => Some(c),
        })
        .collect();
    line.trim().chars().take(LAST_LINE_CHARS).collect()
}

/// The bidirectional controls and the zero-width characters: with them a
/// remote could reorder or hide the app's own words in the sentence that
/// quotes its line.
fn unseen(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn lock(tail: &Mutex<Tail>) -> MutexGuard<'_, Tail> {
    // Nothing panics while holding it.
    tail.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The `ssh` of a forward. Dropping it kills it with its process group and
/// stops reading its stderr.
struct SshProcess {
    child: Running,
    drain: JoinHandle<()>,
}

impl SshProcess {
    /// Its stderr's last line, once the reading ended (a little after it
    /// exited, at most).
    async fn last_line(&mut self, tail: &Mutex<Tail>) -> String {
        if tokio::time::timeout(DRAIN_AFTER_EXIT, &mut self.drain)
            .await
            .is_err()
        {
            self.drain.abort();
        }
        lock(tail).last_line()
    }
}

impl Drop for SshProcess {
    fn drop(&mut self) {
        // `child` is killed when it is dropped, right after.
        self.drain.abort();
    }
}

/// A port on 127.0.0.1 that was free a moment ago.
fn free_local_port() -> io::Result<u16> {
    Ok(std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

/// Reads `ssh -G`'s `key value` lines.
fn read_route(text: &str) -> Result<Route, RemoteError> {
    let (mut host, mut proxied) = (None, false);
    for line in text.lines() {
        let line = line.trim();
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        let value = value.trim();
        if key.eq_ignore_ascii_case("hostname") {
            host = Some(value);
        } else if (key.eq_ignore_ascii_case("proxyjump")
            || key.eq_ignore_ascii_case("proxycommand"))
            && !value.is_empty()
            && !value.eq_ignore_ascii_case("none")
        {
            proxied = true;
        }
    }
    let host = host.ok_or_else(|| RemoteError::BadAnswer("ssh -G printed no hostname".into()))?;
    let host = parse_address(host).map_err(|e| {
        RemoteError::BadAnswer(format!(
            "the hostname ssh -G printed is not an address: {e}"
        ))
    })?;
    Ok(if proxied {
        Route::Proxied { host }
    } else {
        Route::Direct { host }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_command_is_its_script_and_each_argument_in_quotes() {
        let words: Vec<ShellWord> = ["a b", "$(x)", ""]
            .iter()
            .map(|w| ShellWord::new(w).unwrap())
            .collect();
        let echo = Script::new("echo \"$1\"").unwrap();
        assert_eq!(
            remote_command(&echo, &words),
            "sh -c 'echo \"$1\"' smithagents 'a b' '$(x)' ''"
        );
        let nothing = Script::new("true").unwrap();
        assert_eq!(remote_command(&nothing, &[]), "sh -c 'true' smithagents");
        assert!(Script::new("echo 'x'").is_err() && Script::new("printf \"%s\\n\" x").is_err());
        assert!(quote("a\0b").is_err());
        // A script constant can be checked when it is compiled.
        const CHECKED: Script = match Script::new("true") {
            Ok(script) => script,
            Err(_) => panic!("a script that cannot travel in single quotes"),
        };
        assert_eq!(CHECKED.as_str(), "true");
    }

    #[test]
    fn the_last_line_is_cleaned_and_bounded() {
        let mut tail = Tail::default();
        tail.push(
            b"first\nssh: connect to host build.example port 22: \x1b[31mrefused\x1b[0m\r\n\n  \n",
        );
        assert_eq!(
            tail.last_line(),
            "ssh: connect to host build.example port 22: [31mrefused[0m"
        );
        let mut tail = Tail::default();
        tail.push(b"a\tb\x07c\n");
        assert_eq!(tail.last_line(), "a bc");
        let mut tail = Tail::default();
        tail.push(format!("{}\n", "x".repeat(1000)).as_bytes());
        assert_eq!(tail.last_line(), "x".repeat(LAST_LINE_CHARS));
        assert_eq!(Tail::default().last_line(), "");
        // Format characters cannot reorder or hide the app's own words.
        let mut tail = Tail::default();
        tail.push(
            "a\u{202E}b\u{200B}c\u{FEFF}d\u{2066}e\u{061C}f\u{2060}g\u{200F}h\u{2064}i\u{2069}j\n"
                .as_bytes(),
        );
        assert_eq!(tail.last_line(), "abcdefghij");
        for kept in ["d\u{e9}j\u{e0} vu", "\u{4e2d}\u{6587}", "\u{1F600}"] {
            let mut tail = Tail::default();
            tail.push(format!("{kept}\n").as_bytes());
            assert_eq!(tail.last_line(), kept);
        }
    }

    #[test]
    fn only_the_end_of_stderr_is_kept() {
        let mut tail = Tail::default();
        for n in 0..10_000 {
            tail.push(format!("line {n}\n").as_bytes());
        }
        assert!(tail.0.len() <= STDERR_TAIL);
        assert_eq!(tail.last_line(), "line 9999");
    }

    #[test]
    fn ssh_g_says_the_host_and_whether_it_is_proxied() {
        assert_eq!(
            read_route("user dev\nhostname build.example\nproxycommand none\n").unwrap(),
            Route::Direct {
                host: "build.example".into()
            }
        );
        assert_eq!(
            read_route("hostname 2001:db8::1\nproxyjump dev@bastion.example\n").unwrap(),
            Route::Proxied {
                host: "2001:db8::1".into()
            }
        );
        assert!(read_route("user dev\n").is_err());
        assert!(read_route("hostname a b\n").is_err());
    }

    #[test]
    fn standard_output_is_not_in_the_debug_text() {
        let out = SshOutput {
            status: 0,
            stdout: "lock={\"token\":\"secret-token\"}".into(),
            stderr_last_line: String::new(),
        };
        let text = format!("{out:?}");
        assert!(!text.contains("secret-token"), "{text}");
        assert!(text.contains("bytes"), "{text}");
    }
}
