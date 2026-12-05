//! A runtime on another machine, without one: `fake-ssh` with a fake
//! remote machine in a scratch folder ([`FakeSsh`]), with or without a
//! daemon put there by hand ([`FakeRemote`]), a scripted `Remote` whose
//! answers a test queues ([`ScriptedRemote`]), and the configurations and
//! check reports they are given. The real `ssh` is never run, and nothing
//! reads this machine's SSH configuration, keys or agent.

use std::collections::VecDeque;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use futures::future::BoxFuture;
use smithagents_client::remote::{
    tar_len, BinFolder, Bundle, CheckReport, DaemonFound, DaemonLog, Destination, Forward,
    HttpsListen, Machine, MachineCheck, Remote, RemoteConfig, RemoteError, RemoteHome, Route, Tool,
    ToolFound, Tools, FINDER_FIXED_DIRS,
};
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpStream, UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};

use crate::daemon::{no_mise_installed, no_program_looked_up, stop_a_starting_daemon, stop_daemon};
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
/// test changes its own process's environment. The fake machine's folders
/// that `fake-ssh` gives the tools' check in the place of the two of
/// [`FINDER_FIXED_DIRS`] are made empty in the control folder
/// ([`FakeSsh::fixed_dir`]).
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
        for i in 0..FINDER_FIXED_DIRS.len() {
            std::fs::create_dir_all(dir.join(format!("fixed-{i}"))).unwrap();
        }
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

    /// The fake machine's folder that `fake-ssh` gives the tools script in the place of
    /// `FINDER_FIXED_DIRS[i]`: `<control folder>/fixed-<i>` (`$FAKE_SSH_DIR/fixed-<i>`), made
    /// empty.
    pub fn fixed_dir(&self, i: usize) -> PathBuf {
        assert!(i < FINDER_FIXED_DIRS.len(), "there are two fixed folders");
        self.dir.join(format!("fixed-{i}"))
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

    /// The `PATH` a command runs with there from now on (by default
    /// `/usr/bin:/bin`).
    pub fn command_path(&self, path: &str) {
        std::fs::write(self.dir.join("path"), path).unwrap();
    }
}

/// A fake remote machine with a daemon put there by hand: a [`FakeSsh`]
/// whose remote home holds `.smithagents/bin/smithagentsd`, a wrapper that
/// exports fake-claude's fixture and execs the built daemon with
/// `--claude-bin <fake-claude>`, `--agy-bin` and `--codex-bin` at paths
/// beside it that nothing makes, and its own arguments. The wrapper writes the
/// arguments of each run but `--version` to `smithagentsd.args` in the
/// daemon home (beside `bin`, never in it: a `bin` holding anything but the
/// daemon's program and its plugins is not SmithAgents' own, and no install
/// touches it), one per line, its `PATH` to `smithagentsd.path`, and a line
/// to `smithagentsd.launches`.
///
/// Its commands run with `PATH` [`FakeRemote::command_path`]
/// (`<shared tools>:/usr/bin:/bin`), and its login shell (`SHELL` there,
/// reading no profile) gives its commands the `PATH`
/// [`FakeRemote::login_path`] names, by default
/// `<scratch>/remote-bin:<shared tools>:/usr/bin:/bin`: the tools the
/// machine's check looks for are stand-ins a test puts in `remote-bin`
/// ([`FakeRemote::with_tools`]), the shared tools folder holds git's
/// stand-in (so this machine's own git is never run), and a tool left out
/// of both is looked up in the system folders too. For any tool but git,
/// the tools' check also looks where the daemon there would: mise's shims
/// folder and `.local/bin` under the fake remote's `HOME`, and the two
/// fixed folders, which `fake-ssh` gives as the fake machine's
/// ([`FakeSsh::fixed_dir`]): all of them the fake machine's, and empty
/// until a test puts something there. So that no test reaches
/// a real agent program or `mise` there, making a fake remote panics,
/// naming the program and the folder, when `claude`, `agy`, `codex` or
/// `mise` is in `/usr/bin` or `/bin`. The login shell and git's stand-in
/// are files every fake remote shares ([`shared_stand_ins`]): making one
/// writes no program.
///
/// Dropping it stops the daemon of each home it put a program in, and of
/// `~/.smithagents` (where a copy and an activation put one), and one still
/// starting there, before its scratch folder goes, through the helpers that
/// signal only a process that is that home's daemon: a failing test leaves
/// no daemon behind.
///
/// Its bundles ([`FakeRemote::bundle_of_this_daemon`] and the others) are
/// fresh folders of its scratch, never the app's own daemons folder.
pub struct FakeRemote {
    ssh: FakeSsh,
    homes: Mutex<Vec<PathBuf>>,
    bundles: AtomicUsize,
    scratch: tempfile::TempDir,
    /// [`FakeRemote::allow_program_lookup`].
    lookup_allowed: AtomicBool,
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

    /// With nothing in the remote home. A daemon that a copy and an
    /// activation start in `~/.smithagents` is still stopped on drop (there
    /// is nothing to stop where there is no lockfile).
    pub fn without_daemon() -> Self {
        no_agent_program_or_mise_in_the_system_folders();
        let scratch = tempfile::tempdir().unwrap();
        let ssh = FakeSsh::new(scratch.path());
        let home = ssh.remote_home().join(".smithagents");
        let remote = Self {
            ssh,
            homes: Mutex::new(vec![home]),
            bundles: AtomicUsize::new(0),
            scratch,
            lookup_allowed: AtomicBool::new(false),
        };
        std::fs::create_dir(remote.remote_bin()).unwrap();
        let shared = shared_stand_ins();
        remote.login_path(&[
            &remote.remote_bin(),
            &shared.join("tools"),
            Path::new("/usr/bin"),
            Path::new("/bin"),
        ]);
        remote.ssh.login_shell(&shared.join("login-sh"));
        // A script's own PATH, which the start and the tools' check fall
        // back on when the login shell prints none, has git's stand-in
        // before the system folders too.
        remote.ssh.command_path(&remote.command_path());
        remote
    }

    /// The `PATH` a command runs with on this fake remote, the script's
    /// own: `<shared tools>:/usr/bin:/bin` ([`shared_stand_ins`]).
    pub fn command_path(&self) -> String {
        let tools = shared_stand_ins().join("tools");
        format!("{}:/usr/bin:/bin", tools.to_str().unwrap())
    }

    /// `<scratch>/remote-bin`, first on the fake remote's login `PATH` by
    /// default: where [`FakeRemote::with_tools`] puts the tools' stand-ins.
    pub fn remote_bin(&self) -> PathBuf {
        self.scratch().join("remote-bin")
    }

    /// The stand-ins of `tools` in `remote-bin`, each answering
    /// `--version` alone with its line and exit 0 (anything else exits 1):
    /// git `git version 2.43.0`, mise `2026.10.19 macos-arm64
    /// (2026-10-19)`, Claude Code `2.1.332 (Claude Code)`, agy `1.5.18`,
    /// Codex `codex-cli 0.151.0`. A tool left out is not there, but where
    /// the default login `PATH` has one after `remote-bin`: git's stand-in
    /// in the shared tools folder, which every fake remote has from the
    /// start, so this machine's own git (in the system folders after it) is
    /// never run. A test that wants no git there gives the login shell a
    /// `PATH` without the shared tools folder and the system folders
    /// ([`FakeRemote::login_path`]).
    pub fn with_tools(&self, tools: &[Tool]) {
        for tool in tools {
            self.stand_in_tool(tool.command(), &tool_body(*tool));
        }
    }

    /// `remote-bin/<name>`, a script of `body`, run once as it is written
    /// (see [`stand_in_script`]): it replaces a stand-in of that name.
    pub fn stand_in_tool(&self, name: &str, body: &str) {
        stand_in_script(&self.remote_bin().join(name), body);
    }

    /// From now on, the fake remote's login shell gives its commands `PATH`
    /// of `dirs`, in that order (by default
    /// `<scratch>/remote-bin:<shared tools>:/usr/bin:/bin`, the shared tools
    /// folder holding git's stand-in: [`shared_stand_ins`]).
    pub fn login_path(&self, dirs: &[&Path]) {
        let dirs: Vec<&str> = dirs.iter().map(|dir| dir.to_str().unwrap()).collect();
        let path = dirs.join(":");
        assert!(!path.contains('\n'), "{path}");
        std::fs::write(self.login_path_file(), format!("{path}\n")).unwrap();
    }

    /// The file the fake remote's login shell reads its `PATH` from.
    fn login_path_file(&self) -> PathBuf {
        self.scratch().join("login-path")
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
        self.install_program(home, &wrapper());
    }

    /// A bundle of this build's daemon, as the app copies one: a fresh
    /// folder of the scratch with the wrapper of the built daemon as
    /// `smithagentsd` (its `--version` is this build's line) and
    /// `plugins/fixture/` holding `lib.so` (0755, as `cargo plugins pack`
    /// makes a library) and `plugin.toml` (0644). The daemon it starts loads
    /// no plugin from it: the built daemon's own folder is its plugins'.
    pub fn bundle_of_this_daemon(&self) -> Bundle {
        let folder = self.fresh_bundle();
        shell_script(&folder.join("smithagentsd"), &wrapper());
        let fixture = folder.join("plugins").join("fixture");
        std::fs::create_dir_all(&fixture).unwrap();
        crate::chmod(&folder.join("plugins"), 0o755);
        crate::chmod(&fixture, 0o755);
        std::fs::write(fixture.join("lib.so"), b"not a library\n").unwrap();
        crate::chmod(&fixture.join("lib.so"), 0o755);
        std::fs::write(fixture.join("plugin.toml"), "id = \"fixture\"\n").unwrap();
        crate::chmod(&fixture.join("plugin.toml"), 0o644);
        Bundle::read(&folder).unwrap()
    }

    /// A bundle whose `smithagentsd` is a script that prints `version_line`
    /// for `--version` and exits 0, as a daemon of another build or protocol
    /// would; with `""` it prints nothing and exits 126, as a program that
    /// machine cannot run does. Anything else it is asked exits 1.
    pub fn bundle_script(&self, version_line: &str) -> Bundle {
        assert!(!version_line.contains('\''), "{version_line}");
        let folder = self.fresh_bundle();
        let answer = if version_line.is_empty() {
            "exit 126".to_owned()
        } else {
            format!("printf \"%s\\n\" '{version_line}'; exit 0")
        };
        shell_script(
            &folder.join("smithagentsd"),
            &format!("if [ \"$1\" = --version ]; then {answer}; fi\nexit 1"),
        );
        Bundle::read(&folder).unwrap()
    }

    /// [`FakeRemote::bundle_of_this_daemon`] with `plugins/big.bin` of
    /// `bytes` zero bytes (0644) as well.
    pub fn bundle_with_file(&self, bytes: u64) -> Bundle {
        let folder = self.bundle_of_this_daemon().folder;
        let big = folder.join("plugins").join("big.bin");
        std::fs::File::create(&big).unwrap().set_len(bytes).unwrap();
        crate::chmod(&big, 0o644);
        Bundle::read(&folder).unwrap()
    }

    /// `<scratch>/bundle-<n>`, a new folder.
    fn fresh_bundle(&self) -> PathBuf {
        let n = self.bundles.fetch_add(1, Ordering::SeqCst);
        let folder = self.scratch().join(format!("bundle-{n}"));
        std::fs::create_dir(&folder).unwrap();
        folder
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

    /// Takes the daemon's program in `~/.smithagents` away: it is moved out
    /// of `bin` to `smithagentsd.removed` in the daemon home, so the next
    /// check finds no daemon there and `bin` is left empty, a folder an
    /// install may still replace. A daemon running goes on, and is still
    /// stopped on drop.
    pub fn remove_daemon(&self) {
        let home = self.daemon_home();
        std::fs::rename(
            home.join("bin").join("smithagentsd"),
            home.join("smithagentsd.removed"),
        )
        .unwrap();
    }

    /// The arguments the wrapper in `home` was last started with.
    pub fn started_args(&self, home: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(home.join("smithagentsd.args")).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    /// The `PATH` the wrapper in `home` was last started with.
    pub fn started_path(&self, home: &Path) -> String {
        std::fs::read_to_string(home.join("smithagentsd.path")).unwrap()
    }

    /// How many times a wrapper in `home`'s `bin` was started (not counting
    /// `--version`), the wrappers that bin held before an activation
    /// included.
    pub fn launches(&self, home: &Path) -> usize {
        std::fs::read_to_string(home.join("smithagentsd.launches"))
            .map_or(0, |text| text.lines().count())
    }

    /// `run/daemon.log` in `home`.
    pub fn log(&self, home: &Path) -> String {
        std::fs::read_to_string(home.join("run").join("daemon.log")).unwrap_or_default()
    }

    /// This remote's test means to exercise the look-up of an agent program:
    /// its drop does not check the daemons' logs for AGENT_COMMAND_LOOKED_UP.
    /// It still checks them for MISE_INSTALL_STARTED, which no test may opt
    /// out of ([`no_mise_installed`]).
    pub fn allow_program_lookup(&self) {
        self.lookup_allowed.store(true, Ordering::SeqCst);
    }
}

/// The programs no test may reach: the agent programs and `mise`.
const NEVER_REACHED: [&str; 4] = ["claude", "agy", "codex", "mise"];

/// Panics, naming the program and the folder, when one of
/// [`NEVER_REACHED`] is in `/usr/bin` or `/bin`: a fake remote's login
/// `PATH` ends in those folders, so a check of the machine through it would
/// run that program's `--version` (decision 27). The way out is a login
/// `PATH` of the test's own folders, with what the login shell itself needs.
fn no_agent_program_or_mise_in_the_system_folders() {
    for folder in ["/usr/bin", "/bin"] {
        for program in NEVER_REACHED {
            let path = Path::new(folder).join(program);
            assert!(
                std::fs::symlink_metadata(&path).is_err(),
                "{program} is in {folder}, on the fake remote's login PATH: a check of the \
                 machine there would run it, and no test may"
            );
        }
    }
}

/// The stand-in of `tool`: it answers `--version` alone with the tool's
/// line and exit 0; anything else exits 1.
fn tool_body(tool: Tool) -> String {
    let line = match tool {
        Tool::Git => "git version 2.43.0",
        Tool::Mise => "2026.10.19 macos-arm64 (2026-10-19)",
        Tool::ClaudeCode => "2.1.332 (Claude Code)",
        Tool::Agy => "1.5.18",
        Tool::Codex => "codex-cli 0.151.0",
    };
    format!("if [ \"$*\" = --version ]; then printf \"%s\\n\" '{line}'; exit 0; fi\nexit 1")
}

/// The fake remotes' login shell: it drops `-l`, reads `PATH` from the
/// fake remote's `login-path` (beside its `HOME`, which `fake-ssh` sets),
/// and runs `/bin/sh` with the rest.
const LOGIN_SHELL: &str = "case \"$1\" in\n\
     -l) shift; IFS= read -r PATH < \"$HOME/../login-path\"; export PATH ;;\n\
     -lc) shift; set -- -c \"$@\"; IFS= read -r PATH < \"$HOME/../login-path\"; export PATH ;;\n\
     esac\n\
     exec /bin/sh \"$@\"";

/// The folder of the programs every fake remote shares, `test-support` in
/// the Cargo workspace's target folder: `login-sh` ([`LOGIN_SHELL`]) and
/// `tools/git` (git's stand-in). Each is written when it is not there with
/// this text already (through a file of this process's own, renamed into
/// place, so another test process never runs half of one), and run once by
/// each test process ([`warm`]). macOS looks at each new program the first
/// time it runs, one at a time across the whole machine: a program each
/// fake remote wrote for itself made every test that makes one slower (the
/// client's `remote` tests by more than a third).
fn shared_stand_ins() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let folder = crate::target_dir().join("test-support");
        std::fs::create_dir_all(folder.join("tools")).unwrap();
        for (path, body) in [
            (folder.join("login-sh"), LOGIN_SHELL.to_owned()),
            (folder.join("tools").join("git"), tool_body(Tool::Git)),
        ] {
            let text = stand_in_text(&body);
            if std::fs::read_to_string(&path).ok() != Some(text.clone()) {
                let own = folder.join(format!(".written-by-{}", std::process::id()));
                std::fs::write(&own, &text).unwrap();
                crate::chmod(&own, 0o755);
                std::fs::rename(&own, &path).unwrap();
            }
            warm(&path);
        }
        folder
    })
}

/// A stand-in's whole text: `body` after a first line that ends it at once
/// when `STAND_IN_WARM_UP` is set ([`warm`]).
fn stand_in_text(body: &str) -> String {
    format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n{body}\n")
}

/// Writes an executable stand-in at `path` ([`stand_in_text`]) and runs it
/// once ([`warm`]).
fn stand_in_script(path: &Path, body: &str) {
    std::fs::write(path, stand_in_text(body)).unwrap();
    crate::chmod(path, 0o755);
    warm(path);
}

/// Runs the stand-in at `path` once, with `STAND_IN_WARM_UP` set and the
/// environment cleared otherwise, so it ends at its first line. macOS looks
/// at a program the first time it runs, which took seconds while tests ran
/// (as `scripts.rs`'s `warm` says), and a tool's stand-in has 5 s to
/// answer: its second run takes milliseconds. Nothing the fake remote runs
/// has that variable, since `fake-ssh` clears its environment.
fn warm(path: &Path) {
    let warmed = std::process::Command::new(path)
        .env_clear()
        .env("STAND_IN_WARM_UP", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(warmed.success(), "{}: {warmed:?}", path.display());
}

/// The wrapper of the built daemon: it exports fake-claude's fixture, the
/// program guard, `SMITHAGENTS_NO_PROGRAM_LOOKUP=1`, and the switch that
/// takes installing mise away, `SMITHAGENTS_NO_MISE_INSTALL=1` (fake-ssh
/// clears the environment, so cargo's `[env]` does not reach the daemon), and
/// execs the built daemon with `--claude-bin <fake-claude>`, `--agy-bin` and
/// `--codex-bin` at `no-agy` and `no-codex` beside it, which nothing makes
/// (nothing may be made in a `bin`), and its own arguments; for each run but
/// `--version` it writes its own arguments to
/// `smithagentsd.args` in the folder above its own (the daemon home, for
/// `<home>/bin/smithagentsd`), one per line, its `PATH` to
/// `smithagentsd.path`, and a line to `smithagentsd.launches`.
fn wrapper() -> String {
    wrapper_text(&claude_fixture(), daemon_bin(), &fake_claude())
}

/// The text of [`wrapper`] for the given fixture, daemon and fake-claude
/// paths, so a test can check it without building a daemon.
fn wrapper_text(fixture: &Path, daemon: &Path, claude: &Path) -> String {
    let quoted = |path: &Path| {
        let text = path.to_str().unwrap();
        assert!(!text.contains('\''), "a path with a quote: {text}");
        format!("'{text}'")
    };
    format!(
        "record_launch=1\n\
         for a in \"$@\"; do case \"$a\" in --version|--help|-h|status|stop|log|tools|start|activate|verify-copy) record_launch=;; esac; done\n\
         if [ -n \"$record_launch\" ]; then r=\"${{0%/*/*}}/smithagentsd\"; \
         printf \"%s\\n\" \"$@\" > \"$r.args\"; printf \"%s\" \"$PATH\" > \"$r.path\"; \
         echo launched >> \"$r.launches\"; fi\n\
         FAKE_CLAUDE_FIXTURE={}\nexport FAKE_CLAUDE_FIXTURE\n\
         SMITHAGENTS_NO_PROGRAM_LOOKUP=1\nexport SMITHAGENTS_NO_PROGRAM_LOOKUP\n\
         SMITHAGENTS_NO_MISE_INSTALL=1\nexport SMITHAGENTS_NO_MISE_INSTALL\n\
         exec {} --claude-bin {} --agy-bin \"$(dirname \"$0\")/no-agy\" \
         --codex-bin \"$(dirname \"$0\")/no-codex\" \"$@\"",
        quoted(fixture),
        quoted(daemon),
        quoted(claude),
    )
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
        for home in &homes {
            no_mise_installed(&home.join("run").join("daemon.log"));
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
    Copy,
    Activate,
    Stop,
    Log,
    CheckMachine,
    AskRunning,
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
    copies: Mutex<VecDeque<Result<(), RemoteError>>>,
    activates: Mutex<VecDeque<Result<DaemonInfo, RemoteError>>>,
    stops: Mutex<VecDeque<Result<(), RemoteError>>>,
    logs: Mutex<VecDeque<Result<DaemonLog, RemoteError>>>,
    machine_checks: Mutex<VecDeque<Result<MachineCheck, RemoteError>>>,
    forwards: Mutex<Forwards>,
    silent: Arc<AtomicBool>,
    asked: Mutex<Vec<(Asked, Instant)>>,
    open: Arc<AtomicUsize>,
    tasks: Mutex<Vec<AbortHandle>>,
    running: Mutex<VecDeque<Result<DaemonVersion, RemoteError>>>,
    holds: Mutex<Vec<(Asked, watch::Receiver<bool>)>>,
}

impl ScriptedRemote {
    /// With no answer yet, and forwards [`Forwards::AsAsked`].
    pub fn new(config: RemoteConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            checks: Mutex::new(VecDeque::new()),
            starts: Mutex::new(VecDeque::new()),
            routes: Mutex::new(VecDeque::new()),
            copies: Mutex::new(VecDeque::new()),
            activates: Mutex::new(VecDeque::new()),
            stops: Mutex::new(VecDeque::new()),
            logs: Mutex::new(VecDeque::new()),
            machine_checks: Mutex::new(VecDeque::new()),
            forwards: Mutex::new(Forwards::AsAsked),
            silent: Arc::new(AtomicBool::new(false)),
            asked: Mutex::new(Vec::new()),
            open: Arc::new(AtomicUsize::new(0)),
            tasks: Mutex::new(Vec::new()),
            running: Mutex::new(VecDeque::new()),
            holds: Mutex::new(Vec::new()),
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

    /// The copies from now on: these in turn, then the last again. Each
    /// copy tells its `progress` the bundle's stream length in two halves
    /// first, as a real one counts the bytes `ssh` takes.
    pub fn answer_copies(&self, answers: Vec<Result<(), RemoteError>>) {
        *self.copies.lock().unwrap() = answers.into();
    }

    /// The activations from now on: these in turn, then the last again.
    pub fn answer_activates(&self, answers: Vec<Result<DaemonInfo, RemoteError>>) {
        *self.activates.lock().unwrap() = answers.into();
    }

    /// The stops from now on: these in turn, then the last again.
    pub fn answer_stops(&self, answers: Vec<Result<(), RemoteError>>) {
        *self.stops.lock().unwrap() = answers.into();
    }

    /// The log's reads from now on: these in turn, then the last again.
    pub fn answer_logs(&self, answers: Vec<Result<DaemonLog, RemoteError>>) {
        *self.logs.lock().unwrap() = answers.into();
    }

    /// The checks of the machine from now on: these in turn, then the last
    /// again.
    pub fn answer_machine_checks(&self, answers: Vec<Result<MachineCheck, RemoteError>>) {
        *self.machine_checks.lock().unwrap() = answers.into();
    }

    /// The questions to a running daemon from now on: these in turn, then the last again. With
    /// none given it answers this build's version (`DaemonVersion::this_build()`): a test that
    /// does not care sees the run it saw before this question existed.
    pub fn answer_running(&self, answers: Vec<Result<DaemonVersion, RemoteError>>) {
        *self.running.lock().unwrap() = answers.into();
    }

    /// Until the returned function is called, every later call of `what`'s kind (any port for a
    /// Forward) waits, then answers as queued. It waits by awaiting, never by blocking a thread,
    /// so a Tokio runtime that is dropped meanwhile ends it. A held check of the machine waits after
    /// `connected` was called; a held copy after its first half's progress was told. The
    /// function dropped without being called lets them through too.
    pub fn hold(&self, what: Asked) -> impl FnOnce() + Send + 'static {
        let (release, held) = watch::channel(false);
        self.holds.lock().unwrap().push((what, held));
        move || {
            let _ = release.send(true);
        }
    }

    /// What a call of `what`'s kind asked now waits for: every hold of its
    /// kind given so far, until released.
    fn held(&self, what: Asked) -> impl Future<Output = ()> + Send + 'static {
        let kind = std::mem::discriminant(&what);
        let holds: Vec<watch::Receiver<bool>> = self
            .holds
            .lock()
            .unwrap()
            .iter()
            .filter(|(of, _)| std::mem::discriminant(of) == kind)
            .map(|(_, held)| held.clone())
            .collect();
        async move {
            for mut held in holds {
                // An error: the release was dropped, which lets it through.
                let _ = held.wait_for(|released| *released).await;
            }
        }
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
        let held = self.held(Asked::Check);
        Box::pin(async move {
            held.await;
            answer
        })
    }

    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.ask(Asked::Start);
        let answer = next_answer(&self.starts, "start");
        let held = self.held(Asked::Start);
        Box::pin(async move {
            held.await;
            answer
        })
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        self.ask(Asked::Route);
        let answer = next_answer(&self.routes, "route");
        let held = self.held(Asked::Route);
        Box::pin(async move {
            held.await;
            answer
        })
    }

    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        self.ask(Asked::Forward(remote_port));
        let how = self.forwards.lock().unwrap().clone();
        let held = self.held(Asked::Forward(remote_port));
        Box::pin(async move {
            held.await;
            match how {
                Forwards::AsAsked => Ok(self.open_forward(remote_port)),
                Forwards::Fails(e) => Err(e),
                Forwards::Hangs => std::future::pending().await,
            }
        })
    }

    fn copy<'a>(
        &'a self,
        bundle: &'a Bundle,
        _expected: &'a DaemonVersion,
        progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>> {
        self.ask(Asked::Copy);
        let answer = next_answer(&self.copies, "copy");
        let held = self.held(Asked::Copy);
        Box::pin(async move {
            let len = tar_len(bundle);
            progress(len / 2);
            held.await;
            progress(len);
            answer
        })
    }

    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.ask(Asked::Activate);
        let answer = next_answer(&self.activates, "new daemon's activation");
        let held = self.held(Asked::Activate);
        Box::pin(async move {
            held.await;
            answer
        })
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>> {
        self.ask(Asked::Stop);
        let answer = next_answer(&self.stops, "stop");
        let held = self.held(Asked::Stop);
        Box::pin(async move {
            held.await;
            answer
        })
    }

    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>> {
        self.ask(Asked::Log);
        let answer = next_answer(&self.logs, "log");
        let held = self.held(Asked::Log);
        Box::pin(async move {
            held.await;
            answer
        })
    }

    /// It calls `connected` before an `Ok` answer, as the machine's first
    /// call answering does, and never before an error.
    fn check_machine<'a>(
        &'a self,
        connected: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>> {
        self.ask(Asked::CheckMachine);
        let answer = next_answer(&self.machine_checks, "check of the machine");
        let held = self.held(Asked::CheckMachine);
        Box::pin(async move {
            if answer.is_ok() {
                connected();
            }
            held.await;
            answer
        })
    }

    fn ask_running<'a>(
        &'a self,
        _info: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        self.ask(Asked::AskRunning);
        let answer = if self.running.lock().unwrap().is_empty() {
            Ok(DaemonVersion::this_build())
        } else {
            next_answer(&self.running, "question to a running daemon")
        };
        let held = self.held(Asked::AskRunning);
        Box::pin(async move {
            held.await;
            answer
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

/// A check of a Linux x86_64 machine (its report built here, not by
/// [`check_report`], which gives this computer's kind) with `daemon` in the
/// home and `running` the lockfile of the one running there: tar, a home
/// that is there and can be written, its `bin` none where no daemon is and
/// SmithAgents' own where one is, what is mounted in the home known, 50 GB
/// free, a usable `timeout`, no reading of logind's, git and Claude Code
/// found with their versions, the tools' call and the connection of its own
/// fine.
pub fn machine_check(daemon: DaemonFound, running: Option<DaemonInfo>) -> MachineCheck {
    let found = |path: &str, line: &str| ToolFound {
        path: path.to_owned(),
        version_line: Some(line.to_owned()),
    };
    let bin = match &daemon {
        DaemonFound::Missing => BinFolder::Absent,
        DaemonFound::Found(_) | DaemonFound::Unusable => BinFolder::Ours,
    };
    MachineCheck {
        check: CheckReport {
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            user_home: Some("/path/to/home".to_owned()),
            home: "/path/to/home/.smithagents".to_owned(),
            daemon,
            running,
        },
        machine: Machine {
            login_shell: Some("/bin/bash".to_owned()),
            tar: true,
            home_exists: true,
            bin: Some(bin),
            writable: Some(true),
            free_bytes: Some(50_000_000_000),
            usable_timeout: true,
            ends_processes_at_logout: None,
            lingers: None,
            user_manager: None,
            port_listening: None,
            bin_others: None,
            mounts_known: true,
        },
        tools: Ok(Tools::default()
            .with(Tool::Git, found("/usr/bin/git", "git version 2.43.0"))
            .with(
                Tool::ClaudeCode,
                found("/path/to/home/.local/bin/claude", "2.1.332 (Claude Code)"),
            )),
        own_connection: Ok(()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wrapper_exports_the_program_guard_and_still_passes_the_three_flags() {
        let text = wrapper_text(
            Path::new("/path/to/fixture"),
            Path::new("/path/to/smithagentsd"),
            Path::new("/path/to/fake-claude"),
        );
        assert!(
            text.contains(
                "\nSMITHAGENTS_NO_PROGRAM_LOOKUP=1\nexport SMITHAGENTS_NO_PROGRAM_LOOKUP\n"
            ),
            "{text}"
        );
        let exec = text.find("\nexec ").expect("the wrapper execs the daemon");
        assert!(
            text.find("export SMITHAGENTS_NO_PROGRAM_LOOKUP").unwrap() < exec,
            "{text}"
        );
        assert!(
            text.contains("\nSMITHAGENTS_NO_MISE_INSTALL=1\nexport SMITHAGENTS_NO_MISE_INSTALL\n"),
            "{text}"
        );
        assert!(
            text.find("export SMITHAGENTS_NO_MISE_INSTALL").unwrap() < exec,
            "{text}"
        );
        for flag in ["--claude-bin", "--agy-bin", "--codex-bin"] {
            assert!(text[exec..].contains(flag), "{flag}: {text}");
        }
    }
}
