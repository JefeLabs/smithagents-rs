//! A real daemon of this build, for the tests of command plugins: the
//! binary is copied into a temporary folder with a `plugins` folder beside
//! it, which holds the manifests the test hands over, and started with a
//! home of its own. Written as `plugin_e2e.rs`'s `Daemon` is (that file is
//! not edited; a later cleanup may make them one).
//!
//! Every program the daemon could run is given by a flag: the three agent
//! programs name files that do not exist, and `work` names the test's
//! stand-in (or a file that does not exist). Both guard switches are set. The
//! daemon is stopped when the value is dropped, whatever the test's ending.

#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use smithagents_client::{ensure_daemon_with, Client, EnsureError, SpawnOptions};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::VERSION;
use tempfile::TempDir;

/// How long a test waits for anything the daemon does.
pub const PATIENCE: Duration = Duration::from_secs(60);

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A daemon started from a copy of the binary, in a temporary folder. It is
/// stopped on drop.
pub struct CopiedDaemon {
    tmp: TempDir,
    pub client: Client,
}

impl CopiedDaemon {
    /// Copies the daemon binary to `<tmp>/smithagentsd`, writes each
    /// `(id, plugin.toml text)` of `plugin_manifests` to
    /// `<tmp>/plugins/<id>/plugin.toml` (the folder `0755`, the file `0644`:
    /// the built-in root and what is in it must be owned by this user and not
    /// writable by others), and starts it. `--claude-bin`, `--agy-bin` and
    /// `--codex-bin` name files that do not exist; `--work-bin` names `work`,
    /// or a file that does not exist when there is none.
    pub async fn start(plugin_manifests: &[(&str, &str)], work: Option<&Path>) -> CopiedDaemon {
        let tmp = tempfile::tempdir().unwrap();
        chmod(tmp.path(), 0o755);
        let bin = tmp.path().join("smithagentsd");
        fs::copy(smithagents_test_support::daemon_bin(), &bin).unwrap();
        chmod(&bin, 0o755);
        let root = tmp.path().join("plugins");
        fs::create_dir(&root).unwrap();
        chmod(&root, 0o755);
        for (id, manifest) in plugin_manifests {
            let dir = root.join(id);
            fs::create_dir(&dir).unwrap();
            chmod(&dir, 0o755);
            let file = dir.join("plugin.toml");
            fs::write(&file, manifest).unwrap();
            chmod(&file, 0o644);
        }
        let home = tmp.path().join("home");
        let no_work = tmp.path().join("no-work");
        let work: PathBuf = work.map_or(no_work, Path::to_path_buf);
        let options = SpawnOptions {
            args: vec![
                "--claude-bin".into(),
                tmp.path().join("no-claude").into(),
                "--agy-bin".into(),
                tmp.path().join("no-agy").into(),
                "--codex-bin".into(),
                tmp.path().join("no-codex").into(),
                "--work-bin".into(),
                work.into(),
            ],
            env: vec![
                ("SMITHAGENTS_NO_PROGRAM_LOOKUP".into(), "1".into()),
                ("SMITHAGENTS_NO_MISE_INSTALL".into(), "1".into()),
                ("SMITHAGENTS_NO_ENGINE_LOOKUP".into(), "1".into()),
                ("SMITHAGENTS_NO_SANDBOX_LOOKUP".into(), "1".into()),
            ],
        };
        // `ensure_daemon_with` gives up after a deadline of its own, and
        // leaves the daemon it started to finish starting, for a later call
        // to find. A daemon just copied can take longer than that on a busy
        // machine: the test then waits, up to its patience, for that
        // daemon's lockfile, and asks again.
        let begun = Instant::now();
        let deadline = begun + PATIENCE;
        let mut asked_again = false;
        let started = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let attempt =
                tokio::time::timeout(left, ensure_daemon_with(&home, &bin, VERSION, &options))
                    .await;
            let gave_up = matches!(attempt, Ok(Err(EnsureError::StartTimeout { .. })));
            if !gave_up || !lockfile_written(&home, deadline).await {
                break attempt;
            }
            asked_again = true;
        };
        if asked_again {
            eprintln!(
                "slow daemon start: the client gave up at its own deadline; {:?} in all",
                begun.elapsed()
            );
        }
        let client = match started {
            Ok(Ok(client)) => client,
            other => {
                let log =
                    fs::read_to_string(home.join("run").join("daemon.log")).unwrap_or_default();
                stop_daemon(&home);
                panic!(
                    "the daemon did not start: {:?}; daemon log:\n{log}",
                    other.map(|r| r.map(|_| ()))
                )
            }
        };
        CopiedDaemon { tmp, client }
    }

    pub fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    /// The daemon's own log, as text.
    pub fn log(&self) -> String {
        fs::read_to_string(self.home().join("run").join("daemon.log")).unwrap_or_default()
    }
}

impl Drop for CopiedDaemon {
    /// Stops the daemon, then fails if it looked an agent program up
    /// because no flag gave its file, or if its log is there and cannot be
    /// read (skipped while the thread panics), or if it began to install
    /// mise.
    fn drop(&mut self) {
        stop_daemon(&self.home());
        smithagents_test_support::no_program_looked_up(&self.home().join("run").join("daemon.log"));
        smithagents_test_support::no_mise_installed(&self.home().join("run").join("daemon.log"));
    }
}

/// Whether a daemon of `home` has written its lockfile by `deadline`: it
/// writes it once it is ready to answer.
async fn lockfile_written(home: &Path, deadline: Instant) -> bool {
    loop {
        if read_lockfile(home).ok().flatten().is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// SIGTERM to the daemon the lockfile names, then SIGKILL if it does not
/// remove its lockfile in time.
fn stop_daemon(home: &Path) {
    use rustix::process::{kill_process, Pid, Signal};

    let Ok(Some(info)) = read_lockfile(home) else {
        return;
    };
    let Some(pid) = i32::try_from(info.pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    if kill_process(pid, Signal::TERM).is_err() {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if read_lockfile(home).ok().flatten().map(|i| i.pid) != Some(info.pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = kill_process(pid, Signal::KILL);
}
