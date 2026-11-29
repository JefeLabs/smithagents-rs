//! Helpers shared by the client integration tests: the daemon binary, a
//! temporary home that stops its daemon on drop, a start that waits for a
//! slow daemon, the installed wasm fixture plugin, and git fixtures.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use smithagents_client::{ensure_daemon_with, Client, EnsureError, SpawnOptions};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::VERSION;
use smithagents_plugins_tool::pack_fixtures_once;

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
/// daemon running.
pub struct TestHome {
    home: PathBuf,
    tmp: tempfile::TempDir,
}

impl TestHome {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        Self { home, tmp }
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
    }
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
/// its lockfile, SIGKILL if it does not.
pub fn stop_daemon(home: &Path) {
    use rustix::process::{kill_process, Pid, Signal};

    let Ok(Some(info)) = read_lockfile(home) else {
        return;
    };
    // A test may plant a lockfile naming this very process.
    if info.pid == std::process::id() {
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
    let _ = kill_process(pid, Signal::KILL);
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
