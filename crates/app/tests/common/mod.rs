//! Helpers for the integration tests: the daemon binary, a temporary home
//! that stops its daemon on drop, and a git fixture (the link tests), plus
//! [`ui`] for the headless shell tests, [`root`] for those of the window's
//! root view, [`intents`] for the intent tests, [`remote`] for the link of
//! a Workspace on another machine and [`tools`] for those of the plugins'
//! tools.
//! [`secrets`] has the daemon's secrets overviews, for the Secrets section's tests.
#![allow(dead_code)]

pub mod feedback;
pub mod feedback_submit;
pub mod intents;
pub mod remote;
pub mod root;
pub mod secrets;
pub mod tools;
pub mod ui;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use smithagents_core::daemon::read_lockfile;
use smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP;

/// How long a stopped daemon gets to remove its lockfile before SIGKILL.
const STOP_PATIENCE: Duration = Duration::from_secs(10);

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/app sits two levels below the workspace root")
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

/// `crates/server/tests/bin/fake-claude`, the test double for the claude CLI.
pub fn fake_claude() -> PathBuf {
    workspace_root().join("crates/server/tests/bin/fake-claude")
}

/// `--agy-bin` and `--codex-bin` at `dir/no-agy` and `dir/no-codex`, which
/// nothing makes: a daemon a test starts then finds neither program and
/// runs neither, not even for its version, when the app lists its plugins.
pub fn no_agy_or_codex(dir: &Path) -> Vec<OsString> {
    vec![
        "--agy-bin".into(),
        dir.join("no-agy").into(),
        "--codex-bin".into(),
        dir.join("no-codex").into(),
    ]
}

/// A unique temporary SmithAgents home. Dropping it stops the daemon its
/// lockfile names before the directory is deleted, and one that is still
/// starting (it holds the home's instance lock and has not yet written its
/// lockfile) once it has, so a failing test never leaves a daemon running;
/// then it fails if that daemon looked an agent program up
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
        remote::stop_a_starting_daemon(&self.home);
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
    let text = match std::fs::read(log) {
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

/// Runs git with a fixed identity and C locale, panicking on failure; returns
/// its trimmed stdout.
pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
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
