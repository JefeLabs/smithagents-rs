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
/// `diagnose-exit`, `policy-ls-err`, `hang`, `forbidden`, and, for the
/// sandboxes it makes, `sandboxes/<name>/`, `running`, `create-exit`,
/// `create-err`, `rm-exit`, `stop-exit`, `ls-exit`, `exec-exit`, `exec-err`,
/// `exec-git-exit` and `exec-git-exit-<word>` (one git subcommand alone), as
/// the script's header lists;
/// [`FakeSbx::set`] writes one and [`FakeSbx::calls`] reads the record.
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
    /// For a `run -d`: whether a program of that sandbox still ran when it
    /// was asked to start it (so no stop came first). False for any other
    /// call.
    pub inner_alive: bool,
}

impl FakeSbxCall {
    /// What the call is: the first argument after `--no-input` (`create`,
    /// `run`, `stop`, `rm`, `exec`, `secret`, ...), or `upload-pack` for a
    /// call that does not begin so (the command git runs for a fetch).
    #[must_use]
    pub fn word(&self) -> String {
        match self.args.as_slice() {
            [first, word, ..] if first == "--no-input" => word.clone(),
            _ => "upload-pack".to_owned(),
        }
    }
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
                    inner_alive: value
                        .get("inner_alive")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                }
            })
            .collect()
    }

    /// The clone a worktree sandbox `name` holds: its working copy of the
    /// repository (`create --clone`). It is there from the sandbox's making
    /// until `rm`.
    #[must_use]
    pub fn clone_of(&self, name: &str) -> PathBuf {
        self.dir.join("sandboxes").join(name).join("clone")
    }

    /// The names of the sandboxes that run now, in the order they started.
    ///
    /// # Panics
    /// When the file the stand-in keeps them in cannot be read.
    #[must_use]
    pub fn running(&self) -> Vec<String> {
        self.read("running")
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Makes `program` the one `exec … -- claude ARGS` runs: the tree's
    /// fake-claude, copied and warmed by the caller.
    ///
    /// # Panics
    /// When the control file cannot be written.
    pub fn with_claude(&self, program: &Path) {
        self.set("claude", &program.to_string_lossy());
    }

    /// The secrets sbx holds of the sandbox `name`: the file names under
    /// `secrets/<name>/` (`anthropic`), and `custom/<placeholder>` for each
    /// custom secret, sorted. Never a value: the stand-in keeps none.
    ///
    /// # Panics
    /// When a folder of them cannot be read.
    #[must_use]
    pub fn secrets_of(&self, name: &str) -> Vec<String> {
        let base = self.dir.join("secrets").join(name);
        let mut found = Vec::new();
        for (folder, prefix) in [(base.clone(), ""), (base.join("custom"), "custom/")] {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => panic!("could not read {}: {e}", folder.display()),
            };
            for entry in entries {
                let entry =
                    entry.unwrap_or_else(|e| panic!("could not read {}: {e}", folder.display()));
                let file = entry.file_name().to_string_lossy().into_owned();
                if file != "custom" || !prefix.is_empty() {
                    found.push(format!("{prefix}{file}"));
                }
            }
        }
        found.sort();
        found
    }

    /// Whether sbx still uses a key for the sandbox `name`: the key was set
    /// and `secret rm anthropic` has not taken it back since. The entry stays
    /// in [`FakeSbx::secrets_of`] either way, as in sbx's own list.
    #[must_use]
    pub fn key_in_use(&self, name: &str) -> bool {
        let file = self.dir.join("secrets").join(name).join("anthropic");
        fs::read_to_string(file).is_ok_and(|text| text.trim() == "set")
    }

    /// The recorded calls whose [`FakeSbxCall::word`] is `word`, in order.
    ///
    /// # Panics
    /// As [`FakeSbx::calls`].
    #[must_use]
    pub fn calls_named(&self, word: &str) -> Vec<FakeSbxCall> {
        self.calls()
            .into_iter()
            .filter(|call| call.word() == word)
            .collect()
    }

    /// What came down the standard input of each call that was given a pipe
    /// and is not an `exec`, in order: its length in bytes and whether its
    /// last byte is a newline. Never the bytes themselves.
    ///
    /// # Panics
    /// When a line of `stdin.log` is not `<length> <0 or 1>`.
    #[must_use]
    pub fn stdin_shapes(&self) -> Vec<(usize, bool)> {
        self.read("stdin.log")
            .lines()
            .map(|line| {
                let (length, newline) = line
                    .split_once(' ')
                    .unwrap_or_else(|| panic!("a line of stdin.log is not two words"));
                let length = length
                    .parse()
                    .unwrap_or_else(|_| panic!("a length of stdin.log is not a number"));
                (length, newline == "1")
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
    fn a_call_is_named_by_its_first_word_after_no_input() {
        let call = |args: &[&str]| FakeSbxCall {
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            env: Vec::new(),
            set: BTreeMap::new(),
            stdin: false,
            inner_alive: false,
        };
        assert_eq!(
            call(&["--no-input", "create", "--name", "n"]).word(),
            "create"
        );
        assert_eq!(call(&["--no-input", "secret", "set"]).word(), "secret");
        // The command git runs for a fetch has no `--no-input` before it.
        assert_eq!(call(&["--no-input"]).word(), "upload-pack");
        assert_eq!(call(&["upload-pack", "/sandbox/n"]).word(), "upload-pack");
        assert_eq!(call(&[]).word(), "upload-pack");
    }

    #[test]
    fn a_folder_sandbox_runs_from_its_create_until_its_stop_and_is_gone_after_rm() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let name = "sa-000000-000000000001";
        let folder = tmp.path().to_string_lossy().into_owned();
        let code = |args: &[&str]| run(&fake, args, None).status.code();
        let create = [
            "--no-input",
            "create",
            "--name",
            name,
            "--cpus",
            "2",
            "--memory",
            "4096m",
            "--skills=off",
            "claude",
            folder.as_str(),
        ];
        assert_eq!(code(&create), Some(0));
        assert_eq!(fake.running(), [name]);
        assert_eq!(fake.calls_named("create").len(), 1);
        // Without -w it is refused.
        assert_eq!(
            code(&["--no-input", "exec", name, "--", "git", "status"]),
            Some(2)
        );
        assert_eq!(code(&["--no-input", "stop", name]), Some(0));
        assert!(fake.running().is_empty(), "a stopped sandbox runs");
        assert_eq!(fake.calls_named("stop").len(), 1);
        // An exec of a stopped sandbox starts it and says so, on a line of its own.
        let exec = run(
            &fake,
            &[
                "--no-input",
                "exec",
                "-w",
                &folder,
                name,
                "--",
                "git",
                "status",
            ],
            None,
        );
        let said = String::from_utf8_lossy(&exec.stderr).into_owned();
        let started = format!("✓ sandbox {name} — started");
        assert!(said.lines().any(|line| line == started), "{said:?}");
        assert_eq!(fake.running(), [name]);
        assert_eq!(code(&["--no-input", "stop", name]), Some(0));
        assert_eq!(code(&["--no-input", "run", "-d", "--name", name]), Some(0));
        assert_eq!(fake.running(), [name]);
        // A failed removal removes nothing, a removal removes it, and a second finds none.
        fake.set("rm-exit", "3");
        assert_eq!(code(&["--no-input", "rm", "--force", name]), Some(3));
        assert!(fake.dir().join("sandboxes").join(name).exists());
        fake.set("rm-exit", "");
        assert_eq!(code(&["--no-input", "rm", "--force", name]), Some(0));
        assert!(!fake.dir().join("sandboxes").join(name).exists());
        assert!(fake.running().is_empty());
        assert_eq!(code(&["--no-input", "rm", "--force", name]), Some(1));
        // A name the daemon never makes never reaches the folder.
        assert_eq!(code(&["--no-input", "rm", "--force", "../x"]), Some(64));
        assert!(!fake.forbidden_ran());
    }

    #[test]
    fn ls_json_lists_the_sandboxes_it_holds_and_ls_exit_and_stop_exit_fail_their_calls() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let name = "sa-000000-000000000001";
        let folder = tmp.path().to_string_lossy().into_owned();
        let code = |args: &[&str]| run(&fake, args, None).status.code();
        let listed = || -> serde_json::Value {
            let out = run(&fake, &["--no-input", "ls", "--json"], None);
            assert_eq!(out.status.code(), Some(0));
            serde_json::from_slice(&out.stdout)
                .unwrap_or_else(|e| panic!("ls --json did not print JSON: {e}"))
        };
        assert_eq!(listed(), serde_json::json!([]), "a list of nothing");
        let create = [
            "--no-input",
            "create",
            "--name",
            name,
            "--cpus",
            "2",
            "--memory",
            "4096m",
            "--skills=off",
            "claude",
            folder.as_str(),
        ];
        assert_eq!(code(&create), Some(0));
        assert_eq!(listed(), serde_json::json!([{"name": name}]));
        // A failed list says so on stderr and prints no list.
        fake.set("ls-exit", "3");
        let out = run(&fake, &["--no-input", "ls", "--json"], None);
        assert_eq!(out.status.code(), Some(3));
        assert!(out.stdout.is_empty(), "a failed list printed a list");
        fake.set("ls-exit", "");
        // A failed stop leaves the sandbox running.
        fake.set("stop-exit", "4");
        assert_eq!(code(&["--no-input", "stop", name]), Some(4));
        assert_eq!(fake.running(), [name]);
        fake.set("stop-exit", "");
        assert_eq!(code(&["--no-input", "stop", name]), Some(0));
        assert!(fake.running().is_empty());
        assert_eq!(code(&["--no-input", "rm", "--force", name]), Some(0));
        assert_eq!(
            listed(),
            serde_json::json!([]),
            "a removed sandbox is listed"
        );
        // Only the JSON form is faked.
        assert_eq!(code(&["--no-input", "ls"]), Some(64));
        assert!(!fake.forbidden_ran());
    }

    #[test]
    fn secrets_are_kept_without_their_value_and_a_custom_one_gets_the_placeholder_it_asked_for() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let name = "sa-000000-000000000001";
        let key = run(
            &fake,
            &[
                "--no-input",
                "secret",
                "set",
                "anthropic",
                "--sandbox",
                name,
            ],
            Some("5ecret-key\n"),
        );
        assert_eq!(key.status.code(), Some(0));
        let custom = [
            "--no-input",
            "secret",
            "set-custom",
            "--sandbox",
            name,
            "--host",
            "api.github.com",
            "--host",
            "uploads.github.com",
            "--env",
            "GH_TOKEN",
            "--placeholder",
            "sa-0123456789ab-{rand}",
            "--value-stdin",
        ];
        let out = run(&fake, &custom, Some("5ecret-gh"));
        assert_eq!(out.status.code(), Some(0));
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        let placeholder = said
            .lines()
            .find_map(|line| line.strip_prefix("Generated placeholder:  "))
            .unwrap_or_else(|| panic!("no placeholder in {said:?}"))
            .to_owned();
        let rand = placeholder
            .strip_prefix("sa-0123456789ab-")
            .unwrap_or_else(|| panic!("{placeholder} is not in the asked shape"));
        assert!(rand.len() == 6 && rand.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            fake.secrets_of(name),
            ["anthropic".to_owned(), format!("custom/{placeholder}")]
        );
        let kept = fs::read_to_string(
            fake.dir()
                .join("secrets")
                .join(name)
                .join("custom")
                .join(&placeholder),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(kept.contains("GH_TOKEN") && kept.contains("uploads.github.com"));
        assert!(!kept.contains("5ecret"), "a value was kept");
        assert!(!said.contains("5ecret"));
        // A refusal stores nothing and exits with its number.
        fake.set("set-custom-exit", "2");
        fake.set("secret-set-exit", "3");
        let other = "sa-000000-000000000002";
        let mut refused = custom;
        refused[4] = other;
        assert_eq!(run(&fake, &refused, Some("x")).status.code(), Some(2));
        let key = run(
            &fake,
            &[
                "--no-input",
                "secret",
                "set",
                "anthropic",
                "--sandbox",
                other,
            ],
            Some("x\n"),
        );
        assert_eq!(key.status.code(), Some(3));
        assert!(fake.secrets_of(other).is_empty());
        assert!(!fake.forbidden_ran());
    }

    /// A fake whose `claude` is the tree's fake-claude, with a folder
    /// sandbox `name` made over `tmp`, which runs.
    fn a_sandbox_that_runs_claude(tmp: &Path, name: &str) -> FakeSbx {
        let fake = FakeSbx::new(tmp);
        let program = tmp.join("fake-claude");
        fs::copy(crate::fake_claude(), &program).unwrap_or_else(|e| panic!("{e}"));
        chmod(&program, 0o755);
        warm(&program);
        fake.with_claude(&program);
        let folder = tmp.to_string_lossy().into_owned();
        let create = [
            "--no-input",
            "create",
            "--name",
            name,
            "--cpus",
            "2",
            "--memory",
            "4096m",
            "--skills=off",
            "claude",
            folder.as_str(),
        ];
        assert_eq!(run(&fake, &create, None).status.code(), Some(0));
        fake
    }

    /// Sets a custom secret for `GH_TOKEN` on the sandbox `name`; the
    /// placeholder the stand-in made.
    fn a_github_secret(fake: &FakeSbx, name: &str) -> String {
        let secret = run(
            fake,
            &[
                "--no-input",
                "secret",
                "set-custom",
                "--sandbox",
                name,
                "--host",
                "api.github.com",
                "--env",
                "GH_TOKEN",
                "--placeholder",
                "sa-0123456789ab-{rand}",
                "--value-stdin",
            ],
            Some("5ecret-gh"),
        );
        let said = String::from_utf8_lossy(&secret.stdout).into_owned();
        said.lines()
            .find_map(|line| line.strip_prefix("Generated placeholder:  "))
            .unwrap_or_else(|| panic!("no placeholder in {said:?}"))
            .to_owned()
    }

    #[test]
    fn an_exec_of_claude_runs_the_program_with_only_its_variables_and_cleans_up_with_the_sandbox() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let name = "sa-000000-000000000001";
        let fake = a_sandbox_that_runs_claude(tmp.path(), name);
        let folder = tmp.path().to_string_lossy().into_owned();
        let args_file = tmp.path().join("args");
        let names_file = tmp.path().join("names");
        let placeholder = a_github_secret(&fake, name);
        let exec = |envs: &[&str]| {
            let mut command = vec![
                "--no-input",
                "exec",
                "-i",
                "-w",
                folder.as_str(),
                "-e",
                "ANTHROPIC_API_KEY=sk-ant-api03-smithagents-stand-in",
                "-e",
                "FAKE_CLAUDE_ARGS_FILE",
                "-e",
                "FAKE_CLAUDE_ENV_NAMES_FILE",
                "-e",
                "FAKE_CLAUDE_EXIT",
            ];
            for env in envs {
                command.extend(["-e", env]);
            }
            command.extend([name, "--", "claude", "-p", "hello"]);
            Command::new(fake.file())
                .args(&command)
                .env("SBX_NO_TELEMETRY", "1")
                .env("SECRET_ONE", "not-recorded")
                .env("FAKE_CLAUDE_ARGS_FILE", &args_file)
                .env("FAKE_CLAUDE_ENV_NAMES_FILE", &names_file)
                .env("FAKE_CLAUDE_EXIT", "7")
                .stdin(Stdio::null())
                .output()
                .unwrap_or_else(|e| panic!("the copy did not run: {e}"))
        };
        let ran = exec(&[&format!("GH_TOKEN={placeholder}")]);
        assert_eq!(ran.status.code(), Some(7), "the program's own status");
        assert_eq!(
            fs::read_to_string(&args_file).unwrap_or_else(|e| panic!("{e}")),
            "-p\nhello\n"
        );
        let names = fs::read_to_string(&names_file).unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<&str> = names
            .lines()
            .filter(|n| !matches!(*n, "PWD" | "OLDPWD" | "SHLVL" | "_"))
            .collect();
        assert_eq!(
            names,
            [
                "ANTHROPIC_API_KEY",
                "FAKE_CLAUDE_ARGS_FILE",
                "FAKE_CLAUDE_ENV_NAMES_FILE",
                "FAKE_CLAUDE_EXIT",
                "GH_TOKEN",
                "HOME",
                "PATH"
            ]
        );
        assert!(
            fs::read_to_string(fake.dir().join("sandboxes").join(name).join("pids"))
                .unwrap_or_else(|e| panic!("no pids: {e}"))
                .lines()
                .count()
                == 1
        );
        // A value that is neither the key's stand-in nor a placeholder.
        let leaked = exec(&["GH_TOKEN=5ecret-gh"]);
        assert_eq!(leaked.status.code(), Some(3));
        assert!(String::from_utf8_lossy(&leaked.stderr).contains("a value reached exec"));
        // A stop ends what it started.
        assert_eq!(
            run(&fake, &["--no-input", "stop", name], None)
                .status
                .code(),
            Some(0)
        );
        assert!(!fake
            .dir()
            .join("sandboxes")
            .join(name)
            .join("pids")
            .exists());
        assert!(!fake.forbidden_ran());
    }

    /// Whether the process `pid` runs, asked of `kill -0`.
    fn alive(pid: &str) -> bool {
        Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn a_term_to_the_exec_client_s_group_leaves_the_program_running_until_the_stop() {
        use std::os::unix::process::CommandExt;
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let name = "sa-000000-000000000001";
        let fake = a_sandbox_that_runs_claude(tmp.path(), name);
        let folder = tmp.path().to_string_lossy().into_owned();
        // The client's stderr is a file: the program holds it open as long as
        // it runs, so a pipe would not end with the client.
        let said_file = tmp.path().join("client-stderr");
        let said = fs::File::create(&said_file).unwrap_or_else(|e| panic!("{e}"));
        let mut client = Command::new(fake.file())
            .args(["--no-input", "exec", "-i", "-w", folder.as_str()])
            .args(["-e", "FAKE_CLAUDE_SLEEP", name, "--", "claude"])
            .env("FAKE_CLAUDE_SLEEP", "20")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(said)
            .process_group(0)
            .spawn()
            .unwrap_or_else(|e| panic!("the copy did not run: {e}"));
        let pids = fake.dir().join("sandboxes").join(name).join("pids");
        let start = Instant::now();
        let program_pid = loop {
            let text = fs::read_to_string(&pids).unwrap_or_default();
            if let Some(line) = text.lines().next().filter(|line| !line.is_empty()) {
                break line.to_owned();
            }
            assert!(start.elapsed() < PID_WAIT, "the program never started");
            std::thread::sleep(Duration::from_millis(20));
        };
        let group = format!("-{}", client.id());
        let sent = Command::new("kill")
            .args(["-s", "TERM", "--", &group])
            .status()
            .unwrap_or_else(|e| panic!("kill did not run: {e}"));
        assert!(
            sent.success(),
            "the TERM was not sent to the client's group"
        );
        let ended = client
            .wait()
            .unwrap_or_else(|e| panic!("the client did not end: {e}"));
        assert_eq!(ended.code(), Some(1));
        let said = fs::read_to_string(&said_file).unwrap_or_else(|e| panic!("{e}"));
        assert!(said.contains("error: context canceled"), "{said:?}");
        assert!(alive(&program_pid), "the TERM reached the program");
        assert_eq!(
            run(&fake, &["--no-input", "stop", name], None)
                .status
                .code(),
            Some(0)
        );
        let start = Instant::now();
        while alive(&program_pid) {
            assert!(start.elapsed() < PID_WAIT, "the stop left the program");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_program_s_client_traps_term_before_it_does_anything_else() {
        // A TERM that lands while the client starts its program must meet the
        // trap, not kill it by signal: no timing can show that, so the order
        // of the script's own lines does.
        let script = fs::read_to_string(FakeSbx::source())
            .unwrap_or_else(|e| panic!("could not read the script: {e}"));
        let body = script
            .split("\nrun_claude() {\n")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap_or_else(|| panic!("no run_claude in the script"));
        let first = body
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))
            .unwrap_or_else(|| panic!("run_claude is empty"));
        assert!(
            first.starts_with("trap ") && first.ends_with(" TERM"),
            "run_claude begins with {first:?}"
        );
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
        // A line from before `inner_alive` existed reads as false.
        fake.set("calls.log", first);
        assert!(!fake.calls()[0].inner_alive);
    }

    /// A folder sandbox `name` made by the copy, under `tmp`.
    fn folder_sandbox(fake: &FakeSbx, tmp: &Path, name: &str) {
        let folder = tmp.to_string_lossy().into_owned();
        let made = run(
            fake,
            &[
                "--no-input",
                "create",
                "--name",
                name,
                "--cpus",
                "2",
                "--memory",
                "4096m",
                "--skills=off",
                "claude",
                &folder,
            ],
            None,
        );
        assert_eq!(made.status.code(), Some(0));
    }

    #[test]
    fn a_run_d_says_whether_a_program_of_the_sandbox_still_ran() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let name = "sa-000000-000000000001";
        folder_sandbox(&fake, tmp.path(), name);
        let pids = fake.dir().join("sandboxes").join(name).join("pids");
        // This test's own process runs; a child that has ended does not.
        fs::write(&pids, format!("{}\n", std::process::id()))
            .unwrap_or_else(|e| panic!("no pids: {e}"));
        run(&fake, &["--no-input", "run", "-d", "--name", name], None);
        let mut ended = Command::new("true")
            .spawn()
            .unwrap_or_else(|e| panic!("no child: {e}"));
        let gone = ended.id();
        ended
            .wait()
            .unwrap_or_else(|e| panic!("the child did not end: {e}"));
        fs::write(&pids, format!("{gone}\n")).unwrap_or_else(|e| panic!("no pids: {e}"));
        run(&fake, &["--no-input", "run", "-d", "--name", name], None);
        let alive: Vec<bool> = fake
            .calls_named("run")
            .iter()
            .map(|call| call.inner_alive)
            .collect();
        assert_eq!(alive, [true, false]);
        assert!(fake.calls_named("create").iter().all(|c| !c.inner_alive));
    }

    #[test]
    fn policy_log_answers_an_object_of_allowed_and_blocked_unless_told_otherwise() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let name = "sa-000000-000000000001";
        let log = [
            "--no-input",
            "policy",
            "log",
            name,
            "--json",
            "--limit",
            "0",
        ];
        let out = run(&fake, &log, None);
        assert_eq!(out.status.code(), Some(0));
        let said: serde_json::Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("not JSON: {e}"));
        assert_eq!(said, serde_json::json!({"allowed": [], "blocked": []}));
        fake.set("policy-log", "[]");
        let out = run(&fake, &log, None);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "[]");
    }

    #[test]
    fn secret_rm_removes_what_secret_set_wrote_prints_a_table_and_exits_0_for_nothing() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
        let fake = FakeSbx::new(tmp.path());
        let name = "sa-000000-000000000001";
        folder_sandbox(&fake, tmp.path(), name);
        let set = [
            "--no-input",
            "secret",
            "set",
            "anthropic",
            "--sandbox",
            name,
        ];
        run(&fake, &set, Some("5ecret\n"));
        assert_eq!(fake.secrets_of(name), ["anthropic"]);
        assert!(fake.key_in_use(name), "a key that was set is in use");
        let rm = [
            "--no-input",
            "secret",
            "rm",
            "anthropic",
            "--sandbox",
            name,
            "-f",
        ];
        let out = run(&fake, &rm, None);
        assert_eq!(out.status.code(), Some(0));
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("SECRET"),
            "a table with a SECRET column"
        );
        // sbx keeps the key's name in its list after the key is removed,
        // and stops using the key.
        assert_eq!(fake.secrets_of(name), ["anthropic"]);
        assert!(!fake.key_in_use(name), "a removed key is still in use");
        // Nothing to remove is still 0.
        assert_eq!(run(&fake, &rm, None).status.code(), Some(0));
        assert_eq!(fake.secrets_of(name), ["anthropic"]);
        assert!(!fake.key_in_use(name));
        // A removal told to fail removes nothing and exits with the number.
        let by = |placeholder| {
            [
                "--no-input",
                "secret",
                "rm",
                "--placeholder",
                placeholder,
                "--sandbox",
                name,
                "-f",
            ]
        };
        let made = "sa-0123456789ab-0a1b2c";
        std::fs::create_dir_all(fake.dir().join("secrets").join(name).join("custom"))
            .unwrap_or_else(|e| panic!("no folder: {e}"));
        std::fs::write(
            fake.dir()
                .join("secrets")
                .join(name)
                .join("custom")
                .join(made),
            "X\nhost",
        )
        .unwrap_or_else(|e| panic!("no file: {e}"));
        fake.set("secret-rm-exit", "1");
        assert_eq!(run(&fake, &by(made), None).status.code(), Some(1));
        assert_eq!(
            fake.secrets_of(name),
            ["anthropic", &format!("custom/{made}")]
        );
        assert_eq!(run(&fake, &rm, None).status.code(), Some(1));
        fake.set("secret-rm-exit", "");
        assert_eq!(run(&fake, &by(made), None).status.code(), Some(0));
        assert_eq!(fake.secrets_of(name), ["anthropic"]);
        let by_placeholder = [
            "--no-input",
            "secret",
            "rm",
            "--placeholder",
            "sa-0123456789ab-0a1b2c",
            "--sandbox",
            name,
            "-f",
        ];
        assert_eq!(run(&fake, &by_placeholder, None).status.code(), Some(0));
        // A placeholder that is a path is refused.
        let path = [
            "--no-input",
            "secret",
            "rm",
            "--placeholder",
            "../anthropic",
            "--sandbox",
            name,
            "-f",
        ];
        assert_eq!(run(&fake, &path, None).status.code(), Some(64));
        assert!(!fake.forbidden_ran());
    }
}
