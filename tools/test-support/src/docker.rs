//! The stand-in container engine: a copy of the tree's `fake-docker` and
//! its control folder.

use crate::{chmod, fake_claude, shell_script, warm, workspace_root};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// A copy of `crates/server/tests/bin/fake-docker` at `<root>/bin/docker`,
/// warmed, with its control folder `<root>/docker` (and `<root>/docker/bin`,
/// first on the `PATH` of what a `run` runs). Nothing installed on the
/// machine is found or run through it.
///
/// The control folder holds `calls.log`, `state`, `version`, `images`,
/// `hang` and the rest the script's header lists; [`FakeDocker::set`] writes
/// one and [`FakeDocker::calls`] reads the record.
#[derive(Debug)]
pub struct FakeDocker {
    file: PathBuf,
    dir: PathBuf,
}

/// One recorded call: its arguments and the NAMES of the variables it was
/// given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeDockerCall {
    /// The call's arguments, in order.
    pub args: Vec<String>,
    /// The names (never the values) of the variables the call was given.
    pub env: Vec<String>,
}

impl FakeDocker {
    /// The tree's script.
    #[must_use]
    pub fn source() -> PathBuf {
        workspace_root().join("crates/server/tests/bin/fake-docker")
    }

    /// Copies the script to `<root>/bin/docker` and warms it. `root` must be
    /// under the system's temporary folder (a test's `tempdir()`): `warm`
    /// refuses others.
    #[must_use]
    pub fn new(root: &Path) -> FakeDocker {
        let file = root.join("bin/docker");
        let dir = root.join("docker");
        for folder in [root.join("bin"), dir.join("bin")] {
            fs::create_dir_all(&folder)
                .unwrap_or_else(|e| panic!("could not make {}: {e}", folder.display()));
        }
        fs::copy(Self::source(), &file)
            .unwrap_or_else(|e| panic!("could not copy fake-docker to {}: {e}", file.display()));
        chmod(&file, 0o755);
        warm(&file);
        FakeDocker { file, dir }
    }

    /// What `--docker-bin` is given.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The control folder.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Copies the tree's fake-claude to `<dir>/bin/fake-claude` and warms it,
    /// then writes `<dir>/bin/claude` with `shell_script`: it exports `vars`
    /// (each value single-quoted; one holding `'` panics) and `exec`s the
    /// copy, so a `run`'s `claude` (under `env -i`) is the stand-in driven by
    /// those variables. Returns the wrapper's path.
    pub fn install_claude(&self, vars: &[(&str, &OsStr)]) -> PathBuf {
        let bin = self.dir.join("bin");
        let copy = bin.join("fake-claude");
        fs::copy(fake_claude(), &copy)
            .unwrap_or_else(|e| panic!("could not copy fake-claude to {}: {e}", copy.display()));
        chmod(&copy, 0o755);
        warm(&copy);
        let mut body = String::new();
        for (name, value) in vars {
            assert!(
                !name.is_empty()
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !name.starts_with(|c: char| c.is_ascii_digit()),
                "{name} is not a variable name"
            );
            body.push_str(&format!("export {name}={}\n", single_quoted(value)));
        }
        body.push_str(&format!("exec {} \"$@\"", single_quoted(copy.as_os_str())));
        shell_script(&bin.join("claude"), &body)
    }

    /// Runs the copy with `args` and the test's environment (to plant
    /// leftovers).
    pub fn docker(&self, args: &[&str]) -> std::process::Output {
        std::process::Command::new(&self.file)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("could not run {}: {e}", self.file.display()))
    }

    /// Writes `text` to `<dir>/<name>` (an empty text is as no file, for
    /// `exit` and `hang`).
    pub fn set(&self, name: &str, text: &str) {
        let path = self.dir.join(name);
        fs::write(&path, text)
            .unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
    }

    /// `calls.log`, one call a line, in order; empty when nothing ran. Only
    /// lines that end in a newline are read: an unterminated last piece is a
    /// call being written (a test may read while the daemon runs the fake).
    #[must_use]
    pub fn calls(&self) -> Vec<FakeDockerCall> {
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
                FakeDockerCall {
                    args: strings(&value, "args"),
                    env: strings(&value, "env"),
                }
            })
            .collect()
    }
}

/// `value` in single quotes for `sh`; one that holds a `'` (or is not text)
/// panics rather than being escaped.
fn single_quoted(value: &OsStr) -> String {
    let text = value
        .to_str()
        .unwrap_or_else(|| panic!("a value for the stand-in is not text"));
    assert!(!text.contains('\''), "a value for the stand-in holds a '");
    format!("'{text}'")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_runs_the_copy_and_install_claude_writes_a_guarded_wrapper() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeDocker::new(tmp.path());
        let out = fake.docker(&["version"]);
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "27.3.1");
        assert_eq!(fake.calls().len(), 1);
        let wrapper = fake.install_claude(&[("FAKE_CLAUDE_VERSION", OsStr::new("9.9.9"))]);
        assert_eq!(wrapper, fake.dir().join("bin/claude"));
        let text = fs::read_to_string(&wrapper).unwrap_or_else(|e| panic!("no wrapper: {e}"));
        assert!(
            text.contains("STAND_IN_WARM_UP")
                && text.contains("export FAKE_CLAUDE_VERSION='9.9.9'")
        );
        let version = std::process::Command::new(&wrapper)
            .arg("--version")
            .output()
            .unwrap_or_else(|e| panic!("could not run the wrapper: {e}"));
        assert_eq!(String::from_utf8_lossy(&version.stdout).trim(), "9.9.9");
    }

    #[test]
    fn calls_reads_only_finished_lines() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeDocker::new(tmp.path());
        let first = "{\"args\":[\"version\"],\"env\":[\"PATH\"]}\n";
        // A partial last line, as while the fake's `printf` is appending.
        fake.set("calls.log", &format!("{first}{{\"args\":[\"ps\",\"-a"));
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].args, ["version"]);
        fake.set("calls.log", "{\"args\":[\"ps");
        assert!(fake.calls().is_empty(), "only a piece, no finished line");
        fake.set(
            "calls.log",
            &format!("{first}{{\"args\":[\"ps\"],\"env\":[]}}\n"),
        );
        assert_eq!(fake.calls().len(), 2, "finished, it is read");
    }
}
