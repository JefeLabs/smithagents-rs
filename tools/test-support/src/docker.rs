//! The stand-in container engine: a copy of the tree's `fake-docker` and
//! its control folder.

use crate::{chmod, warm, workspace_root};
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
