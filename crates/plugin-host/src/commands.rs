//! Command-line programs a built-in plugin depends on: finding them, checking
//! their version, installing one through mise when the user asks (mise
//! itself first, when none is found and SmithAgents has one for this kind
//! of machine), running one for the daemon's own code (with the secrets its
//! declaration names), and running a secrets provider's.
//!
//! The daemon runs these programs; a plugin never does. Each is found by its
//! bare name in a fixed list of absolute directories (never through a shell,
//! never relative to the working directory), unless a daemon flag overrides
//! it ([`CommandOverride`]): then the file the flag gives is run as given, or
//! the name it gives is looked up in its place. Each is run with
//! [`run_command`]: stdin closed, stderr discarded, a timeout, and only the
//! exit status in errors.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use smithagents_core::plugin::InstallItem;
use smithagents_plugin_protocol::{CommandDecl, MAX_PAGE_BYTES};

use crate::mise::{MiseInstallError, MiseInstaller, WriteReason, MISE_PLACE, MISE_VERSION};
use crate::secrets::{
    run_command, run_mise_use, Discard, FirstLine, MiseInstalls, OneLine, RunError, Secret, Stdout,
    COMMAND_TIMEOUT, GH_ENV_ALLOWLIST, PROVIDER_ENV_ALLOWLIST,
};

/// Where mise's own installation is explained: the page `mise_missing`
/// points to on a kind of machine SmithAgents has no mise for.
pub const MISE_INSTALL_URL: &str = "https://mise.jdx.dev";
/// The longest `mise use` may run.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// What every `--version` the host runs to check a command is given, over
/// the caller's variables ([`version_line`]). A command found through
/// mise's shims is mise itself, and a shim whose pinned version is not
/// installed begins an install when it is run, also with `--version`,
/// unless `MISE_NOT_FOUND_AUTO_INSTALL` is `false`. With these three, mise
/// installs nothing, writes nothing (its state goes to a path that cannot
/// exist) and asks the network nothing, and a shim still prints its
/// program's version. The first, `MISE_NOT_FOUND_AUTO_INSTALL=false`, every
/// program the host runs is given anyway ([`set_command_env`]), but an
/// install's own `mise use`, which must install; the other two are a
/// check's alone. An install's `mise use` is no check, and is given none of
/// them.
///
/// [`set_command_env`]: crate::secrets::set_command_env
pub(crate) const CHECK_ENV: [(&str, &str); 3] = [
    ("MISE_NOT_FOUND_AUTO_INSTALL", "false"),
    ("MISE_DISABLE_UPDATE_WARNING", "1"),
    ("MISE_STATE_DIR", "/dev/null/mise"),
];
/// What mise is given to install Node.js, first, for an `npm:` spec.
const NODE_SPEC: &str = "node@lts";
/// The oldest `node` that counts as Node.js being there.
const NODE_MIN: semver::Version = semver::Version::new(18, 0, 0);

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandState {
    /// Found at `path`. `version` is read only when the declaration sets a
    /// `min_version`, and is then at least that.
    Ready {
        path: PathBuf,
        version: Option<semver::Version>,
    },
    Missing {
        reason: MissingReason,
    },
    /// Found, but older than the declaration's `min_version`.
    TooOld {
        found: semver::Version,
    },
    /// Found at `path`, but a `min_version` is set and `<name> --version`
    /// printed no version (or failed), so it cannot be said to be new enough.
    /// A plugin reads it as needs_setup (could not read its version), except
    /// the command an agent provider's binding names, which its plugin reads
    /// as ready (that program's own state is unknown_version: usable, with a
    /// warning).
    UnknownVersion {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingReason {
    /// No executable of that name in the search path.
    NotFound,
}

/// Why [`CommandFinder::install`] did not install the command. Carries nothing
/// mise printed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    /// The declaration has no valid `install.mise` spec.
    #[error("the command has no mise package to install")]
    NoMiseSpec,
    /// No mise was found, and the installer has no release for this build's
    /// kind of machine.
    #[error(
        "mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); see {install_url}",
        std::env::consts::OS,
        std::env::consts::ARCH
    )]
    MiseMissing { install_url: String },
    /// `status` is mise's exit code; `None` when it could not be started or
    /// was ended by a signal.
    #[error("mise failed ({})", exit_text(.status))]
    Failed { status: Option<i32> },
    #[error("mise did not finish within 10 minutes")]
    Timeout,
    /// A daemon flag gives the command's file or name
    /// ([`CommandFinder::with_override`]), so an install would not change
    /// what runs. Names the flag, never the file.
    #[error("this daemon was started with {flag}, so it runs that file; an install would not change what runs")]
    Overridden { flag: String },
    /// No mise was found and it could not be installed: nothing was
    /// installed.
    #[error("{0}")]
    MiseInstall(MiseInstallError),
    /// `error` came after this install installed `installed` (mise,
    /// Node.js), which stay installed.
    #[error("{error}. Installed before it failed: {}.", said(.installed))]
    AfterInstalling {
        installed: Vec<InstallItem>,
        error: Box<InstallError>,
    },
    /// `mise use --global node@lts`, run first for an `npm:` spec, failed;
    /// `label` is the command's, which was not installed.
    #[error("mise could not install Node.js ({}), so {label} was not installed", exit_text(.status))]
    NodeFailed { label: String, status: Option<i32> },
    /// It did not finish within 10 minutes.
    #[error("mise could not install Node.js (it did not finish within 10 minutes), so {label} was not installed")]
    NodeTimeout { label: String },
}

fn exit_text(status: &Option<i32>) -> String {
    match status {
        Some(code) => format!("exit status {code}"),
        None => "no exit status".to_string(),
    }
}

/// `error` as it is when nothing was installed before it; else
/// `AfterInstalling`, naming what stays installed.
fn after_installing(installed: Vec<InstallItem>, error: InstallError) -> InstallError {
    if installed.is_empty() {
        error
    } else {
        InstallError::AfterInstalling {
            installed,
            error: Box::new(error),
        }
    }
}

/// What an install answers when no mise was found and the installer has no
/// release for this kind of machine; a plan answers it the same.
fn mise_missing() -> InstallError {
    InstallError::MiseMissing {
        install_url: MISE_INSTALL_URL.to_string(),
    }
}

/// Each item as a sentence names it, joined by `, `.
fn said(items: &[InstallItem]) -> String {
    items
        .iter()
        .map(InstallItem::said)
        .collect::<Vec<_>>()
        .join(", ")
}

/// What an install did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The command's state, checked again after it.
    pub state: CommandState,
    /// What it installed, in order: mise, Node.js, the command.
    pub installed: Vec<InstallItem>,
}

/// One run of a command by [`CommandFinder::run`],
/// [`CommandFinder::run_with_secrets`], [`CommandFinder::run_status`] or
/// [`CommandFinder::run_provider`]:
/// `<command> <args>` in `cwd`, with `env` added to the daemon's environment
/// (any `SMITHAGENTS_*` variable, the daemon's or one given here, is left
/// out), stopped after `timeout` on tokio's clock.
#[derive(Debug, Clone, Copy)]
pub struct CommandRun<'a> {
    /// Each one reaches the command as one argument, as it is (no shell). An
    /// argument that starts with `-` is read as an option, so a value that
    /// comes from a user must be joined to its option (`--title=<value>`)
    /// or follow `--`, never stand alone.
    pub args: &'a [String],
    /// The folder it runs in: an absolute path (a relative or empty one is
    /// refused with [`CommandRunError::NotStarted`] before anything starts,
    /// since it would depend on the daemon's own working directory). A
    /// command found through mise's shims picks its version from the mise
    /// configuration of this directory and its parents: when the command does
    /// not need a repository, prefer a neutral directory.
    pub cwd: &'a Path,
    /// What the daemon's code sets for this run: it wins over the daemon's
    /// own variables and over the secrets a manifest's `env` names, but not
    /// over the `MISE_NOT_FOUND_AUTO_INSTALL=false` every run is given last.
    pub env: &'a [(&'a str, &'a str)],
    pub timeout: Duration,
}

/// What a secrets provider's command answered when it exited 0, judged by
/// lines: its output (at most 64 KiB) is split at each `\n`, each line is
/// trimmed of ASCII white space (so a `\r` before the `\n` goes too, and a
/// no-break space stays), and empty lines are ignored. Nothing inside a line
/// is changed. `Debug` shows no value: `Value(Secret(..))`.
#[derive(Debug)]
pub enum ProviderAnswer {
    /// Exactly one line was left: the value.
    Value(Secret),
    /// No line was left: it printed nothing, or white space only.
    Nothing,
    /// Two lines or more were left.
    MoreThanOneLine,
    /// What it printed is not UTF-8, or holds a NUL: no value can be made
    /// of it without changing it (a NUL can reach no command as a variable).
    NotText,
}

/// Why [`CommandFinder::run`] has no answer. Carries nothing the command
/// printed: its messages are fixed sentences with an exit status at most.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandRunError {
    /// No usable executable of that name in the search path.
    #[error("the command is not installed")]
    NotFound,
    /// It could not be started (its directory is not absolute, or the
    /// system refused): nothing ran.
    #[error("the command could not be started")]
    NotStarted,
    /// It started, but its output could not be read or its end could not be
    /// awaited: whatever it does may have been done all the same.
    #[error("the command started, but its answer was lost")]
    OutputLost,
    #[error("the command did not finish in time")]
    Timeout,
    /// It printed more than the host reads of it: 64 KiB, 256 KiB for
    /// an action's command ([`CommandFinder::run_action`]) or 5 MiB for a
    /// page's ([`CommandFinder::run_page`]), of which nothing is kept.
    #[error("the command printed more than {}", format_output_limit(*limit))]
    TooMuchOutput { limit: u64 },
    /// `status` is its exit code; `None` when it was ended by a signal.
    #[error("the command failed ({})", exit_text(.status))]
    Failed { status: Option<i32> },
}

/// The most of an action's command's output the host reads.
const MAX_ACTION_OUTPUT_BYTES: u64 = 256 * 1024;

/// What an action's or a page's command left: its exit code (None: ended by a
/// signal) and at most 256 KiB (an action's) or 5 MiB (a page's) of its
/// standard output. A non-zero exit is not an error here. Its `Debug` shows
/// the code and the output's size, never the output.
#[derive(Clone, PartialEq, Eq)]
pub struct ActionOutput {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
}

impl std::fmt::Debug for ActionOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionOutput")
            .field("status", &self.status)
            .field("stdout_bytes", &self.stdout.len())
            .finish()
    }
}

/// [`CommandFinder::run_action`]'s reading: the output whole, up to
/// [`MAX_ACTION_OUTPUT_BYTES`], and every exit an answer.
struct WholeOutput;

impl Stdout for WholeOutput {
    type Answer = ActionOutput;
    const READ: bool = true;
    const MAX_BYTES: u64 = MAX_ACTION_OUTPUT_BYTES;

    fn answer(printed: Vec<u8>) -> ActionOutput {
        ActionOutput {
            status: Some(0),
            stdout: printed,
        }
    }

    fn ended(status: std::process::ExitStatus, printed: Vec<u8>) -> Result<ActionOutput, RunError> {
        Ok(ActionOutput {
            status: status.code(),
            stdout: printed,
        })
    }
}

/// [`CommandFinder::run_page`]'s reading: the output whole, up to
/// [`MAX_PAGE_BYTES`], and every exit an answer.
struct WholePage;

impl Stdout for WholePage {
    type Answer = ActionOutput;
    const READ: bool = true;
    const MAX_BYTES: u64 = MAX_PAGE_BYTES as u64;

    fn answer(printed: Vec<u8>) -> ActionOutput {
        WholeOutput::answer(printed)
    }

    fn ended(status: std::process::ExitStatus, printed: Vec<u8>) -> Result<ActionOutput, RunError> {
        WholeOutput::ended(status, printed)
    }
}

/// What a daemon flag says about one command. Its `Debug` prints no file
/// (`Path(..)`), so a finder or a config that holds one can never log it.
#[derive(Clone, PartialEq, Eq)]
pub enum OverrideTo {
    /// This file, as given: no lookup, and no check of who owns it or who
    /// can write it.
    Path(PathBuf),
    /// This name, looked up in place of the command's own.
    Name(String),
}

impl std::fmt::Debug for OverrideTo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OverrideTo::Path(_) => f.write_str("Path(..)"),
            OverrideTo::Name(name) => f.debug_tuple("Name").field(name).finish(),
        }
    }
}

/// A daemon flag's override of one command ([`CommandFinder::with_override`]):
/// the person who started the daemon chose what runs for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOverride {
    /// The flag that gave it (`--claude-bin`): an install's refusal names it.
    pub flag: String,
    pub to: OverrideTo,
}

impl CommandOverride {
    /// `None` when `value` is `command` itself (the flag's default); a value
    /// holding `/` is a file, made absolute against the working directory
    /// (`std::path::absolute`, kept as given if that fails); any other value
    /// is a name (lossy if not UTF-8).
    pub fn from_flag(flag: &str, value: &Path, command: &str) -> Option<CommandOverride> {
        let raw = value.as_os_str();
        if raw == command {
            return None;
        }
        let to = if raw.as_encoded_bytes().contains(&b'/') {
            OverrideTo::Path(std::path::absolute(value).unwrap_or_else(|_| value.to_path_buf()))
        } else {
            OverrideTo::Name(raw.to_string_lossy().into_owned())
        };
        Some(CommandOverride {
            flag: flag.to_owned(),
            to,
        })
    }
}

/// Finds commands in a fixed list of directories, each command unless an
/// override gives its file or another name ([`CommandFinder::with_override`]),
/// or it is never looked up ([`CommandFinder::never_looked_up`]).
/// The daemon uses [`CommandFinder::default`]; tests give their own
/// directories.
#[derive(Debug, Clone)]
pub struct CommandFinder {
    dirs: Vec<PathBuf>,
    /// By the command's name.
    overrides: BTreeMap<String, CommandOverride>,
    /// The commands found only through an override.
    never: BTreeSet<String>,
    /// SmithAgents-private mise root (`<SMITHAGENTS_HOME>/mise`).
    mise_home: Option<PathBuf>,
    /// Never warns of a folder it skips (the warning names the folder).
    quiet: bool,
}

impl Default for CommandFinder {
    /// `PATH`, then mise's shims directory, `/opt/homebrew/bin`,
    /// `/usr/local/bin` and `~/.local/bin`: the places a command the user
    /// installed is found even when the daemon was started without the
    /// shell's `PATH`.
    fn default() -> CommandFinder {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        CommandFinder::new(default_dirs(
            var("PATH"),
            var("HOME").map(PathBuf::from),
            var("MISE_DATA_DIR").map(PathBuf::from),
            var("XDG_DATA_HOME").map(PathBuf::from),
        ))
    }
}

/// The default search path, in order. mise keeps its shims in
/// `<data dir>/shims`, the data directory being `MISE_DATA_DIR`, else
/// `$XDG_DATA_HOME/mise`, else `~/.local/share/mise` (mise's documentation,
/// "Directories" and "Shims").
fn default_dirs(
    path: Option<OsString>,
    home: Option<PathBuf>,
    mise_data_dir: Option<PathBuf>,
    xdg_data_home: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let mise_data = mise_data_dir
        .or_else(|| xdg_data_home.map(|d| d.join("mise")))
        .or_else(|| home.as_ref().map(|h| h.join(".local/share/mise")));
    dirs.extend(mise_data.map(|d| d.join("shims")));
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.extend(home.map(|h| h.join(".local/bin")));
    dirs
}

impl CommandFinder {
    /// Searches `dirs` in order, with no override. Relative directories are
    /// dropped: they would depend on the daemon's working directory.
    pub fn new(dirs: Vec<PathBuf>) -> CommandFinder {
        let mut kept: Vec<PathBuf> = Vec::with_capacity(dirs.len());
        for dir in dirs {
            if dir.is_absolute() && !kept.contains(&dir) {
                kept.push(dir);
            }
        }
        CommandFinder {
            dirs: kept,
            overrides: BTreeMap::new(),
            never: BTreeSet::new(),
            mise_home: None,
            quiet: false,
        }
    }

    /// This finder, never warning of a folder it skips (the warning names
    /// the folder). The folder is still skipped.
    pub fn quiet(mut self) -> CommandFinder {
        self.quiet = true;
        self
    }

    /// Configures a SmithAgents-private mise root at `<home>/mise` and adds
    /// `<home>/mise/data/shims` ahead of any user `shims` directory so `mise`
    /// installs never touch `~/.config/mise` or `~/.local/share/mise`.
    pub fn with_mise_home(mut self, home: PathBuf) -> CommandFinder {
        if !home.is_absolute() {
            return self;
        }
        let mise_root = home.join("mise");
        let shims = mise_root.join("data").join("shims");
        if !self.dirs.contains(&shims) {
            let pos = self
                .dirs
                .iter()
                .position(|dir| dir.file_name() == Some(std::ffi::OsStr::new("shims")))
                .unwrap_or(self.dirs.len());
            self.dirs.insert(pos, shims);
        }
        self.mise_home = Some(mise_root);
        self
    }

    /// The configured SmithAgents-private mise root (`<home>/mise`), if any.
    pub fn mise_home(&self) -> Option<&Path> {
        self.mise_home.as_deref()
    }

    /// This finder, with `over` deciding what `command` is (replacing any
    /// override `command` had): [`Self::find`] answers it before the
    /// directories, and [`Self::install_with`] refuses to install `command`.
    pub fn with_override(mut self, command: &str, over: CommandOverride) -> CommandFinder {
        self.overrides.insert(command.to_owned(), over);
        self
    }

    /// The override of `command`, if a flag gave one.
    pub fn overridden(&self, command: &str) -> Option<&CommandOverride> {
        self.overrides.get(command)
    }

    /// This finder, with `command` never looked up in the directories:
    /// [`Self::find`] finds it only through an override, which still
    /// answers first ([`Self::with_override`]: a flag always wins). The
    /// daemon's guard for the programs a test must never run.
    pub fn never_looked_up(mut self, command: &str) -> CommandFinder {
        self.never.insert(command.to_owned());
        self
    }

    /// Whether [`Self::find`] looks `command` up in the directories when no
    /// override names it: false once [`Self::never_looked_up`] named it.
    pub fn looks_up(&self, command: &str) -> bool {
        !self.never.contains(command)
    }

    /// The directories searched, in order.
    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// The first `<dir>/<name>` that is a regular executable file not
    /// writable by others. `name` must be a bare command name as the manifest
    /// allows (so never a path). The path is returned as found, not with its
    /// links resolved: a shim decides what to run from the name it was
    /// called by.
    ///
    /// An override of `name` is answered first. Its file is `name`'s when
    /// it is (links followed) a regular file with an execute bit, whoever
    /// owns it and whoever can write it, and otherwise `name` is not found:
    /// the directories are never searched in its place. Its name is looked
    /// up in the directories as `name` would be, and must itself be a bare
    /// command name. Without an override, a name [`Self::never_looked_up`]
    /// gave is not found.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        if !CommandDecl::is_valid_name(name) {
            return None;
        }
        match self.overrides.get(name).map(|over| &over.to) {
            Some(OverrideTo::Path(path)) => is_executable_file(path).then(|| path.clone()),
            Some(OverrideTo::Name(other)) => self.look_up(other),
            None if self.never.contains(name) => None,
            None => self.look_up(name),
        }
    }

    /// The first `<dir>/<name>` the trust rule keeps; `None` when `name` is
    /// not a bare command name.
    fn look_up(&self, name: &str) -> Option<PathBuf> {
        if !CommandDecl::is_valid_name(name) {
            return None;
        }
        for dir in &self.dirs {
            if is_trusted_dir(dir) {
                let path = dir.join(name);
                if is_trusted_executable(&path) {
                    return Some(path);
                }
            } else if !self.quiet {
                warn_if_group_writable_dir(dir, name);
            }
        }
        None
    }

    /// Whether the command is there and, when the declaration sets a
    /// `min_version`, new enough: compared with the first version in the first
    /// line `<name> --version` prints. Without a `min_version` the command is
    /// not run. [`Self::check_with`] with no variables.
    pub async fn check(&self, decl: &CommandDecl) -> CommandState {
        self.check_with(decl, &[]).await
    }

    /// [`Self::check`], with `env` given to `<command> --version` as the
    /// caller's variables (a `SMITHAGENTS_*` name among them is left out, as
    /// always). Every other name is passed as given, a reserved one (`PATH`,
    /// `HOME`, `LD_*`, `DYLD_*`) too, so a caller passes only variables the
    /// manifest's rule has already checked (an agent provider's `fixed_env`).
    ///
    /// A check never makes mise install: the command may be a mise shim,
    /// which begins an install of its pinned version when that version is
    /// missing, also when it is only asked for its version. So
    /// `<command> --version` is also given `MISE_NOT_FOUND_AUTO_INSTALL=false`,
    /// `MISE_DISABLE_UPDATE_WARNING=1` and `MISE_STATE_DIR=/dev/null/mise`
    /// ([`CHECK_ENV`]), which a caller's variable of the same name does not
    /// replace: mise then installs nothing, writes nothing and asks the
    /// network nothing, and the shim still prints the version.
    pub async fn check_with(&self, decl: &CommandDecl, env: &[(&str, &str)]) -> CommandState {
        let Some(path) = self.find(&decl.name) else {
            return CommandState::Missing {
                reason: MissingReason::NotFound,
            };
        };
        let Some(min) = &decl.min_version else {
            return CommandState::Ready {
                path,
                version: None,
            };
        };
        // Never given the command's secrets: its version is read without
        // them, with the caller's variables only.
        let line = version_line(&path, env).await;
        match line.as_deref().and_then(first_version) {
            None => CommandState::UnknownVersion { path },
            Some(found) if found < *min => CommandState::TooOld { found },
            Some(found) => CommandState::Ready {
                path,
                version: Some(found),
            },
        }
    }

    /// Runs `mise use --global <spec>` for the declaration's `install.mise`
    /// spec (installing the command and adding it to the user's global mise
    /// configuration: the command is then in mise's shims folder, which the
    /// default finder searches, and on the user's `PATH` only where the user
    /// activated mise or put that folder there), then checks the
    /// command again. mise's output is discarded; it may run for 10 minutes.
    /// Neither mise nor the check is given the command's secrets. Run only
    /// when the user asks for it. [`Self::install_with`] with no variables.
    pub async fn install(&self, decl: &CommandDecl) -> Result<CommandState, InstallError> {
        self.install_with(decl, &[]).await
    }

    /// [`Self::install`], refused with [`InstallError::Overridden`] (after
    /// [`InstallError::NoMiseSpec`], before mise is looked for) when an
    /// override names the command; `env` reaches only the check after the
    /// install (as [`Self::check_with`] gives it), never mise.
    /// [`Self::install_all`] with [`MiseInstaller::none`], which installs no
    /// mise (a missing one is `MiseMissing`), and its `state` only.
    pub async fn install_with(
        &self,
        decl: &CommandDecl,
        env: &[(&str, &str)],
    ) -> Result<CommandState, InstallError> {
        self.install_all(decl, env, &MiseInstaller::none())
            .await
            .map(|done| done.state)
    }

    /// Installs `decl`: `NoMiseSpec`, then `Overridden`, as
    /// [`Self::install_with`] refuses; then mise when `find("mise")` finds
    /// none, with `mise` (`MiseMissing` when it has no release for this
    /// machine, `MiseInstall` when it fails; on `MiseInstall(Write(NotOurs))`
    /// it looks mise up again and goes on with the one it now finds,
    /// installing nothing, else answers that error); then, for a spec that
    /// is `npm:` and something after it, `mise use --global node@lts` unless
    /// a `node` of 18.0.0 or newer is found (run as the next step is;
    /// `NodeFailed`, `NodeTimeout`), so that the program can run; then `mise
    /// use --global <spec>` with the found or installed mise (10 minutes,
    /// output discarded, no variable of `env`); then `check_with(decl, env)`. A
    /// failure after mise or Node.js was installed is `AfterInstalling`,
    /// which names them: they stay. Run only when a person asks.
    pub async fn install_all(
        &self,
        decl: &CommandDecl,
        env: &[(&str, &str)],
        mise: &MiseInstaller,
    ) -> Result<Installed, InstallError> {
        let spec = self.spec_to_install(decl)?;
        let mut installed = Vec::new();
        let program = match self.find("mise") {
            Some(found) => found,
            None => match mise.install().await {
                Ok(placed) => {
                    installed.push(InstallItem::mise(MISE_VERSION, MISE_PLACE));
                    placed
                }
                Err(MiseInstallError::NoRelease) => return Err(mise_missing()),
                // Something named mise was there, or appeared before the
                // link: another daemon of the same user may have placed
                // its own verified mise meanwhile.
                Err(e @ MiseInstallError::Write(WriteReason::NotOurs)) => {
                    self.find("mise").ok_or(InstallError::MiseInstall(e))?
                }
                Err(e) => return Err(InstallError::MiseInstall(e)),
            },
        };
        // The program an `npm:` package installs runs on `node`, which
        // mise's shims supply once Node.js is in the global configuration.
        if self.node_needed(spec).await {
            if let Err(failed) =
                mise_use(&program, NODE_SPEC, "node", self.mise_home.as_deref()).await
            {
                let label = decl.label.clone();
                let error = match failed {
                    UseFailed::Status(status) => InstallError::NodeFailed { label, status },
                    UseFailed::Timeout => InstallError::NodeTimeout { label },
                };
                return Err(after_installing(installed, error));
            }
            installed.push(InstallItem::node(NODE_SPEC));
        }
        if let Err(failed) = mise_use(&program, spec, "command", self.mise_home.as_deref()).await {
            let error = match failed {
                UseFailed::Status(status) => InstallError::Failed { status },
                UseFailed::Timeout => InstallError::Timeout,
            };
            return Err(after_installing(installed, error));
        }
        installed.push(InstallItem::command(&decl.label, spec));
        Ok(Installed {
            state: self.check_with(decl, env).await,
            installed,
        })
    }

    /// What `install_all(decl, _, mise)` would install now, in order, with its
    /// refusals before mise (`NoMiseSpec`, `Overridden`, `MiseMissing`) and,
    /// where mise would be installed, the destination's
    /// ([`MiseInstaller::check_destination`]: every refusal the install
    /// would answer before it asks the network, `MiseInstall(Write(..))`):
    /// mise when none is found, Node.js for an `npm:` spec when none new
    /// enough is found, and always the command. Runs nothing but `node
    /// --version`; reads the home's metadata; downloads and writes nothing.
    ///
    /// Each answer is the install's own decision, asked of the same lookups
    /// now: [`Self::install_all`] asks them again when it runs, so another
    /// install in between can change what it does. The install looks mise
    /// up again after `Write(NotOurs)`; the plan's lookup came first, so for
    /// it "none found, and something named mise is there" is that refusal.
    pub async fn install_plan(
        &self,
        decl: &CommandDecl,
        mise: &MiseInstaller,
    ) -> Result<Vec<InstallItem>, InstallError> {
        let spec = self.spec_to_install(decl)?;
        let mut plan = Vec::new();
        if self.find("mise").is_none() {
            // The installer's own first step: no release, no install.
            if mise.release().is_none() {
                return Err(mise_missing());
            }
            mise.check_destination()
                .map_err(InstallError::MiseInstall)?;
            plan.push(InstallItem::mise(MISE_VERSION, MISE_PLACE));
        }
        if self.node_needed(spec).await {
            plan.push(InstallItem::node(NODE_SPEC));
        }
        plan.push(InstallItem::command(&decl.label, spec));
        Ok(plan)
    }

    /// The declaration's `install.mise` spec, refused as every install
    /// refuses before it looks for mise: `NoMiseSpec` without a valid one,
    /// then `Overridden` when a daemon flag gives the command.
    fn spec_to_install<'a>(&self, decl: &'a CommandDecl) -> Result<&'a String, InstallError> {
        let spec = decl
            .install
            .get("mise")
            .filter(|spec| CommandDecl::is_valid_spec(spec))
            .ok_or(InstallError::NoMiseSpec)?;
        if let Some(over) = self.overridden(&decl.name) {
            return Err(InstallError::Overridden {
                flag: over.flag.clone(),
            });
        }
        Ok(spec)
    }

    /// Whether `spec` is an `npm:` package ([`needs_node`]) and Node.js is not
    /// there ([`Self::node_is_there`]): the one rule by which an install
    /// installs Node.js first, and a plan says it would. `node` is looked up
    /// (and its version read) only for such a spec.
    async fn node_needed(&self, spec: &str) -> bool {
        needs_node(spec) && !self.node_is_there().await
    }

    /// Whether Node.js is there for a program an `npm:` spec installs: a
    /// `node` the lookup finds whose first version, read as a check reads
    /// one ([`version_line`], with none of the caller's variables), is at
    /// least [`NODE_MIN`]. One whose version cannot be read is not there.
    async fn node_is_there(&self) -> bool {
        let Some(node) = self.find("node") else {
            return false;
        };
        version_line(&node, &[])
            .await
            .as_deref()
            .and_then(first_version)
            .is_some_and(|found| found >= NODE_MIN)
    }

    /// Runs `<name> <args>` in `run.cwd` (absolute; see [`CommandRun`]) as
    /// [`run_command`] runs every command, with `run.env` added; the answer
    /// is the first line it printed, trimmed (`None` when that is empty).
    /// `name` is found as [`CommandFinder::find`] finds it. The caller decides
    /// which commands may run: the daemon allows only those a built-in plugin
    /// declares.
    pub async fn run(
        &self,
        name: &str,
        run: CommandRun<'_>,
    ) -> Result<Option<String>, CommandRunError> {
        self.run_with_secrets(name, run, &[]).await
    }

    /// [`Self::run`], with `secrets` as the declared layer: each a variable
    /// and its secret (the variables a manifest's `env` names, as
    /// [`SecretSource::command_env`](crate::SecretSource::command_env) gives
    /// them). A secret reaches the command as a variable only, never as an
    /// argument. A variable of the daemon's of the same name is replaced;
    /// one `run.env` sets wins; a `SMITHAGENTS_*` name is left out.
    pub async fn run_with_secrets(
        &self,
        name: &str,
        run: CommandRun<'_>,
        secrets: &[(String, Secret)],
    ) -> Result<Option<String>, CommandRunError> {
        self.run_reading(name, run, secrets, extra_allowlist_for(name), FirstLine)
            .await
    }

    /// [`Self::run_with_secrets`] for its exit status alone: neither its
    /// standard output nor its standard error is read (both go to
    /// `/dev/null`, so nothing it prints is ever in memory, and printing
    /// more than 64 KiB is no error). `Ok` when it exits 0; otherwise the
    /// error says only which way it failed.
    pub async fn run_status(
        &self,
        name: &str,
        run: CommandRun<'_>,
        secrets: &[(String, Secret)],
    ) -> Result<(), CommandRunError> {
        self.run_reading(name, run, secrets, extra_allowlist_for(name), Discard)
            .await
    }

    /// A secrets provider's command: as [`Self::run_with_secrets`], but its
    /// answer is read whole (at most 64 KiB) and judged by lines (see
    /// [`ProviderAnswer`]). Reading waits for the END of its standard
    /// output, not for the command's exit: a background process it leaves
    /// holding the pipe keeps the answer waiting, so an exit 0 becomes
    /// `Timeout` at `run.timeout`, and the command's process group is then
    /// killed (that process with it only if it stayed in the group). It has
    /// no standard input to prompt on, and what it prints on its standard
    /// error is never read. The error says only
    /// which way it failed: `NotFound`, `NotStarted` (also a relative
    /// `run.cwd`), `OutputLost`, `Timeout`, `TooMuchOutput` (more than
    /// 64 KiB, of which nothing is kept), or `Failed` with its exit code
    /// (`None` when a signal ended it).
    pub async fn run_provider(
        &self,
        name: &str,
        run: CommandRun<'_>,
        secrets: &[(String, Secret)],
    ) -> Result<ProviderAnswer, CommandRunError> {
        self.run_reading(name, run, secrets, PROVIDER_ENV_ALLOWLIST, OneLine)
            .await
    }

    /// `name` found and run in `run.cwd` with both layers, its output read
    /// as `stdout` says.
    async fn run_reading<S: Stdout>(
        &self,
        name: &str,
        run: CommandRun<'_>,
        secrets: &[(String, Secret)],
        extra_allowlist: &[&str],
        stdout: S,
    ) -> Result<S::Answer, CommandRunError> {
        let path = self.find(name).ok_or(CommandRunError::NotFound)?;
        if !run.cwd.is_absolute() {
            // `name` is a bare command name now. The directory is not logged.
            tracing::warn!(command = %name, "a command was asked to run in a relative directory");
            return Err(CommandRunError::NotStarted);
        }
        let mut cmd = tokio::process::Command::new(&path);
        cmd.args(run.args).current_dir(run.cwd);
        // `secrets` is the declared layer and `run.env` the command's own:
        // `set_command_env` leaves out any `SMITHAGENTS_*` name in either, as
        // it does the daemon's.
        run_command(
            cmd,
            secrets,
            run.env,
            extra_allowlist,
            run.timeout,
            stdout,
            MiseInstalls::Never,
        )
        .await
        .map_err(|e| run_error(e, Some(name)))
    }

    /// `<name> <args>` found as [`CommandFinder::find`] finds it (`NotFound`
    /// otherwise) and run from `/` for at most 10 s, as [`run_command`] runs
    /// every command: its first line, trimmed, as a secret (`None` when it
    /// printed nothing).
    pub async fn secret(
        &self,
        name: &str,
        args: &[String],
    ) -> Result<Option<Secret>, CommandRunError> {
        let path = self.find(name).ok_or(CommandRunError::NotFound)?;
        match run_command(
            command_at(&path, args),
            &[],
            &[],
            PROVIDER_ENV_ALLOWLIST,
            COMMAND_TIMEOUT,
            FirstLine,
            MiseInstalls::Never,
        )
        .await
        {
            Ok(line) => Ok(line.map(Secret::new)),
            Err(e) => Err(run_error(e, Some(name))),
        }
    }

    /// As [`Self::run_with_secrets`] runs a command, but its output is kept
    /// up to 256 KiB (more is `TooMuchOutput`, whose own sentence says
    /// 64 KiB, and the group is killed) and every exit is an answer. Each of
    /// `secrets`' values of 8 bytes or more that it printed is `[secret]` in
    /// the output it answers ([`mask_secrets`](crate::mask_secrets)), so
    /// what it printed of a secret it was given goes no further than this
    /// call.
    pub async fn run_action(
        &self,
        name: &str,
        run: CommandRun<'_>,
        secrets: &[(String, Secret)],
    ) -> Result<ActionOutput, CommandRunError> {
        let mut output = self
            .run_reading(name, run, secrets, extra_allowlist_for(name), WholeOutput)
            .await?;
        output.stdout = crate::services::mask_secrets(&output.stdout, secrets);
        Ok(output)
    }

    /// As [`Self::run_action`] runs a command, but its output is kept up to
    /// 5 MiB ([`MAX_PAGE_BYTES`]; one byte more is `TooMuchOutput`, whose own
    /// sentence says 64 KiB, and the group is killed) and every exit is an
    /// answer. Each of `secrets`' values of 8 bytes or more that it printed
    /// is `[secret]` in the output it answers. A resource's page is what
    /// this runs.
    pub async fn run_page(
        &self,
        name: &str,
        run: CommandRun<'_>,
        secrets: &[(String, Secret)],
    ) -> Result<ActionOutput, CommandRunError> {
        let mut output = self
            .run_reading(name, run, secrets, extra_allowlist_for(name), WholePage)
            .await?;
        output.stdout = crate::services::mask_secrets(&output.stdout, secrets);
        Ok(output)
    }
}

/// Extra ambient environment variables permitted for built-in CLI commands
/// beyond the universal OS/TLS/proxy/IPC baseline.
fn extra_allowlist_for(name: &str) -> &'static [&'static str] {
    match name {
        "gh" => GH_ENV_ALLOWLIST,
        _ => &[],
    }
}

/// What a failed run is to the caller of [`CommandFinder::run`],
/// [`CommandFinder::secret`] and [`secret_from_argv`](crate::secret_from_argv).
/// A start that failed and an answer that was lost are logged with the
/// error's kind only (the system's message may name paths), and with
/// `command` when it is a bare command name: a `secrets.toml` command is the
/// file's text, which is never logged.
pub(crate) fn run_error(err: RunError, command: Option<&str>) -> CommandRunError {
    let command = command.map(tracing::field::display);
    match err {
        RunError::Status(status) => CommandRunError::Failed {
            status: status.code(),
        },
        RunError::Spawn(e) => {
            tracing::warn!(command, kind = ?e.kind(), "a command could not be started");
            CommandRunError::NotStarted
        }
        RunError::Lost(e) => {
            tracing::warn!(command, kind = ?e.kind(), "a command's answer was lost after it started");
            CommandRunError::OutputLost
        }
        RunError::Timeout => CommandRunError::Timeout,
        RunError::TooMuchOutput { limit } => CommandRunError::TooMuchOutput { limit },
    }
}

/// Formats an output byte cap as `"64 KiB"`, `"256 KiB"`, `"5 MiB"`, or `<n> B`.
fn format_output_limit(limit: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    const KIB: u64 = 1024;
    if limit >= MIB && limit.is_multiple_of(MIB) {
        format!("{} MiB", limit / MIB)
    } else if limit >= KIB && limit.is_multiple_of(KIB) {
        format!("{} KiB", limit / KIB)
    } else {
        format!("{limit} B")
    }
}

/// Whether the command is installed; see [`CommandFinder::find`].
pub fn find_command(name: &str) -> Option<PathBuf> {
    CommandFinder::default().find(name)
}

/// See [`CommandFinder::check`].
pub async fn check_command(decl: &CommandDecl) -> CommandState {
    CommandFinder::default().check(decl).await
}

/// See [`CommandFinder::install`].
pub async fn install_command(decl: &CommandDecl) -> Result<CommandState, InstallError> {
    CommandFinder::default().install(decl).await
}

/// `path` with `args`, run from the file system root: a command (mise above
/// all, which reads the configuration files of the directory it runs in)
/// must not depend on whichever directory the daemon was started from.
pub(crate) fn command_at(path: &Path, args: &[String]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(path);
    cmd.args(args);
    #[cfg(unix)]
    cmd.current_dir("/");
    cmd
}

/// Whether `spec` is an npm package, whose program runs on `node`: `npm:`
/// and something after it (`npm:` alone names no package).
fn needs_node(spec: &str) -> bool {
    spec.strip_prefix("npm:")
        .is_some_and(|package| !package.is_empty())
}

/// Why [`mise_use`] did not install.
enum UseFailed {
    /// mise's exit code; `None` when it could not be started or followed,
    /// was ended by a signal, or printed more than 64 KiB.
    Status(Option<i32>),
    /// It did not finish within 10 minutes.
    Timeout,
}

const MAX_MISE_STDERR_LOG_CHARS: usize = 512;

fn prepare_mise_dirs(root: &Path) -> std::io::Result<Vec<(&'static str, String)>> {
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let subdirs = [
        ("MISE_DATA_DIR", root.join("data")),
        ("MISE_CONFIG_DIR", root.join("config")),
        ("MISE_CACHE_DIR", root.join("cache")),
        ("MISE_STATE_DIR", root.join("state")),
    ];
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(root)?;
    #[cfg(unix)]
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    let mut vars = Vec::with_capacity(subdirs.len() + 1);
    for (var, dir) in &subdirs {
        builder.create(dir)?;
        #[cfg(unix)]
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        vars.push((*var, dir.to_string_lossy().into_owned()));
    }
    vars.push((
        "MISE_GLOBAL_CONFIG_FILE",
        root.join("config")
            .join("config.toml")
            .to_string_lossy()
            .into_owned(),
    ));
    Ok(vars)
}

fn log_mise_use_stderr(step: &'static str, status: Option<i32>, tail: &[u8]) {
    if tail.is_empty() {
        return;
    }
    let raw = String::from_utf8_lossy(tail);
    let recent = match raw.char_indices().rev().nth(MAX_MISE_STDERR_LOG_CHARS) {
        Some((idx, _)) => &raw[idx..],
        None => &raw,
    };
    let sanitized = smithagents_plugin_protocol::text::line(recent, MAX_MISE_STDERR_LOG_CHARS);
    if !sanitized.is_empty() {
        tracing::warn!(step = %step, status = ?status, stderr = %sanitized, "mise use failed");
    }
}

/// `<mise> use --global <spec>`, the one place an install runs it: from `/`,
/// for at most 10 minutes, draining stdout (discarded) and a bounded stderr
/// tail concurrently for sanitized failure diagnostics. When `mise_home` is
/// configured, isolates mise into `<mise_home>/{data,config,cache,state}`
/// (`0o700`) via `MISE_*` overrides rather than mutating `~/.config/mise`.
async fn mise_use(
    program: &Path,
    spec: &str,
    step: &'static str,
    mise_home: Option<&Path>,
) -> Result<(), UseFailed> {
    let args = ["use".to_string(), "--global".to_string(), spec.to_string()];
    let owned = match mise_home {
        Some(root) => match prepare_mise_dirs(root) {
            Ok(vars) => vars,
            Err(e) => {
                tracing::warn!(step = %step, kind = ?e.kind(), "mise directories could not be created");
                return Err(UseFailed::Status(None));
            }
        },
        None => Vec::new(),
    };
    let own: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    match run_mise_use(command_at(program, &args), &own, INSTALL_TIMEOUT).await {
        Ok(()) => Ok(()),
        Err((RunError::Status(status), tail)) => {
            log_mise_use_stderr(step, status.code(), &tail);
            Err(UseFailed::Status(status.code()))
        }
        Err((RunError::Spawn(e) | RunError::Lost(e), _)) => {
            // The kind only: the system's message may name paths.
            tracing::warn!(step = %step, kind = ?e.kind(), "mise could not be started or followed");
            Err(UseFailed::Status(None))
        }
        Err((RunError::Timeout, _)) => Err(UseFailed::Timeout),
        Err((RunError::TooMuchOutput { .. }, _)) => Err(UseFailed::Status(None)),
    }
}

/// `<path> --version` as every check runs it, the one place each goes
/// through: from `/`, for at most 10 s, with no secret, given `env` and then
/// [`CHECK_ENV`], which wins over a variable of `env` of the same name. The
/// first line it printed, trimmed; `None` when it printed none or failed.
async fn version_line(path: &Path, env: &[(&str, &str)]) -> Option<String> {
    let args = ["--version".to_string()];
    let own: Vec<(&str, &str)> = env.iter().copied().chain(CHECK_ENV).collect();
    run_command(
        command_at(path, &args),
        &[],
        &own,
        &[],
        COMMAND_TIMEOUT,
        FirstLine,
        MiseInstalls::Never,
    )
    .await
    .ok()
    .flatten()
}

/// `<path> --version` as every check runs it ([`version_line`], with none of
/// the caller's variables): `None` when it failed or printed nothing, else
/// the first version of its first line, if there is one.
pub async fn version_of_file(path: &Path) -> Option<Option<semver::Version>> {
    let line = version_line(path, &[]).await?;
    Some(first_version(&line))
}

// What the daemon runs must not be something another user could have put
// there: a search directory, and every directory on its way from `/`, must
// belong to the current user or root and be writable by neither its group
// nor others, and so must an executable. One case more, for both: one its
// group can write is kept when the current user, who is not root, owns it
// and that group is a group whose id is the user's id (taken as the user's
// private group, as a Linux with private groups gives), where an npm that
// ran under a umask of 002 leaves its programs so. Only the id is compared,
// never who is in the group. A group with another id, such as macOS's
// `staff`, which every account of the Mac is in, never counts, and the log
// names a folder skipped for it ([`warn_if_group_writable_dir`]). One case
// more for a folder only, on macOS: root's or the user's, writable by
// `wheel` or `admin` ([`is_admin_group`]), whose members can act as root
// already; so Homebrew's `/opt/homebrew/bin`, `/usr/local/bin`, its
// `Cellar` and `Caskroom`, and `/Applications` (all `0775` in `admin`) pass.
// Unix only: other platforms have no such permission bits here.

/// Maximum number of symlink hops resolved while validating directory ancestors
/// or executable targets.
#[cfg(unix)]
const MAX_SYMLINK_HOPS: u8 = 16;

/// A search directory to use, or one on the way to it or to a link's target.
/// Owned by root or the current user and not writable by group or others, or
/// owned by the non-root current user in a private group (`group == my_group == me`),
/// or owned by root or the current user and writable only by a group whose
/// members can already act as root ([`is_admin_group`]).
#[cfg(unix)]
fn dir_mode_ok(mode: u32, owner: u32, group: u32, me: u32, my_group: u32) -> bool {
    let plain = (owner == 0 || owner == me) && mode & 0o022 == 0;
    let private_group =
        me != 0 && owner == me && mode & 0o002 == 0 && group == my_group && my_group == me;
    let admins = (owner == 0 || owner == me) && mode & 0o002 == 0 && is_admin_group(group);
    plain || private_group || admins
}

/// On macOS, `wheel` (gid 0) and `admin` (gid 80): a member of `admin` may run
/// anything as root through `sudo`, so that group's write on a folder lets
/// nobody change what the daemon runs who could not already. Homebrew's
/// folders (`/opt/homebrew/bin`, its `Cellar` and `Caskroom`, `/usr/local/bin`)
/// and `/Applications` are `0775` in `admin`. Elsewhere no group counts: on
/// Linux a group named so grants nothing by itself.
#[cfg(unix)]
fn is_admin_group(group: u32) -> bool {
    cfg!(target_os = "macos") && (group == 0 || group == 80)
}

/// An executable to run: owned by root or the current user, executable, and
/// writable by neither its group nor others. One its group can write is kept
/// only when the current user owns it and is not root, others cannot write
/// it, and its group (`group`) is the user's own effective group (`my_group`)
/// and a group whose id is the user's id (taken as the user's private group:
/// the id is compared, never who is in the group). A group-writable file of
/// root's, also for a daemon that runs as root, or one in a group with
/// another id (macOS's `staff`), is refused: any member of that group could
/// change what the daemon runs. This is the rule of every command looked up
/// here.
#[cfg(unix)]
fn exe_mode_ok(mode: u32, owner: u32, me: u32, group: u32, my_group: u32) -> bool {
    let plain = (owner == 0 || owner == me) && mode & 0o111 != 0 && mode & 0o022 == 0;
    plain
        || (me != 0
            && owner == me
            && mode & 0o111 != 0
            && mode & 0o002 == 0
            && group == my_group
            && my_group == me)
}

#[cfg(unix)]
pub(crate) fn effective_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[cfg(unix)]
fn effective_gid() -> u32 {
    rustix::process::getegid().as_raw()
}

#[cfg(unix)]
fn sticky_root_ancestor_ok(
    cur: &Path,
    next: Option<&std::path::Component<'_>>,
    owner: u32,
    mode: u32,
    me: u32,
) -> bool {
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;
    if owner != 0 || mode & 0o1000 == 0 {
        return false;
    }
    let Some(Component::Normal(child)) = next else {
        return false;
    };
    std::fs::symlink_metadata(cur.join(child)).is_ok_and(|meta| meta.uid() == 0 || meta.uid() == me)
}

#[cfg(unix)]
fn trusted_ancestors(path: &Path, me: u32, my_group: u32) -> bool {
    trusted_ancestors_hops(path, me, my_group, MAX_SYMLINK_HOPS)
}

#[cfg(unix)]
fn trusted_ancestors_hops(path: &Path, me: u32, my_group: u32, hops: u8) -> bool {
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;

    if !path.is_absolute() {
        return false;
    }
    let components: Vec<Component<'_>> = path
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let mut cur = PathBuf::new();
    for (idx, comp) in components.iter().enumerate() {
        cur.push(comp.as_os_str());
        let is_root = idx == 0 && matches!(comp, Component::RootDir);
        let Ok(meta) = std::fs::symlink_metadata(&cur) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            if (meta.uid() != 0 && meta.uid() != me) || hops == 0 {
                return false;
            }
            let Ok(target) = std::fs::read_link(&cur) else {
                return false;
            };
            let mut next_path = if target.is_absolute() {
                target
            } else {
                let Some(parent) = cur.parent() else {
                    return false;
                };
                parent.join(target)
            };
            for rest in &components[idx + 1..] {
                next_path.push(rest.as_os_str());
            }
            return trusted_ancestors_hops(&next_path, me, my_group, hops - 1);
        }
        if !meta.is_dir() {
            return false;
        }
        if is_root {
            continue;
        }
        let dir_ok = dir_mode_ok(meta.mode(), meta.uid(), meta.gid(), me, my_group)
            || sticky_root_ancestor_ok(&cur, components.get(idx + 1), meta.uid(), meta.mode(), me);
        if !dir_ok {
            return false;
        }
    }
    !cur.as_os_str().is_empty()
}

#[cfg(unix)]
fn is_trusted_dir(dir: &Path) -> bool {
    let (me, my_group) = (effective_uid(), effective_gid());
    if !trusted_ancestors(dir, me, my_group) {
        return false;
    }
    std::fs::canonicalize(dir).is_ok_and(|real| trusted_ancestors(&real, me, my_group))
}

#[cfg(unix)]
fn warn_if_group_writable_dir(dir: &Path, name: &str) {
    use std::os::unix::fs::MetadataExt;
    let (me, my_group) = (effective_uid(), effective_gid());
    let Ok(meta) = std::fs::metadata(dir) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let (mode, owner, group) = (meta.mode(), meta.uid(), meta.gid());
    if mode & 0o002 == 0
        && mode & 0o020 != 0
        && (owner == 0 || owner == me)
        && !dir_mode_ok(mode, owner, group, me, my_group)
        && is_executable_file(&dir.join(name))
    {
        tracing::warn!(
            command = %name,
            dir = %dir.display(),
            "found in a group-writable directory; tighten permissions with chmod g-w"
        );
    }
}

#[cfg(not(unix))]
fn warn_if_group_writable_dir(_dir: &Path, _name: &str) {}

#[cfg(unix)]
fn is_trusted_executable(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (me, my_group) = (effective_uid(), effective_gid());
    let mut cur = path.to_path_buf();
    let mut hops = MAX_SYMLINK_HOPS;
    loop {
        if !cur.parent().is_some_and(is_trusted_dir) {
            return false;
        }
        let Ok(meta) = std::fs::symlink_metadata(&cur) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            if (meta.uid() != 0 && meta.uid() != me) || hops == 0 {
                return false;
            }
            let Ok(target) = std::fs::read_link(&cur) else {
                return false;
            };
            cur = if target.is_absolute() {
                target
            } else {
                let Some(parent) = cur.parent() else {
                    return false;
                };
                parent.join(target)
            };
            hops -= 1;
            continue;
        }
        return meta.is_file() && exe_mode_ok(meta.mode(), meta.uid(), me, meta.gid(), my_group);
    }
}

#[cfg(not(unix))]
fn is_trusted_dir(dir: &Path) -> bool {
    dir.is_dir()
}

#[cfg(not(unix))]
fn is_trusted_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Whether the lookup's folder rule accepts `dir` (links followed), for the
/// installer of mise, which holds each folder on the way to mise to it.
pub(crate) fn folder_is_trusted(dir: &Path) -> bool {
    is_trusted_dir(dir)
}

/// An override's file: a regular file (links followed) with an execute bit,
/// whoever owns it and whoever can write it, since the person who started
/// the daemon chose it.
#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// The first word of `line` that is a semantic version, with an optional
/// leading `v` and surrounding punctuation ignored: `gh version 2.41.0
/// (2024-01-09)` gives 2.41.0.
pub(crate) fn first_version(line: &str) -> Option<semver::Version> {
    line.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')'))
        .map(|word| word.strip_prefix('v').unwrap_or(word))
        .find_map(|word| semver::Version::parse(word).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_search_path_is_path_then_the_usual_install_places() {
        let path = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let dirs = default_dirs(Some(path), Some("/home/u".into()), None, None);
        let want: Vec<PathBuf> = [
            "/usr/bin",
            "/bin",
            "/home/u/.local/share/mise/shims",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/home/u/.local/bin",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(dirs, want);
    }

    #[test]
    fn mise_data_dir_then_xdg_data_home_move_the_shims() {
        let shims = |mise: Option<&str>, xdg: Option<&str>| {
            default_dirs(
                None,
                Some("/home/u".into()),
                mise.map(Into::into),
                xdg.map(Into::into),
            )[0]
            .clone()
        };
        assert_eq!(
            shims(Some("/data/mise"), Some("/xdg")),
            PathBuf::from("/data/mise/shims")
        );
        assert_eq!(shims(None, Some("/xdg")), PathBuf::from("/xdg/mise/shims"));
        assert_eq!(
            shims(None, None),
            PathBuf::from("/home/u/.local/share/mise/shims")
        );
    }

    #[test]
    fn relative_entries_of_the_default_path_are_dropped() {
        let path = std::env::join_paths(["", ".", "bin", "/usr/bin"]).unwrap();
        let finder = CommandFinder::new(default_dirs(Some(path), None, Some("rel".into()), None));
        assert_eq!(
            finder.dirs(),
            ["/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_search_directory_others_could_fill_is_skipped() {
        let (me, other, root) = (501, 502, 0);
        let (staff, private) = (20, me);
        // Not group- or world-writable: only root or the current user.
        for (group, mine) in [(staff, staff), (private, private), (staff, private)] {
            assert!(dir_mode_ok(0o755, me, group, me, mine));
            assert!(dir_mode_ok(0o755, root, group, me, mine));
            assert!(dir_mode_ok(0o700, me, group, me, mine));
            assert!(
                !dir_mode_ok(0o755, other, group, me, mine),
                "another user's 0755"
            );
            // World-writable, sticky or not: nobody's leaf directory.
            for owner in [me, other, root] {
                assert!(!dir_mode_ok(0o777, owner, group, me, mine));
                assert!(!dir_mode_ok(0o1777, owner, group, me, mine));
                assert!(!dir_mode_ok(0o757, owner, group, me, mine));
            }
        }
        // Group-writable: kept when the user owns it and its group is their
        // private group, or (on macOS) when root or the user owns it and its
        // group is `wheel` or `admin`, whose members can act as root already.
        assert!(dir_mode_ok(0o775, me, private, me, private));
        assert!(!dir_mode_ok(0o775, me, staff, me, staff), "shared group");
        assert!(!dir_mode_ok(0o775, me, staff, me, private));
        assert!(!dir_mode_ok(0o775, root, private, me, private));
        assert!(!dir_mode_ok(0o775, other, private, me, private));
        let admin = 80;
        let on_a_mac = cfg!(target_os = "macos");
        // Homebrew's folders: the user's, in `admin`; `/Applications`: root's, in `admin`.
        assert_eq!(dir_mode_ok(0o775, me, admin, me, staff), on_a_mac);
        assert_eq!(dir_mode_ok(0o775, root, admin, me, staff), on_a_mac);
        assert_eq!(
            dir_mode_ok(0o775, 0, 0, 0, 0),
            on_a_mac,
            "root's 0775 in wheel"
        );
        // Never another user's, and never one others can write.
        assert!(!dir_mode_ok(0o775, other, admin, me, staff));
        assert!(!dir_mode_ok(0o777, me, admin, me, staff));
    }

    #[cfg(unix)]
    #[test]
    fn an_executable_must_be_root_s_or_the_user_s_and_written_by_no_one_else() {
        let (me, other, root) = (501, 502, 0);
        // A shared group (macOS's `staff`) and the user's private one.
        let (staff, private) = (20, me);
        // Not group-writable: the groups do not matter.
        for (group, mine) in [(staff, staff), (private, private), (staff, private)] {
            assert!(exe_mode_ok(0o755, me, me, group, mine));
            assert!(exe_mode_ok(0o755, root, me, group, mine));
            assert!(exe_mode_ok(0o700, me, me, group, mine));
            assert!(exe_mode_ok(0o4755, root, me, group, mine));
            assert!(
                !exe_mode_ok(0o755, other, me, group, mine),
                "another user's"
            );
            assert!(!exe_mode_ok(0o757, root, me, group, mine), "world-writable");
            assert!(!exe_mode_ok(0o777, me, me, group, mine), "world-writable");
            assert!(!exe_mode_ok(0o644, me, me, group, mine), "not executable");
        }
        // Group-writable: kept only when the user owns it and its group is
        // the user's own, a group whose id is the user's id.
        assert!(exe_mode_ok(0o775, me, me, private, private));
        assert!(
            !exe_mode_ok(0o775, 0, 0, 0, 0),
            "a daemon running as root, whose group 0 is no private group"
        );
        assert!(
            !exe_mode_ok(0o775, me, me, staff, private),
            "the file's group is another one"
        );
        assert!(
            !exe_mode_ok(0o775, me, me, staff, staff),
            "a shared primary group"
        );
        assert!(
            !exe_mode_ok(0o775, me, me, private, staff),
            "the user's group is a shared one"
        );
        assert!(!exe_mode_ok(0o775, root, me, private, private), "root's");
        assert!(!exe_mode_ok(0o775, root, me, 0, private), "root's");
        assert!(
            !exe_mode_ok(0o775, other, me, private, private),
            "another user's"
        );
        assert!(
            !exe_mode_ok(0o777, me, me, private, private),
            "world-writable"
        );
        assert!(
            !exe_mode_ok(0o664, me, me, private, private),
            "not executable"
        );
    }

    #[test]
    fn the_first_version_of_a_line_is_read() {
        let v = |s: &str| first_version(s).map(|v| v.to_string());
        assert_eq!(
            v("gh version 2.41.0 (2024-01-09)").as_deref(),
            Some("2.41.0")
        );
        assert_eq!(
            v("2024.12.0 macos-arm64 (2024-12-01)").as_deref(),
            Some("2024.12.0")
        );
        assert_eq!(v("node v20.1.0").as_deref(), Some("20.1.0"));
        assert_eq!(
            v("command 1.2.3-rc.1, then 4.5.6").as_deref(),
            Some("1.2.3-rc.1")
        );
        assert_eq!(v("git version 2.39"), None);
        assert_eq!(v(""), None);
    }

    #[test]
    fn the_agent_programs_version_lines_are_read() {
        // As the design recorded them (Claude Code 2.1.332, Codex 0.151.0, agy 1.5.18).
        let v = |s: &str| first_version(s).map(|v| v.to_string());
        assert_eq!(v("2.1.332 (Claude Code)").as_deref(), Some("2.1.332"));
        assert_eq!(v("codex-cli 0.151.0").as_deref(), Some("0.151.0"));
        assert_eq!(v("1.5.18").as_deref(), Some("1.5.18"));
    }

    #[test]
    fn a_flag_is_a_file_a_name_or_nothing() {
        let o =
            |value: &str| CommandOverride::from_flag("--claude-bin", Path::new(value), "claude");
        assert_eq!(o("claude"), None, "the flag's default overrides nothing");
        assert_eq!(
            o("/bin/fake").map(|o| o.to),
            Some(OverrideTo::Path("/bin/fake".into()))
        );
        assert_eq!(
            o("bin/fake").map(|o| o.to),
            Some(OverrideTo::Path(
                std::env::current_dir().unwrap().join("bin/fake")
            ))
        );
        assert_eq!(
            o("claude-dev").map(|o| o.to),
            Some(OverrideTo::Name("claude-dev".into()))
        );
        assert_eq!(
            o("").map(|o| o.to),
            Some(OverrideTo::Name(String::new())),
            "an empty value is a name nothing finds"
        );
        assert_eq!(
            o("/bin/fake").map(|o| o.flag).as_deref(),
            Some("--claude-bin")
        );
    }
}
