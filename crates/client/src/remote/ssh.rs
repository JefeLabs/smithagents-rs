//! Running commands on the remote with the system's `ssh`, at the path the
//! configuration names.
//!
//! Every call is `ssh -T -o BatchMode=yes -o ConnectTimeout=10
//! -o ServerAliveInterval=15 -o ServerAliveCountMax=3 [-p <port>] --
//! <destination> <command>`: a command (the check, the start) adds
//! `-o ClearAllForwardings=yes` before `-p`, so the owner's `LocalForward`,
//! `RemoteForward` and `DynamicForward` are not set up for it, and one on a
//! connection of its own ([`Ssh::run_on_own_connection`]) adds `-o
//! ControlMaster=no -o ControlPath=none` as well; a forward adds its own
//! options before `--` (and not that one, which would clear its own `-L`);
//! `ssh -G` has `-p` alone. The destination is a checked [`Destination`],
//! which never starts with `-`, and is one argument after `--`. A remote
//! command is `sh -c '<script>' smithagents <arguments>`: the script is a
//! fixed text of this crate checked once ([`Script`]) and each argument one
//! checked word ([`ShellWord`]) in single quotes, so the owner's login shell
//! and then `sh` read no value as anything but itself.
//!
//! A forward's local end is a Unix-domain socket in a fresh folder of this
//! user's alone, never a loopback port another program could take first;
//! the forward is Unix only, as the process-group kill is. The folder is
//! made only in a place no other user can write in (or a sticky one), and
//! the socket is trusted only when what accepts on it runs as this user.
//!
//! Each call has a time limit; when it passes, or the call is dropped, the
//! call's whole process group is killed. Standard output can carry the daemon's lockfile, token
//! included: it is never logged, and is read up to 1 MiB. Of standard error
//! only the last 4 KiB are kept, for its last line, which is cleaned of
//! control and format characters (`smithagents_core::text::hidden`) and cut
//! to 256 characters.
//!
//! A command's standard input is `/dev/null`, but for the copy's
//! ([`Ssh::run_with_input`]): there it is a stream written on a thread of
//! its own, compressed by `ssh` (`-o Compression=yes`), and the limits are
//! on its progress, not on the whole call.

use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use smithagents_core::text;
use smithagents_ssh_options::{
    FORWARD_OPTIONS, INPUT_OPTIONS, OPTIONS, OWN_CONNECTION_OPTIONS, RUN_OPTIONS,
};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use super::config::{
    parse_address, unquotable, Destination, InvalidRemote, RemoteConfig, RemoteHome,
};
use super::error::{classify_ssh_line, RemoteError, SshFailureKind};

/// The chunks a standard input is handed to `ssh` in.
const INPUT_CHUNK: usize = 64 * 1024;
/// How many chunks of a standard input wait for `ssh` at most.
const INPUT_CHUNKS: usize = 4;
/// `ssh -G` makes no connection.
const ROUTE_LIMIT: Duration = Duration::from_secs(10);
/// The most of a call's standard output that is read.
const STDOUT_LIMIT: usize = 1024 * 1024;
/// The end of standard error that is kept.
const STDERR_TAIL: usize = 4096;
/// The most characters of the last line kept.
const LAST_LINE_CHARS: usize = 256;
/// How long the output is still read once `ssh` exited, for what it printed
/// last: a process it left behind can hold its pipes open.
const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(200);
/// How long a killed call is waited for, so it is not left unreaped; past
/// that tokio reaps it once it ends.
const REAP_LIMIT: Duration = Duration::from_secs(2);

/// One argument in single quotes for the owner's login shell, which reads
/// the command line `ssh` sends before `sh` does. It refuses a single quote
/// (it ends the quotes), a backslash (`fish` reads `\\` and `\'` inside
/// single quotes as escapes), an exclamation mark (`csh` and `tcsh` read
/// `!` followed by almost anything as a history event, inside single quotes
/// too), a line break (`csh` refuses one inside quotes) and a NUL (no
/// argument can hold one). With none of these inside the quotes, POSIX
/// shells, `csh`, `tcsh` and `fish` all read the same one word: inside
/// single quotes they then give every other character its own meaning.
pub fn quote(arg: &str) -> Result<String, InvalidRemote> {
    ShellWord::new(arg).map(|word| in_quotes(&word.0))
}

fn in_quotes(text: &str) -> String {
    format!("'{text}'")
}

/// One word for the remote shell: no single quote, backslash, exclamation
/// mark, line break or NUL, so [`quote`] carries it as it is. The default is
/// the empty word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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

/// `<ip>:<port>` or `[<ipv6>]:<port>` (a scope as `%<number>`): digits, hex
/// digits and `. : [ ] %`, none of which is refused.
impl From<SocketAddr> for ShellWord {
    fn from(address: SocketAddr) -> Self {
        Self(address.to_string())
    }
}

/// A port's digits, which no rule refuses.
impl From<u16> for ShellWord {
    fn from(port: u16) -> Self {
        Self(port.to_string())
    }
}

/// A script of this crate for `sh -c`, checked once for what a [`ShellWord`]
/// refuses: it is one line, with no single quote, no backslash and no
/// exclamation mark. `new` is a `const fn`, so a script constant can be
/// checked when it is compiled.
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

    /// A multi-line script delivered via stdin to `sh -s -- <args>`.
    pub const fn stdin(text: &'static str) -> Self {
        Self(text)
    }

    pub const fn as_str(&self) -> &'static str {
        self.0
    }
}

/// `sh -s -- <args, each quoted>`.
pub(super) fn stdin_command(args: &[ShellWord]) -> String {
    let mut command = String::from("sh -s --");
    for arg in args {
        command.push(' ');
        command.push_str(&in_quotes(&arg.0));
    }
    command
}

/// `sh -c '<raw_script>' smithagents <args, each quoted>`.
fn raw_command(raw_script: &str, args: &[ShellWord]) -> Result<String, InvalidRemote> {
    let script = ShellWord::new(raw_script)?;
    let mut command = format!("sh -c {} smithagents", in_quotes(&script.0));
    for arg in args {
        command.push(' ');
        command.push_str(&in_quotes(&arg.0));
    }
    Ok(command)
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
    /// not be reachable from this computer, and is only named (it is not
    /// checked as an address).
    Proxied {
        host: String,
    },
}

trait ForwardCleanup: Send + Sync {
    fn cleanup(self: Box<Self>);
    fn cleanup_in_background(self: Box<Self>);
}

struct AnyForwardGuard(Option<Box<dyn Send + Sync>>);

impl ForwardCleanup for AnyForwardGuard {
    fn cleanup(mut self: Box<Self>) {
        drop(self.0.take());
    }

    fn cleanup_in_background(mut self: Box<Self>) {
        drop(self.0.take());
    }
}

/// A port-forward held open; calling [`Forward::close`] awaits cleanup of the
/// `ssh` process and socket directory, and dropping it cleans up in the background.
pub struct Forward {
    socket: PathBuf,
    guard: Option<Box<dyn ForwardCleanup>>,
}

impl Forward {
    /// A forward whose local end is the Unix-domain socket `socket`, held
    /// open for as long as `guard` lives.
    pub fn new(socket: PathBuf, guard: impl Send + Sync + 'static) -> Self {
        Self {
            socket,
            guard: Some(Box::new(AnyForwardGuard(Some(Box::new(guard))))),
        }
    }

    fn from_cleanup(socket: PathBuf, cleanup: impl ForwardCleanup + 'static) -> Self {
        Self {
            socket,
            guard: Some(Box::new(cleanup)),
        }
    }

    /// The local end, for [`super::Upstream::Plain`].
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Close the port-forward cleanly, killing `ssh`, reaping it, and removing
    /// the socket directory before returning.
    pub async fn close(mut self) {
        if let Some(guard) = self.guard.take() {
            let _ = tokio::task::spawn_blocking(move || guard.cleanup()).await;
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        if let Some(guard) = self.guard.take() {
            guard.cleanup_in_background();
        }
    }
}

/// It names no path: only that it is a forward.
impl fmt::Debug for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Forward").finish_non_exhaustive()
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

    /// The arguments of one command, `command` already quoted: the options
    /// of every call and `-o ClearAllForwardings=yes`, then `-p` when the
    /// configuration has a port, `--`, the destination and `command`.
    pub fn args(&self, command: &str) -> Vec<OsString> {
        self.command_args(command, &[])
    }

    /// [`Ssh::args`] with `more` options after `-o ClearAllForwardings=yes`,
    /// before `-p`.
    fn command_args(&self, command: &str, more: &[&str]) -> Vec<OsString> {
        let mut args: Vec<OsString> = OPTIONS.map(OsString::from).into();
        args.extend(RUN_OPTIONS.map(OsString::from));
        args.extend(more.iter().map(OsString::from));
        self.push_port(&mut args);
        self.push_destination(&mut args);
        args.push(command.into());
        args
    }

    /// Runs `sh -c '<script>' smithagents <args quoted>` there, with the
    /// arguments of [`Ssh::args`] (the owner's forwardings cleared), giving
    /// up after `limit` (the call's process group is killed): SshTimedOut.
    /// Exit 255 or an end by a signal: SshFailed with stderr's last line; a
    /// program that is not there: SshMissing; one that is there and cannot
    /// be started (not executable, no descriptor or process left):
    /// SshFailed with the system's reason, retried; more than 1 MiB of
    /// output: BadAnswer. Any other exit is the command's, in the output.
    /// Standard output is never logged.
    pub async fn run(
        &self,
        script: &Script,
        args: &[ShellWord],
        limit: Duration,
    ) -> Result<SshOutput, RemoteError> {
        let mut command = format!("sh -c {} smithagents", in_quotes(script.0));
        for arg in args {
            command.push(' ');
            command.push_str(&in_quotes(&arg.0));
        }
        self.call(self.args(&command), limit).await?.output()
    }

    /// Runs a multi-line script delivered via stdin to `sh -s -- <args quoted>`,
    /// freeing the script body from single-quote restrictions.
    pub async fn run_stdin_script(
        &self,
        script: &Script,
        args: &[ShellWord],
        limit: Duration,
    ) -> Result<SshOutput, RemoteError> {
        let command = stdin_command(args);
        self.call_stdin_script(self.args(&command), script.0.as_bytes(), limit)
            .await?
            .output()
    }

    /// As [`Ssh::run_stdin_script`], forcing an isolated connection (`ControlPath=none`).
    pub async fn run_stdin_script_on_own_connection(
        &self,
        script: &Script,
        args: &[ShellWord],
        limit: Duration,
    ) -> Result<SshOutput, RemoteError> {
        let command = stdin_command(args);
        let args = self.command_args(&command, &OWN_CONNECTION_OPTIONS);
        self.call_stdin_script(args, script.0.as_bytes(), limit)
            .await?
            .output()
    }

    async fn call_stdin_script(
        &self,
        args: Vec<OsString>,
        bytes: &'static [u8],
        limit: Duration,
    ) -> Result<Ended, RemoteError> {
        tokio::time::timeout(
            limit,
            self.call_with_input(args, move |w| w.write_all(bytes), &|_| {}, limit, limit),
        )
        .await
        .unwrap_or(Err(RemoteError::SshTimedOut))
    }

    /// As `run`, with `-o ControlPath=none` before `-p`: never the owner's
    /// shared connection. It opens one connection of its own and closes it, and no socket is
    /// made on this computer for it.
    pub async fn run_on_own_connection(
        &self,
        script: &Script,
        args: &[ShellWord],
        limit: Duration,
    ) -> Result<SshOutput, RemoteError> {
        let mut command = format!("sh -c {} smithagents", in_quotes(script.0));
        for arg in args {
            command.push(' ');
            command.push_str(&in_quotes(&arg.0));
        }
        let args = self.command_args(&command, &OWN_CONNECTION_OPTIONS);
        self.call(args, limit).await?.output()
    }

    /// Runs `sh -c '<raw_script>' smithagents <args quoted>` with `input` streamed over stdin.
    pub async fn run_with_input_command(
        &self,
        raw_script: &str,
        args: &[ShellWord],
        input: impl FnOnce(&mut dyn io::Write) -> io::Result<()> + Send + 'static,
        progress: &(dyn Fn(u64) + Send + Sync),
        stall: Duration,
        finish: Duration,
    ) -> Result<SshOutput, RemoteError> {
        let command = raw_command(raw_script, args)
            .map_err(|e| RemoteError::BadAnswer(format!("invalid remote copy command: {e}")))?;
        let args = self.command_args(&command, &INPUT_OPTIONS);
        self.call_with_input(args, input, progress, stall, finish)
            .await?
            .output()
    }

    pub async fn run_with_input(
        &self,
        script: &Script,
        args: &[ShellWord],
        input: impl FnOnce(&mut dyn io::Write) -> io::Result<()> + Send + 'static,
        progress: &(dyn Fn(u64) + Send + Sync),
        stall: Duration,
        finish: Duration,
    ) -> Result<SshOutput, RemoteError> {
        self.run_with_input_command(script.0, args, input, progress, stall, finish)
            .await
    }

    /// `ssh -G [-p <port>] -- <destination>` (no connection, 10 s):
    /// `hostname`, and Proxied when `proxyjump` or `proxycommand` is set to
    /// something other than `none`. No hostname: BadAnswer. A direct route's
    /// hostname must be an address ([`parse_address`]), else BadAnswer; a
    /// proxied one's is only named, cleaned as `ssh`'s last line is.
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
    /// -o StreamLocalBindMask=0177 -o ControlMaster=no -o ControlPath=none
    /// -L <socket>:127.0.0.1:<remote_port>`, held open. The socket is
    /// `forward` in a fresh folder of mode 0700, made only in a place that
    /// is this user's or root's and that no one else can write in unless it
    /// is sticky; the forward is ready once a process of this user's accepts
    /// on it (15 s), else ForwardFailed with the last line `ssh` printed (or,
    /// when another user's accepted, or no place can be trusted, a sentence
    /// that says so and names no path).
    /// It never rides the owner's shared connection (a ControlMaster would
    /// keep the forward after this handle is gone), so it signs in on a
    /// connection of its own. Dropped before it is ready, as when it fails
    /// and when its handle goes, it leaves no process and no folder.
    #[cfg(unix)]
    pub async fn forward(&self, remote_port: u16) -> Result<Forward, RemoteError> {
        socket::forward(self, remote_port).await
    }

    /// A forward's local end is a Unix-domain socket.
    #[cfg(not(unix))]
    pub async fn forward(&self, _remote_port: u16) -> Result<Forward, RemoteError> {
        Err(RemoteError::ForwardFailed {
            last_line: "a port-forward needs a Unix system".to_owned(),
        })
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

    /// Starts `ssh` with `args`: stdin as given, stderr piped, in a process group
    /// of its own, which is killed when the handle is dropped before `ssh`
    /// was reaped. A program that is not there is SshMissing; one that could
    /// not be started otherwise (not executable, too many open files, no
    /// process left) is SshFailed with the system's reason, which names no
    /// path, so the link tries again.
    fn spawn(
        &self,
        args: &[OsString],
        stdin: Stdio,
        stdout: Stdio,
    ) -> Result<Running, RemoteError> {
        let mut cmd = Command::new(&self.program);
        cmd.args(args)
            .stdin(stdin)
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
        let mut child = self.spawn(&args, Stdio::null(), Stdio::piped())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RemoteError::BadAnswer("ssh stdout was not piped".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RemoteError::BadAnswer("ssh stderr was not piped".to_owned()))?;
        let (mut out, mut tail) = (Vec::new(), Tail::default());
        let reading = read_output(stdout, stderr, &mut out, &mut tail);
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
        Ok(Ended::new(&options, status, &out, &tail))
    }

    /// One call of `ssh` with `args` whose standard input is what `input`
    /// writes (see [`Ssh::run_with_input`]), its output read as it comes.
    /// Logs (at debug) only the options and how it ended.
    async fn call_with_input(
        &self,
        args: Vec<OsString>,
        input: impl FnOnce(&mut dyn io::Write) -> io::Result<()> + Send + 'static,
        progress: &(dyn Fn(u64) + Send + Sync),
        stall: Duration,
        finish: Duration,
    ) -> Result<Ended, RemoteError> {
        let options = options_of(&args);
        // Declared before the call it belongs to: locals go in the reverse
        // order, so a call dropped in the middle kills `ssh`'s process
        // group (`child`) before its standard input is closed (`stdin`).
        let mut stdin;
        let mut child = self.spawn(&args, Stdio::piped(), Stdio::piped())?;
        stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RemoteError::BadAnswer("ssh stdout was not piped".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RemoteError::BadAnswer("ssh stderr was not piped".to_owned()))?;
        let (chunks, mut done_rx, writer) = start_input(input);
        let (mut out, mut tail) = (Vec::new(), Tail::default());
        let sent = {
            let reading = read_output(stdout, stderr, &mut out, &mut tail);
            let answer = until_ended(&mut child, reading);
            tokio::pin!(answer);
            let mut feeding = Box::pin(feed(&mut stdin, chunks, progress, stall));
            tokio::select! {
                // What `input` said comes first: one that failed fails the
                // call, whatever ssh answered meanwhile.
                biased;
                fed = &mut feeding => match fed {
                    Fed::All | Fed::Broke => {
                        match tokio::time::timeout(finish, &mut answer).await {
                            Ok(ended) => Sent::Ended(ended),
                            Err(_) => Sent::TimedOut,
                        }
                    }
                    Fed::Stalled => Sent::TimedOut,
                    Fed::Failed(e) => Sent::InputFailed(e),
                },
                // Ended before it took everything: as its exit says.
                ended = &mut answer => Sent::Ended(ended),
            }
        };
        if let Sent::Ended(Ok(status)) = sent {
            drop(stdin);
            let input_err =
                match tokio::time::timeout(Duration::from_millis(50), &mut done_rx).await {
                    Ok(Ok(Err(e))) if e.kind() != io::ErrorKind::BrokenPipe => Some(e),
                    _ => None,
                };
            let _ = tokio::task::spawn_blocking(move || {
                let _ = writer.join();
            })
            .await;
            if let Some(e) = input_err {
                tracing::debug!(?options, "what was sent to ssh could not be read");
                return Err(RemoteError::BadAnswer(format!(
                    "what was sent could not be read: {e}"
                )));
            }
            return Ok(Ended::new(&options, status, &out, &tail));
        }
        let failed = match sent {
            Sent::Ended(Ok(_)) => unreachable!(),
            Sent::Ended(Err(lost)) => {
                tracing::debug!(?options, "the output of ssh could not be read");
                lost.into()
            }
            Sent::TimedOut => {
                tracing::debug!(?options, "ssh did not take its input or answer in time");
                RemoteError::SshTimedOut
            }
            Sent::InputFailed(e) => {
                tracing::debug!(?options, "what was sent to ssh could not be read");
                RemoteError::BadAnswer(format!("what was sent could not be read: {e}"))
            }
        };
        // Killed before its standard input is closed. Over a real `ssh` the
        // other machine still sees its stream end where it was cut, which
        // the copy's script tells from a whole one by counting its entries.
        kill(&mut child);
        drop(stdin);
        reap(&mut child).await;
        drop(tokio::task::spawn_blocking(move || {
            let _ = writer.join();
        }));
        Err(failed)
    }
}

/// How the sending of a call's standard input ended.
enum Fed {
    /// All of it was taken, and standard input closed.
    All,
    /// `ssh` stopped taking it (a broken pipe): it ended, or is ending.
    Broke,
    /// Nothing was taken for the call's `stall`.
    Stalled,
    /// `input` failed (not by a pipe that broke).
    Failed(io::Error),
}

/// How a call with a standard input went, before its end is looked at.
enum Sent {
    /// `ssh` ended (its output read), or its output could not be read.
    Ended(Result<ExitStatus, Lost>),
    /// No byte taken for `stall`, or no answer within `finish` after the
    /// input.
    TimedOut,
    InputFailed(io::Error),
}

/// What the thread that runs `input` hands the call.
enum Chunk {
    Bytes(Vec<u8>),
    /// `input` returned: whether it wrote all it had to.
    End(io::Result<()>),
}

/// Runs `input` on a thread of its own, writing into a channel of at most
/// [`INPUT_CHUNKS`] chunks of [`INPUT_CHUNK`] bytes, and ending it with
/// what `input` returned. When the call stops reading the channel, the
/// thread's next write fails, which ends `input`.
fn start_input(
    input: impl FnOnce(&mut dyn io::Write) -> io::Result<()> + Send + 'static,
) -> (
    tokio::sync::mpsc::Receiver<Chunk>,
    tokio::sync::oneshot::Receiver<io::Result<()>>,
    std::thread::JoinHandle<()>,
) {
    let (chunks, taken) = tokio::sync::mpsc::channel(INPUT_CHUNKS);
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let ends = chunks.clone();
    let started = std::thread::Builder::new()
        .name("ssh input".into())
        .spawn(move || {
            let mut pipe = ChunkPipe {
                chunks,
                chunk: Vec::with_capacity(INPUT_CHUNK),
            };
            let wrote = input(&mut pipe).and_then(|()| pipe.send());
            let oneshot_result = match &wrote {
                Ok(()) => Ok(()),
                Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
            };
            let _ = done_tx.send(oneshot_result);
            // A call that stopped listening has decided already.
            let _ = pipe.chunks.blocking_send(Chunk::End(wrote));
        });
    let handle = match started {
        Ok(h) => h,
        Err(e) => {
            let _ = ends.try_send(Chunk::End(Err(e)));
            std::thread::spawn(|| {})
        }
    };
    (taken, done_rx, handle)
}

/// What `input` writes into: whole chunks for the call.
struct ChunkPipe {
    chunks: tokio::sync::mpsc::Sender<Chunk>,
    chunk: Vec<u8>,
}

impl ChunkPipe {
    /// Hands the chunk so far to the call, waiting while the channel is
    /// full. A call that stopped listening is a broken pipe.
    fn send(&mut self) -> io::Result<()> {
        if self.chunk.is_empty() {
            return Ok(());
        }
        let chunk = std::mem::replace(&mut self.chunk, Vec::with_capacity(INPUT_CHUNK));
        self.chunks
            .blocking_send(Chunk::Bytes(chunk))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the call ended"))
    }
}

impl io::Write for ChunkPipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = bytes.len().min(INPUT_CHUNK - self.chunk.len());
        self.chunk.extend_from_slice(&bytes[..n]);
        if self.chunk.len() == INPUT_CHUNK {
            self.send()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.send()
    }
}

/// Writes each chunk of `chunks` into `stdin` as `ssh` takes it, telling
/// `progress` the bytes taken so far after each chunk, until `input` ended:
/// then `stdin` is closed. `stall` is how long it waits, for a chunk or for
/// `ssh` to take one, without a byte taken. A write that fails is `ssh`
/// that stopped taking it; `stdin` is closed then too. On a stall or a
/// failed `input`, `stdin` is left open for the caller, which kills the
/// call before it closes it.
async fn feed(
    stdin: &mut Option<tokio::process::ChildStdin>,
    mut chunks: tokio::sync::mpsc::Receiver<Chunk>,
    progress: &(dyn Fn(u64) + Send + Sync),
    stall: Duration,
) -> Fed {
    use tokio::io::AsyncWriteExt;

    let mut taken = 0u64;
    let mut deadline = tokio::time::Instant::now() + stall;
    loop {
        let Ok(next) = tokio::time::timeout_at(deadline, chunks.recv()).await else {
            return Fed::Stalled;
        };
        let bytes = match next {
            Some(Chunk::Bytes(bytes)) => bytes,
            Some(Chunk::End(Ok(()))) => {
                *stdin = None;
                return Fed::All;
            }
            Some(Chunk::End(Err(e))) => return Fed::Failed(e),
            // Its thread went without a word: it panicked.
            None => return Fed::Failed(io::Error::other("the writer stopped")),
        };
        let Some(pipe) = stdin.as_mut() else {
            return Fed::Broke;
        };
        let mut at = 0;
        while at < bytes.len() {
            match tokio::time::timeout_at(deadline, pipe.write(&bytes[at..])).await {
                Err(_) => return Fed::Stalled,
                Ok(Ok(n)) if n > 0 => {
                    at += n;
                    taken += n as u64;
                    deadline = tokio::time::Instant::now() + stall;
                }
                Ok(_) => {
                    *stdin = None;
                    return Fed::Broke;
                }
            }
        }
        progress(taken);
    }
}

/// The arguments before `--`: what a call logs.
fn options_of(args: &[OsString]) -> Vec<OsString> {
    args.iter()
        .take_while(|arg| *arg != "--")
        .cloned()
        .collect()
}

/// Reads a call's standard output into `out`, up to [`STDOUT_LIMIT`] (more
/// is [`Lost::TooMuch`]: it can hold the daemon's lockfile, and no more of
/// it is kept), and the end of its standard error into `tail`, both until
/// they end.
async fn read_output(
    stdout: impl AsyncRead + Unpin,
    stderr: impl AsyncRead + Unpin,
    out: &mut Vec<u8>,
    tail: &mut Tail,
) -> Result<(), Lost> {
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
    /// How a call (`options`, logged) ended with `status`, its standard
    /// output in `out` and its standard error's end in `tail`. It logs (at
    /// debug) the options and the status, never the output.
    fn new(options: &[OsString], status: ExitStatus, out: &[u8], tail: &Tail) -> Self {
        tracing::debug!(?options, status = ?status.code(), "ssh ended");
        Self {
            status,
            stdout: String::from_utf8_lossy(out).into_owned(),
            last_line: tail.failure_line(),
        }
    }

    /// The command's output, as [`Ssh::run`] answers: exit 255 or an end by
    /// a signal is SshFailed with the last line.
    fn output(self) -> Result<SshOutput, RemoteError> {
        match self.status.code() {
            Some(255) | None => Err(RemoteError::SshFailed {
                last_line: self.failure_line(),
            }),
            Some(status) => Ok(SshOutput {
                status,
                stdout: self.stdout,
                stderr_last_line: self.last_line,
            }),
        }
    }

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

    /// The last line that is not blank, [`clean`]ed.
    fn last_line(&self) -> String {
        String::from_utf8_lossy(&self.0)
            .lines()
            .rev()
            .map(clean)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
    }

    /// Scans the full 4 KiB tail buffer for any host-key or auth-refusal failure
    /// line before falling back to the final non-empty line.
    fn failure_line(&self) -> String {
        let text = String::from_utf8_lossy(&self.0);
        let cleaned: Vec<String> = text
            .lines()
            .rev()
            .map(clean)
            .filter(|line| !line.is_empty())
            .collect();
        if let Some(classified) = cleaned
            .iter()
            .find(|line| classify_ssh_line(line) != SshFailureKind::Other)
        {
            return classified.clone();
        }
        cleaned.into_iter().next().unwrap_or_default()
    }
}

/// A line another program printed, for a sentence of the app's: a tab
/// becomes a space, the other characters [`text::hidden`] names are removed
/// (control characters, and those that draw nothing, reorder or break the
/// text: with them a remote could reorder or hide the app's own words in the
/// sentence that quotes its line), trimmed, at most [`LAST_LINE_CHARS`]
/// characters. [`text::hidden`] is the list the daemon and the app clean a
/// plugin's text by too.
pub(super) fn clean(line: &str) -> String {
    let line: String = line
        .chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            c if text::hidden(c) => None,
            c => Some(c),
        })
        .collect();
    line.trim().chars().take(LAST_LINE_CHARS).collect()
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
    // Behind another machine, the host is only named (HTTPS is skipped), so
    // it need not be an address this computer could connect to.
    if proxied {
        return Ok(Route::Proxied { host: clean(host) });
    }
    let host = parse_address(host).map_err(|e| {
        RemoteError::BadAnswer(format!(
            "the hostname ssh -G printed is not an address: {e}"
        ))
    })?;
    Ok(Route::Direct { host })
}

/// This process's user (its effective user id): the user a forward's
/// socket must be accepted by.
#[cfg(unix)]
pub(super) fn this_user() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Whether the process at the other end of `stream`, a connection to a
/// forward's socket, runs as `user` (the system's `peer_cred`). One whose
/// user cannot be read does not. A path alone proves nothing: the folder
/// it is in may not be what it was when the forward was set up.
#[cfg(unix)]
pub(super) fn accepted_by(stream: &tokio::net::UnixStream, user: u32) -> bool {
    stream.peer_cred().is_ok_and(|peer| peer.uid() == user)
}

/// The port-forward: `ssh -N -L <socket>:127.0.0.1:<port>`, its socket in a
/// fresh folder of this user's alone. Unix only.
#[cfg(unix)]
mod socket {
    use std::ffi::OsString;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::{ExitStatus, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::Duration;

    use tokio::task::JoinHandle;

    use super::{
        classify_ssh_line, describe, kill, options_of, read_chunks, reap, this_user, Forward,
        ForwardCleanup, RemoteError, Running, Ssh, SshFailureKind, Tail, DRAIN_AFTER_EXIT,
        FORWARD_OPTIONS,
    };
    /// How long a forward gets until its socket accepts.
    const FORWARD_READY: Duration = Duration::from_secs(15);
    /// How often the forward's socket is tried until then.
    const FORWARD_PROBE: Duration = Duration::from_millis(50);
    /// The most bytes of a socket's path: macOS allows 103, Linux 107.
    const SOCKET_PATH_MAX: usize = 100;
    /// How many fresh names a forward's folder is tried with in each place.
    const SOCKET_DIR_TRIES: usize = 8;
    /// The socket's name in its folder.
    const SOCKET_NAME: &str = "forward";
    /// What [`SocketDir::new`] says when it cannot make a folder: it names
    /// no path.
    pub(super) const NO_FOLDER: &str = "a private folder for the port-forward could not be made";
    /// What [`SocketDir::new`] says when the only places it could use are
    /// another user's, or open to other users' writes: it names no path.
    pub(super) const UNTRUSTED_FOLDER: &str =
        "the temporary folder cannot be trusted: another user owns it or can write in it";
    /// What a forward says when its socket was accepted on by a process of
    /// another user: it is not this forward's `ssh`.
    pub(super) const FOREIGN_SOCKET: &str =
        "the port-forward's socket was answered by another user's program";

    pub(super) async fn forward(ssh: &Ssh, remote_port: u16) -> Result<Forward, RemoteError> {
        let dir = tokio::task::spawn_blocking(SocketDir::new)
            .await
            .map_err(|_| RemoteError::ForwardFailed {
                last_line: NO_FOLDER.to_owned(),
            })??;
        let mut args = ssh.options();
        args.extend(FORWARD_OPTIONS.map(OsString::from));
        args.push("-L".into());
        let mut spec = dir.socket.clone().into_os_string();
        spec.push(format!(":127.0.0.1:{remote_port}"));
        args.push(spec);
        ssh.push_destination(&mut args);
        // Logged without the socket's path.
        let mut options = options_of(&args);
        if let Some(spec) = options.last_mut() {
            *spec = format!("<socket>:127.0.0.1:{remote_port}").into();
        }

        let mut child = ssh.spawn(&args, Stdio::null(), Stdio::null())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RemoteError::ForwardFailed {
                last_line: "ssh stderr was not piped".to_owned(),
            })?;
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
        // From here, a dropped call kills ssh and removes the folder.
        let socket = dir.socket.clone();
        let mut process = ForwardProcess {
            ssh: Some(child),
            drain,
            dir: Some(dir),
        };
        let user = this_user();

        let ready = tokio::time::timeout(FORWARD_READY, async {
            loop {
                let Some(ssh_ref) = process.ssh.as_mut() else {
                    return Err(NotReady::Lost(io::Error::other("ssh process missing")));
                };
                if let Some(status) = ssh_ref.try_wait().map_err(NotReady::Lost)? {
                    return Err(NotReady::Exited(status));
                }
                // Only this ssh was given the path, in a folder of this
                // user's alone; readiness uses symlink_metadata so zero TCP
                // connections are opened to the remote during polling.
                match probe(&socket, user).await {
                    Probe::Accepted => return Ok(()),
                    Probe::Foreign => return Err(NotReady::Foreign),
                    Probe::Nothing => {}
                }
                tokio::select! {
                    status = ssh_ref.wait() => {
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
                return Ok(Forward::from_cleanup(socket, process));
            }
            Ok(Err(not_ready)) => not_ready,
            Err(_) => NotReady::TimedOut,
        };
        // One that exited was reaped, and is not signalled again.
        if let Some(ssh_ref) = process.ssh.as_mut() {
            kill(ssh_ref);
        }
        let last_line = process.failure_line(&tail).await;
        if let Some(ssh_ref) = process.ssh.as_mut() {
            reap(ssh_ref).await;
        }
        let status = match &failed {
            NotReady::Exited(status) => status.code(),
            NotReady::Lost(_) | NotReady::TimedOut | NotReady::Foreign => None,
        };
        tracing::debug!(?options, ?status, "the SSH port-forward did not start");
        let last_line = match failed {
            NotReady::Foreign => FOREIGN_SOCKET.to_owned(),
            _ if !last_line.is_empty() => last_line,
            NotReady::Exited(status) => describe(status),
            NotReady::Lost(e) => format!("ssh could not be waited for: {e}"),
            NotReady::TimedOut => format!(
                "the port-forward was not ready within {} s",
                FORWARD_READY.as_secs()
            ),
        };
        // Ensure ssh is reaped and the socket directory is removed before returning.
        let _ = tokio::task::spawn_blocking(move || Box::new(process).cleanup()).await;
        Err(RemoteError::ForwardFailed { last_line })
    }

    /// Why a forward did not become ready.
    enum NotReady {
        Exited(ExitStatus),
        Lost(io::Error),
        TimedOut,
        /// Its socket was accepted on by a process of another user.
        Foreign,
    }

    /// What one try of a forward's socket found.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Probe {
        /// A process of `user`'s accepted: the forward is ready.
        Accepted,
        /// A process of another user accepted. The connection is closed at
        /// once, nothing written on it.
        Foreign,
        /// Nothing accepts there yet.
        Nothing,
    }

    /// Checks socket metadata without opening any connection during readiness polling.
    pub(super) async fn probe(socket: &Path, user: u32) -> Probe {
        use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};

        match tokio::fs::symlink_metadata(socket).await {
            Err(_) => Probe::Nothing,
            Ok(meta) => {
                let ft = meta.file_type();
                if ft.is_symlink() || !ft.is_socket() || meta.uid() != user {
                    return Probe::Foreign;
                }
                if meta.permissions().mode() & 0o077 != 0 {
                    return Probe::Nothing;
                }
                Probe::Accepted
            }
        }
    }

    fn lock(tail: &Mutex<Tail>) -> MutexGuard<'_, Tail> {
        // Nothing panics while holding it.
        tail.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What a forward holds. [`Forward::close`] shuts down synchronously in
    /// `spawn_blocking`, and dropping without `close` kills `ssh` synchronously
    /// and offloads bounded reap + socket directory cleanup so async worker
    /// threads never block.
    struct ForwardProcess {
        ssh: Option<Running>,
        drain: JoinHandle<()>,
        dir: Option<SocketDir>,
    }

    fn shutdown_forward_sync(mut ssh: Running, dir: SocketDir) {
        kill(&mut ssh);
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        loop {
            match ssh.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) if std::time::Instant::now() >= deadline => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        drop(ssh);
        drop(dir);
    }

    impl ForwardCleanup for ForwardProcess {
        fn cleanup(mut self: Box<Self>) {
            self.drain.abort();
            if let (Some(ssh), Some(dir)) = (self.ssh.take(), self.dir.take()) {
                shutdown_forward_sync(ssh, dir);
            } else {
                drop(self.ssh.take());
                drop(self.dir.take());
            }
        }

        fn cleanup_in_background(mut self: Box<Self>) {
            self.drain.abort();
            if let (Some(mut ssh), Some(dir)) = (self.ssh.take(), self.dir.take()) {
                kill(&mut ssh);
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn_blocking(move || shutdown_forward_sync(ssh, dir));
                } else {
                    std::thread::spawn(move || shutdown_forward_sync(ssh, dir));
                }
            } else {
                drop(self.ssh.take());
                drop(self.dir.take());
            }
        }
    }

    impl ForwardProcess {
        /// Its stderr failure line, once the reading ended (a little after it
        /// exited, at most).
        async fn failure_line(&mut self, tail: &Mutex<Tail>) -> String {
            if tokio::time::timeout(DRAIN_AFTER_EXIT, &mut self.drain)
                .await
                .is_err()
            {
                self.drain.abort();
            }
            let guard = lock(tail);
            let line = guard.failure_line();
            if classify_ssh_line(&line) != SshFailureKind::Other || !line.is_empty() {
                line
            } else {
                guard.last_line()
            }
        }
    }

    impl Drop for ForwardProcess {
        fn drop(&mut self) {
            self.drain.abort();
            if let Some(mut ssh) = self.ssh.take() {
                kill(&mut ssh);
                let dir = self.dir.take();
                if let Some(dir) = dir {
                    if let Ok(handle) = tokio::runtime::Handle::try_current() {
                        handle.spawn_blocking(move || shutdown_forward_sync(ssh, dir));
                    } else {
                        std::thread::spawn(move || shutdown_forward_sync(ssh, dir));
                    }
                }
            }
        }
    }

    /// A fresh folder for one forward's socket, made with mode 0700 so only
    /// this user can bind or connect in it, and removed, with what is in it,
    /// when dropped.
    pub(super) struct SocketDir {
        pub(super) dir: PathBuf,
        pub(super) socket: PathBuf,
    }

    impl SocketDir {
        /// Right in the system's temporary folder, else in `/tmp`.
        fn new() -> Result<Self, RemoteError> {
            Self::new_in(&[std::env::temp_dir(), PathBuf::from("/tmp")])
        }

        /// In the first of `places` that can be trusted (see
        /// [`trusted_place`]), where the socket's path fits (see
        /// [`socket_path_fits`]) and a folder can be made. A name that is
        /// taken, a symbolic link too, is never used: another is tried, at
        /// most [`SOCKET_DIR_TRIES`] in each place. When none gave a folder
        /// and one was passed over as untrusted, [`UNTRUSTED_FOLDER`].
        pub(super) fn new_in(places: &[PathBuf]) -> Result<Self, RemoteError> {
            let mut untrusted = false;
            for place in places {
                if !trusted_place(place, this_user()) {
                    // The place may be in the owner's home: no path.
                    tracing::debug!("a place for a port-forward's folder cannot be trusted");
                    untrusted |= std::fs::metadata(place).is_ok_and(|found| found.is_dir());
                    continue;
                }
                for _ in 0..SOCKET_DIR_TRIES {
                    let dir = place.join(fresh_name());
                    let socket = dir.join(SOCKET_NAME);
                    if !socket_path_fits(&socket) {
                        break;
                    }
                    match create_private_dir(&dir) {
                        Ok(()) => return Ok(Self { dir, socket }),
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(e) => {
                            // The system's reason names no path.
                            tracing::debug!("a folder for a port-forward could not be made: {e}");
                            break;
                        }
                    }
                }
            }
            Err(RemoteError::ForwardFailed {
                last_line: if untrusted {
                    UNTRUSTED_FOLDER
                } else {
                    NO_FOLDER
                }
                .to_owned(),
            })
        }
    }

    /// Whether a forward's folder may be made in `place`: a folder (a
    /// symbolic link to one is followed, as making the folder in it does)
    /// that is `user`'s or root's, and that no group or other user can write
    /// in, unless it has the sticky bit (only a name's owner may then remove
    /// or rename it, as in `/tmp`). Anyone else who can write there could
    /// put another folder in the place of this forward's.
    pub(super) fn trusted_place(place: &Path, user: u32) -> bool {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let Ok(found) = std::fs::metadata(place) else {
            return false;
        };
        let mode = found.permissions().mode();
        found.is_dir()
            && (found.uid() == user || found.uid() == 0)
            && (mode & 0o022 == 0 || mode & 0o1000 != 0)
    }

    /// It removes what the forward made, and nothing else: the socket, then
    /// the folder (which `remove_dir` leaves when anything else is in it).
    impl Drop for SocketDir {
        fn drop(&mut self) {
            // An ssh killed a moment ago may still finish a bind in it: the
            // removal is tried again.
            for _ in 0..3 {
                match std::fs::remove_file(&self.socket) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => continue,
                    _ => {}
                }
                match std::fs::remove_dir(&self.dir) {
                    Ok(()) => return,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return,
                    Err(_) => {}
                }
            }
            tracing::debug!("a port-forward's folder could not be removed");
        }
    }

    /// `smithagents-` and 16 hex digits that no other process can foresee
    /// (the standard library's random hash keys).
    pub(super) fn fresh_name() -> String {
        use std::hash::{BuildHasher, Hasher};

        static MADE: AtomicU64 = AtomicU64::new(0);
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(MADE.fetch_add(1, Ordering::Relaxed));
        format!("smithagents-{:016x}", hasher.finish())
    }

    /// Whether ssh reads this socket path as it is, and the system can bind
    /// it: UTF-8, absolute, at most [`SOCKET_PATH_MAX`] bytes, and none of
    /// `:` (ssh splits a forward on it), `\` (an escape there), `%` and `$`
    /// (ssh expands `%` tokens and `${VAR}` in a socket path), nor a control
    /// character.
    pub(super) fn socket_path_fits(path: &Path) -> bool {
        path.to_str().is_some_and(|text| {
            text.len() <= SOCKET_PATH_MAX
                && text.starts_with('/')
                && !text
                    .chars()
                    .any(|c| matches!(c, ':' | '\\' | '%' | '$') || c.is_control())
        })
    }

    /// Makes `dir`, which must not exist (a symbolic link there counts as
    /// existing), with mode 0700 at creation, and checks that it is a folder
    /// of this user's that no one else may enter.
    pub(super) fn create_private_dir(dir: &Path) -> io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
        let made = std::fs::symlink_metadata(dir)?;
        let private = made.file_type().is_dir()
            && made.uid() == rustix::process::geteuid().as_raw()
            && made.permissions().mode() & 0o077 == 0;
        if !private {
            let _ = std::fs::remove_dir(dir);
            return Err(io::Error::other("the new folder is not this user's alone"));
        }
        Ok(())
    }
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
        assert_eq!(
            raw_command("echo \"$1\"", &words).unwrap(),
            "sh -c 'echo \"$1\"' smithagents 'a b' '$(x)' ''"
        );
        assert_eq!(
            raw_command("true", &[]).unwrap(),
            "sh -c 'true' smithagents"
        );
        assert_eq!(stdin_command(&words), "sh -s -- 'a b' '$(x)' ''");
        assert_eq!(stdin_command(&[]), "sh -s --");
        // A port is its digits.
        let ports = [ShellWord::from(7443u16), ShellWord::from(0u16)];
        assert_eq!(
            raw_command("echo \"$1\"", &ports).unwrap(),
            "sh -c 'echo \"$1\"' smithagents '7443' '0'"
        );
        assert!(Script::new("echo 'x'").is_err() && Script::new("printf \"%s\\n\" x").is_err());
        assert!(raw_command("echo 'x'", &[]).is_err());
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
        // Format characters cannot reorder or hide the app's own words: no
        // character the shared rule names reaches the line, the line and
        // paragraph separators, the soft hyphen, the deprecated format
        // controls and the tags among them.
        let mut tail = Tail::default();
        tail.push(
            "a\u{202E}b\u{200B}c\u{FEFF}d\u{2066}e\u{061C}f\u{2060}g\u{200F}h\u{2064}i\u{2069}j\
             \u{2028}k\u{2029}l\u{AD}m\u{206A}n\u{206F}o\u{E0001}p\u{E0041}q\n"
                .as_bytes(),
        );
        assert_eq!(tail.last_line(), "abcdefghijklmnopq");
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

    /// A machine behind another one is reached by the forward: its
    /// hostname is never an address this computer connects to, so one that
    /// is not an address (a name outside ASCII) does not fail the connect.
    /// Whichever line comes first.
    #[test]
    fn a_proxied_route_is_decided_before_its_hostname_is_read_as_an_address() {
        for text in [
            "hostname b\u{fc}ro.example\nproxyjump dev@bastion.example\n",
            "proxyjump dev@bastion.example\nhostname b\u{fc}ro.example\n",
            "proxycommand ssh -W %h:%p bastion\nhostname b\u{fc}ro.example\n",
        ] {
            assert_eq!(
                read_route(text),
                Ok(Route::Proxied {
                    host: "b\u{fc}ro.example".into()
                }),
                "{text}"
            );
        }
        // Shown in a sentence, it is cleaned as ssh's own lines are.
        assert_eq!(
            read_route("proxyjump bastion\nhostname b\u{202e}x\u{7}y\u{2028}z\u{e0020}w\n"),
            Ok(Route::Proxied {
                host: "bxyzw".into()
            })
        );
        // Reached directly, it must be an address, whichever line comes first.
        for text in [
            "hostname b\u{fc}ro.example\nproxyjump none\n",
            "proxycommand none\nhostname b\u{fc}ro.example\n",
        ] {
            assert!(
                matches!(read_route(text), Err(RemoteError::BadAnswer(_))),
                "{text}"
            );
        }
        // A proxied route with no hostname at all is still not an answer.
        assert!(read_route("proxyjump bastion\n").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_path_is_one_ssh_reads_as_it_is() {
        use super::socket::socket_path_fits;

        assert!(socket_path_fits(Path::new(
            "/tmp/smithagents-0123456789abcdef/forward"
        )));
        // 100 bytes fit, 101 do not.
        let at_most = format!("/{}/forward", "a".repeat(91));
        assert!(socket_path_fits(Path::new(&at_most)));
        let too_long = format!("/{}/forward", "a".repeat(92));
        assert!(!socket_path_fits(Path::new(&too_long)));
        for refused in [
            "relative/forward",
            "/a:b/forward",
            "/a\\b/forward",
            "/a%h/forward",
            "/a${HOME}/forward",
            "/a\nb/forward",
        ] {
            assert!(!socket_path_fits(Path::new(refused)), "{refused:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_forward_s_folder_is_fresh_private_and_removed() {
        use std::os::unix::fs::PermissionsExt;

        use super::socket::{create_private_dir, fresh_name, SocketDir, NO_FOLDER};

        let name = fresh_name();
        assert!(
            name.starts_with("smithagents-") && name.len() == 28,
            "{name}"
        );
        assert!(name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
        assert_ne!(fresh_name(), fresh_name());

        let scratch = tempfile::tempdir().unwrap();
        // A name that is taken, a symbolic link too, is not used.
        let taken = scratch.path().join("taken");
        std::fs::create_dir(&taken).unwrap();
        let err = create_private_dir(&taken).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        let link = scratch.path().join("link");
        std::os::unix::fs::symlink(scratch.path().join("nowhere"), &link).unwrap();
        let err = create_private_dir(&link).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(!scratch.path().join("nowhere").exists());

        // Too long a place, or one with a character ssh reads in its own
        // way: the next place is used.
        let long = scratch.path().join("x".repeat(100));
        let colon = scratch.path().join("a:b");
        let folder =
            SocketDir::new_in(&[long.clone(), colon.clone(), scratch.path().to_owned()]).unwrap();
        assert_eq!(folder.dir.parent(), Some(scratch.path()));
        assert_eq!(folder.socket, folder.dir.join("forward"));
        let mode = std::fs::symlink_metadata(&folder.dir)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(!long.exists() && !colon.exists());
        // Dropped, it goes with its socket: the socket first, then the
        // folder.
        let bound = std::os::unix::net::UnixListener::bind(&folder.socket).unwrap();
        let dir = folder.dir.clone();
        drop(folder);
        assert!(!dir.exists());
        drop(bound);
        // Only what the forward made: a folder that holds anything else is
        // left as it is.
        let folder = SocketDir::new_in(&[scratch.path().to_owned()]).unwrap();
        std::fs::write(folder.dir.join("left"), "x").unwrap();
        let dir = folder.dir.clone();
        drop(folder);
        assert!(dir.join("left").exists());

        // Nowhere to make one: a sentence that names no path.
        let Err(nowhere) = SocketDir::new_in(&[scratch.path().join("missing")]) else {
            panic!("a folder was made in a place that does not exist");
        };
        assert_eq!(
            nowhere,
            RemoteError::ForwardFailed {
                last_line: NO_FOLDER.into()
            }
        );
    }

    /// The ready probe of a forward accepts its socket only when a process
    /// of this user's accepted on it; on another user's it writes nothing
    /// and says so.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_forward_s_socket_answered_by_another_user_is_not_the_forward() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::AsyncReadExt;

        use super::socket::{probe, Probe};

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("forward");
        assert_eq!(probe(&socket, this_user()).await, Probe::Nothing);
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        // Each connection's bytes, once it ends.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let accepting = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut got = Vec::new();
                    let _ = stream.read_to_end(&mut got).await;
                    let _ = tx.send(got);
                });
            }
        });
        assert_eq!(
            probe(&socket, this_user().wrapping_add(1)).await,
            Probe::Foreign
        );
        assert_eq!(probe(&socket, this_user()).await, Probe::Accepted);
        // Probing socket metadata must NOT open any connection on the listener.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(rx.try_recv().is_err(), "probe must not connect to socket");
        accepting.abort();
    }

    /// A forward's folder is made only in a place that is this user's or
    /// root's and that no one else can write in, unless it is sticky: anyone
    /// who can write there could put another folder in its place, and take
    /// the socket. A place that is not is passed over, without its path in
    /// the log; when no other place is left, the forward says so.
    #[cfg(unix)]
    #[test]
    fn a_forward_s_folder_is_made_only_in_a_place_that_can_be_trusted() {
        use std::os::unix::fs::PermissionsExt;

        use super::socket::{trusted_place, SocketDir, UNTRUSTED_FOLDER};

        let scratch = tempfile::tempdir().unwrap();
        // Short names: the socket's path must fit in 100 bytes.
        let place = |name: &str, mode: u32| {
            let dir = scratch.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
            dir
        };
        let open = place("o", 0o777);
        let group = place("g", 0o775);
        let others = place("w", 0o757);
        let sticky = place("s", 0o1777);
        let private = place("p", 0o700);
        let me = this_user();
        for refused in [&open, &group, &others] {
            assert!(!trusted_place(refused, me), "{refused:?}");
            let Err(e) = SocketDir::new_in(std::slice::from_ref(refused)) else {
                panic!("a folder was made in {refused:?}");
            };
            assert_eq!(
                e,
                RemoteError::ForwardFailed {
                    last_line: UNTRUSTED_FOLDER.into()
                }
            );
            assert_eq!(std::fs::read_dir(refused).unwrap().count(), 0);
        }
        for trusted in [&sticky, &private] {
            assert!(trusted_place(trusted, me), "{trusted:?}");
        }
        // Another user's place, here the test's own seen as another user's.
        assert!(!trusted_place(&private, me.wrapping_add(1)));
        // Root's are trusted: the system's temporary folder is root's and
        // sticky.
        assert!(trusted_place(Path::new("/tmp"), me));
        // An untrusted place is passed over for the next.
        let folder = SocketDir::new_in(&[open.clone(), sticky.clone()]).unwrap();
        assert_eq!(folder.dir.parent(), Some(sticky.as_path()));
        drop(folder);
        assert_eq!(std::fs::read_dir(&open).unwrap().count(), 0);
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
