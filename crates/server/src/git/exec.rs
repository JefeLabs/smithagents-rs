use super::*;

/// The git program every command runs; see [`set_program`].
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Sets the git program the daemon runs (its `--git-bin`), once, when it
/// starts and before any git runs. Until then, and without it, the program
/// is `git` found on `PATH`. A later call changes nothing.
pub fn set_program(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

/// The git program as the daemon runs it, from [`program`] (which knows
/// `--git-bin` and the tests' hook): a value that holds `/` is that file,
/// made absolute against the working directory when it is relative; else the
/// first `git` in an absolute folder of `PATH` (a relative entry is skipped)
/// that is a file with an execute bit; `None` when there is none.
pub fn program_file() -> Option<PathBuf> {
    let program = program();
    if program.as_os_str().as_encoded_bytes().contains(&b'/') {
        return Some(std::path::absolute(&program).unwrap_or(program));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&program))
        .find(|file| is_executable_file(file))
}

/// A file (links followed) with an execute bit.
pub(super) fn is_executable_file(file: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(file) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub(super) fn program() -> PathBuf {
    #[cfg(feature = "test-util")]
    if let Ok(program) = PROGRAM_OVERRIDE.try_with(PathBuf::clone) {
        return program;
    }
    PROGRAM
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("git"))
}

#[cfg(feature = "test-util")]
tokio::task_local! {
    /// Another git program for one task (see [`with_git_program`]).
    static PROGRAM_OVERRIDE: PathBuf;
}

/// Runs `f` with every git command of this task run by `program`.
#[cfg(feature = "test-util")]
pub async fn with_git_program<F: std::future::Future>(program: PathBuf, f: F) -> F::Output {
    PROGRAM_OVERRIDE.scope(program, f).await
}

/// The git programs a test that proves no hook ran is run with, each with
/// what its `--version` says: `git` on `PATH`, and `/usr/bin/git` when it
/// is there and says another version. On macOS `/usr/bin/git` stands for
/// the developer tools' git and asks to install them when there are none,
/// so it is used only when `xcode-select -p` names them: no test opens that
/// dialog.
#[cfg(feature = "test-util")]
pub fn programs_to_test() -> Vec<(PathBuf, String)> {
    let version = |program: &Path| -> Option<String> {
        let out = std::process::Command::new(program)
            .arg("--version")
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let mut programs = Vec::new();
    let on_path = PathBuf::from("git");
    if let Some(said) = version(&on_path) {
        programs.push((on_path, said));
    }
    let system = PathBuf::from("/usr/bin/git");
    let usable = system.exists()
        && (!cfg!(target_os = "macos")
            || std::process::Command::new("/usr/bin/xcode-select")
                .arg("-p")
                .output()
                .is_ok_and(|out| out.status.success()));
    if usable {
        if let Some(said) = version(&system) {
            if programs.iter().all(|(_, seen)| *seen != said) {
                programs.push((system, said));
            }
        }
    }
    programs
}

/// Whether a git whose `--version` says `version` runs hooks defined in
/// configuration (2.54 and later).
#[cfg(feature = "test-util")]
pub fn runs_hooks_from_configuration(version: &str) -> bool {
    parse_version(version).is_some_and(|v| v >= HOOKS_FROM_CONFIGURATION)
}

/// A git version: major, minor and patch.
pub(super) type Version = (u32, u32, u32);

/// The first git that runs hooks defined in configuration
/// (`hook.<name>.command`, `git help hook`). It knows no
/// `hook.<event>.enabled`, which came in a later version (2.56.1 has it).
pub(super) const HOOKS_FROM_CONFIGURATION: Version = (2, 54, 0);

/// The first version the tests take to honour `hook.<event>.enabled=false` in `init` for a
/// hook of the user's configuration. Of the gits measured, 2.56.1 does and Apple's 2.54.0
/// does not; 2.55.x and 2.56.0 were not measured, so 2.56.0 is a guess that turns the tests
/// red if it is wrong.
#[cfg(test)]
pub(super) const EVENT_SWITCH_SINCE: Version = (2, 56, 0);

/// The version a `git --version` line says, as major, minor and patch:
/// `git version 2.56.1`, `git version 2.54.0 (Apple Git-157)`,
/// `git version 2.45.1.windows.1`. A missing patch is 0.
pub(super) fn parse_version(text: &str) -> Option<Version> {
    let number = text
        .trim()
        .strip_prefix("git version ")?
        .split_whitespace()
        .next()?;
    let mut parts = number.split('.').map(|part| {
        let end = part
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(part.len());
        part[..end].parse::<u32>().ok()
    });
    let major = parts.next()??;
    let minor = parts.next()??;
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// The version of the git program in use, as its `--version` says now;
/// `None` when it says nothing [`parse_version`] reads. Asked at every call
/// and never kept: the git at a path can change while the daemon runs (on
/// macOS `/usr/bin/git` is the selected developer tools' git, and an update
/// of them changes it), and what it said before would then decide for
/// another git.
pub(super) async fn program_version() -> Result<Option<Version>, GitError> {
    let ran = run(
        git_command(Path::new("/"), &["--version"]),
        local_timeout(),
        None,
        ERROR_OUTPUT_MAX,
    )
    .await?;
    ran.ok()?;
    Ok(parse_version(&ran.stdout_text()))
}

/// What git was last found to be: not looked for yet, missing, or there.
static INSTALLED: AtomicU8 = AtomicU8::new(NOT_CHECKED);
pub(super) const NOT_CHECKED: u8 = 0;
pub(super) const MISSING: u8 = 1;
pub(super) const FOUND: u8 = 2;

pub(super) fn remember_installed(found: bool) {
    INSTALLED.store(if found { FOUND } else { MISSING }, Ordering::Relaxed);
}

/// Whether git can be run: `<program> --version` starts and succeeds. The
/// answer is kept for [`installed_as_last_found`].
pub async fn is_installed() -> bool {
    // `--version` needs no repository: any folder that exists will do.
    let ran = run(
        git_command(Path::new("/"), &["--version"]),
        local_timeout(),
        None,
        ERROR_OUTPUT_MAX,
    )
    .await;
    let found = matches!(ran, Ok(ran) if ran.status.success());
    remember_installed(found);
    found
}

/// What git was found to be the last time [`is_installed`] ran, or when it
/// could not be started since; `None` before either. Runs no git, for
/// `GET /v1/health`: the daemon looks for git only when something asks for
/// it, since where git is not installed, running it can open the system's
/// dialog offering to install it.
pub fn installed_as_last_found() -> Option<bool> {
    match INSTALLED.load(Ordering::Relaxed) {
        FOUND => Some(true),
        MISSING => Some(false),
        _ => None,
    }
}

/// [`GitError::NotInstalled`] for `e` that says the git program itself was
/// not found, else `e`. Only for a command run in a folder known to exist:
/// a missing working folder fails the same way.
pub(super) fn missing_program(e: GitError) -> GitError {
    match e {
        GitError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            remember_installed(false);
            GitError::NotInstalled
        }
        e => e,
    }
}

/// Builds a git command with a sanitized environment. `LC_ALL`/`LANGUAGE` are
/// pinned to `C` so the stderr patterns we match are never localized, and no
/// plugin secret is passed on.
pub(super) fn git_command(cwd: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(program());
    cmd.args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .kill_on_drop(true);
    remove_plugin_secrets(&mut cmd);
    // An inherited git token never reaches a call that does not carry the credential itself
    // (the clone's two calls that do set both again).
    cmd.env_remove(TOKEN_VAR).env_remove(USER_VAR);
    cmd
}

/// Runs git for at most [`local_timeout`]; see [`git_within`].
pub(super) async fn git_raw(cwd: &Path, args: &[&str]) -> Result<Ran, GitError> {
    git_within(cwd, args, local_timeout()).await
}

/// Runs git for at most `timeout`, in a process group of its own: when the
/// time is up (`TimedOut`) or the future is dropped, git is killed together
/// with whatever it started (a hook, a filter).
pub(super) async fn git_within(
    cwd: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Ran, GitError> {
    run(git_command(cwd, args), timeout, None, OUTPUT_MAX).await
}

pub(super) fn stderr_of(out: &Ran) -> String {
    String::from_utf8_lossy(&out.stderr).trim().to_string()
}

pub(super) fn stdout_of(out: &Ran) -> String {
    out.stdout_text()
}

/// Runs git and returns trimmed stdout, mapping failures to typed errors.
pub(super) async fn git(cwd: &Path, args: &[&str]) -> Result<String, GitError> {
    let out = git_raw(cwd, args).await?;
    if out.status.success() {
        return Ok(stdout_of(&out));
    }
    let stderr = stderr_of(&out);
    if stderr.contains("not a git repository") {
        Err(GitError::NotAGitRepo)
    } else {
        Err(GitError::Command { stderr })
    }
}

/// Runs git and reports only whether it exited successfully.
pub(super) async fn git_ok(cwd: &Path, args: &[&str]) -> Result<bool, GitError> {
    Ok(git_raw(cwd, args).await?.status.success())
}

// killed when the time is up or the future is dropped. None returns or logs
// what git printed. A value from the user is passed after `--` or where git
// cannot read it as an option, and one starting with `-` is refused before
// git runs. Over SSH, ssh itself may still prompt on a terminal the daemon
// has (an unknown host key, a passphrase); a push then waits until its
// timeout.

/// The longest a local git command may take, for the feedback tool and for
/// an agent's quick commands (checking a branch, reading a name).
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest making or removing an agent's worktree may take. A checkout
/// runs the repository's hooks and filters (Git LFS downloads files), so it
/// gets far longer than [`LOCAL_TIMEOUT`]. It is still bounded: while one
/// runs, no other agent or intent can start.
pub const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(600);
/// The most of stdout a command keeps; the rest is read and dropped.
pub(super) const OUTPUT_MAX: u64 = 16 * 1024 * 1024;
/// The most of stderr a command keeps, only ever to classify a failure.
pub(super) const ERROR_OUTPUT_MAX: u64 = 64 * 1024;

tokio::task_local! {
    /// Another [`LOCAL_TIMEOUT`] and [`CHECKOUT_TIMEOUT`] for one task (see
    /// [`with_git_timeout`]).
    pub(super) static TIMEOUT_OVERRIDE: Duration;
}

/// The time a local command may take in this task.
pub(crate) fn local_timeout() -> Duration {
    TIMEOUT_OVERRIDE
        .try_with(|timeout| *timeout)
        .unwrap_or(LOCAL_TIMEOUT)
}

/// The time making or removing a worktree may take in this task.
pub(super) fn checkout_timeout() -> Duration {
    TIMEOUT_OVERRIDE
        .try_with(|timeout| *timeout)
        .unwrap_or(CHECKOUT_TIMEOUT)
}

/// Runs `f` with every local git command, a checkout included, limited to
/// `timeout` instead of [`LOCAL_TIMEOUT`] or [`CHECKOUT_TIMEOUT`].
#[cfg(feature = "test-util")]
pub async fn with_git_timeout<F: std::future::Future>(timeout: Duration, f: F) -> F::Output {
    TIMEOUT_OVERRIDE.scope(timeout, f).await
}

/// `f` (a git call not made through [`run`]) limited to [`local_timeout`];
/// git is killed when the time is up.
pub(crate) async fn bounded<T>(
    f: impl std::future::Future<Output = Result<T, GitError>>,
) -> Result<T, GitError> {
    tokio::time::timeout(local_timeout(), f)
        .await
        .unwrap_or(Err(GitError::TimedOut))
}

/// Configuration given ahead of the repository's own: no hook from the
/// hooks folder, file-system monitor or signing program runs, no background
/// maintenance starts, and a sparse checkout of the user's does not narrow
/// what is committed. Hooks defined in configuration are switched off by
/// event ([`configured_hooks_off`], which [`isolated_command`] adds; git
/// 2.56 honours it, 2.54 does not), and for the feedback tool's commands
/// that write, also by name ([`HooksOff`]).
pub(super) const ISOLATED_CONFIG: [&str; 14] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "commit.gpgSign=false",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "core.sparseCheckout=false",
    "-c",
    "index.sparse=false",
];

/// Variables the daemon may have inherited that would point git at other
/// objects or refs, put another identity or date on a commit, or add or
/// replace configuration (the numbered `GIT_CONFIG_KEY_<n>` and
/// `GIT_CONFIG_VALUE_<n>` are removed as well, see
/// [`INHERITED_CONFIG_PREFIXES`]).
pub(super) const UNWANTED_ENV: [&str; 18] = [
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
    "SSH_ASKPASS",
];

/// The numbered configuration variables (`GIT_CONFIG_KEY_0`, …), found by
/// looking through the daemon's environment.
pub(super) const INHERITED_CONFIG_PREFIXES: [&[u8]; 2] = [b"GIT_CONFIG_KEY_", b"GIT_CONFIG_VALUE_"];

/// Every hook event git documents, in the order of `githooks(5)` of git
/// 2.56.1. A hook runs for one of these from the hooks folder
/// (`core.hooksPath`) or from git's configuration (`hook.<name>.event` and
/// `hook.<name>.command`, `git help hook`, from git 2.54);
/// [`configured_hooks_off`] switches the second kind off for each, on a git
/// that knows that switch (2.56 does, 2.54 does not).
pub(super) const HOOK_EVENTS: [&str; 28] = [
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

/// `-c hook.<event>.enabled=false` for every event of [`HOOK_EVENTS`]. Git
/// 2.56 documents it as "no hooks fire for that event, regardless of any
/// per-hook settings", and there no hook defined in any configuration (the
/// system's, the user's or the repository's) runs. It is not enough on
/// every git: 2.54 runs hooks from configuration but knows no such switch,
/// and runs them all (Apple Git-157, a 2.54.0 that `/usr/bin/git` runs on
/// macOS, is one);
/// before 2.54 git runs no hook from configuration and ignores the setting.
/// So a checkout of someone else's content does not rest on it
/// ([`untrusted_worktree`]). The hooks folder is another setting
/// (`core.hooksPath`), and both are needed.
pub(super) fn configured_hooks_off() -> Vec<String> {
    HOOK_EVENTS
        .iter()
        .flat_map(|event| ["-c".to_owned(), format!("hook.{event}.enabled=false")])
        .collect()
}

/// [`git_command`] with [`ISOLATED_CONFIG`] and [`configured_hooks_off`],
/// and without [`UNWANTED_ENV`]; no
/// editor (`GIT_EDITOR=:` is git's "start none"); paths are never patterns
/// (`GIT_LITERAL_PATHSPECS`); no replacement or graft the user made
/// (`git replace`) changes what a commit's history is
/// (`GIT_NO_REPLACE_OBJECTS`: a push always sends the real one); and no
/// program asks a person for a credential: an empty `GIT_ASKPASS` stops git
/// looking for one, and Git Credential Manager is told not to open a window.
pub(super) fn isolated_command(cwd: &Path, args: &[&str]) -> Command {
    isolated_command_with(cwd, &HooksOff::default(), args)
}

/// [`isolated_command`] with `hooks` switched off by name as well.
pub(super) fn isolated_command_with(cwd: &Path, hooks: &HooksOff, args: &[&str]) -> Command {
    let hooks_off = configured_hooks_off();
    let all: Vec<&str> = ISOLATED_CONFIG
        .iter()
        .copied()
        .chain(hooks_off.iter().map(String::as_str))
        .chain(hooks.0.iter().map(String::as_str))
        .chain(args.iter().copied())
        .collect();
    let mut cmd = git_command(cwd, &all);
    cmd.env("GIT_EDITOR", ":")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1");
    for name in UNWANTED_ENV {
        cmd.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if INHERITED_CONFIG_PREFIXES
            .iter()
            .any(|prefix| bytes.starts_with(prefix))
        {
            cmd.env_remove(&name);
        }
    }
    cmd
}

/// What a command printed (the start of it) and how it ended.
pub(super) struct Ran {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
}

impl Ran {
    pub(super) fn ok(&self) -> Result<(), GitError> {
        if self.status.success() {
            Ok(())
        } else {
            Err(GitError::Failed {
                status: self.status.code(),
            })
        }
    }

    pub(super) fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }
}

/// How long the pipes of a git that has ended are still read. Everything git
/// wrote is in them by then; only something it left running (a process a
/// hook started) can keep them open, and that is not waited for.
pub(super) const PIPES_AFTER_EXIT: Duration = Duration::from_secs(2);

/// Runs `cmd` in a process group of its own for at most `timeout`, with
/// `input` (or nothing) on stdin. When the time is up (`TimedOut`) the whole
/// group is asked to stop, so git removes its lock files, then killed; when
/// the future is dropped it is killed at once. Once git has ended on its
/// own, what it left running is left alone and not waited for.
pub(super) async fn run(
    mut cmd: Command,
    timeout: Duration,
    input: Option<&[u8]>,
    stdout_max: u64,
) -> Result<Ran, GitError> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    // Declared after `child`, so it is dropped first: the group is killed
    // while its leader is not yet reaped and its id cannot be reused.
    let mut group = GroupKiller::of(child.id());
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let write = async move {
        if let (Some(mut pipe), Some(bytes)) = (stdin, input) {
            // git may stop reading early; its exit status tells.
            let _ = pipe.write_all(bytes).await;
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = {
        let pipes = async {
            tokio::join!(
                write,
                read_capped(stdout, stdout_max, &mut out),
                read_capped(stderr, ERROR_OUTPUT_MAX, &mut err),
            );
        };
        tokio::pin!(pipes);
        let mut read = false;
        // The limit is on git itself: the pipes are read meanwhile, but
        // their end is not what is waited for.
        let ended = tokio::time::timeout(timeout, async {
            loop {
                tokio::select! {
                    () = &mut pipes, if !read => read = true,
                    status = child.wait() => break status,
                }
            }
        })
        .await;
        match ended {
            Err(_) => {
                // Asked to stop first, so git removes its lock files. It is
                // not reaped meanwhile, so the group's id stays its own;
                // dropping `group` then kills whatever did not stop.
                group.stop().await;
                return Err(GitError::TimedOut);
            }
            Ok(Err(e)) => return Err(GitError::Io(e)),
            Ok(Ok(status)) => {
                // Reaped: the group's id may be reused from here on.
                group.disarm();
                if !read {
                    let _ = tokio::time::timeout(PIPES_AFTER_EXIT, &mut pipes).await;
                }
                status
            }
        }
    };
    Ok(Ran {
        status,
        stdout: out,
        stderr: err,
    })
}

/// Reads `pipe` to its end into `kept`, keeping at most `max` bytes. What
/// was read so far is in `kept` even when this is dropped before the end.
pub(super) async fn read_capped<R: AsyncRead + Unpin>(
    pipe: Option<R>,
    max: u64,
    kept: &mut Vec<u8>,
) {
    let Some(mut pipe) = pipe else {
        return;
    };
    let _ = (&mut pipe).take(max).read_to_end(kept).await;
    let _ = tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await;
}

/// [`run`] for a `Drop`: blocking, output discarded, at most `timeout`; only
/// whether git succeeded.
pub(super) fn run_blocking(cmd: Command, timeout: Duration) -> bool {
    let mut cmd = cmd.into_std();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                kill_group(Some(child.id()));
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Runs an isolated command for at most [`local_timeout`].
pub(super) async fn isolated(cwd: &Path, args: &[&str]) -> Result<Ran, GitError> {
    run(
        isolated_command(cwd, args),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await
}

/// Runs an isolated command and keeps only whether it succeeded.
pub(super) async fn isolated_ok(cwd: &Path, args: &[&str]) -> Result<(), GitError> {
    isolated(cwd, args).await?.ok()
}

/// [`isolated_ok`] with `hooks` switched off by name as well.
pub(super) async fn isolated_ok_with(
    cwd: &Path,
    hooks: &HooksOff,
    args: &[&str],
) -> Result<(), GitError> {
    run(
        isolated_command_with(cwd, hooks, args),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?
    .ok()
}

/// The hooks a repository's configuration defines by name, each switched
/// off (`-c hook.<name>.enabled=false`), for the feedback tool's commands
/// that write there: the worktree, its index, the commit and the branch,
/// and its push ([`push_commit`]). Read once for that sequence
/// ([`HooksOff::read`]), in the repository's own folder: a hook defined
/// only through an `includeIf "gitdir:…"` that matches the tool's worktree
/// and not the repository is not seen, and runs on 2.54. Git 2.54 runs
/// hooks defined in configuration and knows no switch for a whole event,
/// only one per name, so without these its hooks would run on the tool's
/// commit. The tool commits the owner's own feedback, not someone else's
/// content, so when the names cannot be read the commit goes on as before,
/// with the switches by event only; nothing is refused.
#[derive(Debug, Clone, Default)]
pub struct HooksOff(Vec<String>);

impl HooksOff {
    /// The names `repo_root`'s configuration defines, read with an
    /// isolated `git config`. A name an argument cannot hold
    /// ([`is_hook_name`]) is left out, and that hook is not switched off by
    /// name; a configuration that cannot be read gives none.
    pub async fn read(repo_root: &Path) -> HooksOff {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        match hook_names(isolated_command(repo_root, &read)).await {
            Ok(names) => {
                let held: Vec<&String> = names.iter().filter(|name| is_hook_name(name)).collect();
                if held.len() < names.len() {
                    tracing::debug!("a hook's name is not one an argument can hold, so it is not switched off by name");
                }
                HooksOff(switched_off(held))
            }
            Err(_) => {
                tracing::debug!("the hooks a repository's configuration names could not be read, so none is switched off by name");
                HooksOff::default()
            }
        }
    }

    /// The names `dir`'s configuration defines, read through [`isolated_command`],
    /// which removes the configuration variables the daemon inherits: every name one
    /// an argument can hold ([`is_hook_name`]), each switched off by name.
    ///
    /// # Errors
    ///
    /// `NotSafe` when the read fails or a name is not one an argument can hold.
    pub(super) async fn read_strictly(dir: &Path) -> Result<HooksOff, GitError> {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        HooksOff::strict(isolated_command(dir, &read)).await
    }

    /// The names the configuration around a folder that is in no repository defines (the
    /// system's and the user's), read as [`HooksOff::read_strictly`] reads them in `dir`
    /// with `GIT_CEILING_DIRECTORIES` set to `ceiling`, so no repository around `dir` is
    /// read. The variable is set after the builder removed the inherited one.
    ///
    /// # Errors
    ///
    /// `NotSafe` as [`HooksOff::read_strictly`].
    pub(super) async fn read_strictly_outside(
        dir: &Path,
        ceiling: &Path,
    ) -> Result<HooksOff, GitError> {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        let mut cmd = isolated_command(dir, &read);
        cmd.env("GIT_CEILING_DIRECTORIES", ceiling);
        HooksOff::strict(cmd).await
    }

    /// The names `cmd`, a hook-key read, lists, every one an argument can hold.
    async fn strict(cmd: Command) -> Result<HooksOff, GitError> {
        let names = hook_names(cmd).await.map_err(|_| GitError::NotSafe)?;
        if !names.iter().all(|name| is_hook_name(name)) {
            return Err(GitError::NotSafe);
        }
        Ok(HooksOff(switched_off(&names)))
    }
}

pub(super) fn refuse_option_like(value: &str) -> Result<(), GitError> {
    if value.starts_with('-') {
        Err(GitError::UnsafeArgument)
    } else {
        Ok(())
    }
}

/// `rev` as a commit id (40 or 64 hex digits) or a local branch: any other
/// name is read as `refs/heads/<name>`, so a tag of the same name never wins.
pub(super) fn branch_or_commit(rev: &str) -> Result<String, GitError> {
    refuse_option_like(rev)?;
    Ok(if is_commit_id(rev) || rev.starts_with("refs/heads/") {
        rev.to_string()
    } else {
        format!("refs/heads/{rev}")
    })
}
