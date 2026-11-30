//! Helpers shared by the integration tests of `crates/client` and
//! `crates/app`: the daemon and `fake-ssh` binaries, a temporary home that
//! stops its daemon on drop, a daemon started on this computer, `fake-ssh`
//! with a fake remote machine in a scratch folder, with or without a daemon
//! put there by hand, a scripted `Remote` whose answers a test queues, git
//! fixtures, and a capture of the logs.
//!
//! Dev-only, and for integration tests (`tests/`) only: a dev-dependency of
//! those two crates, never a dependency of anything built into the app or
//! the daemon, and not published. A unit test inside `crates/client/src`
//! would see a second copy of the client's types. Each crate's
//! `tests/common` re-exports what its tests use from here.

mod daemon;
mod logs;
mod remote;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub use daemon::{
    local_daemon, pid_alive, runs_the_daemon_of, stop_a_starting_daemon, stop_daemon, TestHome,
    READY_PATIENCE,
};
pub use logs::{log_capture, Captured};
pub use remote::{
    check_report, https_on, machine_check, not_running, running, scripted_config, Asked,
    FakeRemote, FakeSsh, Forwards, ScriptedRemote,
};

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("tools/test-support sits two levels below the workspace root")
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

/// `crates/server/tests/bin/fake-claude`, the test double for the claude CLI.
pub fn fake_claude() -> PathBuf {
    workspace_root().join("crates/server/tests/bin/fake-claude")
}

/// A claude stream-json transcript that fake-claude replays.
pub fn claude_fixture() -> PathBuf {
    workspace_root().join("crates/server/tests/fixtures/claude_stream_hello.jsonl")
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
