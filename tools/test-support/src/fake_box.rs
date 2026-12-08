//! The stand-in Strands Box: a copy of the tree's `fake-box` and its control
//! folder.

use crate::{chmod, warm, workspace_root};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long [`FakeBox::pid_of`] waits for a process id to be written.
const PID_WAIT: Duration = Duration::from_secs(60);

/// A copy of `crates/server/tests/bin/fake-box` at `<root>/bin/box`, warmed,
/// with its control folder `<root>/box`. Nothing installed on the machine is
/// found or run through it.
///
/// The control folder holds `calls.log`, `version`, `hang`, `create-exit`,
/// `create-error`, `delete-exit` and the rest the
/// script's header lists; [`FakeBox::set`] writes one and [`FakeBox::calls`]
/// reads the record.
#[derive(Debug)]
pub struct FakeBox {
    file: PathBuf,
    dir: PathBuf,
}

/// One recorded call: its arguments, the NAMES of the variables it was given
/// and the values of box's own non-secret variables among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeBoxCall {
    /// The call's arguments, in order.
    pub args: Vec<String>,
    /// The names (never the values) of the variables the call was given.
    pub env: Vec<String>,
    /// The values of `BOX_TELEMETRY`, `DO_NOT_TRACK`, `NO_COLOR`, `HOME`,
    /// `BOX_HOME`, `RUSTUP_HOME` and `CARGO_HOME` that the call was given.
    pub set: BTreeMap<String, String>,
}

impl FakeBox {
    /// The tree's script.
    #[must_use]
    pub fn source() -> PathBuf {
        workspace_root().join("crates/server/tests/bin/fake-box")
    }

    /// Copies the script to `<root>/bin/box` and warms it. `root` must be
    /// under the system's temporary folder or the target folder: `warm`
    /// refuses others.
    #[must_use]
    pub fn new(root: &Path) -> FakeBox {
        let file = root.join("bin/box");
        let dir = root.join("box");
        for folder in [root.join("bin"), dir.clone()] {
            fs::create_dir_all(&folder)
                .unwrap_or_else(|e| panic!("could not make {}: {e}", folder.display()));
        }
        fs::copy(Self::source(), &file)
            .unwrap_or_else(|e| panic!("could not copy fake-box to {}: {e}", file.display()));
        chmod(&file, 0o755);
        warm(&file);
        FakeBox { file, dir }
    }

    /// The stand-in `box`.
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
    /// `hang`).
    pub fn set(&self, name: &str, text: &str) {
        let path = self.dir.join(name);
        fs::write(&path, text)
            .unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
    }

    /// What `box run` runs: the files `agent` (the program's path) and
    /// `agent.env` (one `NAME=VALUE` line for each of `vars`, exported before
    /// the program starts).
    ///
    /// # Panics
    /// When a file cannot be written, or a name or value is not text without a
    /// newline.
    pub fn set_agent(&self, program: &Path, vars: &[(&str, &OsStr)]) {
        let text = |value: &OsStr| -> String {
            value
                .to_str()
                .filter(|text| !text.contains('\n'))
                .unwrap_or_else(|| panic!("an agent variable is not one line of text"))
                .to_owned()
        };
        self.set("agent", &text(program.as_os_str()));
        let lines: String = vars
            .iter()
            .map(|(name, value)| format!("{name}={}\n", text(value)))
            .collect();
        self.set("agent.env", &lines);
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
    #[must_use]
    pub fn calls(&self) -> Vec<FakeBoxCall> {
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
                FakeBoxCall {
                    args: strings(&value, "args"),
                    env: strings(&value, "env"),
                    set: values(&value, "set"),
                }
            })
            .collect()
    }

    /// The text of profile `name`'s file in `box_home` (`<box_home>/profiles/<name>/profile.toml`).
    ///
    /// # Panics
    /// When the file cannot be read.
    #[must_use]
    pub fn profile_text(&self, box_home: &Path, name: &str) -> String {
        let path = box_home.join("profiles").join(name).join("profile.toml");
        fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("could not read {}: {e}", path.display()))
    }

    /// The process id the control file `name` holds (`hang.pid`,
    /// `hang.child.pid`), once it holds one. Blocks its thread, polling every
    /// 20 ms, for at most a minute: both callers ask after box has started.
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

    #[test]
    fn calls_read_the_arguments_the_names_and_the_values_set() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeBox::new(tmp.path());
        let out = std::process::Command::new(fake.file())
            .arg("--version")
            .env("BOX_TELEMETRY", "0")
            .env("SECRET_ONE", "not-recorded")
            .output()
            .unwrap_or_else(|e| panic!("could not run the copy: {e}"));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "box 0.3.3");
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].args, ["--version"]);
        assert!(calls[0].env.iter().any(|name| name == "SECRET_ONE"));
        assert_eq!(
            calls[0].set.get("BOX_TELEMETRY").map(String::as_str),
            Some("0")
        );
        assert!(
            !calls[0].set.values().any(|value| value == "not-recorded"),
            "a value outside box's own names was recorded"
        );
    }

    #[test]
    fn the_agent_is_two_files_and_a_missing_control_file_reads_empty() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeBox::new(tmp.path());
        assert_eq!(fake.read("agent"), "");
        fake.set_agent(
            Path::new("/path/to/program"),
            &[("ONE", OsStr::new("1")), ("TWO", OsStr::new("a b"))],
        );
        assert_eq!(fake.read("agent"), "/path/to/program");
        assert_eq!(fake.read("agent.env"), "ONE=1\nTWO=a b\n");
    }

    #[test]
    fn calls_reads_only_finished_lines() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeBox::new(tmp.path());
        let first = "{\"args\":[\"--version\"],\"env\":[\"PATH\"],\"set\":{}}\n";
        // A partial last line, as while the fake's `printf` is appending.
        fake.set("calls.log", &format!("{first}{{\"args\":[\"run"));
        assert_eq!(fake.calls().len(), 1);
        fake.set("calls.log", "{\"args\":[\"run");
        assert!(fake.calls().is_empty(), "only a piece, no finished line");
    }
}
