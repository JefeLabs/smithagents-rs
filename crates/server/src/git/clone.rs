//! A clone made as `git clone` would make it, in steps the daemon checks: the repository is
//! made first, from an empty template and with no credential, and asked from inside which
//! hooks its configuration defines before any call that holds a credential.

use std::os::unix::fs::DirBuilderExt;

use smithagents_core::text;
use uuid::Uuid;

use super::*;
use crate::paths::ensure_private_real_dir;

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

    /// Removes what the clone made, as a failed `init_repo` does: the topmost folder made,
    /// or everything in the folder that was there empty, never following a link out of it.
    pub async fn take_back(self) {
        take_back_init(&self.path, self.made.as_deref()).await;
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
}

impl std::fmt::Debug for CloneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CloneError::HooksWouldRun => "HooksWouldRun",
            CloneError::Refused => "Refused",
            CloneError::Failed { .. } => "Failed",
            CloneError::Git(_) => "Git",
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
    step(
        "origin-url",
        isolated_command_with(dir, &names, &url),
        within,
    )
    .await?;
    let fetch = [
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/*",
    ];
    step(
        "origin-fetch",
        isolated_command_with(dir, &names, &fetch),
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
    Ok(isolated_command_with(
        dir,
        names,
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
        let cmd = isolated_command_with(dir, &hooks, &["hook", "list", "-z", event]);
        if !no_hook_would_run_with(cmd).await {
            return Err(CloneError::HooksWouldRun);
        }
    }
    Ok(hooks)
}
