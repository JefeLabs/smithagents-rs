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
//! `tests/common` re-exports what its tests use from here. The server's
//! integration tests are a third user, of [`daemon_bin`], [`warm`],
//! [`no_program_looked_up`] and [`no_mise_installed`] alone.

mod daemon;
mod logs;
mod remote;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub use daemon::{
    local_daemon, no_mise_installed, no_program_looked_up, pid_alive, runs_the_daemon_of,
    stop_a_starting_daemon, stop_daemon, wait_until_ended, TestHome, READY_PATIENCE,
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

/// The Cargo workspace's target folder, where the tests' own builds go.
/// A relative `CARGO_TARGET_DIR` is relative to where cargo ran: the root.
pub(crate) fn target_dir() -> PathBuf {
    let root = workspace_root();
    std::env::var_os("CARGO_TARGET_DIR")
        .map(|dir| root.join(dir))
        .unwrap_or_else(|| root.join("target"))
}

/// Builds `smithagentsd` once per test process, runs it once
/// ([`warm_daemon`]), and returns its path.
///
/// `CARGO_BIN_EXE_*` only exists for binaries of the package under test, and
/// the daemon lives in `smithagents-server`, so the tests build it themselves.
///
/// The daemons the client's and the app's tests start come from this path,
/// so it is where such a test fails first unless
/// `SMITHAGENTS_NO_MISE_INSTALL` is exactly `1` in the test process
/// ([`mise_install_left_on`]): the daemon inherits it, and without it could
/// install mise into this computer's home. The server's own tests start
/// theirs from `CARGO_BIN_EXE_smithagentsd` (`daemon_process.rs`,
/// `plugin_e2e.rs`), where the presence test of `daemon_process.rs` holds
/// the variable instead.
pub fn daemon_bin() -> &'static Path {
    let switch = std::env::var_os("SMITHAGENTS_NO_MISE_INSTALL");
    if let Some(refusal) = mise_install_left_on(switch.as_deref()) {
        panic!("{refusal}");
    }
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let root = workspace_root();
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into());
        let out = Command::new(cargo)
            .args([
                "build",
                "--quiet",
                "-p",
                "smithagentsd",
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
        let bin = target_dir()
            .join("debug")
            .join(format!("smithagentsd{}", std::env::consts::EXE_SUFFIX));
        assert!(bin.is_file(), "no daemon binary at {}", bin.display());
        warm_daemon(&bin);
        bin
    })
}

/// Runs the daemon at `bin` once with `--version`, which prints its line
/// and exits before it logs, takes a lock or makes a home, in this test
/// process's own environment. macOS looks at a program the first time it
/// runs, which took seconds while tests ran (up to 4.6 s), against the 5 s
/// `ensure_daemon` gives a daemon's whole start (ten tests of
/// `crates/client/tests/ensure.rs` once failed at once in a full check, each
/// with an empty daemon log, and passed alone). Run here, untimed, that look
/// is over before any test times a start.
fn warm_daemon(bin: &Path) {
    let out = Command::new(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("could not run {}: {e}", bin.display()));
    assert!(
        out.status.success(),
        "{} --version failed: {out:?}",
        bin.display()
    );
}

/// Why no test daemon may start, given `SMITHAGENTS_NO_MISE_INSTALL`'s value
/// in the test process: `None` when it is exactly `1`, as
/// `.cargo/config.toml`'s `[env]` sets it. cargo keeps a value that is
/// already set, so another one came from the environment cargo was run in,
/// a shell that exported it. Only this switch: the program switch stays the
/// test's own (an ignored test that runs the real `claude` needs it off).
fn mise_install_left_on(value: Option<&std::ffi::OsStr>) -> Option<String> {
    let (why, then) = match value {
        Some(value) if value == "1" => return None,
        Some(value) => (
            format!(
                "is {:?} in this test process, not 1: a shell exported another value, and \
                 cargo keeps a value that is already set over its [env] (.cargo/config.toml)",
                value.to_string_lossy()
            ),
            "unset the variable, then run the tests again",
        ),
        None => (
            "is not set in this test process".to_owned(),
            "run the tests through cargo, which sets it to 1 for every program it runs \
             (.cargo/config.toml)",
        ),
    };
    Some(format!(
        "SMITHAGENTS_NO_MISE_INSTALL {why}. No test daemon is started, since it could \
         install mise into this computer's home: {then}"
    ))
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
        let bin = target_dir()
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

/// A claude stream-json transcript that fake-claude replays.
pub fn claude_fixture() -> PathBuf {
    workspace_root().join("crates/server/tests/fixtures/claude_stream_hello.jsonl")
}

/// Writes an executable `sh` script, `body` after the shebang line and a
/// line that ends it at once when `STAND_IN_WARM_UP` is set, and runs it
/// once that way ([`warm`]), so a test that times its start times the start
/// alone. Returns `path`.
pub fn shell_script(path: &Path, body: &str) -> PathBuf {
    fs::write(path, stand_in_text(body))
        .unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
    chmod(path, 0o755);
    warm(path);
    path.to_owned()
}

/// A script's whole text: `body` after the shebang line and a line that
/// ends it at once when `STAND_IN_WARM_UP` is set ([`warm`]).
pub(crate) fn stand_in_text(body: &str) -> String {
    format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n{body}\n")
}

/// Runs the script at `path` once, with `STAND_IN_WARM_UP` set and the
/// environment cleared otherwise, so one [`shell_script`] wrote ends at its
/// first line having done nothing; a copied test double must end there the
/// same way (the server's `fake-gh` does). macOS looks at a program the first
/// time it runs: a script just written took 0.15 s at the median and up to
/// 2.5 s, and up to 4.6 s while tests ran, against a few milliseconds for
/// its second run, and it looks again at a copy, which is a new file. That
/// is near or over the 5 s a daemon's start or a command's check gets, so a
/// program a test wrote or copied is run once here, where nothing is timed.
/// Nothing a test's daemon or fake remote runs has the variable: the daemon
/// passes its programs an allowed list, and `fake-ssh` clears its
/// environment.
pub fn warm(path: &Path) {
    let warmed = Command::new(path)
        .env_clear()
        .env("STAND_IN_WARM_UP", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap_or_else(|e| panic!("could not run {}: {e}", path.display()));
    assert!(warmed.success(), "{}: {warmed:?}", path.display());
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    // A function of the variable's value: no variable is set here.
    #[test]
    fn a_test_daemon_starts_only_where_installing_mise_is_taken_away() {
        assert_eq!(mise_install_left_on(Some(OsStr::new("1"))), None);
        for value in ["0", "", "true", " 1", "1 "] {
            let refusal = mise_install_left_on(Some(OsStr::new(value))).expect(value);
            assert!(
                refusal.starts_with(&format!(
                    "SMITHAGENTS_NO_MISE_INSTALL is {value:?} in this test process, not 1: \
                     a shell exported another value"
                )),
                "{refusal}"
            );
            assert!(
                refusal.ends_with(
                    "No test daemon is started, since it could install mise into this \
                     computer's home: unset the variable, then run the tests again"
                ),
                "{refusal}"
            );
        }
        assert_eq!(
            mise_install_left_on(None).as_deref(),
            Some(
                "SMITHAGENTS_NO_MISE_INSTALL is not set in this test process. No test daemon \
                 is started, since it could install mise into this computer's home: run the \
                 tests through cargo, which sets it to 1 for every program it runs \
                 (.cargo/config.toml)"
            )
        );
    }
}
