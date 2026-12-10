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
//! [`no_program_looked_up`], [`no_mise_installed`], [`FakeDocker`],
//! [`FakeBox`] and [`FakeSbx`] alone;
//! the daemon's process tests (`crates/smithagentsd/tests`) use
//! [`FakeDocker`] too.

mod daemon;
mod docker;
mod fake_box;
mod fake_sbx;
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
pub use docker::{FakeDocker, FakeDockerCall};
pub use fake_box::{FakeBox, FakeBoxCall};
pub use fake_sbx::{FakeSbx, FakeSbxCall};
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

/// Runs the script at `path` once, with `STAND_IN_WARM_UP` added to this
/// test process's environment (whose two switches it keeps), so one
/// [`shell_script`] wrote ends at its first line having done nothing; a
/// copied test double must end there the same way (the server's `fake-gh`
/// does). macOS looks at a program the first time it runs: a script just
/// written took 0.15 s at the median and up to 2.5 s, and up to 4.6 s while
/// tests ran, against a few milliseconds for its second run, and it looks
/// again at a copy, which is a new file. That is near or over the 5 s a
/// daemon's start or a command's check gets, so a program a test wrote or
/// copied is run once here, where nothing is timed. Only this run has the
/// variable: no test process sets it for itself.
///
/// It runs only a stand-in: before anything runs, the file must not be a
/// symbolic link, it must be a `#!` script with a guard line (one holding
/// both `STAND_IN_WARM_UP` and `exit`) in its first five lines, and it must sit
/// under the system's temporary folder or this Cargo workspace's target
/// folder; otherwise it panics and runs nothing. A start that fails with
/// "text file busy" (a writer of the file has not closed it yet) is tried
/// again a few times.
pub fn warm(path: &Path) {
    let roots = [std::env::temp_dir(), target_dir()];
    if let Err(why) = warm_refusal(path, &roots) {
        panic!("warm will not run {}: {why}", path.display());
    }
    let warmed =
        warm_status(path).unwrap_or_else(|e| panic!("could not run {}: {e}", path.display()));
    assert!(warmed.success(), "{}: {warmed:?}", path.display());
}

/// Why `path` may not be run by [`warm`], or `Ok` when it may: not a
/// symbolic link, a script (`#!` first line) with the `STAND_IN_WARM_UP`
/// guard in its first five lines, and under one
/// of `roots` once both are resolved (macOS's `/var` is `/private/var`).
fn warm_refusal(path: &Path, roots: &[PathBuf]) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("cannot look at it: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("it is a symbolic link".to_owned());
    }
    let text = fs::read(path).map_err(|e| format!("cannot read it: {e}"))?;
    // A stand-in is a script that opens with `#!` and ends at its guard line
    // within its first lines (`stand_in_text` has it on the second); a
    // binary, or a file that only mentions the word, is not one.
    let head: Vec<&[u8]> = text.split(|&b| b == b'\n').take(5).collect();
    let script = head.first().is_some_and(|line| line.starts_with(b"#!"));
    let guard = b"STAND_IN_WARM_UP";
    let has = |line: &[u8], word: &[u8]| line.windows(word.len()).any(|w| w == word);
    let guarded = head
        .iter()
        .any(|line| has(line, guard) && has(line, b"exit"));
    if !script || !guarded {
        return Err(
            "it is not a script with a STAND_IN_WARM_UP guard in its first lines, so it is not a stand-in"
                .to_owned(),
        );
    }
    let real = fs::canonicalize(path).map_err(|e| format!("cannot resolve it: {e}"))?;
    let under = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .any(|root| real.starts_with(root));
    if under {
        Ok(())
    } else {
        Err("it is outside the temporary folder and the target folder".to_owned())
    }
}

/// Runs `path` as a warm-up, trying again a few times while the system says
/// the file is busy (ETXTBSY).
fn warm_status(path: &Path) -> std::io::Result<std::process::ExitStatus> {
    retry_busy(|| {
        Command::new(path)
            .env("STAND_IN_WARM_UP", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    })
}

/// `start`, again up to 5 times (50 ms apart) while it fails with ETXTBSY;
/// any other result, or the sixth ETXTBSY, is returned as it is.
fn retry_busy<T>(mut start: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let busy = rustix::io::Errno::TXTBSY.raw_os_error();
    let mut tries = 0;
    loop {
        match start() {
            Err(e) if e.raw_os_error() == Some(busy) && tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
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

    /// A script that leaves a mark file when it runs for real, and ends at
    /// once under the warm-up variable only when `guarded`.
    fn marking_script(dir: &Path, name: &str, guarded: bool) -> (PathBuf, PathBuf) {
        let (script, mark) = (dir.join(name), dir.join(format!("{name}.mark")));
        let guard = if guarded {
            "[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n"
        } else {
            ""
        };
        let text = format!("#!/bin/sh\n{guard}: > '{}'\n", mark.display());
        fs::write(&script, text).unwrap();
        chmod(&script, 0o755);
        (script, mark)
    }

    fn refused(path: &Path) -> bool {
        std::panic::catch_unwind(|| warm(path)).is_err()
    }

    #[test]
    fn warm_runs_a_script_made_by_shell_script() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("ran");
        let body = format!(": > '{}'\nexit 7", mark.display());
        let script = shell_script(&dir.path().join("ok"), &body);
        // Run again here, it ends at its guard: exit 0 and no mark, though
        // its body would leave a mark and exit 7.
        warm(&script);
        assert!(!mark.exists(), "the warm-up ran the body");
        let plain = Command::new(&script).status().unwrap();
        assert_eq!(plain.code(), Some(7), "without the variable it runs");
        assert!(mark.exists());
    }

    #[test]
    fn a_busy_start_is_tried_again_a_few_times_then_given_up() {
        let busy = || std::io::Error::from_raw_os_error(rustix::io::Errno::TXTBSY.raw_os_error());
        let mut calls = 0;
        let got = retry_busy(|| {
            calls += 1;
            if calls <= 2 {
                Err(busy())
            } else {
                Ok(calls)
            }
        });
        assert_eq!(got.unwrap(), 3, "two busy starts, then it starts");
        let mut calls = 0;
        let got: std::io::Result<()> = retry_busy(|| {
            calls += 1;
            Err(busy())
        });
        assert!(got.is_err());
        assert_eq!(calls, 6, "the first start and five more");
        let mut calls = 0;
        let got: std::io::Result<()> = retry_busy(|| {
            calls += 1;
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        });
        assert!(got.is_err());
        assert_eq!(calls, 1, "another failure is not tried again");
    }

    #[test]
    fn a_file_that_only_mentions_the_guard_or_is_a_binary_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let roots = [dir.path().to_owned()];
        // The word on the sixth line only.
        let late = dir.path().join("late");
        fs::write(&late, "#!/bin/sh\n:\n:\n:\n:\n# STAND_IN_WARM_UP\n").unwrap();
        let why = warm_refusal(&late, &roots).unwrap_err();
        assert!(why.contains("not a stand-in"), "{why}");
        // A comment that holds the word is no guard line.
        let comment = dir.path().join("comment");
        fs::write(&comment, "#!/bin/sh\n# STAND_IN_WARM_UP\n: > mark\n").unwrap();
        assert!(warm_refusal(&comment, &roots).is_err(), "a comment passed");
        // No `#!` line, the word on the first.
        let bare = dir.path().join("bare");
        fs::write(&bare, "STAND_IN_WARM_UP\n").unwrap();
        assert!(warm_refusal(&bare, &roots).is_err());
        // A compiled binary: this test's own, which holds the word and sits
        // under `target/`.
        let exe = std::env::current_exe().unwrap();
        let in_target = [target_dir()];
        assert!(warm_refusal(&exe, &in_target).is_err());
        // The same text with the guard on the second line passes.
        let good = dir.path().join("good");
        fs::write(&good, stand_in_text("exit 1")).unwrap();
        assert_eq!(warm_refusal(&good, &roots), Ok(()));
    }

    #[test]
    fn warm_refuses_a_file_without_the_guard_before_running_it() {
        let dir = tempfile::tempdir().unwrap();
        let (script, mark) = marking_script(dir.path(), "bare", false);
        assert!(refused(&script));
        assert!(!mark.exists(), "the refused file ran");
    }

    #[test]
    fn warm_refuses_a_link_to_a_stand_in_before_running_it() {
        let dir = tempfile::tempdir().unwrap();
        let (script, mark) = marking_script(dir.path(), "real", true);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&script, &link).unwrap();
        assert!(refused(&link));
        assert!(!mark.exists(), "the refused link ran its target");
        // The same stand-in, not through a link, is run.
        warm(&script);
    }

    #[test]
    fn warm_refuses_a_file_outside_the_temporary_and_target_folders() {
        let (inside, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (script, mark) = marking_script(elsewhere.path(), "far", true);
        let roots = [inside.path().to_owned()];
        let why = warm_refusal(&script, &roots).unwrap_err();
        assert!(why.contains("outside"), "{why}");
        assert!(!mark.exists());
        let roots = [inside.path().to_owned(), elsewhere.path().to_owned()];
        assert_eq!(warm_refusal(&script, &roots), Ok(()));
    }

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
