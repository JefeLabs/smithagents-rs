//! A clone made as `git clone` would make it, in steps the daemon checks: the repository is
//! made first, from an empty template and with no credential, and asked from inside which
//! hooks its configuration defines before any call that holds a credential.

use std::os::unix::fs::DirBuilderExt;

use smithagents_core::agent::MAX_BRANCH_BYTES;
use smithagents_core::text;
use uuid::Uuid;

use super::*;
use crate::child_env::git_env;
use crate::paths::ensure_private_real_dir;
use crate::secrets::{AgentEnv, GitCredential, Masker};

/// The events the calls that reach the host and set the default branch can fire, as git
/// 2.54.0 and 2.56.1 run them: tried with a configured hook for every event of
/// [`HOOK_EVENTS`], this one ran, and no other.
pub(super) const CLONE_EVENTS: [&str; 1] = ["reference-transaction"];

/// The longest line of git's output a failure keeps, as the engine's calls keep theirs.
pub(super) const LINE_MAX: usize = 200;

/// The folder a clone is made in: one that was missing (made here, with the missing
/// folders above it) or empty.
pub struct CloneFolder {
    path: PathBuf,
    /// The topmost folder [`CloneFolder::make`] created, when the folder was missing.
    made: Option<PathBuf>,
}

impl CloneFolder {
    /// Makes `path` ready for a clone. `path` is absolute (the caller's canonical path).
    ///
    /// # Errors
    ///
    /// `Io` (`InvalidInput`) for a path with a `..` part, refused before anything is
    /// made; `FolderNotEmpty` when something is there that is not an empty folder; `Io`
    /// when the folder cannot be made.
    pub async fn make(path: &Path) -> Result<CloneFolder, GitError> {
        let path = std::path::absolute(path)?;
        if path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(GitError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a new clone's path must not hold `..`",
            )));
        }
        // The first folder this makes: the topmost one of `path` that is missing.
        let made = match tokio::fs::symlink_metadata(&path).await {
            Ok(_) if is_empty_folder(&path).await => None,
            Ok(_) => return Err(GitError::FolderNotEmpty(path)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(first_missing(&path).await),
            Err(e) => return Err(e.into()),
        };
        if made.is_some() {
            if let Err(e) = tokio::fs::create_dir_all(&path).await {
                take_back_init(&path, made.as_deref()).await;
                return Err(e.into());
            }
        }
        Ok(CloneFolder { path, made })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The topmost folder [`CloneFolder::make`] made, when the folder was missing.
    pub fn made(&self) -> Option<&Path> {
        self.made.as_deref()
    }

    /// Removes what the clone made and nothing else. A folder the clone made: its own folder
    /// whole, then each folder above it that the clone made, up to the topmost, one at a time
    /// and only while empty, stopping at the first that is not (another clone, or a person,
    /// has put something there). A folder that was there empty: everything in it, never
    /// following a link out of it. A folder that no longer resolves to itself (a link was put
    /// in place of one the clone made, or of one above it) is left: nothing is removed.
    ///
    /// The check and the removal are two steps, and the removal looks its path up again: a
    /// link put in place of a folder in between, by another program of the same user, is
    /// followed. Each folder above is checked on its own just before it is removed.
    pub async fn take_back(self) {
        match tokio::fs::canonicalize(&self.path).await {
            Ok(resolved) if resolved == self.path => {}
            // The clone's own folder is gone: the folders it made above it may remain, each
            // checked on its own, since this answer is also what a link above it gives.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(made) = self.made.as_deref() {
                    remove_made_above(&self.path, made).await;
                }
                return;
            }
            _ => {
                tracing::warn!(
                    "a clone's folder was not taken back: it no longer resolves to itself"
                );
                return;
            }
        }
        let Some(made) = self.made.as_deref() else {
            take_back_init(&self.path, None).await;
            return;
        };
        match tokio::fs::remove_dir_all(&self.path).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("could not remove what a clone that failed left behind: {e}");
                return;
            }
        }
        remove_made_above(&self.path, made).await;
    }
}

/// Whether `path` (canonical when the clone began) still resolves to itself: no link has been
/// put in place of it or of a folder above it since.
async fn resolves_to_itself(path: &Path) -> bool {
    matches!(tokio::fs::canonicalize(path).await, Ok(resolved) if resolved == path)
}

/// Removes each folder above `path` that the clone made (`made` is the topmost), one at a time
/// and only while empty, stopping at the first that is not or that no longer resolves to
/// itself (a link was put in its place, which `remove_dir` would follow from above).
async fn remove_made_above(path: &Path, made: &Path) {
    for folder in path
        .ancestors()
        .skip(1)
        .take_while(|folder| folder.starts_with(made))
    {
        if !resolves_to_itself(folder).await {
            tracing::warn!(
                "a folder a clone made was not taken back: it no longer resolves to itself"
            );
            return;
        }
        match tokio::fs::remove_dir(folder).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                if e.kind() != std::io::ErrorKind::DirectoryNotEmpty {
                    tracing::warn!("could not remove a folder a clone that failed made: {e}");
                }
                return;
            }
        }
    }
}

/// Why a clone stopped. `Debug` prints the variant only: a line may name an address.
pub enum CloneError {
    /// A hook could run in a call of the clone, or git could not be asked.
    HooksWouldRun,
    /// The host refused the sign-in git had ([`PUSH_AUTH`]'s texts).
    Refused,
    /// git failed: the last line it printed (masked when a credential was given) and
    /// whether that line says "not found".
    Failed {
        line: String,
        not_found: bool,
    },
    Git(GitError),
    /// The host names no default branch the daemon can take.
    NoDefaultBranch,
    /// Steps 2 to 6 did not end in their time.
    TimedOut,
    /// A clone with a credential refused before any call carried it: git does not name the
    /// address itself for `origin` (the person's configuration rewrites it, or git's answer
    /// is not one line), or the address holds `=` or a control byte. Nothing of the URL git
    /// named is kept.
    AddressNotUsable,
    /// A clone with a credential refused before any call carried it: git's question about
    /// the URL it uses for `origin` ended with a failure, so nothing says the address is
    /// the one it would use.
    AddressNotRead,
}

impl std::fmt::Debug for CloneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CloneError::HooksWouldRun => "HooksWouldRun",
            CloneError::Refused => "Refused",
            CloneError::Failed { .. } => "Failed",
            CloneError::Git(_) => "Git",
            CloneError::NoDefaultBranch => "NoDefaultBranch",
            CloneError::TimedOut => "TimedOut",
            CloneError::AddressNotUsable => "AddressNotUsable",
            CloneError::AddressNotRead => "AddressNotRead",
        })
    }
}

impl From<GitError> for CloneError {
    fn from(e: GitError) -> CloneError {
        CloneError::Git(e)
    }
}

/// A git run that did not start or end: `NotInstalled` when the program is missing.
fn ran_error(e: GitError) -> CloneError {
    CloneError::Git(missing_program(e))
}

/// Steps 1 to 3: git's version read, the template made, the repository made in `folder`
/// with it (then the template removed), `origin` set to `address`, and the hooks its
/// configuration defines read and asked about from inside it. The calls that make the
/// repository run for at most `within` each. Answers the switches every later call carries
/// (none on a git before 2.54, which runs no hook from configuration).
///
/// # Errors
///
/// `HooksWouldRun` on a git that runs hooks from configuration (or one whose version
/// cannot be read) when a name cannot be switched off, the read fails, or git does not
/// say that no hook would run for each of [`CLONE_EVENTS`]; `Failed` or `Refused` when a
/// call fails; `Git` when the template cannot be made or git cannot run.
pub async fn prepare_clone(
    folder: &CloneFolder,
    templates: &Path,
    address: &str,
    within: Duration,
) -> Result<HooksOff, CloneError> {
    let version = program_version().await.map_err(ran_error)?;
    make_repository(folder, templates, address, version, within).await?;
    ask_about_hooks(folder.path(), version).await
}

/// A failed call's error: `Refused` when `output` holds one of [`PUSH_AUTH`]'s texts, else
/// `Failed` with its last non-empty line through `text::line` at [`LINE_MAX`] (or `git
/// ended with <exit status>` when it printed nothing).
pub(super) fn failed(output: &str, status: Option<i32>) -> CloneError {
    if PUSH_AUTH.iter().any(|marker| output.contains(marker)) {
        return CloneError::Refused;
    }
    match output.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(last) => {
            let line = text::line(last, LINE_MAX);
            let not_found = line.to_lowercase().contains("not found");
            CloneError::Failed { line, not_found }
        }
        None => CloneError::Failed {
            line: format!("git ended with {}", exit_status_text(&status)),
            not_found: false,
        },
    }
}

/// Runs `cmd` for at most `within`; a non-zero exit is [`failed`].
async fn step(name: &str, cmd: Command, within: Duration) -> Result<(), CloneError> {
    tracing::debug!(step = name, "a clone's step");
    let ran = run(cmd, within, None, ERROR_OUTPUT_MAX)
        .await
        .map_err(ran_error)?;
    if ran.status.success() {
        Ok(())
    } else {
        Err(failed(&stderr_of(&ran), ran.status.code()))
    }
}

/// The template made, `init` run with it and the template removed, then `origin` set.
async fn make_repository(
    folder: &CloneFolder,
    templates: &Path,
    address: &str,
    version: Option<Version>,
    within: Duration,
) -> Result<(), CloneError> {
    ensure_private_real_dir(templates).map_err(GitError::Io)?;
    let template = templates.join(Uuid::new_v4().simple().to_string());
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&template)
        .map_err(GitError::Io)?;
    let made = init_with(folder.path(), &template, templates, version, within).await;
    // Only `init` reads the template: it goes whatever `init` did.
    if std::fs::remove_dir_all(&template).is_err() {
        tracing::warn!("a clone's empty template folder could not be removed");
    }
    let names = made?;
    refuse_option_like(address)?;
    let dir = folder.path();
    let url = ["config", "remote.origin.url", address];
    step("origin-url", clone_command(dir, &names, None, &url), within).await?;
    let fetch = [
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/*",
    ];
    step(
        "origin-fetch",
        clone_command(dir, &names, None, &fetch),
        within,
    )
    .await
}

/// `init` with the switches by name that the configuration outside any repository calls for:
/// on a git that runs hooks from configuration (or one whose version could not be read),
/// the names read in the empty `template` with `templates` as the ceiling, so no
/// repository around it is read; a failed read is `HooksWouldRun`. Answers those names, which
/// the calls that set `origin` carry too.
async fn init_with(
    dir: &Path,
    template: &Path,
    templates: &Path,
    version: Option<Version>,
    within: Duration,
) -> Result<HooksOff, CloneError> {
    let names = if version.is_some_and(|version| version < HOOKS_FROM_CONFIGURATION) {
        HooksOff::default()
    } else {
        HooksOff::read_strictly_outside(template, templates)
            .await
            .map_err(|_| CloneError::HooksWouldRun)?
    };
    step("init", init_command(dir, template, &names)?, within).await?;
    Ok(names)
}

/// `init --quiet --template=<template>` in `dir`, which the cwd names: nothing can read as
/// an option, with the hooks `names` switched off. The one place `init` is built.
///
/// # Errors
///
/// `Io` (`InvalidInput`) for a template whose path is not text.
pub(super) fn init_command(
    dir: &Path,
    template: &Path,
    names: &HooksOff,
) -> Result<Command, GitError> {
    let Some(template) = template.to_str() else {
        return Err(GitError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the template's path is not text",
        )));
    };
    let argument = format!("--template={template}");
    Ok(clone_command(
        dir,
        names,
        None,
        &["init", "--quiet", &argument],
    ))
}

/// On a git that runs hooks from configuration (or one whose `version` could not be read):
/// the strict read, then `hook list` for each of [`CLONE_EVENTS`]; the switches.
async fn ask_about_hooks(dir: &Path, version: Option<Version>) -> Result<HooksOff, CloneError> {
    if version.is_some_and(|version| version < HOOKS_FROM_CONFIGURATION) {
        return Ok(HooksOff::default());
    }
    tracing::debug!(step = "hooks", "a clone's step");
    let hooks = HooksOff::read_strictly(dir)
        .await
        .map_err(|_| CloneError::HooksWouldRun)?;
    for event in CLONE_EVENTS {
        let cmd = clone_command(dir, &hooks, None, &["hook", "list", "-z", event]);
        if !no_hook_would_run_with(cmd).await {
            return Err(CloneError::HooksWouldRun);
        }
    }
    Ok(hooks)
}

/// The credential a call carries and the address it is for: the URL git uses for `origin`,
/// as `refuse_unless_the_address` has shown, so the keys of [`verify_host`] match it.
pub(super) struct Carried<'a> {
    pub(super) credential: &'a GitCredential,
    pub(super) address: &'a str,
}

/// The command of every call of the clone: the one builder with `hooks` and
/// [`NO_PLAIN_HTTP`], an inherited `GIT_ALLOW_PROTOCOL` (which would override it) removed;
/// with a credential `carried`, the settings that verify the host's certificate
/// ([`verify_host`]) and the helper's pair just before `args`, its variables by name from
/// `git_env`, `GIT_TRACE_REDACT=1`, `GIT_ALLOW_PROTOCOL=https` (and nothing else in that
/// list: a program the person's configuration names for `origin` is then never run with
/// the token, whatever `protocol.<name>.allow` says), and `GIT_CURL_VERBOSE`,
/// `GIT_TRACE_CURL` and `GIT_SSL_NO_VERIFY` removed. A call that carries none has no token
/// variable at all, and keeps the person's own setup of transports.
pub(super) fn clone_command(
    dir: &Path,
    hooks: &HooksOff,
    carried: Option<&Carried>,
    args: &[&str],
) -> Command {
    let verify = carried.map(|c| verify_host(c.address));
    let pair = carried.map(|c| helper_config(&c.credential.host));
    let all: Vec<&str> = NO_PLAIN_HTTP
        .iter()
        .copied()
        .chain(verify.iter().flatten().map(String::as_str))
        .chain(pair.iter().flatten().map(String::as_str))
        .chain(args.iter().copied())
        .collect();
    let mut cmd = isolated_command_with(dir, hooks, &all);
    cmd.env_remove("GIT_ALLOW_PROTOCOL");
    if let Some(carried) = carried {
        for (name, value) in git_env(Some(carried.credential)).values() {
            cmd.env(name, value);
        }
        cmd.env("GIT_ALLOW_PROTOCOL", "https")
            .env("GIT_TRACE_REDACT", "1")
            .env_remove("GIT_CURL_VERBOSE")
            .env_remove("GIT_TRACE_CURL")
            .env_remove(SSL_NO_VERIFY_VAR);
    }
    cmd
}

/// The branch `ls-remote --symref <remote> HEAD`'s `answer` names: the target of its first
/// `ref: ` line, under `refs/heads/`, at most `MAX_BRANCH_BYTES`, not starting with `-` or
/// `+`, with a `<oid>\tHEAD` line beside it; `None` otherwise.
pub(super) fn head_branch(answer: &str) -> Option<String> {
    let target = answer.lines().find_map(|line| line.strip_prefix("ref: "))?;
    let (target, symbol) = target.split_once('\t')?;
    let name = target.strip_prefix("refs/heads/")?;
    if symbol != "HEAD" || name.len() > MAX_BRANCH_BYTES || name.starts_with(['-', '+']) {
        return None;
    }
    let has_commit = answer.lines().any(|line| {
        line.split_once('\t')
            .is_some_and(|(oid, what)| what == "HEAD" && is_commit_id(oid))
    });
    has_commit.then(|| name.to_owned())
}

/// The clone, steps 1 to 6, for at most `within` in all: [`prepare_clone`]'s steps, then
/// `ls-remote --symref origin HEAD` and the fetch (with `credential`'s helper and variables,
/// when given), the default branch as `git clone` sets it, and the untrusted fill. What it
/// made stays: the caller takes it back.
///
/// # Errors
///
/// [`prepare_clone`]'s errors; `NoDefaultBranch` when the host's answer names no branch the
/// daemon takes; `Refused` or `Failed` when a call fails (a branch the fetch did not bring is
/// `Failed` with `the host's default branch was not fetched`); `HooksWouldRun` when the fill
/// finds a hook it cannot switch off; `AddressNotUsable` when a credential is given and git
/// does not name `address` itself for `origin` (or `address` holds `=`), and `AddressNotRead`
/// when git's question about it fails, each before any call carries the credential;
/// `TimedOut` when `within` passes first.
pub async fn clone_into(
    folder: &CloneFolder,
    templates: &Path,
    address: &str,
    credential: Option<&GitCredential>,
    within: Duration,
) -> Result<(), CloneError> {
    let steps = clone_steps(folder, templates, address, credential, within);
    match tokio::time::timeout(within, steps).await {
        Ok(Err(CloneError::Git(GitError::TimedOut))) | Err(_) => Err(CloneError::TimedOut),
        Ok(done) => done,
    }
}

/// Steps 1 to 6 of [`clone_into`], with no bound of their own on the whole.
async fn clone_steps(
    folder: &CloneFolder,
    templates: &Path,
    address: &str,
    credential: Option<&GitCredential>,
    within: Duration,
) -> Result<(), CloneError> {
    let hooks = prepare_clone(folder, templates, address, within).await?;
    // The token's text is known to the masker alone: a line git printed is kept only masked.
    let masker = credential.map(|c| {
        Masker::new(&AgentEnv::new(vec![(
            TOKEN_VAR.to_owned(),
            c.token.clone(),
        )]))
    });
    let dir = folder.path();
    // With a credential, git is asked (no credential, no network) for the URL it will use for
    // `origin`; no call carries the credential unless that is the address itself.
    if credential.is_some() {
        refuse_unless_the_address(dir, &hooks, address, within).await?;
    }
    let carried = credential.map(|credential| Carried {
        credential,
        address,
    });
    let name = reach_host(dir, &hooks, carried.as_ref(), masker.as_ref(), within).await?;
    set_default_branch(dir, &hooks, &name, within).await?;
    fill(dir).await
}

/// Whether `answer` (what `ls-remote --get-url origin` printed) is exactly `address` and
/// one line, and `address` holds no `=` (which `-c` would split a key at) and no control
/// byte (below 0x20, or 0x7f: a key holding one is read in no single way).
pub(super) fn names_the_address(answer: &[u8], address: &str) -> bool {
    !address.contains('=')
        && !address.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        && answer.strip_suffix(b"\n") == Some(address.as_bytes())
}

/// Asks git which URL it will use for `origin` (`ls-remote --get-url origin`, which reaches
/// no host; no call holds a credential) and refuses unless it is `address` itself. The
/// URL git names is compared and dropped: it is never put on a command line, logged or kept.
async fn refuse_unless_the_address(
    dir: &Path,
    hooks: &HooksOff,
    address: &str,
    within: Duration,
) -> Result<(), CloneError> {
    tracing::debug!(step = "get-url", "a clone's step");
    let ask = clone_command(dir, hooks, None, &["ls-remote", "--get-url", "origin"]);
    let ran = run(ask, within, None, ERROR_OUTPUT_MAX)
        .await
        .map_err(ran_error)?;
    if !ran.status.success() {
        Err(CloneError::AddressNotRead)
    } else if names_the_address(&ran.stdout, address) {
        Ok(())
    } else {
        Err(CloneError::AddressNotUsable)
    }
}

/// A failed call's error from what it printed, the token masked when one was given.
fn failed_masked(ran: &Ran, masker: Option<&Masker>) -> CloneError {
    let printed = stderr_of(ran);
    let shown = masker.map_or_else(|| printed.clone(), |masker| masker.mask(&printed));
    failed(&shown, ran.status.code())
}

/// Step 4: what `origin` names as its default branch, asked and checked, then the fetch.
/// The two calls that reach the host carry the credential; the check between them does not.
async fn reach_host(
    dir: &Path,
    hooks: &HooksOff,
    carried: Option<&Carried<'_>>,
    masker: Option<&Masker>,
    within: Duration,
) -> Result<String, CloneError> {
    tracing::debug!(step = "ls-remote", "a clone's step");
    let asked = clone_command(
        dir,
        hooks,
        carried,
        &["ls-remote", "--symref", "origin", "HEAD"],
    );
    let ran = run(asked, within, None, ERROR_OUTPUT_MAX)
        .await
        .map_err(ran_error)?;
    if !ran.status.success() {
        return Err(failed_masked(&ran, masker));
    }
    let name = head_branch(&stdout_of(&ran))
        .filter(|name| !branch_name_refused(name))
        .ok_or(CloneError::NoDefaultBranch)?;
    tracing::debug!(step = "check-ref-format", "a clone's step");
    let check = clone_command(dir, hooks, None, &["check-ref-format", "--branch", &name]);
    let checked = run(check, within, None, ERROR_OUTPUT_MAX)
        .await
        .map_err(ran_error)?;
    if !checked.status.success() {
        return Err(CloneError::NoDefaultBranch);
    }
    tracing::debug!(step = "fetch", "a clone's step");
    let fetch = clone_command(
        dir,
        hooks,
        carried,
        &["fetch", "--no-recurse-submodules", "origin"],
    );
    let fetched = run(fetch, within, None, OUTPUT_MAX)
        .await
        .map_err(ran_error)?;
    if !fetched.status.success() {
        return Err(failed_masked(&fetched, masker));
    }
    Ok(name)
}

/// Step 5: the default branch as `git clone` leaves it: the branch made from what the fetch
/// brought and tracking it, `origin/HEAD` pointing at that, and `HEAD` last. No call holds a
/// credential. A branch the fetch did not bring is a failure.
async fn set_default_branch(
    dir: &Path,
    hooks: &HooksOff,
    name: &str,
    within: Duration,
) -> Result<(), CloneError> {
    let tracking = format!("refs/remotes/origin/{name}");
    tracing::debug!(step = "show-ref", "a clone's step");
    let show = clone_command(
        dir,
        hooks,
        None,
        &["show-ref", "--verify", "--quiet", &tracking],
    );
    let shown = run(show, within, None, ERROR_OUTPUT_MAX)
        .await
        .map_err(ran_error)?;
    match shown.status.code() {
        Some(0) => {}
        // `show-ref --verify` answers 1 for a ref that is not there.
        Some(1) => {
            return Err(CloneError::Failed {
                line: "the host's default branch was not fetched".to_owned(),
                not_found: false,
            })
        }
        status => return Err(failed(&stderr_of(&shown), status)),
    }
    let branch = clone_command(dir, hooks, None, &["branch", "--track", name, &tracking]);
    step("branch", branch, within).await?;
    let remote_head = clone_command(
        dir,
        hooks,
        None,
        &["symbolic-ref", "refs/remotes/origin/HEAD", &tracking],
    );
    step("origin-head", remote_head, within).await?;
    let local = format!("refs/heads/{name}");
    let head = clone_command(dir, hooks, None, &["symbolic-ref", "HEAD", &local]);
    step("head", head, within).await
}

/// Step 6: git's version read again (never kept), then the untrusted fill: the files of
/// `HEAD` checked out with no hook that could run.
async fn fill(dir: &Path) -> Result<(), CloneError> {
    tracing::debug!(step = "fill", "a clone's step");
    let version = program_version()
        .await
        .map_err(ran_error)?
        .unwrap_or(HOOKS_FROM_CONFIGURATION);
    match fill_untrusted(dir, version).await {
        Ok(()) => Ok(()),
        Err(GitError::NotSafe) => Err(CloneError::HooksWouldRun),
        Err(GitError::TimedOut) => Err(CloneError::TimedOut),
        Err(GitError::Command { stderr }) => Err(failed(&stderr, None)),
        Err(e) => Err(ran_error(e)),
    }
}
