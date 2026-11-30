//! A Workspace on another machine, without one: `fake-ssh` with a fake
//! remote machine in a scratch folder ([`FakeSsh`]), with or without a
//! daemon put there by hand ([`FakeRemote`]), a scripted `Remote` whose
//! answers a test queues ([`ScriptedRemote`]), and the configurations and
//! check reports they are given. The real `ssh` is never run, and nothing
//! reads this machine's SSH configuration, keys or agent.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use futures::future::BoxFuture;
use smithagents_client::remote::{
    CheckReport, DaemonFound, Destination, Forward, HttpsListen, Remote, RemoteConfig, RemoteError,
    RemoteHome, Route,
};
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpStream, UnixListener, UnixStream};
use tokio::task::{AbortHandle, JoinSet};

use crate::daemon::{stop_a_starting_daemon, stop_daemon};
use crate::{claude_fixture, daemon_bin, fake_claude, fake_ssh_bin, shell_script};

/// HTTPS on 127.0.0.1 at `port` (0: the system picks it).
pub fn https_on(port: u16) -> Option<HttpsListen> {
    Some(HttpsListen {
        ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        port,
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
/// still starting there, before its scratch folder goes, through the
/// helpers that signal only a process that is that home's daemon: a failing
/// test leaves no daemon behind.
pub struct FakeRemote {
    ssh: FakeSsh,
    homes: Mutex<Vec<PathBuf>>,
    scratch: tempfile::TempDir,
}

impl FakeRemote {
    /// With the daemon in `~/.smithagents`.
    #[expect(
        clippy::new_without_default,
        reason = "each fake remote is a new scratch folder, which a default value would hide"
    )]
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

    /// Takes the daemon's program in `~/.smithagents` away (it is renamed):
    /// the next check finds no daemon there. A daemon running goes on, and
    /// is still stopped on drop.
    pub fn remove_daemon(&self) {
        let bin = self.daemon_home().join("bin");
        std::fs::rename(bin.join("smithagentsd"), bin.join("smithagentsd.removed")).unwrap();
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
}

impl Drop for FakeRemote {
    fn drop(&mut self) {
        let homes = std::mem::take(&mut *self.homes.lock().unwrap_or_else(|e| e.into_inner()));
        for home in homes {
            stop_daemon(&home);
            stop_a_starting_daemon(&home);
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
/// asked, and when. Each kind of answer is given in turn, and the last one
/// again and again; one never given panics. It runs no `ssh`: its forward
/// is a task of the runtime that asked for it (the test's, or a link's).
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
    asked: Mutex<Vec<(Asked, Instant)>>,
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
        self.asked
            .lock()
            .unwrap()
            .iter()
            .map(|(what, _)| *what)
            .collect()
    }

    /// What it was asked, in order, each with when.
    pub fn asked_at(&self) -> Vec<(Asked, Instant)> {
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
        self.asked.lock().unwrap().push((what, Instant::now()));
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
