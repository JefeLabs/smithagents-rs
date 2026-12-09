//! The stand-in Docker Sandboxes: a copy of the tree's `fake-sbx` and its
//! control folder.

use crate::{chmod, warm, workspace_root};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long [`FakeSbx::pid_of`] waits for a process id to be written.
const PID_WAIT: Duration = Duration::from_secs(60);

/// A copy of `crates/server/tests/bin/fake-sbx` at `<root>/bin/sbx`, warmed,
/// with its control folder `<root>/sbx`. Nothing installed on the machine is
/// found or run through it.
///
/// The control folder holds `calls.log`, `version`, `diagnose`,
/// `diagnose-exit`, `policy-ls-err`, `hang` and `forbidden`, as the script's
/// header lists; [`FakeSbx::set`] writes one and [`FakeSbx::calls`] reads the
/// record.
#[derive(Debug)]
pub struct FakeSbx {
    file: PathBuf,
    dir: PathBuf,
}

/// One recorded call: its arguments, the NAMES of the variables it was given,
/// the value of `SBX_NO_TELEMETRY` when it was given one, and whether it was
/// given a pipe on its standard input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeSbxCall {
    /// The call's arguments, in order.
    pub args: Vec<String>,
    /// The names (never the values) of the variables the call was given.
    pub env: Vec<String>,
    /// The value of `SBX_NO_TELEMETRY` when the call was given it, and no
    /// other value.
    pub set: BTreeMap<String, String>,
    /// Whether the call's standard input was a pipe (what came down it is
    /// never recorded).
    pub stdin: bool,
}

impl FakeSbx {
    /// The tree's script.
    #[must_use]
    pub fn source() -> PathBuf {
        workspace_root().join("crates/server/tests/bin/fake-sbx")
    }

    /// Copies the script to `<root>/bin/sbx` and warms it. `root` must be
    /// under the system's temporary folder or the target folder: `warm`
    /// refuses others.
    #[must_use]
    pub fn new(root: &Path) -> FakeSbx {
        let file = root.join("bin/sbx");
        let dir = root.join("sbx");
        for folder in [root.join("bin"), dir.clone()] {
            fs::create_dir_all(&folder)
                .unwrap_or_else(|e| panic!("could not make {}: {e}", folder.display()));
        }
        fs::copy(Self::source(), &file)
            .unwrap_or_else(|e| panic!("could not copy fake-sbx to {}: {e}", file.display()));
        chmod(&file, 0o755);
        warm(&file);
        FakeSbx { file, dir }
    }

    /// The stand-in `sbx`.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The control folder.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes `text` to `<dir>/<name>`.
    ///
    /// # Panics
    /// When the file cannot be written.
    pub fn set(&self, name: &str, text: &str) {
        let path = self.dir.join(name);
        fs::write(&path, text)
            .unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
    }

    /// The control file `name`, or an empty text when it is not there.
    ///
    /// # Panics
    /// When the file is there and cannot be read.
    #[must_use]
    pub fn read(&self, name: &str) -> String {
        let path = self.dir.join(name);
        match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => panic!("could not read {}: {e}", path.display()),
        }
    }

    /// `calls.log`, one call a line, in order; empty when nothing ran. Only
    /// lines that end in a newline are read: an unterminated last piece is a
    /// call being written (a test may read while the daemon runs the fake).
    ///
    /// # Panics
    /// When the file cannot be read or a line of it is not a recorded call.
    #[must_use]
    pub fn calls(&self) -> Vec<FakeSbxCall> {
        let path = self.dir.join("calls.log");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => panic!("could not read {}: {e}", path.display()),
        };
        let finished = text.rfind('\n').map_or("", |end| &text[..=end]);
        finished
            .lines()
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line)
                    .unwrap_or_else(|e| panic!("a line of calls.log is not JSON: {e}"));
                FakeSbxCall {
                    args: strings(&value, "args"),
                    env: strings(&value, "env"),
                    set: values(&value, "set"),
                    stdin: value
                        .get("stdin")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or_else(|| panic!("a line of calls.log has no stdin flag")),
                }
            })
            .collect()
    }

    /// Whether a call the daemon must never make was made: the script writes
    /// `forbidden` for each.
    #[must_use]
    pub fn forbidden_ran(&self) -> bool {
        self.dir.join("forbidden").exists()
    }

    /// The process id the control file `name` holds (`hang.pid`,
    /// `hang.child.pid`), once it holds one. Blocks its thread, polling every
    /// 20 ms, for at most a minute: a caller asks after sbx has started.
    ///
    /// # Panics
    /// When no process id is written in time.
    #[must_use]
    pub fn pid_of(&self, name: &str) -> String {
        let path = self.dir.join(name);
        let start = Instant::now();
        loop {
            if let Ok(text) = fs::read_to_string(&path) {
                let pid = text.trim();
                if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) {
                    return pid.to_owned();
                }
            }
            assert!(
                start.elapsed() < PID_WAIT,
                "{} was never written",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The string array `key` of a recorded call.
fn strings(call: &serde_json::Value, key: &str) -> Vec<String> {
    call.get(key)
        .and_then(serde_json::Value::as_array)
        .unwrap_or_else(|| panic!("a line of calls.log has no {key} array"))
        .iter()
        .map(|item| {
            item.as_str()
                .unwrap_or_else(|| panic!("a {key} item of calls.log is not a string"))
                .to_owned()
        })
        .collect()
}

/// The string-valued object `key` of a recorded call.
fn values(call: &serde_json::Value, key: &str) -> BTreeMap<String, String> {
    call.get(key)
        .and_then(serde_json::Value::as_object)
        .unwrap_or_else(|| panic!("a line of calls.log has no {key} object"))
        .iter()
        .map(|(name, item)| {
            let text = item
                .as_str()
                .unwrap_or_else(|| panic!("a {key} value of calls.log is not a string"));
            (name.clone(), text.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    /// Runs the copy with `args`, `SBX_NO_TELEMETRY` and a variable that is
    /// not recorded, and `piped` on its standard input when it holds text.
    fn run(fake: &FakeSbx, args: &[&str], piped: Option<&str>) -> std::process::Output {
        let mut child = Command::new(fake.file())
            .args(args)
            .env("SBX_NO_TELEMETRY", "1")
            .env("SECRET_ONE", "not-recorded")
            .stdin(if piped.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("could not run the copy: {e}"));
        if let (Some(text), Some(mut stdin)) = (piped, child.stdin.take()) {
            stdin
                .write_all(text.as_bytes())
                .unwrap_or_else(|e| panic!("could not write to the copy: {e}"));
        }
        child
            .wait_with_output()
            .unwrap_or_else(|e| panic!("the copy did not end: {e}"))
    }

    #[test]
    fn calls_read_the_arguments_the_names_the_telemetry_value_and_whether_stdin_was_a_pipe() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let out = run(&fake, &["--no-input", "--version"], None);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "sbx version v0.55.0"
        );
        run(&fake, &["--no-input", "policy", "ls"], Some("a value\n"));
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].args, ["--no-input", "--version"]);
        assert!(calls[0].env.iter().any(|name| name == "SECRET_ONE"));
        assert_eq!(
            calls[0].set.get("SBX_NO_TELEMETRY").map(String::as_str),
            Some("1")
        );
        assert!(
            !calls[0].set.values().any(|value| value == "not-recorded"),
            "a value outside sbx's own name was recorded"
        );
        assert!(!calls[0].stdin, "a null standard input read as a pipe");
        assert!(calls[1].stdin, "a pipe read as a null standard input");
        assert!(!fake.forbidden_ran());
    }

    #[test]
    fn a_call_the_daemon_must_never_make_is_refused_and_remembered() {
        for args in [
            &["--no-input", "secret", "ls"][..],
            &["--no-input", "login"],
            &[
                "--no-input",
                "policy",
                "allow",
                "network",
                "example.invalid",
            ],
            &["--version"],
        ] {
            let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
            let fake = FakeSbx::new(tmp.path());
            let out = run(&fake, args, None);
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            assert!(fake.forbidden_ran(), "{args:?}");
        }
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        run(&fake, &["--no-input", "policy", "ls"], None);
        assert!(!fake.forbidden_ran(), "a call the daemon may make");
    }

    #[test]
    fn a_missing_control_file_reads_empty_and_calls_reads_only_finished_lines() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        assert_eq!(fake.read("diagnose"), "");
        let first = "{\"args\":[\"--no-input\"],\"env\":[\"PATH\"],\"set\":{},\"stdin\":false}\n";
        // A partial last line, as while the fake's `printf` is appending.
        fake.set("calls.log", &format!("{first}{{\"args\":[\"run"));
        assert_eq!(fake.calls().len(), 1);
        fake.set("calls.log", "{\"args\":[\"run");
        assert!(fake.calls().is_empty(), "only a piece, no finished line");
    }
}
