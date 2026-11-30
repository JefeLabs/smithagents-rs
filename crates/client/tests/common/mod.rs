//! Helpers shared by the client integration tests: the daemon binary, a
//! temporary home that stops its daemon on drop, a start that waits for a
//! slow daemon, the installed wasm fixture plugin, git fixtures, TLS test
//! servers on loopback with certificates made in memory, `fake-ssh` with a
//! fake remote machine in a scratch folder, with or without a daemon put
//! there by hand, a scripted `Remote` whose answers a test queues, and a
//! capture of the logs.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use futures::StreamExt;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::ServerConfig;
use smithagents_client::remote::{
    CheckReport, Connected, Connector, DaemonFound, Destination, Forward, HttpsListen, Remote,
    RemoteConfig, RemoteError, RemoteHome, Route,
};
use smithagents_client::{ensure_daemon_with, Client, EnsureError, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, AgentState, Role};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, Fingerprint};
use smithagents_core::event::EventKind;
use smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP;
use smithagents_core::VERSION;
use smithagents_plugins_tool::pack_fixtures_once;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::task::{AbortHandle, JoinSet};
use tokio_rustls::TlsAcceptor;

/// How long a stopped daemon gets to remove its lockfile before SIGKILL. Covers
/// the daemon's 5 s shutdown grace.
const STOP_PATIENCE: Duration = Duration::from_secs(10);
/// How long [`ensure_ready`] asks again for a daemon that is still starting,
/// and how long a home being dropped waits for one to finish starting. Only
/// an upper bound, for a busy machine.
const READY_PATIENCE: Duration = Duration::from_secs(60);

/// A client for the daemon of `home`, started from `bin` with `options` when
/// none runs: `ensure_daemon_with` for this crate's version, asked again
/// while it answers that no daemon became ready in time, for up to 60 s, as
/// the app's link asks again. Each attempt is the product's own, with its
/// 5 s deadline, and a daemon an attempt started is found by the next one:
/// a slow start (a cold build, a wasm plugin to compile, a busy machine) is
/// not a failure. Panics, with the daemon's log, on any other error and when
/// 60 s have passed.
pub async fn ensure_ready(home: &TestHome, bin: &Path, options: &SpawnOptions) -> Client {
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        match ensure_daemon_with(home.path(), bin, VERSION, options).await {
            Ok(client) => return client,
            Err(EnsureError::StartTimeout { .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "ensure_daemon_with failed: {e}; daemon log:\n{}",
                home.log()
            ),
        }
    }
}

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/client sits two levels below the workspace root")
}

/// Builds `smithagentsd` once per test process and returns its path.
///
/// `CARGO_BIN_EXE_*` only exists for binaries of the package under test, and
/// the daemon lives in `smithagents-server`, so the tests build it themselves.
pub fn daemon_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let root = workspace_root();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into());
        let out = Command::new(cargo)
            .args([
                "build",
                "--quiet",
                "-p",
                "smithagents-server",
                "--bin",
                "smithagentsd",
            ])
            .current_dir(root)
            .output()
            .expect("could not run cargo");
        assert!(
            out.status.success(),
            "building smithagentsd failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        // A relative CARGO_TARGET_DIR is relative to where cargo ran: the root.
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(|dir| root.join(dir))
            .unwrap_or_else(|| root.join("target"));
        let bin = target
            .join("debug")
            .join(format!("smithagentsd{}", std::env::consts::EXE_SUFFIX));
        assert!(bin.is_file(), "no daemon binary at {}", bin.display());
        bin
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
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&remote).unwrap();
        // "-l" would make /bin/sh read this machine's profiles, which can
        // change PATH; the fake remote's login shell drops it.
        let login = shell_script(
            &scratch.join("login-sh"),
            "if [ \"$1\" = -l ]; then shift; fi\n\
             if [ \"$1\" = -lc ]; then shift; set -- -c \"$@\"; fi\n\
             exec /bin/sh \"$@\"",
        );
        std::fs::write(dir.join("home"), remote.to_str().unwrap()).unwrap();
        std::fs::write(dir.join("shell"), login.to_str().unwrap()).unwrap();
        let quoted = |path: &Path| {
            let text = path.to_str().unwrap();
            assert!(!text.contains('\''), "a scratch path with a quote: {text}");
            format!("'{text}'")
        };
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

    /// The fake remote's `HOME`.
    pub fn remote_home(&self) -> &Path {
        &self.remote
    }

    /// The control folder, what `FAKE_SSH_DIR` names.
    pub fn control_dir(&self) -> &Path {
        &self.dir
    }

    /// The arguments of each call so far, in order.
    pub fn calls(&self) -> Vec<Vec<String>> {
        let Ok(entries) = std::fs::read_dir(self.dir.join("calls")) else {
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
                let bytes = std::fs::read(self.dir.join("calls").join(name)).unwrap();
                String::from_utf8_lossy(&bytes)
                    .split_terminator('\0')
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }

    /// Every later call prints `line` to stderr and exits with `code`,
    /// running nothing.
    pub fn fail(&self, code: u8, line: &str) {
        std::fs::write(self.dir.join("fail"), format!("{code}\n{line}\n")).unwrap();
    }

    /// Every later call writes its pid to `hang.pid` and sleeps until killed.
    pub fn hang(&self) {
        std::fs::write(self.dir.join("hang"), "").unwrap();
    }

    /// The pid of the `n`th call (from 0), which each call writes to
    /// `pids/<its sequence>` once it has recorded its arguments.
    pub fn pid(&self, n: usize) -> Option<u32> {
        let file = self.dir.join("pids").join(format!("{:06}", n + 1));
        std::fs::read_to_string(file).ok()?.trim().parse().ok()
    }

    /// The pid a hanging call wrote.
    pub fn hang_pid(&self) -> Option<u32> {
        let text = std::fs::read_to_string(self.dir.join("hang.pid")).ok()?;
        text.trim().parse().ok()
    }

    /// What `ssh -G` prints.
    pub fn answer_g(&self, text: &str) {
        std::fs::write(self.dir.join("G"), text).unwrap();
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

    /// The remote's `SHELL` from now on is `program` (by default a login
    /// shell that reads no profile).
    pub fn login_shell(&self, program: &Path) {
        std::fs::write(self.dir.join("shell"), program.to_str().unwrap()).unwrap();
    }
}

/// A fake remote machine with a daemon put there by hand: a [`FakeSsh`]
/// whose remote home holds `.smithagents/bin/smithagentsd`, a wrapper that
/// exports fake-claude's fixture and execs the built daemon with
/// `--claude-bin <fake-claude>` and its own arguments. The wrapper writes the
/// arguments of each run but `--version` to `smithagentsd.args` beside it,
/// one per line, its `PATH` to `smithagentsd.path`, and a line to
/// `smithagentsd.launches`.
///
/// Dropping it stops the daemon of each home it put a program in, and one
/// still starting there, before its scratch folder goes: a failing test
/// leaves no daemon behind.
pub struct FakeRemote {
    ssh: FakeSsh,
    homes: Mutex<Vec<PathBuf>>,
    scratch: tempfile::TempDir,
    /// [`FakeRemote::allow_program_lookup`].
    lookup_allowed: AtomicBool,
}

impl FakeRemote {
    /// With the daemon in `~/.smithagents`.
    pub fn new() -> Self {
        let remote = Self::without_daemon();
        remote.install_daemon(&remote.daemon_home());
        remote
    }

    /// With nothing in the remote home.
    pub fn without_daemon() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        Self {
            ssh: FakeSsh::new(scratch.path()),
            homes: Mutex::new(Vec::new()),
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

    /// The fake remote's `HOME`.
    pub fn remote_home(&self) -> &Path {
        self.ssh.remote_home()
    }

    /// `~/.smithagents` there.
    pub fn daemon_home(&self) -> PathBuf {
        self.remote_home().join(".smithagents")
    }

    /// `dev@build.example`, the home `~/.smithagents`, `https` as given and
    /// HTTPS reached at 127.0.0.1.
    pub fn config(&self, https: Option<HttpsListen>) -> RemoteConfig {
        self.config_for("~/.smithagents", https)
    }

    /// [`FakeRemote::config`] with another home, as the owner types it.
    pub fn config_for(&self, home: &str, https: Option<HttpsListen>) -> RemoteConfig {
        RemoteConfig {
            https,
            https_address: Some("127.0.0.1".into()),
            ..self.ssh.config("dev@build.example", home)
        }
    }

    /// Puts the wrapper of the built daemon in `<home>/bin/smithagentsd`.
    pub fn install_daemon(&self, home: &Path) {
        let quoted = |path: &Path| {
            let text = path.to_str().unwrap();
            assert!(!text.contains('\''), "a path with a quote: {text}");
            format!("'{text}'")
        };
        self.install_program(
            home,
            &format!(
                "case \" $* \" in *\" --version \"*) ;; *) printf \"%s\\n\" \"$@\" > \"$0.args\"; \
                 printf \"%s\" \"$PATH\" > \"$0.path\"; echo launched >> \"$0.launches\";; esac\n\
                 FAKE_CLAUDE_FIXTURE={}\nexport FAKE_CLAUDE_FIXTURE\n\
                 exec {} --claude-bin {} \"$@\"",
                quoted(&claude_fixture()),
                quoted(daemon_bin()),
                quoted(&fake_claude()),
            ),
        );
    }

    /// Puts a script of `body` in `<home>/bin/smithagentsd`, and stops the
    /// daemon of `home` when dropped.
    pub fn install_program(&self, home: &Path, body: &str) {
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        shell_script(&bin.join("smithagentsd"), body);
        let mut homes = self.homes.lock().unwrap();
        if !homes.iter().any(|h| h == home) {
            homes.push(home.to_owned());
        }
    }

    /// The arguments the wrapper in `home` was last started with.
    pub fn started_args(&self, home: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(home.join("bin").join("smithagentsd.args")).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    /// The `PATH` the wrapper in `home` was last started with.
    pub fn started_path(&self, home: &Path) -> String {
        std::fs::read_to_string(home.join("bin").join("smithagentsd.path")).unwrap()
    }

    /// How many times the wrapper in `home` was started (not counting
    /// `--version`).
    pub fn launches(&self, home: &Path) -> usize {
        std::fs::read_to_string(home.join("bin").join("smithagentsd.launches"))
            .map_or(0, |text| text.lines().count())
    }

    /// `run/daemon.log` in `home`.
    pub fn log(&self, home: &Path) -> String {
        std::fs::read_to_string(home.join("run").join("daemon.log")).unwrap_or_default()
    }

    /// This remote's test means to exercise the look-up of an agent program:
    /// its drop does not check the daemons' logs for AGENT_COMMAND_LOOKED_UP.
    pub fn allow_program_lookup(&self) {
        self.lookup_allowed.store(true, Ordering::SeqCst);
    }
}

impl Drop for FakeRemote {
    fn drop(&mut self) {
        let homes = std::mem::take(&mut *self.homes.lock().unwrap_or_else(|e| e.into_inner()));
        for home in &homes {
            stop_daemon(home);
            stop_a_starting_daemon(home);
        }
        // After every daemon has stopped, so a failing check leaves none running.
        if !self.lookup_allowed.load(Ordering::SeqCst) {
            for home in &homes {
                no_program_looked_up(&home.join("run").join("daemon.log"));
            }
        }
    }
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
    /// The forward never becomes ready: its future never ends.
    Hangs,
}

/// A [`Remote`] whose answers a test queues and which records what it was
/// asked. Each kind of answer is given in turn, and the last one again and
/// again; one never given panics. It runs no `ssh`: its forward is a task
/// of the test's runtime.
///
/// Its forwards can be made to die as a forward whose `ssh` died does
/// ([`ScriptedRemote::kill_forwards`]: the socket then refuses), or to take
/// each new connection and answer nothing, as a forward whose connection
/// hangs does ([`ScriptedRemote::silence_forwards`]). A forward dropped by
/// its holder ends its connections and removes its folder.
pub struct ScriptedRemote {
    config: RemoteConfig,
    checks: Mutex<VecDeque<Result<CheckReport, RemoteError>>>,
    starts: Mutex<VecDeque<Result<DaemonInfo, RemoteError>>>,
    routes: Mutex<VecDeque<Result<Route, RemoteError>>>,
    forwards: Mutex<Forwards>,
    silent: Arc<AtomicBool>,
    asked: Mutex<Vec<Asked>>,
    open: Arc<AtomicUsize>,
    tasks: Mutex<Vec<AbortHandle>>,
}

impl ScriptedRemote {
    /// With no answer yet, and forwards [`Forwards::AsAsked`].
    pub fn new(config: RemoteConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            checks: Mutex::new(VecDeque::new()),
            starts: Mutex::new(VecDeque::new()),
            routes: Mutex::new(VecDeque::new()),
            forwards: Mutex::new(Forwards::AsAsked),
            silent: Arc::new(AtomicBool::new(false)),
            asked: Mutex::new(Vec::new()),
            open: Arc::new(AtomicUsize::new(0)),
            tasks: Mutex::new(Vec::new()),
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

    /// The routes from now on: these in turn, then the last again.
    pub fn answer_routes(&self, answers: Vec<Result<Route, RemoteError>>) {
        *self.routes.lock().unwrap() = answers.into();
    }

    /// How the forwards asked from now on answer.
    pub fn forward_as(&self, how: Forwards) {
        *self.forwards.lock().unwrap() = how;
    }

    /// What it was asked, in order.
    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    /// The forwards it gave that were not dropped yet.
    pub fn open_forwards(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    /// Every forward it gave dies, as when its `ssh` dies: its socket stays
    /// but refuses, and the connections it carried end.
    pub fn kill_forwards(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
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
    /// connection to `127.0.0.1:port`, in a task of the test's runtime.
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
        let task = task.abort_handle();
        self.tasks.lock().unwrap().push(task.clone());
        self.open.fetch_add(1, Ordering::SeqCst);
        Forward::new(
            socket,
            ScriptedForward {
                task,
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
        let answer = next_answer(&self.routes, "route");
        Box::pin(async move { answer })
    }

    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        self.ask(Asked::Forward(remote_port));
        let how = self.forwards.lock().unwrap().clone();
        Box::pin(async move {
            match how {
                Forwards::AsAsked => Ok(self.open_forward(remote_port)),
                Forwards::Fails(e) => Err(e),
                Forwards::Hangs => std::future::pending().await,
            }
        })
    }
}

/// A [`RemoteConfig`] for a [`ScriptedRemote`]: `dev@build.example`, the home
/// `~/.smithagents`, `https` and `https_address` as given. Its `ssh` program
/// is a path where nothing is: a scripted remote runs none.
pub fn scripted_config(https: Option<HttpsListen>, https_address: Option<&str>) -> RemoteConfig {
    RemoteConfig {
        ssh_program: PathBuf::from("/path/to/no-ssh"),
        destination: Destination::parse("dev@build.example").unwrap(),
        ssh_port: None,
        home: RemoteHome::parse("~/.smithagents").unwrap(),
        https,
        https_address: https_address.map(str::to_owned),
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

/// `c.connect()`, asked again while the daemon it started on `fake` is
/// still starting (as the link asks again), for up to a minute. Panics, with
/// the daemon's log, on any other failure.
pub async fn connect_patiently(c: &mut Connector, fake: &FakeRemote) -> Connected {
    let deadline = Instant::now() + READY_PATIENCE;
    loop {
        let answer = tokio::time::timeout(READY_PATIENCE, c.connect())
            .await
            .expect("a connect did not finish within a minute");
        match answer {
            Ok(connected) => return connected,
            Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
            Err(e) => panic!(
                "the connect failed: {e:?}; daemon log:\n{}",
                fake.log(&fake.daemon_home())
            ),
        }
    }
}

/// What fake-claude replays with [`claude_fixture`]: its streamed reply.
pub fn fixture_reply() -> String {
    let raw = std::fs::read_to_string(claude_fixture()).unwrap();
    let mut reply = String::new();
    for line in raw.lines().filter(|line| !line.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        if v["type"] == "stream_event" && v["event"]["delta"]["type"] == "text_delta" {
            reply.push_str(v["event"]["delta"]["text"].as_str().unwrap());
        }
    }
    assert!(!reply.is_empty(), "the fixture streams no text");
    reply
}

/// Through `client`, a daemon on `fake`: a repository on the plain folder
/// `folder`, an agent on it, and "hi" sent with the events socket open. The
/// turn ends Done, and its reply is fake-claude's.
pub async fn an_agent_answers(client: &Client, folder: &Path, fake: &FakeRemote) {
    let log = || fake.log(&fake.daemon_home());
    std::fs::create_dir_all(folder).unwrap();
    let repo = client
        .add_repo(folder, AddSourceControl::None)
        .await
        .unwrap();
    let agent = client.create_agent(repo.id).await.unwrap();
    let seq = client.health().await.unwrap().latest_seq;
    let mut events = tokio::time::timeout(READY_PATIENCE, client.events(Some(seq)))
        .await
        .expect("the events socket did not open within a minute")
        .unwrap();
    client.send_message(agent.id, "hi").await.unwrap();
    let ended = tokio::time::timeout(READY_PATIENCE, async {
        while let Some(event) = events.next().await {
            if let EventKind::AgentUpdated(a) = event.kind {
                if a.id == agent.id && matches!(a.state, AgentState::Done | AgentState::Dead) {
                    return a.state;
                }
            }
        }
        panic!("the event stream ended first; daemon log:\n{}", log());
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the turn did not end within a minute; daemon log:\n{}",
            log()
        )
    });
    assert_eq!(ended, AgentState::Done, "daemon log:\n{}", log());
    let said: Vec<(Role, String)> = client
        .messages(agent.id, 0)
        .await
        .unwrap()
        .into_iter()
        .map(|m| (m.role, m.text))
        .collect();
    assert_eq!(
        said,
        [
            (Role::User, "hi".to_owned()),
            (Role::Assistant, fixture_reply())
        ]
    );
}

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
pub struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    /// Everything written so far.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Every log line of this thread, at every level, until the guard is
/// dropped: a subscriber at TRACE writing to a buffer, set with
/// `tracing::subscriber::set_default`. For a current-thread test (whose
/// runtime's tasks run on its thread) alone in its test binary: tracing
/// keeps whether a log statement is enabled in one cache for the whole
/// process, so another test of the same process could find a statement
/// switched off.
pub fn log_capture() -> (tracing::subscriber::DefaultGuard, Captured) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    (tracing::subscriber::set_default(subscriber), captured)
}

/// `crates/server/tests/bin/fake-claude`, the test double for the claude CLI.
pub fn fake_claude() -> PathBuf {
    workspace_root().join("crates/server/tests/bin/fake-claude")
}

/// A claude stream-json transcript that fake-claude replays.
pub fn claude_fixture() -> PathBuf {
    workspace_root().join("crates/server/tests/fixtures/claude_stream_hello.jsonl")
}

/// A hand-written transcript of a turn that calls a tool between text blocks.
pub fn claude_tool_fixture() -> PathBuf {
    workspace_root().join("crates/server/tests/fixtures/claude_stream_tool_use.jsonl")
}

/// Writes an executable `sh` script, `body` after the shebang line.
pub fn shell_script(path: &Path, body: &str) -> PathBuf {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_owned()
}

/// Sets the permission bits of `path` to `mode`.
pub fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// The packed wasm fixture's entry file.
const FIXTURE_ENTRY: &str = "smithagents_plugin_fixture_wasm.wasm";
/// The icon files [`install_plugin`] gives the fixture and its tool: plain
/// shapes, which pass the daemon's check.
pub const PLUGIN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#;
pub const TOOL_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>"#;

/// Installs the packed wasm fixture as `fixture-wasm` in `home`'s `plugins/`
/// directory, with a manifest of its own: the packed one declares hostile
/// test resources the scheduler would run once enabled. Its own manifest
/// declares one secret, `token`, an icon file, a tool with an icon file of
/// its own, and a resource, `items`, with a filterable field the fixture's
/// items leave out. An installed plugin starts disabled.
pub fn install_plugin(home: &Path) {
    let dir = home.join("plugins").join("fixture-wasm");
    fs::create_dir_all(&dir).unwrap();
    chmod(home, 0o700);
    chmod(&home.join("plugins"), 0o755);
    let wasm = dir.join(FIXTURE_ENTRY);
    fs::copy(
        pack_fixtures_once()
            .dir
            .join("fixture-wasm")
            .join(FIXTURE_ENTRY),
        &wasm,
    )
    .unwrap();
    chmod(&wasm, 0o644);
    let manifest = dir.join("plugin.toml");
    fs::write(
        &manifest,
        format!(
            "id = \"fixture-wasm\"\nname = \"Fixture\"\nversion = \"0.1.0\"\ncontract = 1\n\
             host = \"wasm\"\nentry = \"{FIXTURE_ENTRY}\"\nhosts = [\"fixture.invalid\"]\n\
             icon = {{ file = \"icons/plugin.svg\" }}\n\
             [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"fixture.invalid\"]\n\
             [[settings]]\nkey = \"note\"\nlabel = \"Note\"\nkind = \"text\"\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
             [[resources.fields]]\nkey = \"note\"\nlabel = \"Note\"\ntype = \"text\"\nfilterable = true\n\
             [[tools]]\nid = \"items\"\nlabel = \"Items\"\nresource = \"items\"\n\
             icon = {{ file = \"icons/items.svg\" }}\n"
        ),
    )
    .unwrap();
    chmod(&manifest, 0o644);
    let icons = dir.join("icons");
    fs::create_dir_all(&icons).unwrap();
    for (name, svg) in [("plugin.svg", PLUGIN_SVG), ("items.svg", TOOL_SVG)] {
        fs::write(icons.join(name), svg).unwrap();
        chmod(&icons.join(name), 0o644);
    }
    chmod(&icons, 0o755);
    chmod(&dir, 0o755);
}

/// A unique temporary SmithAgents home. Dropping it, however the test ends,
/// stops the daemon its lockfile names before the directory is deleted, and
/// one that is still starting (it holds the home's instance lock and has not
/// yet written its lockfile) once it has, so a failing test never leaves a
/// daemon running; then it fails if that daemon looked an agent program up
/// ([`no_program_looked_up`]).
pub struct TestHome {
    home: PathBuf,
    tmp: tempfile::TempDir,
    /// [`TestHome::allow_program_lookup`].
    lookup_allowed: AtomicBool,
}

impl TestHome {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        Self {
            home,
            tmp,
            lookup_allowed: AtomicBool::new(false),
        }
    }

    /// This home's test means to exercise the look-up of an agent program:
    /// its drop does not check the daemon's log for AGENT_COMMAND_LOOKED_UP.
    pub fn allow_program_lookup(&self) {
        self.lookup_allowed.store(true, Ordering::SeqCst);
    }

    /// The home directory (not created until a daemon starts).
    pub fn path(&self) -> &Path {
        &self.home
    }

    /// Scratch space next to the home, for fixtures such as git repos.
    pub fn scratch(&self) -> &Path {
        self.tmp.path()
    }

    /// The daemon's stdout and stderr, as `ensure_daemon` redirects them.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.home.join("run").join("daemon.log")).unwrap_or_default()
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        stop_daemon(&self.home);
        stop_a_starting_daemon(&self.home);
        if !self.lookup_allowed.load(Ordering::SeqCst) {
            no_program_looked_up(&self.home.join("run").join("daemon.log"));
        }
    }
}

/// Panics, naming `log`, when the daemon that wrote it looked an agent
/// provider's command up because no flag gave its file: a test's daemon
/// whose plugins are read is started with `--claude-bin`, `--agy-bin` and
/// `--codex-bin`, or it could run this computer's own program. Called once
/// the daemon has stopped; skipped while the thread panics. A log that is
/// not there is clean; one that cannot be read fails too.
pub fn no_program_looked_up(log: &Path) {
    if std::thread::panicking() {
        return;
    }
    let text = match fs::read(log) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        read => read.unwrap_or_else(|e| panic!("{} could not be read: {e}", log.display())),
    };
    assert!(
        !String::from_utf8_lossy(&text).contains(AGENT_COMMAND_LOOKED_UP),
        "{} says \"{AGENT_COMMAND_LOOKED_UP}\": start this test's daemon with \
         --claude-bin, --agy-bin and --codex-bin",
        log.display()
    );
}

/// When a daemon holds `home`'s instance lock and no lockfile names it yet,
/// it is still starting (a test gave up on it first): waits, up to 60 s,
/// until it writes its lockfile, then stops it, or until it lets the lock go.
fn stop_a_starting_daemon(home: &Path) {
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

/// Stops the daemon named by `home`'s lockfile: SIGTERM, wait for it to remove
/// its lockfile, SIGKILL if it does not. Only a process that is this home's
/// daemon is ever signalled ([`runs_the_daemon_of`]): a lockfile left by a
/// daemon that crashed can name a pid another program has by now, and a
/// test may plant one naming any process.
pub fn stop_daemon(home: &Path) {
    use rustix::process::{kill_process, Pid, Signal};

    let Ok(Some(info)) = read_lockfile(home) else {
        return;
    };
    // A test may plant a lockfile naming this very process.
    if info.pid == std::process::id() || !runs_the_daemon_of(info.pid, home) {
        return;
    }
    let Some(pid) = i32::try_from(info.pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    if kill_process(pid, Signal::TERM).is_err() {
        // Already gone (or a planted pid that never existed).
        return;
    }
    let deadline = Instant::now() + STOP_PATIENCE;
    while Instant::now() < deadline {
        let current = read_lockfile(home).ok().flatten().map(|i| i.pid);
        if current != Some(info.pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // Asked again: in 10 s the daemon may have died and its pid gone to
    // another program.
    if runs_the_daemon_of(info.pid, home) {
        let _ = kill_process(pid, Signal::KILL);
    }
}

/// Whether `pid` is a `smithagentsd` started for `home`: its command line
/// (`ps -p <pid> -o args=`, which reads and signals nothing) names
/// `smithagentsd` and holds the home's path, up to its first character that
/// is not printable ASCII (`ps` may show those otherwise). The path is a
/// test's own scratch folder, which no other process names.
pub fn runs_the_daemon_of(pid: u32, home: &Path) -> bool {
    let Some(home) = home.to_str() else {
        return false;
    };
    let printable: String = home
        .chars()
        .take_while(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let Ok(out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "args="])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return false;
    };
    let args = String::from_utf8_lossy(&out.stdout);
    out.status.success() && args.contains("smithagentsd") && args.contains(&printable)
}

/// Whether a process with this pid exists, via `kill(pid, 0)` as the client
/// crate checks it. A child of this process that exited but was not reaped yet
/// (tokio reaps the daemons `ensure_daemon` started while the runtime runs)
/// still counts as alive.
pub fn pid_alive(pid: u32) -> bool {
    use rustix::io::Errno;
    use rustix::process::{test_kill_process, Pid};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    // EPERM means it exists but belongs to someone else.
    !matches!(test_kill_process(pid), Err(Errno::SRCH))
}

/// Runs git with a fixed identity and C locale, and no hook (the machine
/// user's global hooks never run on a test's own commits), panicking on
/// failure; returns its trimmed stdout.
pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Creates a git repo on `main` with one empty commit.
pub fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["commit", "--allow-empty", "-m", "init"]);
}

/// The `origin` of [`github_repo_with_local_origin`]: a GitHub address that
/// names nobody's repository.
pub const GITHUB_REMOTE: &str = "https://github.com/smithagents-test-invalid/widgets.git";

/// The fake `gh` and `agent-browser` of `crates/server/tests/bin`, copied to
/// `<scratch>/bin/{gh,agent-browser}` (mode 0755, in a directory of mode
/// 0755), and the fake `gh`'s control directory `<scratch>/gh` (what
/// `FAKE_GH_DIR` names: its logs and control files). Returns both.
pub fn fake_commands(scratch: &Path) -> (PathBuf, PathBuf) {
    let (bin, dir) = (scratch.join("bin"), scratch.join("gh"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let fakes = workspace_root().join("crates/server/tests/bin");
    for (source, name) in [("fake-gh", "gh"), ("fake-agent-browser", "agent-browser")] {
        let to = bin.join(name);
        std::fs::copy(fakes.join(source), &to).unwrap();
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (bin, dir)
}

/// `<scratch>/repo`: [`init_repo`] with a neutral identity of its own, whose
/// `origin` is [`GITHUB_REMOTE`], which the repository's own
/// `url.<bare>.insteadOf` sends to the bare repository `<scratch>/origin.git`.
/// It is left as a fetch would leave it: `main` is on the bare repository
/// and `refs/remotes/origin/main` points at it. Nothing reaches the network:
/// the bare repository is pushed to by its path, with no hook. Returns the
/// repository and the bare one.
pub fn github_repo_with_local_origin(scratch: &Path) -> (PathBuf, PathBuf) {
    let (repo, bare) = (scratch.join("repo"), scratch.join("origin.git"));
    init_repo(&repo);
    git(&repo, &["config", "user.name", "Test User"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    let bare_path = bare.to_str().unwrap();
    git(scratch, &["init", "-q", "--bare", "-b", "main", bare_path]);
    git(&repo, &["remote", "add", "origin", GITHUB_REMOTE]);
    git(
        &repo,
        &[
            "config",
            &format!("url.{bare_path}.insteadOf"),
            GITHUB_REMOTE,
        ],
    );
    git(
        &repo,
        &[
            "push",
            "-q",
            "--no-verify",
            bare_path,
            "refs/heads/main:refs/heads/main",
        ],
    );
    git(
        &repo,
        &["update-ref", "refs/remotes/origin/main", "refs/heads/main"],
    );
    (repo, bare)
}

/// A port on 127.0.0.1 that nothing listens on: bound by the system's
/// choice, then closed.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// What a [`TlsServer`]'s handler is given: the server's side of a finished
/// handshake, counting the application bytes it reads.
pub type ServerStream = Counted<tokio_rustls::server::TlsStream<TcpStream>>;

/// How a [`TlsServer`] answers a handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
    /// As a daemon does: TLS 1.3, ALPN `http/1.1`, an ECDSA P-256
    /// certificate made for it and the handshake signed with its key.
    LikeADaemon,
    /// The same, but it signs the handshake with another P-256 key than
    /// the certificate's: it shows the certificate without holding its key.
    WithoutTheKey,
    /// TLS 1.2 only.
    Tls12Only,
}

/// A TLS server on `127.0.0.1`, on a port the system picks, with a
/// certificate made in memory. It serves until its test's runtime ends.
pub struct TlsServer {
    pub port: u16,
    /// The fingerprint of the certificate it shows.
    pub fingerprint: Fingerprint,
    /// The bytes it received after each handshake attempt: the application
    /// bytes of a finished handshake (what the handler read), and every raw
    /// byte that still came on a connection whose handshake failed.
    pub received: Arc<AtomicUsize>,
    /// The connections it is done with: the handler returned, or the
    /// handshake failed and the peer then closed.
    pub ended: Arc<AtomicUsize>,
    /// The TCP connections it accepted.
    pub accepted: Arc<AtomicUsize>,
    /// Set: every connection from now on is closed as soon as it is
    /// accepted ([`TlsServer::close_at_accept`]).
    closing: Arc<AtomicBool>,
}

impl TlsServer {
    /// Starts a server that answers as `answers` says and hands each
    /// finished handshake to `handler`.
    pub async fn start<F, Fut>(answers: Answers, handler: F) -> Self
    where
        F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::serve(answers, 0, handler).await
    }

    /// A server like a daemon's that closes its first `n` connections as
    /// soon as it accepts them, as a full HTTPS listener does, and answers
    /// the later ones.
    pub async fn closing_first<F, Fut>(n: usize, handler: F) -> Self
    where
        F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Self::serve(Answers::LikeADaemon, n, handler).await
    }

    async fn serve<F, Fut>(answers: Answers, close_first: usize, handler: F) -> Self
    where
        F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (config, fingerprint) = server_config(answers);
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(AtomicUsize::new(0));
        let ended = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::new(AtomicUsize::new(0));
        let acceptor = TlsAcceptor::from(config);
        let handler = Arc::new(handler);
        let (counter, done) = (Arc::clone(&received), Arc::clone(&ended));
        let count = Arc::clone(&accepted);
        let closing = Arc::new(AtomicBool::new(false));
        let full = Arc::clone(&closing);
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                if count.fetch_add(1, Ordering::SeqCst) < close_first || full.load(Ordering::SeqCst)
                {
                    drop(tcp);
                    continue;
                }
                let (acceptor, handler) = (acceptor.clone(), Arc::clone(&handler));
                let (counter, done) = (Arc::clone(&counter), Arc::clone(&done));
                tokio::spawn(async move {
                    match acceptor.accept(tcp).into_fallible().await {
                        Ok(tls) => handler(Counted::new(tls, Arc::clone(&counter))).await,
                        Err((_, tcp)) => count_until_closed(tcp, &counter).await,
                    }
                    done.fetch_add(1, Ordering::SeqCst);
                });
            }
        });
        Self {
            port,
            fingerprint,
            received,
            ended,
            accepted,
            closing,
        }
    }

    /// From now on it closes every new connection as soon as it accepts it,
    /// as a daemon's HTTPS listener that is full does; the connections it
    /// serves already go on.
    pub fn close_at_accept(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    /// The upstream a relay reaches this server by, pinned to its
    /// certificate.
    pub fn upstream(&self) -> smithagents_client::remote::Upstream {
        smithagents_client::remote::Upstream::Tls {
            host: "127.0.0.1".into(),
            port: self.port,
            fingerprint: self.fingerprint.clone(),
        }
    }

    /// Waits until the server is done with `n` connections.
    pub async fn wait_ended(&self, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.ended.load(Ordering::SeqCst) < n {
            assert!(
                Instant::now() < deadline,
                "the TLS server did not end {n} connections"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// A [`TlsServer`] that answers like a daemon: its port, its certificate's
/// fingerprint and the bytes it received after each handshake attempt.
pub async fn tls_server<F, Fut>(handler: F) -> (u16, Fingerprint, Arc<AtomicUsize>)
where
    F: Fn(ServerStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let server = TlsServer::start(Answers::LikeADaemon, handler).await;
    (server.port, server.fingerprint, server.received)
}

/// A handler that writes back whatever it reads, until the peer closes.
pub async fn echo(mut stream: ServerStream) {
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if stream.write_all(&buf[..n]).await.is_err() || stream.flush().await.is_err() {
                    return;
                }
            }
        }
    }
}

/// The configuration of a [`TlsServer`] and the fingerprint of the
/// certificate it shows.
fn server_config(answers: Answers) -> (Arc<ServerConfig>, Fingerprint) {
    let p256 = &rcgen::PKCS_ECDSA_P256_SHA256;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let key = rcgen::KeyPair::generate_for(p256).unwrap();
    let cert = rcgen::CertificateParams::new(Vec::<String>::new())
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let fingerprint = Fingerprint::of_der(cert.der());
    let signing = match answers {
        Answers::WithoutTheKey => rcgen::KeyPair::generate_for(p256).unwrap(),
        Answers::LikeADaemon | Answers::Tls12Only => key,
    };
    let signing = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signing.serialize_der()));
    let signer = provider.key_provider.load_private_key(signing).unwrap();
    // `CertifiedKey::new` does not check that the key is the certificate's,
    // which is what `WithoutTheKey` needs.
    let shown = SingleCertAndKey::from(CertifiedKey::new(vec![cert.der().clone()], signer));
    let versions: &[&rustls::SupportedProtocolVersion] = match answers {
        Answers::Tls12Only => &[&rustls::version::TLS12],
        Answers::LikeADaemon | Answers::WithoutTheKey => &[&rustls::version::TLS13],
    };
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(shown));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    (Arc::new(config), fingerprint)
}

/// Counts what still comes on `tcp` after a failed handshake, until the
/// peer closes it.
async fn count_until_closed(mut tcp: TcpStream, counter: &AtomicUsize) {
    let mut buf = [0u8; 4096];
    while let Ok(n @ 1..) = tcp.read(&mut buf).await {
        counter.fetch_add(n, Ordering::SeqCst);
    }
}

/// A stream that adds the bytes read from it to a counter.
pub struct Counted<S> {
    inner: S,
    received: Arc<AtomicUsize>,
}

impl<S> Counted<S> {
    pub fn new(inner: S, received: Arc<AtomicUsize>) -> Self {
        Self { inner, received }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let read = Pin::new(&mut this.inner).poll_read(cx, buf);
        this.received
            .fetch_add(buf.filled().len() - before, Ordering::SeqCst);
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}
