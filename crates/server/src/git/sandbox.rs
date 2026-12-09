//! The git this computer runs in a person's repository for a sandboxed
//! agent's tool, every call with its guards: no transport but `file` and no
//! lazy fetch, every hook off by event and by name, no alternate refs
//! command, no automatic maintenance. A guard that cannot be made refuses the
//! step.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use tokio::process::Command;

use super::exec::{isolated_command, local_timeout, program_version, run, OUTPUT_MAX};
use super::worktree::{HOOK_KEYS, HOOK_KEYS_PATTERN};
use super::GitError;
use crate::child_env::set_sandbox_env;

/// The first git whose guards can all be made: `GIT_NO_LAZY_FETCH` is read
/// from git 2.45, and an older git ignores it without a word.
pub const GUARDS_FROM: (u32, u32, u32) = (2, 45, 0);

/// Whether a git that said `version` takes every guard. A version that could
/// not be read does not.
#[must_use]
pub fn guards_hold_on(version: Option<(u32, u32, u32)>) -> bool {
    version.is_some_and(|version| version >= GUARDS_FROM)
}

/// What the isolated git sets itself, for a git given an exact environment
/// (which starts from nothing, so the isolated git's own settings are given
/// again).
pub const GIT_OWN_ENV: [(&str, &str); 8] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("LC_ALL", "C"),
    ("LANGUAGE", "C"),
    ("GIT_EDITOR", ":"),
    ("GIT_ASKPASS", ""),
    ("GCM_INTERACTIVE", "never"),
    ("GIT_LITERAL_PATHSPECS", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
];

/// Why no guarded git can be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unguarded {
    /// The git here is older than [`GUARDS_FROM`], or did not say its version.
    GitTooOld,
    /// The names the configuration gives hooks could not be read.
    ConfigUnread,
}

impl Unguarded {
    /// The words a person reads for the refusal, the last part of a
    /// sentence. Names the version needed and never a path.
    #[must_use]
    pub fn line(self) -> &'static str {
        match self {
            Unguarded::GitTooOld => {
                "this computer's git is older than 2.45, or did not say its version"
            }
            Unguarded::ConfigUnread => "the repository's git configuration could not be read",
        }
    }
}

/// A guarded git over one repository, opened once for a sequence of steps.
/// It holds the names the repository's configuration gives hooks and, for
/// a git given an exact environment, that environment, so it has no `Debug`.
pub struct HostGit {
    root: PathBuf,
    /// Each hook name the configuration defines, as bytes, in git's order.
    hooks: Vec<OsString>,
    /// `None`: the daemon's own git environment, less what the isolated git
    /// removes. `Some`: exactly these, [`GIT_OWN_ENV`] and the guards'
    /// variables.
    env: Option<Vec<(OsString, OsString)>>,
}

impl HostGit {
    /// Opens a guarded git over `root`: asks git's version (never kept) and
    /// reads the hook names the configuration gives, which `command` then
    /// switches off by name. `env` is the exact environment for a git that
    /// must have no more than that; `None` is the isolated git's.
    ///
    /// # Errors
    /// [`Unguarded::GitTooOld`] when git is older than [`GUARDS_FROM`] or
    /// does not say its version; [`Unguarded::ConfigUnread`] when the hook
    /// names cannot be read (the read fails, times out or is cut).
    pub async fn open(
        root: &Path,
        env: Option<&[(OsString, OsString)]>,
    ) -> Result<HostGit, Unguarded> {
        let version = program_version().await.ok().flatten();
        if !guards_hold_on(version) {
            return Err(Unguarded::GitTooOld);
        }
        let mut host = HostGit {
            root: root.to_path_buf(),
            hooks: Vec::new(),
            env: env.map(<[_]>::to_vec),
        };
        host.hooks = host.hook_names().await?;
        Ok(host)
    }

    /// The repository's own git folder (`--git-common-dir`, absolute and
    /// canonical): the same for a repository and each of its linked
    /// worktrees.
    ///
    /// # Errors
    /// A folder that is not in a git repository (`NotAGitRepo`), or git's
    /// failure.
    pub async fn git_folder(&self) -> Result<PathBuf, GitError> {
        let cmd = self.command(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        let ran = run(cmd, local_timeout(), None, OUTPUT_MAX).await?;
        if !ran.status.success() {
            return Err(
                if String::from_utf8_lossy(&ran.stderr).contains("not a git repository") {
                    GitError::NotAGitRepo
                } else {
                    GitError::Failed {
                        status: ran.status.code(),
                    }
                },
            );
        }
        let text = ran.stdout_text();
        let Some(line) = text.lines().next().filter(|line| !line.is_empty()) else {
            return Err(GitError::NotAGitRepo);
        };
        Ok(tokio::fs::canonicalize(line).await?)
    }

    /// A git command over the repository with every guard: no alternate
    /// refs command, no transport but `file`, no lazy fetch, and every hook
    /// the configuration names off through git's own numbered settings
    /// (never `-c`, which reads a key up to its first `=` and so cannot
    /// switch off a hook named `a=b`), on top of the isolated git's own
    /// switches (no hooks folder, no automatic maintenance, every event's
    /// hooks off).
    pub(super) fn command(&self, args: &[&str]) -> Command {
        let mut all = vec!["-c", "core.alternateRefsCommand="];
        all.extend_from_slice(args);
        let mut cmd = isolated_command(&self.root, &all);
        let mut guards: Vec<(OsString, OsString)> = vec![
            ("GIT_ALLOW_PROTOCOL".into(), "file".into()),
            ("GIT_NO_LAZY_FETCH".into(), "1".into()),
        ];
        if !self.hooks.is_empty() {
            guards.push((
                "GIT_CONFIG_COUNT".into(),
                self.hooks.len().to_string().into(),
            ));
            for (i, name) in self.hooks.iter().enumerate() {
                let mut key = OsString::from("hook.");
                key.push(name);
                key.push(".enabled");
                guards.push((format!("GIT_CONFIG_KEY_{i}").into(), key));
                guards.push((format!("GIT_CONFIG_VALUE_{i}").into(), "false".into()));
            }
        }
        match &self.env {
            None => {
                cmd.envs(guards);
            }
            Some(env) => {
                let own = GIT_OWN_ENV
                    .iter()
                    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
                let all: Vec<(OsString, OsString)> =
                    env.iter().cloned().chain(own).chain(guards).collect();
                set_sandbox_env(&mut cmd, &all);
            }
        }
        cmd
    }

    /// Each name the configuration gives a hook (`hook.<name>.<key>`, split
    /// at the key's last `.`), once, in git's order, as bytes: a name is
    /// never changed or left out for what it holds, since it travels in a
    /// variable and not in an argument.
    async fn hook_names(&self) -> Result<Vec<OsString>, Unguarded> {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        let ran = run(self.command(&read), local_timeout(), None, OUTPUT_MAX)
            .await
            .map_err(|_| Unguarded::ConfigUnread)?;
        match ran.status.code() {
            Some(0) => {}
            // No key matches.
            Some(1) => return Ok(Vec::new()),
            _ => return Err(Unguarded::ConfigUnread),
        }
        // An answer as long as the most kept may have been cut.
        if u64::try_from(ran.stdout.len()).unwrap_or(u64::MAX) >= OUTPUT_MAX {
            return Err(Unguarded::ConfigUnread);
        }
        let mut names: Vec<OsString> = Vec::new();
        for key in ran.stdout.split(|b| *b == 0).filter(|key| !key.is_empty()) {
            let Some(name) = key
                .strip_prefix(b"hook.")
                .and_then(|rest| rest.iter().rposition(|b| *b == b'.').map(|at| &rest[..at]))
            else {
                continue;
            };
            let name = OsStr::from_bytes(name);
            if !names.iter().any(|seen| seen == name) {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::super::exec::{program, with_git_program};
    use super::*;

    fn tmp() -> TempDir {
        tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"))
    }

    /// Runs the real git in `dir` on a scratch home with no system file, so
    /// no helper of this computer's can be asked.
    fn git_os(dir: &Path, args: &[&OsStr]) {
        let home = dir.parent().unwrap_or(dir).join("scratch-home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test User",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &home)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn git(dir: &Path, args: &[&str]) {
        let os: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        git_os(dir, &os);
    }

    fn repo(tmp: &TempDir, name: &str) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["commit", "--allow-empty", "-m", "init"]);
        dir
    }

    /// A git that answers `--version` with `said` and runs the real git for
    /// every other argument list.
    fn git_that_says(tmp: &TempDir, said: &str) -> PathBuf {
        let real = program();
        let path = tmp.path().join("git-that-says");
        smithagents_test_support::shell_script(
            &path,
            &format!(
                "if [ \"$1\" = --version ]; then echo '{said}'; exit 0; fi\nexec '{}' \"$@\"",
                real.display()
            ),
        )
    }

    #[tokio::test]
    async fn a_host_git_command_carries_every_guard() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        // A name `-c` cannot hold, a plain one, and one with a byte that is not UTF-8, in that order.
        let odd = |key: &[u8]| OsStr::from_bytes(key).to_owned();
        for (key, value) in [
            (OsString::from("hook.a=b.event"), "reference-transaction"),
            (OsString::from("hook.a=b.command"), "true"),
            (OsString::from("hook.plain.event"), "pre-commit"),
            (OsString::from("hook.plain.command"), "true"),
            (odd(b"hook.n\xffx.event"), "pre-commit"),
            (odd(b"hook.n\xffx.command"), "true"),
        ] {
            git_os(
                &repo,
                &[OsStr::new("config"), key.as_os_str(), OsStr::new(value)],
            );
        }
        // The test's own HOME and PATH, so no person's configuration is read.
        let home = tmp.path().join("home");
        std::fs::create_dir(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        let env: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), home.into()),
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ];
        let host = HostGit::open(&repo, Some(env.as_slice()))
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let cmd = host.command(&["status"]);
        let args: Vec<&OsStr> = cmd.as_std().get_args().collect();
        let at = args
            .iter()
            .position(|a| *a == "status")
            .unwrap_or_else(|| panic!("no status argument"));
        assert_eq!(
            args[at - 2..at],
            [OsStr::new("-c"), OsStr::new("core.alternateRefsCommand=")]
        );
        assert!(
            !args
                .iter()
                .any(|a| a.as_bytes().windows(3).any(|w| w == b"a=b")
                    || a.as_bytes().contains(&0xff)),
            "a hook's name went into -c"
        );
        let env: HashMap<&OsStr, Option<&OsStr>> = cmd.as_std().get_envs().collect();
        let set = |k: &str| env.get(OsStr::new(k)).copied().flatten();
        assert_eq!(set("GIT_ALLOW_PROTOCOL"), Some(OsStr::new("file")));
        assert_eq!(set("GIT_NO_LAZY_FETCH"), Some(OsStr::new("1")));
        let count: usize = set("GIT_CONFIG_COUNT")
            .and_then(OsStr::to_str)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("no GIT_CONFIG_COUNT"));
        let keys: Vec<&OsStr> = (0..count)
            .map(|i| {
                set(&format!("GIT_CONFIG_KEY_{i}"))
                    .unwrap_or_else(|| panic!("no key for number {i}"))
            })
            .collect();
        assert!(
            (0..count).all(|i| set(&format!("GIT_CONFIG_VALUE_{i}")) == Some(OsStr::new("false"))),
            "a value is not false"
        );
        // Containment, in the configuration's order: the command line's own
        // event switches are listed by the read too, so they are among the keys.
        let ours = [
            OsStr::new("hook.a=b.enabled"),
            OsStr::new("hook.plain.enabled"),
            OsStr::from_bytes(b"hook.n\xffx.enabled"),
        ];
        let at: Vec<usize> = ours
            .iter()
            .map(|k| {
                keys.iter()
                    .position(|x| x == k)
                    .unwrap_or_else(|| panic!("{k:?} is not switched off"))
            })
            .collect();
        assert!(
            at.windows(2).all(|w| w[0] < w[1]),
            "the names are not in the configuration's order"
        );
    }

    #[tokio::test]
    async fn a_configuration_that_cannot_be_read_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let config = repo.join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap_or_else(|e| panic!("{e}"));
        text.push_str("[hook \"broken\"\n");
        std::fs::write(&config, text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            HostGit::open(&repo, None).await.err(),
            Some(Unguarded::ConfigUnread)
        );
    }

    #[test]
    fn the_guards_hold_from_git_2_45() {
        assert!(!guards_hold_on(Some((2, 44, 9))));
        assert!(guards_hold_on(Some((2, 45, 0))));
        assert!(guards_hold_on(Some((2, 56, 1))));
        assert!(!guards_hold_on(None));
    }

    #[tokio::test]
    async fn an_older_git_or_one_that_does_not_say_its_version_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        for said in ["git version 2.44.9", "git version unknown"] {
            let stand_in = git_that_says(&tmp, said);
            assert_eq!(
                with_git_program(stand_in, HostGit::open(&repo, None))
                    .await
                    .err(),
                Some(Unguarded::GitTooOld),
                "{said}"
            );
        }
        assert!(
            HostGit::open(&repo, None).await.is_ok(),
            "the real git here is refused"
        );
    }

    /// A git that says it is 2.50.0 and prints `OUTPUT_MAX` bytes for
    /// everything else, so the read of the hook names is cut.
    fn git_that_prints_too_much(tmp: &TempDir) -> PathBuf {
        let path = tmp.path().join("git-that-prints-too-much");
        smithagents_test_support::shell_script(
            &path,
            &format!(
                "if [ \"$1\" = --version ]; then echo 'git version 2.50.0'; exit 0; fi\nhead -c {OUTPUT_MAX} /dev/zero"
            ),
        )
    }

    /// A git that says it is 2.50.0 once and then removes itself, so the next
    /// time it is asked to start it cannot be.
    fn git_that_cannot_start_twice(tmp: &TempDir) -> PathBuf {
        let path = tmp.path().join("git-that-cannot-start-twice");
        smithagents_test_support::shell_script(
            &path,
            "if [ \"$1\" = --version ]; then echo 'git version 2.50.0'; rm -f -- \"$0\"; exit 0; fi\nexit 0",
        )
    }

    #[tokio::test]
    async fn a_cut_answer_to_the_hook_names_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let stand_in = git_that_prints_too_much(&tmp);
        assert_eq!(
            with_git_program(stand_in, HostGit::open(&repo, None))
                .await
                .err(),
            Some(Unguarded::ConfigUnread)
        );
    }

    #[tokio::test]
    async fn a_git_that_cannot_be_started_for_the_hook_names_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let stand_in = git_that_cannot_start_twice(&tmp);
        assert_eq!(
            with_git_program(stand_in.clone(), HostGit::open(&repo, None))
                .await
                .err(),
            Some(Unguarded::ConfigUnread)
        );
        assert!(!stand_in.exists(), "the stand-in was not run once");
    }

    #[test]
    fn the_exact_environment_repeats_what_the_isolated_git_sets() {
        let cmd = isolated_command(Path::new("/"), &["status"]);
        let set: std::collections::BTreeSet<(OsString, OsString)> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect();
        let own: std::collections::BTreeSet<(OsString, OsString)> = GIT_OWN_ENV
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        assert_eq!(set, own);
    }
}
