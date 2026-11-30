//! Helpers for the link of a Workspace on another machine: `fake-ssh` with a
//! fake remote machine in a scratch folder and the daemon put there by hand
//! ([`FakeRemote`]), a scripted `Remote` whose answers a test queues
//! ([`ScriptedRemote`]), a daemon the test starts on this computer for a
//! scripted remote to name, and a stand-in for whatever answers the
//! remote's port ([`Switch`]). As in the client's tests: the real `ssh` is
//! never run, and nothing reads this machine's SSH configuration, keys or
//! agent.

use std::collections::VecDeque;
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use smithagents_client::remote::{
    CheckReport, DaemonFound, Destination, Forward, HttpsListen, Remote, RemoteConfig, RemoteError,
    RemoteHome, Route,
};
use smithagents_client::{ensure_daemon_with, EnsureError, SpawnOptions};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, DaemonVersion};
use smithagents_core::VERSION;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};

use super::{
    daemon_bin, fake_claude, no_agy_or_codex, no_program_looked_up, stop_daemon, workspace_root,
    TestHome,
};

/// How long a daemon still starting is waited for: only an upper bound,
/// for a busy machine.
pub const READY_PATIENCE: Duration = Duration::from_secs(60);

/// HTTPS on 127.0.0.1 at `port` (0: the system picks it).
pub fn https_on(port: u16) -> Option<HttpsListen> {
    Some(HttpsListen {
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port,
    })
}

/// Builds `fake-ssh` (`tools/fake-ssh`) once per test process and returns
/// its path, as [`daemon_bin`] does for the daemon.
pub fn fake_ssh_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let root = workspace_root();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into());
        let out = Command::new(cargo)
            .args(["build", "--quiet", "-p", "fake-ssh", "--bin", "fake-ssh"])
            .current_dir(root)
            .output()
            .expect("could not run cargo");
        assert!(
            out.status.success(),
            "building fake-ssh failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(|dir| root.join(dir))
            .unwrap_or_else(|| root.join("target"));
        let bin = target
            .join("debug")
            .join(format!("fake-ssh{}", std::env::consts::EXE_SUFFIX));
        assert!(bin.is_file(), "no fake-ssh binary at {}", bin.display());
        bin
    })
}

/// A claude stream-json transcript that fake-claude replays.
pub fn claude_fixture() -> PathBuf {
    workspace_root().join("crates/server/tests/fixtures/claude_stream_hello.jsonl")
}

/// Writes an executable `sh` script, `body` after the shebang line.
pub fn shell_script(path: &Path, body: &str) -> PathBuf {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    path.to_owned()
}

/// `'<path>'`, for a script (a test's path holds no single quote).
fn quoted(path: &Path) -> String {
    let text = path.to_str().unwrap();
    assert!(!text.contains('\''), "a path with a quote: {text}");
    format!("'{text}'")
}

/// A fake remote machine for `fake-ssh`, in a test's scratch folder:
/// `<scratch>/fake-ssh` is its control folder, `<scratch>/remote` the remote
/// `HOME`, `<scratch>/login-sh` the remote `SHELL` (a login shell that reads
/// no profile), and `<scratch>/ssh` the program a [`RemoteConfig`] names: a
/// script that sets `FAKE_SSH_DIR` for `fake-ssh` alone and execs it, so no
/// test changes its own process's environment.
pub struct FakeSsh {
    dir: PathBuf,
    remote: PathBuf,
    program: PathBuf,
}

impl FakeSsh {
    pub fn new(scratch: &Path) -> Self {
        let (dir, remote) = (scratch.join("fake-ssh"), scratch.join("remote"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&remote).unwrap();
        // "-l" would make /bin/sh read this machine's profiles, which can
        // change PATH; the fake remote's login shell drops it.
        let login = shell_script(
            &scratch.join("login-sh"),
            "if [ \"$1\" = -l ]; then shift; fi\n\
             if [ \"$1\" = -lc ]; then shift; set -- -c \"$@\"; fi\n\
             exec /bin/sh \"$@\"",
        );
        fs::write(dir.join("home"), remote.to_str().unwrap()).unwrap();
        fs::write(dir.join("shell"), login.to_str().unwrap()).unwrap();
        let program = shell_script(
            &scratch.join("ssh"),
            &format!(
                "FAKE_SSH_DIR={}\nexport FAKE_SSH_DIR\nexec {} \"$@\"",
                quoted(&dir),
                quoted(fake_ssh_bin())
            ),
        );
        Self {
            dir,
            remote,
            program,
        }
    }

    /// What `RemoteConfig::ssh_program` names.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// The arguments of each call so far, in order.
    pub fn calls(&self) -> Vec<Vec<String>> {
        let Ok(entries) = fs::read_dir(self.dir.join("calls")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.len() == 6 && name.bytes().all(|b| b.is_ascii_digit()))
            .collect();
        names.sort();
        names
            .iter()
            .map(|name| {
                let bytes = fs::read(self.dir.join("calls").join(name)).unwrap();
                String::from_utf8_lossy(&bytes)
                    .split_terminator('\0')
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }

    /// Every later call writes its pid to `hang.pid` and sleeps until killed.
    pub fn hang(&self) {
        fs::write(self.dir.join("hang"), "").unwrap();
    }

    /// The pid of the `n`th call (from 0), which each call writes to
    /// `pids/<its sequence>` once it has recorded its arguments.
    pub fn pid(&self, n: usize) -> Option<u32> {
        let file = self.dir.join("pids").join(format!("{:06}", n + 1));
        fs::read_to_string(file).ok()?.trim().parse().ok()
    }

    /// The pid a hanging call wrote.
    pub fn hang_pid(&self) -> Option<u32> {
        let text = fs::read_to_string(self.dir.join("hang.pid")).ok()?;
        text.trim().parse().ok()
    }

    /// A configuration that reaches this fake remote: no SSH port, no HTTPS.
    pub fn config(&self, destination: &str, home: &str) -> RemoteConfig {
        RemoteConfig {
            ssh_program: self.program.clone(),
            destination: Destination::parse(destination).unwrap(),
            ssh_port: None,
            home: RemoteHome::parse(home).unwrap(),
            https: None,
            https_address: None,
        }
    }
}

/// A fake remote machine with a daemon put there by hand: a [`FakeSsh`]
/// whose remote home holds `.smithagents/bin/smithagentsd`, a wrapper that
/// exports fake-claude's fixture and execs the built daemon with
/// `--claude-bin <fake-claude>`, `--agy-bin` and `--codex-bin` at paths
/// beside it that nothing makes, and its own arguments.
///
/// Dropping it stops the daemon of its home, and one still starting there,
/// before its scratch folder goes, through the helpers that signal only a
/// process that is that home's daemon: a failing test leaves no daemon
/// behind.
pub struct FakeRemote {
    ssh: FakeSsh,
    with_daemon: bool,
    scratch: tempfile::TempDir,
    /// [`FakeRemote::allow_program_lookup`].
    lookup_allowed: AtomicBool,
}

impl FakeRemote {
    /// With the daemon in `~/.smithagents`.
    pub fn new() -> Self {
        let mut remote = Self::without_daemon();
        remote.install_daemon();
        remote
    }

    /// With nothing in the remote home.
    pub fn without_daemon() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        Self {
            ssh: FakeSsh::new(scratch.path()),
            with_daemon: false,
            scratch,
            lookup_allowed: AtomicBool::new(false),
        }
    }

    pub fn ssh(&self) -> &FakeSsh {
        &self.ssh
    }

    /// Scratch space beside the remote home.
    pub fn scratch(&self) -> &Path {
        self.scratch.path()
    }

    /// `~/.smithagents` there.
    pub fn daemon_home(&self) -> PathBuf {
        self.ssh.remote.join(".smithagents")
    }

    /// `dev@build.example`, the home `~/.smithagents`, `https` as given and
    /// HTTPS reached at 127.0.0.1.
    pub fn config(&self, https: Option<HttpsListen>) -> RemoteConfig {
        RemoteConfig {
            https,
            https_address: Some("127.0.0.1".into()),
            ..self.ssh.config("dev@build.example", "~/.smithagents")
        }
    }

    /// Takes the daemon's program away (it is renamed): the next check finds
    /// no daemon there. A daemon running goes on.
    pub fn remove_daemon(&self) {
        let bin = self.daemon_home().join("bin");
        fs::rename(bin.join("smithagentsd"), bin.join("smithagentsd.removed")).unwrap();
    }

    /// `run/daemon.log` there.
    pub fn log(&self) -> String {
        fs::read_to_string(self.daemon_home().join("run").join("daemon.log")).unwrap_or_default()
    }

    /// This remote's test means to exercise the look-up of an agent program:
    /// its drop does not check the daemon's log for AGENT_COMMAND_LOOKED_UP.
    pub fn allow_program_lookup(&self) {
        self.lookup_allowed.store(true, Ordering::SeqCst);
    }

    /// Puts the wrapper of the built daemon in `~/.smithagents/bin`.
    fn install_daemon(&mut self) {
        let bin = self.daemon_home().join("bin");
        fs::create_dir_all(&bin).unwrap();
        shell_script(
            &bin.join("smithagentsd"),
            &format!(
                "FAKE_CLAUDE_FIXTURE={}\nexport FAKE_CLAUDE_FIXTURE\n\
                 exec {} --claude-bin {} --agy-bin \"$(dirname \"$0\")/no-agy\" \
                 --codex-bin \"$(dirname \"$0\")/no-codex\" \"$@\"",
                quoted(&claude_fixture()),
                quoted(daemon_bin()),
                quoted(&fake_claude()),
            ),
        );
        self.with_daemon = true;
    }
}

impl Drop for FakeRemote {
    fn drop(&mut self) {
        if self.with_daemon {
            let home = self.daemon_home();
            stop_daemon(&home);
            stop_a_starting_daemon(&home);
            if !self.lookup_allowed.load(Ordering::SeqCst) {
                no_program_looked_up(&home.join("run").join("daemon.log"));
            }
        }
    }
}

/// When a daemon holds `home`'s instance lock and no lockfile names it yet,
/// it is still starting (a test gave up on it first): waits, up to 60 s,
/// until it writes its lockfile, then stops it, or until it lets the lock go.
pub(super) fn stop_a_starting_daemon(home: &Path) {
    let lock = home.join("run").join("daemon.lock");
    let deadline = Instant::now() + READY_PATIENCE;
    while Instant::now() < deadline && held_by_another(&lock) {
        if matches!(read_lockfile(home), Ok(Some(_))) {
            stop_daemon(home);
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Whether another process holds the lock on `path`: a daemon's instance
/// lock. The look takes the lock for a moment when it is free.
fn held_by_another(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
}

/// Whether a process with this pid exists (`kill(pid, 0)`).
pub fn pid_alive(pid: u32) -> bool {
    use rustix::io::Errno;
    use rustix::process::{test_kill_process, Pid};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    !matches!(test_kill_process(pid), Err(Errno::SRCH))
}

/// The lockfile of a daemon started on this computer in `home`, with
/// fake-claude and no agy or Codex ([`no_agy_or_codex`]), asked again while
/// it is still starting, for up to 60 s. The home stops it on drop.
pub async fn local_daemon(home: &TestHome) -> DaemonInfo {
    let mut options = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ],
        env: Vec::new(),
    };
    options.args.extend(no_agy_or_codex(home.path()));
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        match ensure_daemon_with(home.path(), daemon_bin(), VERSION, &options).await {
            Ok(_) => break,
            Err(EnsureError::StartTimeout { .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "ensure_daemon_with failed: {e}; daemon log:\n{}",
                home.log()
            ),
        }
    }
    read_lockfile(home.path())
        .unwrap()
        .expect("the daemon wrote its lockfile")
}

/// What a [`ScriptedRemote`] was asked, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Check,
    Start,
    Route,
    /// A forward to this port of the remote's loopback.
    Forward(u16),
}

/// How a [`ScriptedRemote`] answers a forward.
#[derive(Debug, Clone)]
pub enum Forwards {
    /// As `ssh -L <socket>:127.0.0.1:<port>` does, for the port asked: a
    /// socket in a private scratch folder whose connections are each carried
    /// to `127.0.0.1:<port>` (closed when nothing listens there).
    AsAsked,
    /// The forward fails with this error.
    Fails(RemoteError),
}

/// A [`Remote`] whose answers a test queues and which records what it was
/// asked. Each kind of answer is given in turn, and the last one again and
/// again; one never given panics. It runs no `ssh`: its forward is a task
/// of the runtime that asked for it (the link's).
///
/// Its forwards can be made to take each new connection and answer nothing
/// on it, as a forward whose connection hangs does
/// ([`ScriptedRemote::silence_forwards`]). A forward dropped by its holder
/// ends its connections and removes its folder.
pub struct ScriptedRemote {
    config: RemoteConfig,
    checks: Mutex<VecDeque<Result<CheckReport, RemoteError>>>,
    starts: Mutex<VecDeque<Result<DaemonInfo, RemoteError>>>,
    forwards: Mutex<Forwards>,
    silent: Arc<AtomicBool>,
    asked: Mutex<Vec<Asked>>,
    open: Arc<AtomicUsize>,
}

impl ScriptedRemote {
    /// With no answer yet, and forwards [`Forwards::AsAsked`].
    pub fn new(config: RemoteConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            checks: Mutex::new(VecDeque::new()),
            starts: Mutex::new(VecDeque::new()),
            forwards: Mutex::new(Forwards::AsAsked),
            silent: Arc::new(AtomicBool::new(false)),
            asked: Mutex::new(Vec::new()),
            open: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// The checks from now on: these in turn, then the last again.
    pub fn answer_checks(&self, answers: Vec<Result<CheckReport, RemoteError>>) {
        *self.checks.lock().unwrap() = answers.into();
    }

    /// The starts from now on: these in turn, then the last again.
    pub fn answer_starts(&self, answers: Vec<Result<DaemonInfo, RemoteError>>) {
        *self.starts.lock().unwrap() = answers.into();
    }

    /// How the forwards asked from now on answer.
    pub fn forward_as(&self, how: Forwards) {
        *self.forwards.lock().unwrap() = how;
    }

    /// What it was asked, in order.
    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    /// How many times it was asked `what`.
    pub fn times(&self, what: Asked) -> usize {
        self.asked().iter().filter(|a| **a == what).count()
    }

    /// The forwards it gave that were not dropped yet.
    pub fn open_forwards(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    /// From now on, every forward takes each new connection and answers
    /// nothing on it (`true`), or carries it again (`false`).
    pub fn silence_forwards(&self, silent: bool) {
        self.silent.store(silent, Ordering::SeqCst);
    }

    fn ask(&self, what: Asked) {
        self.asked.lock().unwrap().push(what);
    }

    /// A socket at `<a private scratch folder>/forward` that carries each
    /// connection to `127.0.0.1:port`, in a task of the runtime asking.
    fn open_forward(&self, port: u16) -> Forward {
        // tempfile makes its folders 0700.
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("forward");
        assert!(
            socket.as_os_str().len() <= 100,
            "a scratch path too long for a socket"
        );
        let listener = UnixListener::bind(&socket).unwrap();
        let silent = Arc::clone(&self.silent);
        let task = tokio::spawn(async move {
            // Dropped with the task: the connections end with the forward.
            let mut carried = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = carried.join_next() => {}
                    accepted = listener.accept() => match accepted {
                        Ok((local, _)) => {
                            carried.spawn(carry_to(local, port, silent.load(Ordering::SeqCst)));
                        }
                        Err(_) => return,
                    },
                }
            }
        });
        self.open.fetch_add(1, Ordering::SeqCst);
        Forward::new(
            socket,
            ScriptedForward {
                task: task.abort_handle(),
                open: Arc::clone(&self.open),
                _dir: dir,
            },
        )
    }
}

/// The next of `answers`: each in turn, the last again and again.
fn next_answer<T: Clone>(answers: &Mutex<VecDeque<T>>, what: &str) -> T {
    let mut answers = answers.lock().unwrap();
    match answers.len() {
        0 => panic!("the scripted remote was asked for a {what}, and has no answer"),
        1 => answers[0].clone(),
        _ => answers.pop_front().unwrap(),
    }
}

/// One connection of a scripted forward: carried to `127.0.0.1:port`, or,
/// when `silent`, held with nothing answered until its peer closes it.
async fn carry_to(mut local: UnixStream, port: u16, silent: bool) {
    if silent {
        let mut buf = [0u8; 1024];
        while let Ok(1..) = local.read(&mut buf).await {}
        return;
    }
    if let Ok(mut tcp) = TcpStream::connect(("127.0.0.1", port)).await {
        let _ = tokio::io::copy_bidirectional(&mut local, &mut tcp).await;
    }
}

/// What holds a scripted forward open: its task, then its folder.
struct ScriptedForward {
    task: AbortHandle,
    open: Arc<AtomicUsize>,
    _dir: tempfile::TempDir,
}

impl Drop for ScriptedForward {
    fn drop(&mut self) {
        self.task.abort();
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Remote for ScriptedRemote {
    fn config(&self) -> &RemoteConfig {
        &self.config
    }

    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
        self.ask(Asked::Check);
        let answer = next_answer(&self.checks, "check");
        Box::pin(async move { answer })
    }

    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.ask(Asked::Start);
        let answer = next_answer(&self.starts, "start");
        Box::pin(async move { answer })
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        self.ask(Asked::Route);
        Box::pin(async {
            Ok(Route::Direct {
                host: "127.0.0.1".into(),
            })
        })
    }

    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        self.ask(Asked::Forward(remote_port));
        let how = self.forwards.lock().unwrap().clone();
        Box::pin(async move {
            match how {
                Forwards::AsAsked => Ok(self.open_forward(remote_port)),
                Forwards::Fails(e) => Err(e),
            }
        })
    }
}

/// A [`RemoteConfig`] for a [`ScriptedRemote`]: `dev@build.example`, the home
/// `~/.smithagents`, `https` as given, HTTPS reached at 127.0.0.1. Its `ssh`
/// program is a path where nothing is: a scripted remote runs none.
pub fn scripted_config(https: Option<HttpsListen>) -> RemoteConfig {
    RemoteConfig {
        ssh_program: PathBuf::from("/path/to/no-ssh"),
        destination: Destination::parse("dev@build.example").unwrap(),
        ssh_port: None,
        home: RemoteHome::parse("~/.smithagents").unwrap(),
        https,
        https_address: Some("127.0.0.1".into()),
    }
}

/// A check's report of this machine, with `daemon` in the home and
/// `running` the lockfile of the one running there.
pub fn check_report(daemon: DaemonFound, running: Option<DaemonInfo>) -> CheckReport {
    CheckReport {
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        user_home: Some("/path/to/home".to_owned()),
        home: "/path/to/home/.smithagents".to_owned(),
        daemon,
        running,
    }
}

/// A check that finds this app's daemon running, with the lockfile `info`.
pub fn running(info: &DaemonInfo) -> Result<CheckReport, RemoteError> {
    Ok(check_report(
        DaemonFound::Found(DaemonVersion::this_build()),
        Some(info.clone()),
    ))
}

/// A check that finds this app's daemon there, not running.
pub fn not_running() -> Result<CheckReport, RemoteError> {
    Ok(check_report(
        DaemonFound::Found(DaemonVersion::this_build()),
        None,
    ))
}

/// What a [`Switch`] does with a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Carry,
    CloseNew,
    TakenOver,
}

/// Which carried connections are to end now.
#[derive(Debug, Clone, Copy, Default)]
struct Ends {
    all: bool,
    all_but_events: bool,
}

/// How a request for the events socket begins.
const EVENTS_REQUEST: &[u8] = b"GET /v1/events";

/// A stand-in on 127.0.0.1 for what answers the remote's loopback port,
/// between a scripted forward and a daemon this test started: it carries
/// each connection to the daemon's port until told otherwise.
///
/// - [`Switch::take_over`]: the daemon is gone and another process took its
///   port. The connections carried end (the events socket's with them), and
///   each new one is held, read and answered nothing.
/// - [`Switch::close_new`]: each new connection is closed as soon as it is
///   accepted, and the connections carried end, but the events socket's,
///   which goes on.
/// - [`Switch::carry`]: carried again.
///
/// It counts the connections it was given while not carrying, and all it
/// was given. It serves until its test's runtime ends.
pub struct Switch {
    pub port: u16,
    mode: Arc<Mutex<Mode>>,
    ends: Arc<watch::Sender<Ends>>,
    refused: Arc<AtomicUsize>,
    accepted: Arc<AtomicUsize>,
}

impl Switch {
    /// Carrying to `127.0.0.1:to`.
    pub async fn start(to: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mode = Arc::new(Mutex::new(Mode::Carry));
        let ends = Arc::new(watch::channel(Ends::default()).0);
        let refused = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::new(AtomicUsize::new(0));
        let (now, ending, count) = (Arc::clone(&mode), Arc::clone(&ends), Arc::clone(&refused));
        let all = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((local, _)) = listener.accept().await {
                all.fetch_add(1, Ordering::SeqCst);
                let mode = *now.lock().unwrap();
                match mode {
                    Mode::Carry => {
                        tokio::spawn(carry_switched(local, to, ending.subscribe()));
                    }
                    Mode::CloseNew => {
                        count.fetch_add(1, Ordering::SeqCst);
                        drop(local);
                    }
                    Mode::TakenOver => {
                        count.fetch_add(1, Ordering::SeqCst);
                        tokio::spawn(hold(local));
                    }
                }
            }
        });
        Self {
            port,
            mode,
            ends,
            refused,
            accepted,
        }
    }

    pub fn take_over(&self) {
        *self.mode.lock().unwrap() = Mode::TakenOver;
        self.ends.send_replace(Ends {
            all: true,
            all_but_events: true,
        });
    }

    pub fn close_new(&self) {
        *self.mode.lock().unwrap() = Mode::CloseNew;
        self.ends.send_replace(Ends {
            all: false,
            all_but_events: true,
        });
    }

    pub fn carry(&self) {
        *self.mode.lock().unwrap() = Mode::Carry;
        self.ends.send_replace(Ends::default());
    }

    /// The connections it was given while not carrying.
    pub fn refused(&self) -> usize {
        self.refused.load(Ordering::SeqCst)
    }

    /// Every connection it was given.
    pub fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

/// One connection a [`Switch`] carries to `127.0.0.1:to`, until `ends` says
/// it is to end. Its first bytes say whether it is the events socket.
async fn carry_switched(mut local: TcpStream, to: u16, mut ends: watch::Receiver<Ends>) {
    let mut first = Vec::new();
    let mut buf = [0u8; 1024];
    while first.len() < EVENTS_REQUEST.len() {
        match local.read(&mut buf).await {
            Ok(n @ 1..) => first.extend_from_slice(&buf[..n]),
            _ => return,
        }
    }
    let events = first.starts_with(EVENTS_REQUEST);
    let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", to)).await else {
        return;
    };
    if upstream.write_all(&first).await.is_err() {
        return;
    }
    let ended = async {
        loop {
            if ends.changed().await.is_err() {
                return std::future::pending().await;
            }
            let now = *ends.borrow();
            if now.all || (now.all_but_events && !events) {
                return;
            }
        }
    };
    tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut local, &mut upstream) => {}
        () = ended => {}
    }
}

/// Holds `local`, answering nothing, until its peer closes it.
async fn hold(mut local: TcpStream) {
    let mut buf = [0u8; 1024];
    while let Ok(1..) = local.read(&mut buf).await {}
}
