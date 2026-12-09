//! What a container agent is refused with: the codes, and the sentences a
//! person reads. A sentence may name a variable, an image or a file, so a
//! refusal is logged and printed by its code only. And how one is made: the
//! checks in their order, the volumes, the clone, the folder and the row.

use std::fmt::{self, Write as _};
use std::path::PathBuf;
use std::sync::PoisonError;
use std::time::Duration;

use axum::http::StatusCode;
use smithagents_core::agent::{AgentProgram, DeliverAnswer, Delivery, CONTAINER_CLONE_TIMEOUT};
use smithagents_core::hosts::clone_address;
use smithagents_core::program::ImageState;

use super::agents::agent_branch;
use super::*;
use crate::child_env::{colliding_name, container_env, git_env, holds_sign_in, ContainerEnv};
use crate::engine::call::{
    call, CallFailed, Called, CALL_TIMEOUT, LINE_MAX, PUSH_TIMEOUT, STATUS_TIMEOUT,
};
use crate::engine::check::{image_missing, BUILT_IMAGE, NOT_INSTALLED, NOT_RUNNING};
use crate::engine::container::{
    home_label, one_shot_args, read_status, setup_params, volume_create_args, volume_ls_agent_args,
    volume_rm_args, ContainerNames, Identity, Labels, Limits, Status, DEFAULT_GIT_HOST,
    PUSH_SCRIPT, SETUP_SCRIPT, STATUS_SCRIPT,
};
use crate::engine::{ContainerEngine, ReadyEngine};
use crate::git::{CREDENTIAL_HELPER, TOKEN_VAR};
use crate::harness::{ContainerRun, TurnPlace};
use crate::paths::ensure_private_dir;
use crate::programs::{ProgramBinding, USABLE_FOR};
use crate::secrets::{AgentEnvSource, GitCredential, HeldGit};

/// The stable code of a container refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerCode {
    Unavailable,
    ImageMissing,
    FromBranch,
    ProgramUnsupported,
    SignInNeedsToken,
    EnvCollision,
    WorkMissing,
    CloneFailed,
    NeedsRemote,
    RemoteNotHttps,
    UndeliveredWork,
    NeedsContainer,
    NothingToDeliver,
    DeliveryCredentialMissing,
    DeliveryFailed,
    ImageBuilding,
}

impl ContainerCode {
    /// Every code, in the order the design lists them.
    pub const ALL: [ContainerCode; 16] = [
        ContainerCode::Unavailable,
        ContainerCode::ImageMissing,
        ContainerCode::FromBranch,
        ContainerCode::ProgramUnsupported,
        ContainerCode::SignInNeedsToken,
        ContainerCode::EnvCollision,
        ContainerCode::WorkMissing,
        ContainerCode::CloneFailed,
        ContainerCode::NeedsRemote,
        ContainerCode::RemoteNotHttps,
        ContainerCode::UndeliveredWork,
        ContainerCode::NeedsContainer,
        ContainerCode::NothingToDeliver,
        ContainerCode::DeliveryCredentialMissing,
        ContainerCode::DeliveryFailed,
        ContainerCode::ImageBuilding,
    ];

    /// The word the wire carries in an error body.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "container_unavailable",
            Self::ImageMissing => "container_image_missing",
            Self::FromBranch => "container_from_branch",
            Self::ProgramUnsupported => "container_program_unsupported",
            Self::SignInNeedsToken => "container_sign_in_needs_token",
            Self::EnvCollision => "container_env_collision",
            Self::WorkMissing => "container_work_missing",
            Self::CloneFailed => "container_clone_failed",
            Self::NeedsRemote => "needs_remote",
            Self::RemoteNotHttps => "remote_not_https",
            Self::UndeliveredWork => "undelivered_work",
            Self::NeedsContainer => "needs_container",
            Self::NothingToDeliver => "nothing_to_deliver",
            Self::DeliveryCredentialMissing => "delivery_credential_missing",
            Self::DeliveryFailed => "delivery_failed",
            Self::ImageBuilding => "image_building",
        }
    }

    /// 502 for a clone or a push that failed, else 409.
    pub fn status(self) -> StatusCode {
        match self {
            Self::CloneFailed | Self::DeliveryFailed => StatusCode::BAD_GATEWAY,
            Self::Unavailable
            | Self::ImageMissing
            | Self::FromBranch
            | Self::ProgramUnsupported
            | Self::SignInNeedsToken
            | Self::EnvCollision
            | Self::WorkMissing
            | Self::NeedsRemote
            | Self::RemoteNotHttps
            | Self::UndeliveredWork
            | Self::NeedsContainer
            | Self::NothingToDeliver
            | Self::DeliveryCredentialMissing
            | Self::ImageBuilding => StatusCode::CONFLICT,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only: a sentence may
/// name a variable, an image or a file.
#[derive(Clone, PartialEq, Eq)]
pub struct ContainerRefusal {
    pub code: ContainerCode,
    pub sentence: String,
}

impl ContainerRefusal {
    pub fn new(code: ContainerCode, sentence: impl Into<String>) -> ContainerRefusal {
        ContainerRefusal {
            code,
            sentence: sentence.into(),
        }
    }
}

impl fmt::Debug for ContainerRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ContainerRefusal")
            .field(&self.code.code())
            .finish()
    }
}

pub const FROM_BRANCH: &str =
    "A container starts from the remote's default branch, not from a branch of this computer.";
pub const NEEDS_REMOTE: &str = "A container delivers its work as a pull request, so the repository needs a remote. This one has none.";
pub const REMOTE_NOT_HTTPS: &str = "A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree.";
pub const SIGN_IN_NEEDS_TOKEN: &str = "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a container cannot use. Give it a token: add CLAUDE_CODE_OAUTH_TOKEN to [agent_env] in secrets.toml (claude setup-token prints one).";
pub const WORK_MISSING: &str = "The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent.";
pub const UNDELIVERED_WORK: &str = "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work.";
pub const NEEDS_CONTAINER: &str = "Only an agent in a container delivers by a push.";
pub const NOTHING_TO_DELIVER: &str = "This agent has no commits to deliver.";
/// Deliver's refusal for a remote whose host is not a plain host name (it has a port): a token
/// is given to a host named with no port alone, so no sign-in is asked for.
pub const DELIVERY_HOST_NOT_PLAIN: &str =
    "Delivering needs a token, and a token is given only to a host named with no port.";

/// What a failed clone's sentence ends with when a token exists but was
/// withheld because the remote is on another host.
pub const HOST_HINT: &str = " [container_git]'s token is given only to its host (github.com unless the table names another).";

/// What the build of the agent image answers while another build runs.
pub const IMAGE_BUILDING: &str = "The agent image is being built already.";
/// What the build of the agent image answers while nothing wants the engine.
pub const BUILD_NEEDS_CONTAINERS: &str = "Containers are not in use on this runtime. Choose Container under Isolation in Settings, then build the image.";

/// The line a clone or a push gives when it does not finish in its time.
pub const NOT_IN_TIME: &str = "it did not finish in time";

/// The line a push gives when it exited 0 and printed no commit.
const ANSWERED_NOTHING: &str = "it answered nothing";

/// The sentence for a program that does not run in a container.
pub fn program_unsupported(program: AgentProgram) -> String {
    format!(
        "{} does not run in a container yet. Choose Claude Code, or a worktree.",
        program.name()
    )
}

/// The sentence for a variable the container engine's command needs.
pub fn env_collision(name: &str) -> String {
    format!(
        "The variable {name} is one the container engine's command needs here, so an agent in a container cannot be given it. Use another name."
    )
}

/// `lead`, `line` (one trailing `.` dropped: git's lines often end in one,
/// then cut to [`LINE_MAX`] characters) and a closing `.`.
fn with_line(lead: &str, line: &str) -> String {
    let line = line.strip_suffix('.').unwrap_or(line);
    let line: String = line.chars().take(LINE_MAX).collect();
    format!("{lead}{line}.")
}

/// "The clone of the repository failed: LINE." `line` is already masked.
pub fn clone_failed(line: &str) -> String {
    with_line("The clone of the repository failed: ", line)
}

/// "The push to origin failed: LINE." `line` is already masked.
pub fn delivery_failed(line: &str) -> String {
    with_line("The push to origin failed: ", line)
}

/// The sentence of a making that was cut by the runtime's own end.
pub const DAEMON_STOPPING: &str = "The daemon is stopping.";

/// What a making's task that did not return its answer ends as. A panic is
/// raised again (it is a bug, and no sentence about the engine explains it);
/// a cancelled task (only at the runtime's shutdown) answers that the daemon
/// is stopping.
fn join_failed(e: tokio::task::JoinError) -> Result<Agent, ServiceError> {
    match e.try_into_panic() {
        Ok(panic) => std::panic::resume_unwind(panic),
        Err(_cancelled) => Err(unavailable(DAEMON_STOPPING)),
    }
}

/// A refusal as the error a caller gets.
pub(super) fn refuse(code: ContainerCode, sentence: impl Into<String>) -> ServiceError {
    ServiceError::Container(ContainerRefusal::new(code, sentence))
}

/// The refusal for an engine that cannot answer, with the engine state's sentence.
fn unavailable(sentence: impl Into<String>) -> ServiceError {
    refuse(ContainerCode::Unavailable, sentence)
}

/// Whether `agent` works in a container: the one question the sandbox plan
/// replaces.
pub(super) fn is_container(agent: &Agent) -> bool {
    agent.isolation == Isolation::Container
}

/// Which of an agent's two volumes the engine listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Volumes {
    pub work: bool,
    pub home: bool,
}

/// `volume_ls_agent_args(agent)` in `cwd`, at most [`CALL_TIMEOUT`]: the one
/// positive answer of which volumes exist (a volume is gone only when this
/// exits 0 without its name). A run that cannot start, exits non-zero or
/// times out is `container_unavailable` with the engine-not-running sentence.
///
/// # Errors
///
/// `container_unavailable` when the engine gives no answer.
pub(super) async fn agent_volumes(
    file: &Path,
    cwd: &Path,
    agent: AgentId,
) -> Result<Volumes, ServiceError> {
    let snapshot: Vec<_> = std::env::vars_os().collect();
    let args = volume_ls_agent_args(agent);
    match call(file, cwd, &args, &[], CALL_TIMEOUT, &snapshot).await {
        Ok(called) if called.status == Some(0) => {
            let names = ContainerNames::of(agent);
            let listed: Vec<&str> = called.stdout.lines().map(str::trim).collect();
            Ok(Volumes {
                work: listed.contains(&names.work.as_str()),
                home: listed.contains(&names.home.as_str()),
            })
        }
        _ => Err(unavailable(NOT_RUNNING)),
    }
}

/// The authority of `url` (what follows `://`, up to the path, a query or a
/// fragment), when its scheme is `https`, compared without case.
fn https_authority(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Whether `url`'s scheme is `https`, compared without case.
fn is_https(url: &str) -> bool {
    https_authority(url).is_some()
}

/// A failed clone's refusal; with a `[container_git]` token withheld for the
/// remote's host (and no sign-in given for it) it ends with [`HOST_HINT`], so a
/// private repository elsewhere points the owner at `[container_git].host`.
fn clone_refused(sentence: String, withheld: bool) -> ServiceError {
    let hint = if withheld { HOST_HINT } else { "" };
    refuse(ContainerCode::CloneFailed, format!("{sentence}{hint}"))
}

/// The host of an `https` address as `git::origin_url` gives it (its user
/// information already dropped), in lower case (a port stays on it, so such a
/// host never equals a host name). It is compared with the host
/// `[container_git]` is for and asked of the plugin that holds a host; it is
/// never put in a config key or an argument of git as it is: the helper's key
/// is built from the host a token is for (the held host's name or the configured
/// one), which is this one only when it is a host name.
fn remote_host(url: &str) -> Option<String> {
    https_authority(url).map(str::to_ascii_lowercase)
}

/// Whether a token may be given for `remote` at all: core's rule for an address a clone is
/// made from takes it (an https address of a hosted repository: no user, password, port, query
/// or fragment, an ASCII host name, and a path that reads as an identity on that host, with no
/// `@` in it). The scheme is compared without case, as [`is_https`] does.
fn token_may_go_to(remote: &str) -> bool {
    is_https(remote)
        && remote
            .get(5..)
            .is_some_and(|rest| clone_address(&format!("https{rest}")).is_ok())
}

/// A token given for `credential`, in the variables of a container's git and the mask of
/// its text.
fn given(credential: &GitCredential, host: String, held: HeldGit) -> PushGit {
    let token = AgentEnv::new(vec![(TOKEN_VAR.to_owned(), credential.token.clone())]);
    PushGit {
        env: git_env(Some(credential)),
        masker: Some(Masker::new(&token)),
        withheld: false,
        host,
        held,
    }
}

/// No token, for a helper keyed to `host`: `withheld` when a `[container_git]` token exists
/// for another host and no sign-in was given.
fn no_token(host: String, withheld: bool, held: HeldGit) -> PushGit {
    PushGit {
        env: git_env(None),
        masker: None,
        withheld,
        host,
        held,
    }
}

/// Asks the plugin holding `remote_host` (a host name, for a remote core's rule took) what it
/// gives: its credential, given for that host, or none, in which case a helper is keyed to
/// `key_host` and `withheld` says whether a `[container_git]` token for another host exists.
/// A credential the source gives for another host than the one asked is not believed.
async fn held_or_none(
    source: &dyn AgentEnvSource,
    remote_host: &str,
    key_host: String,
    withheld: bool,
) -> PushGit {
    let mut held = source.held_git(remote_host).await;
    let credential = held
        .credential
        .take()
        .filter(|credential| credential.host.eq_ignore_ascii_case(remote_host));
    match credential {
        Some(credential) => given(&credential, remote_host.to_owned(), held),
        None => no_token(key_host, withheld, held),
    }
}

/// Deliver's refusal for a remote on `host` (as `remote_host` gives it) with no token: that a
/// token is needed for it and how to give one. A plugin that holds the host, is turned on and
/// signs in (`held.signs_in`) is named, with why it gave none (`held.why`) when it says; else
/// only `[container_git]` is named. `withheld` (a `[container_git]` token for another host and
/// no sign-in given) adds [`HOST_HINT`].
#[must_use]
pub fn delivery_needs_token(host: &str, held: &HeldGit, withheld: bool) -> String {
    let mut sentence = match &held.signs_in {
        Some(plugin) => format!(
            "Delivering needs a token for {host}. Sign in to {plugin} on this runtime, or add [container_git] with a token to secrets.toml."
        ),
        None => format!(
            "Delivering needs a token for {host}: add [container_git] with a token to secrets.toml."
        ),
    };
    if let (Some(_), Some(why)) = (&held.signs_in, &held.why) {
        sentence.push(' ');
        sentence.push_str(why);
        sentence.push('.');
    }
    if withheld {
        sentence.push_str(HOST_HINT);
    }
    sentence
}

impl Inner {
    /// The names and colours the next choice may not take: those of the
    /// `open` agents and of the container agents being made.
    pub(super) fn taken(&self, open: &[Agent]) -> (HashSet<String>, Vec<AgentColor>) {
        let making = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        let names = open
            .iter()
            .map(|a| a.name.clone())
            .chain(making.iter().map(|(_, name, _)| name.clone()))
            .collect();
        let colors = open
            .iter()
            .map(|a| a.color)
            .chain(making.iter().map(|(_, _, color)| *color))
            .collect();
        (names, colors)
    }
}

/// An agent being made whose set-up runs outside the creation lock (a
/// container agent, or a sandboxed one): its entry in [`Inner::making`] is
/// taken out when this is dropped, whatever ended the making (its row, a
/// refusal or a future given up).
pub(super) struct Making {
    inner: Arc<Inner>,
    id: AgentId,
}

impl Making {
    /// Holds `name` and `color` for the agent `id` until the guard is
    /// dropped; the caller holds the creation lock, so no other choice of a
    /// name or a colour runs between the choice and this.
    pub(super) fn reserve(
        inner: &Arc<Inner>,
        id: AgentId,
        name: String,
        color: AgentColor,
    ) -> Making {
        inner
            .making
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, name, color));
        Making {
            inner: Arc::clone(inner),
            id,
        }
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        let mut making = self
            .inner
            .making
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        making.retain(|(id, _, _)| *id != self.id);
    }
}

/// What the checks of a container agent's making found, for the making.
struct Checked {
    repo: Repo,
    /// The repository's default branch: the clone's starting point.
    default_branch: String,
    /// The repository's `origin`, an `https` address with no user or token.
    remote: String,
    /// The host the token is for, in lower case (the held host's name, the
    /// configured `[container_git].host`, or `github.com` when neither gives
    /// one): the one host the helper's config key names, whatever the remote.
    host: String,
    engine: ContainerEngine,
    /// The engine, ready; its image is the only image the making runs.
    ready: ReadyEngine,
    /// The one-shot containers' git variables.
    git: ContainerEnv,
    /// Masks the push token in what git printed; `Some` with a credential.
    masker: Option<Masker>,
    /// A `[container_git]` token exists but is for another host, and no
    /// sign-in was given, so none was given.
    withheld: bool,
}

/// The push credential as one remote may have it.
pub(super) struct PushGit {
    pub(super) env: ContainerEnv,
    pub(super) masker: Option<Masker>,
    /// A `[container_git]` token exists but is for another host than the
    /// remote's, and no sign-in was given.
    pub(super) withheld: bool,
    /// The host the token is for (validated, lower case): the held host's name,
    /// the configured `[container_git].host`, or `github.com` when neither gives
    /// one. The only value the helper's config key is built from.
    pub(super) host: String,
    /// What the plugin holding the remote's host answered, when it was asked;
    /// its credential, if it gave one, is in `env` and `masker`.
    pub(super) held: HeldGit,
}

/// What one container agent's making works from.
struct Plan {
    id: AgentId,
    labels: Labels,
    names: ContainerNames,
    branch: String,
    identity: Identity,
}

impl AgentService {
    /// The order of the checks, then the volumes, the clone, the folder, the
    /// row. Each check is a refusal and the first that fails answers; nothing
    /// is made before they have passed, and what a later step made is taken
    /// back when it fails. The clone runs outside the creation lock: the name
    /// is chosen under it and kept in `making` until the row is saved.
    pub(super) async fn create_container_agent(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        // Unreachable through the two places that decide a sandbox; it keeps
        // a container agent from ever carrying one.
        if opts.sandbox.is_some() {
            return Err(super::sandboxes::not_for_container());
        }
        let checked = self.check_container_agent(repo_id, &opts).await?;
        let (name, email) = git::commit_identity(&checked.repo.path).await?;
        let identity = Identity::or_default(name, email);
        // The making runs in a task of its own: a request that is dropped (a
        // client that disconnects) cannot cut it half way and leave volumes
        // with no row. It ends with its row, or takes back what it made.
        let service = self.clone();
        tokio::spawn(async move {
            service
                .make_container_agent(repo_id, opts, checked, identity)
                .await
        })
        .await
        .unwrap_or_else(join_failed)
    }

    /// What follows the checks: the name, the volumes, the clone, the folder
    /// and the row.
    async fn make_container_agent(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        checked: Checked,
        identity: Identity,
    ) -> Result<Agent, ServiceError> {
        let (making, name, color) = self.choose_container_agent().await?;
        let id = making.id;
        let plan = Plan {
            id,
            labels: Labels {
                home: home_label(&self.inner.paths.home),
                agent: id,
            },
            names: ContainerNames::of(id),
            branch: opts.branch.unwrap_or_else(|| agent_branch(&name, id)),
            identity,
        };
        // A first volume whose creation failed may still exist (a call cut at
        // its timeout may have been finished by the engine, and a volume no
        // row names is kept for ever): taken back too, best effort.
        if let Err(e) = self
            .engine_ok(
                &checked.ready,
                volume_create_args(&plan.labels, &plan.names.work),
            )
            .await
        {
            self.take_back(&checked.ready, &plan).await;
            return Err(e);
        }
        if let Err(e) = self.fill_container_agent(&checked, &plan).await {
            self.take_back(&checked.ready, &plan).await;
            return Err(e);
        }
        let agent = Agent {
            id,
            name,
            color,
            repo_id,
            worktree_path: self.inner.paths.agent_container_dir(id),
            branch: Some(plan.branch.clone()),
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: opts.intent_id,
            program: opts.program,
            isolation: Isolation::Container,
            delivery: None,
            sandbox: None,
        };
        // Source control can be switched off while the clone ran (no row
        // held the repository then): read the repository again under the
        // lock that switch takes, and save the row only if it still has it.
        let saved = self
            .inner
            .repo_coord
            .with_create_lock(|| async {
                match self.inner.store.get_repo(repo_id).await? {
                    None => Err(ServiceError::RepoNotFound),
                    Some(repo) if repo.default_branch().is_none() => {
                        Err(ServiceError::NeedsSourceControl)
                    }
                    Some(_) => Ok(self
                        .inner
                        .store
                        .insert_agent_with_append(&agent, opts.system_prompt_append.as_deref())
                        .await?),
                }
            })
            .await;
        if let Err(e) = saved {
            self.take_back(&checked.ready, &plan).await;
            return Err(e);
        }
        drop(making);
        self.inner
            .bus
            .publish(EventKind::AgentCreated(agent.clone()));
        Ok(agent)
    }

    /// Checks 1 to 8, in the design's order. With no program service
    /// connected check 1 refuses nothing, and check 6 answers that no engine
    /// is connected.
    async fn check_container_agent(
        &self,
        repo_id: RepoId,
        opts: &CreateAgentOptions,
    ) -> Result<Checked, ServiceError> {
        let binding = self
            .programs()
            .map(|programs| programs.binding(opts.program))
            .transpose()
            .map_err(|unusable| ServiceError::ProgramUnavailable(unusable.for_new_agent()))?;
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let Some(default_branch) = repo.default_branch().map(str::to_owned) else {
            return Err(ServiceError::NeedsSourceControl);
        };
        if opts.base.is_some() {
            return Err(refuse(ContainerCode::FromBranch, FROM_BRANCH));
        }
        if let Some(branch) = &opts.branch {
            if branch.len() > smithagents_core::agent::MAX_BRANCH_BYTES
                || !git::is_valid_branch_name(&repo.path, branch).await?
            {
                return Err(ServiceError::InvalidBranch);
            }
        }
        let remote = match git::origin_url(&repo.path).await? {
            None => return Err(refuse(ContainerCode::NeedsRemote, NEEDS_REMOTE)),
            Some(url) if !is_https(&url) => {
                return Err(refuse(ContainerCode::RemoteNotHttps, REMOTE_NOT_HTTPS));
            }
            Some(url) => url,
        };
        if opts.program != AgentProgram::ClaudeCode {
            return Err(refuse(
                ContainerCode::ProgramUnsupported,
                program_unsupported(opts.program),
            ));
        }
        let defaults = self.inner.store.agent_defaults().await?;
        let image = defaults
            .isolation
            .container
            .image
            .unwrap_or_else(|| BUILT_IMAGE.to_owned());
        let (engine, ready) = self.ready_engine(opts.intent_id.is_none(), &image).await?;
        // An engine is connected through the program service, so a binding
        // is there; none would be the case of no engine.
        let Some(binding) = binding else {
            return Err(unavailable(NOT_INSTALLED));
        };
        match &opts.env {
            Some(env) => Self::check_container_env(&binding, env)?,
            None => {
                self.container_env_for(&binding).await?;
            }
        }
        let given = self.git_env_for(&remote).await?;
        Ok(Checked {
            repo,
            default_branch,
            remote,
            host: given.host,
            engine,
            ready,
            git: given.env,
            masker: given.masker,
            withheld: given.withheld,
        })
    }

    /// After the sweep, the engine ready, its image present: else
    /// `container_unavailable` (the state's sentence; `NOT_INSTALLED` with no
    /// engine connected) or `container_image_missing` (the image's sentence,
    /// else [`image_missing`]). A path a person presses (`pressed`) never
    /// answers from a refusal kept in memory: it asks with
    /// `ready_with(image, USABLE_FOR, ZERO)` and, when the image is not
    /// present, once more with `ready_with(image, ZERO, ZERO)`. An intent's
    /// start asks `ready(image)` once, so a queue pass with the engine
    /// stopped costs one check every few seconds for all of them.
    ///
    /// `image` is the one the caller's agent defaults name (`container.image`,
    /// else [`BUILT_IMAGE`]), read once where the caller already reads the
    /// defaults; the run's image is taken only from the answer's
    /// `ReadyEngine.image.name`.
    pub(super) async fn ready_engine(
        &self,
        pressed: bool,
        image: &str,
    ) -> Result<(ContainerEngine, ReadyEngine), ServiceError> {
        let Some(engine) = self.programs().and_then(|p| p.engine().cloned()) else {
            return Err(unavailable(NOT_INSTALLED));
        };
        engine.after_sweep().await;
        let mut asked = if pressed {
            engine.ready_with(image, USABLE_FOR, Duration::ZERO).await
        } else {
            engine.ready(image).await
        };
        let absent = |asked: &Result<ReadyEngine, _>| {
            asked
                .as_ref()
                .is_ok_and(|ready| ready.image.state != ImageState::Present)
        };
        if pressed && absent(&asked) {
            asked = engine
                .ready_with(image, Duration::ZERO, Duration::ZERO)
                .await;
        }
        match asked {
            Ok(ready) if ready.image.state == ImageState::Present => Ok((engine, ready)),
            Ok(ready) => {
                let sentence = ready
                    .image
                    .sentence
                    .unwrap_or_else(|| image_missing(&ready.image.name));
                Err(refuse(ContainerCode::ImageMissing, sentence))
            }
            Err(status) => Err(unavailable(
                status.sentence.unwrap_or_else(|| NOT_RUNNING.to_owned()),
            )),
        }
    }

    /// `binding`'s program's environment for a container: resolved
    /// (`agent_env_unresolved`, as [`Self::agent_env`] resolves it), then
    /// [`Self::check_container_env`].
    pub(super) async fn container_env_for(
        &self,
        binding: &ProgramBinding,
    ) -> Result<AgentEnv, ServiceError> {
        let env = self.agent_env(binding.program).await?;
        Self::check_container_env(binding, &env)?;
        Ok(env)
    }

    /// An environment already resolved: holding a sign-in
    /// (`container_sign_in_needs_token`) and colliding with no name the
    /// engine's own command needs (`container_env_collision`). Runs nothing.
    pub(super) fn check_container_env(
        binding: &ProgramBinding,
        env: &AgentEnv,
    ) -> Result<(), ServiceError> {
        let given = container_env(env, binding.program, &binding.rules, &binding.fixed_env);
        if !holds_sign_in(&given, binding.program, &binding.rules) {
            return Err(refuse(ContainerCode::SignInNeedsToken, SIGN_IN_NEEDS_TOKEN));
        }
        match colliding_name(&given) {
            Some(name) => Err(refuse(ContainerCode::EnvCollision, env_collision(name))),
            None => Ok(()),
        }
    }

    /// The push credential's variables and the masker of its token for the
    /// remote `remote` (an `https` address with no user information), in this
    /// order. None at all when core's rule does not take the address for a
    /// clone ([`token_may_go_to`]: a port, an `@` in the path, and the rest),
    /// and no plugin is asked. `[container_git]` wins for its own host: its token,
    /// when its host is the remote's, and a token that does not resolve is
    /// [`ServiceError::PushCredentialUnresolved`] (409 `agent_env_unresolved`) with
    /// the holder not asked. Otherwise (no `[container_git]` token, or one for
    /// another host, which is `withheld` while no sign-in is given) the plugin
    /// that holds the remote's host is asked
    /// ([`AgentEnvSource::held_git`](crate::secrets::AgentEnvSource::held_git)), and what it
    /// answered is in `held`. The `host` it answers is the one the token is
    /// for: the held host's name, else the configured one (`github.com` when
    /// there is no `[container_git]`).
    pub(super) async fn git_env_for(&self, remote: &str) -> Result<PushGit, ServiceError> {
        let remote_host = remote_host(remote).unwrap_or_default();
        let Some(source) = self.inner.agent_env.as_deref() else {
            return Ok(no_token(
                DEFAULT_GIT_HOST.to_owned(),
                false,
                HeldGit::default(),
            ));
        };
        let configured = source
            .container_git_host()
            .await
            .map(|host| host.to_ascii_lowercase());
        let key_host = configured
            .clone()
            .unwrap_or_else(|| DEFAULT_GIT_HOST.to_owned());
        if !token_may_go_to(remote) {
            return Ok(no_token(key_host, false, HeldGit::default()));
        }
        // The host is compared before the token is resolved: a provider
        // command never runs for a remote that would not get the token.
        if configured.is_some_and(|host| host != remote_host) {
            return Ok(held_or_none(source, &remote_host, key_host, true).await);
        }
        match source.container_git().await {
            Ok(None) => Ok(held_or_none(source, &remote_host, key_host, false).await),
            Ok(Some(credential)) => {
                let configured = credential.host.to_ascii_lowercase();
                if configured != remote_host {
                    return Ok(held_or_none(source, &remote_host, configured, true).await);
                }
                Ok(given(&credential, configured, HeldGit::default()))
            }
            Err(sentence) => Err(ServiceError::PushCredentialUnresolved(sentence)),
        }
    }

    /// Chooses the name and colour of the agent being made, under the
    /// creation lock (the names and colours of `making` count as taken), and
    /// keeps them in `making` until the returned guard is dropped.
    async fn choose_container_agent(&self) -> Result<(Making, String, AgentColor), ServiceError> {
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                let open = self.inner.store.list_agents(false).await?;
                let (names, colors) = self.inner.taken(&open);
                let name = next_agent_name(&PLANETS, &names);
                let color = next_color(&colors);
                let id = AgentId::new();
                let making = Making::reserve(&self.inner, id, name.clone(), color);
                Ok((making, name, color))
            })
            .await
    }

    /// The home volume, the clone and the folder, after the work volume.
    async fn fill_container_agent(&self, c: &Checked, plan: &Plan) -> Result<(), ServiceError> {
        self.engine_ok(&c.ready, volume_create_args(&plan.labels, &plan.names.home))
            .await?;
        self.clone_into_volume(c, plan).await?;
        self.ensure_container_dir(plan.id)
    }

    /// The folder a container agent's commands run from (nothing else lives
    /// there), made when it is missing.
    fn ensure_container_dir(&self, id: AgentId) -> Result<(), ServiceError> {
        let paths = &self.inner.paths;
        ensure_private_dir(&paths.containers_dir())
            .and_then(|()| ensure_private_dir(&paths.agent_container_dir(id)))
            .map_err(|e| ServiceError::Git(GitError::Io(e)))
    }

    /// Where `agent`'s turn runs. A sandboxed agent's place is decided first,
    /// by [`Self::sandbox_place`], and is never [`TurnPlace::Host`]: every
    /// refusal of it starts nothing. [`TurnPlace::Host`] for an agent that is
    /// neither sandboxed nor in a container. For one in a container, before
    /// its message is kept: `env` (resolved by the caller) checked by
    /// [`Self::check_container_env`], the
    /// engine ready with its image (`ready_engine(pressed, image)`, the image
    /// the agent defaults name, read once with the limits), both volumes
    /// listed (one not listed is `container_work_missing`; no answer is
    /// `container_unavailable`), and its folder made again when missing. The
    /// run's image is the engine's answer's, and its limits the agent
    /// defaults' now (a stored value out of bounds takes the default).
    /// `pressed`: a person's message (true) or an intent's first message
    /// (false), as `ready_engine` reads it.
    ///
    /// # Errors
    ///
    /// The refusals above.
    pub(super) async fn turn_place(
        &self,
        agent: &Agent,
        binding: Option<&ProgramBinding>,
        env: &AgentEnv,
        pressed: bool,
    ) -> Result<TurnPlace, ServiceError> {
        if let Some(sandbox) = agent.sandbox {
            return self.sandbox_place(agent, sandbox, env).await;
        }
        if !is_container(agent) {
            return Ok(TurnPlace::Host);
        }
        let Some(binding) = binding else {
            return Err(unavailable(NOT_INSTALLED));
        };
        Self::check_container_env(binding, env)?;
        let settings = self.inner.store.agent_defaults().await?.isolation.container;
        let image = settings
            .image
            .clone()
            .unwrap_or_else(|| BUILT_IMAGE.to_owned());
        let (engine, ready) = self.ready_engine(pressed, &image).await?;
        let paths = &self.inner.paths;
        let volumes = agent_volumes(&ready.file, &paths.home, agent.id).await?;
        if !(volumes.work && volumes.home) {
            return Err(refuse(ContainerCode::WorkMissing, WORK_MISSING));
        }
        self.ensure_container_dir(agent.id)?;
        Ok(TurnPlace::Container(ContainerRun {
            file: ready.file,
            image: ready.image.name,
            labels: Labels {
                home: home_label(&paths.home),
                agent: agent.id,
            },
            limits: Limits::of(&settings),
            in_flight: engine.in_flight(),
        }))
    }

    /// The setup container: clones the remote's default branch into the work
    /// volume and starts the agent's branch there, given git's variables by
    /// name. A setup that exits non-zero is `container_clone_failed` with the
    /// last line git printed, masked; one that does not finish in its time,
    /// with [`NOT_IN_TIME`]; one that cannot start is `container_unavailable`.
    async fn clone_into_volume(&self, c: &Checked, plan: &Plan) -> Result<(), ServiceError> {
        let names: Vec<&str> = c.git.names().iter().map(String::as_str).collect();
        let params = setup_params(
            c.masker.is_some(),
            &c.default_branch,
            &c.remote,
            &plan.branch,
            &plan.identity,
            &c.host,
        );
        let params: Vec<&str> = params.iter().map(String::as_str).collect();
        let args = one_shot_args(
            &plan.names.setup,
            &plan.labels,
            &c.ready.image.name,
            &names,
            SETUP_SCRIPT,
            &params,
        );
        let ran = c
            .engine
            .one_shot(
                &c.ready.file,
                &self.inner.paths.home,
                &plan.names.setup,
                &args,
                c.git.values(),
                CONTAINER_CLONE_TIMEOUT,
            )
            .await;
        match ran {
            Ok(called) if called.status == Some(0) => Ok(()),
            Ok(called) => Err(clone_refused(
                clone_failed(&last_line_masked(&called, c.masker.as_ref())),
                c.withheld,
            )),
            Err(CallFailed::TimedOut) => Err(clone_refused(clone_failed(NOT_IN_TIME), c.withheld)),
            Err(CallFailed::Start(_)) => Err(unavailable(NOT_RUNNING)),
        }
    }

    /// A short call of the engine that must exit 0 (a volume): any other
    /// answer is `container_unavailable` with the engine-not-running
    /// sentence.
    async fn engine_ok(&self, ready: &ReadyEngine, args: Vec<String>) -> Result<(), ServiceError> {
        match self.engine_call(ready, &args).await {
            Ok(called) if called.status == Some(0) => Ok(()),
            _ => Err(unavailable(NOT_RUNNING)),
        }
    }

    async fn engine_call(
        &self,
        ready: &ReadyEngine,
        args: &[String],
    ) -> Result<Called, CallFailed> {
        let snapshot: Vec<_> = std::env::vars_os().collect();
        call(
            &ready.file,
            &self.inner.paths.home,
            args,
            &[],
            CALL_TIMEOUT,
            &snapshot,
        )
        .await
    }

    /// Takes back what a failed making left: both volumes (best effort, a
    /// failure is not logged) and the folder.
    async fn take_back(&self, ready: &ReadyEngine, plan: &Plan) {
        let _ = tokio::fs::remove_dir_all(self.inner.paths.agent_container_dir(plan.id)).await;
        let args = volume_rm_args(&[&plan.names.work, &plan.names.home]);
        let _ = self.engine_call(ready, &args).await;
    }
}

impl AgentService {
    /// Pushes a container agent's branch, saves the delivery
    /// and publishes `agent_updated`. Refusals, in order: `turn_in_progress`
    /// / `agent_closed` (the reservation), `agent_not_found`,
    /// `needs_container`, `needs_remote` / `remote_not_https` (the host's
    /// origin now), `delivery_credential_missing` / `agent_env_unresolved`,
    /// `container_unavailable` / `container_image_missing`,
    /// `container_work_missing`, `nothing_to_deliver`, `delivery_failed`.
    ///
    /// # Errors
    ///
    /// As above.
    pub async fn deliver(&self, id: AgentId) -> Result<DeliverAnswer, ServiceError> {
        // Held to the end: no turn, no close and no second delivery meanwhile.
        let _reservation = self.reserve(id, Slot::Delivering)?;
        let agent = self.open_agent(id).await?;
        if !is_container(&agent) {
            return Err(refuse(ContainerCode::NeedsContainer, NEEDS_CONTAINER));
        }
        let (default_branch, remote) = self.delivery_target(&agent).await?;
        let PushGit {
            env: git,
            masker,
            host,
            held,
            withheld,
        } = self.git_env_for(&remote).await?;
        let Some(masker) = masker else {
            // A token goes only to an address core's rule takes for a clone: a remote with a
            // port or an `@` in its path is never asked for a sign-in.
            let sentence = if token_may_go_to(&remote) {
                delivery_needs_token(&remote_host(&remote).unwrap_or_default(), &held, withheld)
            } else {
                DELIVERY_HOST_NOT_PLAIN.to_owned()
            };
            return Err(refuse(ContainerCode::DeliveryCredentialMissing, sentence));
        };
        let defaults = self.inner.store.agent_defaults().await?;
        let image = defaults
            .isolation
            .container
            .image
            .unwrap_or_else(|| BUILT_IMAGE.to_owned());
        let (engine, ready) = self.ready_engine(true, &image).await?;
        // The push container mounts the work volume only: a home volume that
        // is gone does not stop a delivery (a turn needs both).
        let volumes = agent_volumes(&ready.file, &self.inner.paths.home, id).await?;
        if !volumes.work {
            return Err(refuse(ContainerCode::WorkMissing, WORK_MISSING));
        }
        let status = self
            .container_status(&agent, &engine, &ready, &default_branch)
            .await?;
        let delivered = agent.delivery.as_ref().map(|d| d.commit.as_str());
        if status.nothing_to_deliver(delivered) {
            return Err(refuse(ContainerCode::NothingToDeliver, NOTHING_TO_DELIVER));
        }
        let push = Push {
            engine: &engine,
            ready: &ready,
            git: &git,
            masker: &masker,
            remote: &remote,
            host: &host,
        };
        let commit = self.push_branch(&agent, &push).await?;
        let branch = agent.branch.clone().unwrap_or_default();
        let saved = self
            .record_delivery(id, commit.clone(), branch.clone(), remote.clone())
            .await?;
        Ok(DeliverAnswer {
            agent: saved,
            compare_url: compare_url(&remote, &default_branch, &branch),
            branch,
            base: default_branch,
            commit,
            remote,
            // What the status could not read is taken as uncommitted.
            uncommitted: status.uncommitted != Some(false),
        })
    }

    /// The repository's default branch and its `origin` as the host's git
    /// reads it now: no remote is `needs_remote`, one that is not an `https`
    /// address `remote_not_https`.
    async fn delivery_target(&self, agent: &Agent) -> Result<(String, String), ServiceError> {
        let repo = self
            .inner
            .store
            .get_repo(agent.repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let Some(default_branch) = repo.default_branch().map(str::to_owned) else {
            return Err(ServiceError::NeedsSourceControl);
        };
        match git::origin_url(&repo.path).await? {
            None => Err(refuse(ContainerCode::NeedsRemote, NEEDS_REMOTE)),
            Some(url) if !is_https(&url) => {
                Err(refuse(ContainerCode::RemoteNotHttps, REMOTE_NOT_HTTPS))
            }
            Some(url) => Ok((default_branch, url)),
        }
    }

    /// The status one-shot (`sa-<id12>-status`, [`STATUS_TIMEOUT`], no
    /// credential; the script's third parameter is the delivered commit, else
    /// empty): what the volume's clone holds, each value it could not read a
    /// `None`. `container_unavailable` (the engine-not-running sentence) only
    /// when the run cannot start, exits non-zero, times out or prints what
    /// [`read_status`] cannot read.
    pub(super) async fn container_status(
        &self,
        agent: &Agent,
        engine: &ContainerEngine,
        ready: &ReadyEngine,
        default_branch: &str,
    ) -> Result<Status, ServiceError> {
        let name = ContainerNames::of(agent.id).status;
        let delivered = agent.delivery.as_ref().map_or("", |d| d.commit.as_str());
        let branch = agent.branch.as_deref().unwrap_or_default();
        let args = one_shot_args(
            &name,
            &self.labels_of(agent.id),
            &ready.image.name,
            &[],
            STATUS_SCRIPT,
            &[default_branch, branch, delivered],
        );
        let ran = engine
            .one_shot(
                &ready.file,
                &self.inner.paths.home,
                &name,
                &args,
                &[],
                STATUS_TIMEOUT,
            )
            .await;
        match ran {
            Ok(called) if called.status == Some(0) => {
                read_status(&called.stdout).ok_or_else(|| unavailable(NOT_RUNNING))
            }
            _ => Err(unavailable(NOT_RUNNING)),
        }
    }

    /// The push one-shot (`sa-<id12>-push`, [`PUSH_TIMEOUT`]): the commit the
    /// remote's branch is at. A push that exits non-zero is `delivery_failed`
    /// with the last line git printed, masked; one that does not finish in its
    /// time, with [`NOT_IN_TIME`]; one that prints no commit, with
    /// [`ANSWERED_NOTHING`]; one that cannot start is `container_unavailable`.
    async fn push_branch(&self, agent: &Agent, push: &Push<'_>) -> Result<String, ServiceError> {
        let name = ContainerNames::of(agent.id).push;
        let branch = agent.branch.as_deref().unwrap_or_default();
        let env_names: Vec<&str> = push.git.names().iter().map(String::as_str).collect();
        let args = one_shot_args(
            &name,
            &self.labels_of(agent.id),
            &push.ready.image.name,
            &env_names,
            PUSH_SCRIPT,
            &[CREDENTIAL_HELPER, branch, push.remote, push.host],
        );
        let ran = push
            .engine
            .one_shot(
                &push.ready.file,
                &self.inner.paths.home,
                &name,
                &args,
                push.git.values(),
                PUSH_TIMEOUT,
            )
            .await;
        let failed = |line: &str| refuse(ContainerCode::DeliveryFailed, delivery_failed(line));
        match ran {
            Ok(called) if called.status == Some(0) => {
                pushed_commit(&called).ok_or_else(|| failed(ANSWERED_NOTHING))
            }
            Ok(called) => Err(failed(&last_line_masked(&called, Some(push.masker)))),
            Err(CallFailed::TimedOut) => Err(failed(NOT_IN_TIME)),
            Err(CallFailed::Start(_)) => Err(unavailable(NOT_RUNNING)),
        }
    }

    /// Saves the delivery, reads the agent again and publishes it.
    async fn record_delivery(
        &self,
        id: AgentId,
        commit: String,
        branch: String,
        remote: String,
    ) -> Result<Agent, ServiceError> {
        let delivery = Delivery {
            commit,
            branch,
            remote,
            at: Utc::now(),
        };
        self.inner.store.set_agent_delivery(id, &delivery).await?;
        let saved = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        self.inner
            .bus
            .publish(EventKind::AgentUpdated(saved.clone()));
        Ok(saved)
    }

    /// The labels every container and volume of `agent` carries.
    fn labels_of(&self, agent: AgentId) -> Labels {
        Labels {
            home: home_label(&self.inner.paths.home),
            agent,
        }
    }
}

impl AgentService {
    /// The close's ask of a container agent's volumes. Answers the engine's
    /// file when the engine was ready (the removal after the close uses it),
    /// else `None`. Work not delivered is refused `undelivered_work` with
    /// [`UNDELIVERED_WORK`]; an engine that cannot answer, with the same code
    /// and the engine's own sentence; both unless `discard_undelivered`.
    pub(super) async fn ask_before_close(
        &self,
        agent: &Agent,
        discard_undelivered: bool,
    ) -> Result<Option<PathBuf>, ServiceError> {
        let mut file = None;
        match self.work_to_lose(agent, &mut file).await {
            Ok(true) if !discard_undelivered => {
                Err(refuse(ContainerCode::UndeliveredWork, UNDELIVERED_WORK))
            }
            Ok(_) => Ok(file),
            Err(ServiceError::Container(_)) if discard_undelivered => Ok(file),
            Err(ServiceError::Container(refusal)) => {
                Err(refuse(ContainerCode::UndeliveredWork, refusal.sentence))
            }
            Err(other) => Err(other),
        }
    }

    /// Whether closing `agent` would lose work. A work volume the engine
    /// positively did not list holds none; a listing or a status that cannot
    /// be had is a refusal of the engine's, never "no work". `file` is set
    /// as soon as the engine is ready.
    async fn work_to_lose(
        &self,
        agent: &Agent,
        file: &mut Option<PathBuf>,
    ) -> Result<bool, ServiceError> {
        let image = self
            .inner
            .store
            .agent_defaults()
            .await?
            .isolation
            .container
            .image
            .unwrap_or_else(|| BUILT_IMAGE.to_owned());
        let (engine, ready) = self.ready_engine(true, &image).await?;
        *file = Some(ready.file.clone());
        let volumes = agent_volumes(&ready.file, &self.inner.paths.home, agent.id).await?;
        if !volumes.work {
            return Ok(false);
        }
        // A repository that is gone, or has no default branch, cannot happen
        // once the agent's row is saved (source control cannot be switched
        // off then, and the making reads the repository again under the
        // creation lock before it saves the row): it reads as the engine not
        // answering.
        let repo = self.inner.store.get_repo(agent.repo_id).await?;
        let Some(default_branch) = repo.as_ref().and_then(|r| r.default_branch()) else {
            return Err(unavailable(NOT_RUNNING));
        };
        let status = self
            .container_status(agent, &engine, &ready, default_branch)
            .await?;
        let delivered = agent.delivery.as_ref().map(|d| d.commit.as_str());
        Ok(status.undelivered(delivered))
    }

    /// After the close: both volumes removed with the engine's file the ask
    /// found ready, and the agent's folder. A removal that cannot be made
    /// (no ready engine, a failed or timed-out call) is logged by agent id
    /// and noted in the store as a sweep owed: the next start sweeps a closed
    /// agent's volumes even when the engine is not wanted then.
    pub(super) async fn remove_container_work(&self, agent: &Agent, file: Option<&Path>) {
        let names = ContainerNames::of(agent.id);
        let removed = match file {
            Some(file) => {
                let snapshot: Vec<_> = std::env::vars_os().collect();
                let args = volume_rm_args(&[&names.work, &names.home]);
                let ran = call(
                    file,
                    &self.inner.paths.home,
                    &args,
                    &[],
                    CALL_TIMEOUT,
                    &snapshot,
                )
                .await;
                matches!(ran, Ok(called) if called.status == Some(0))
            }
            None => false,
        };
        if !removed {
            tracing::warn!(agent_id = %agent.id, "could not remove the volumes of a closed container agent");
            // The start's sweep is owed, even when the engine is not wanted
            // then; only a full sweep clears the mark.
            if self.inner.store.owe_container_sweep().await.is_err() {
                tracing::warn!(agent_id = %agent.id, "could not note that a closed container agent's volumes are left to the start's sweep");
            }
        }
        // A folder left is empty and harmless.
        let _ = tokio::fs::remove_dir_all(self.inner.paths.agent_container_dir(agent.id)).await;
    }
}

/// What the push one-shot is run with, besides the agent.
struct Push<'a> {
    engine: &'a ContainerEngine,
    ready: &'a ReadyEngine,
    /// The push credential's variables, handed by name.
    git: &'a ContainerEnv,
    /// Masks the token in what git printed.
    masker: &'a Masker,
    /// The host repository's `origin`, a plain `https` address.
    remote: &'a str,
    /// The configured host in lower case: the one the helper is scoped to
    /// (never taken from the remote).
    host: &'a str,
}

/// What a push that exited 0 answers: the last line of standard output, when
/// it is a commit's 40 hex digits.
fn pushed_commit(called: &Called) -> Option<String> {
    let line = called
        .stdout
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())?;
    (line.len() == 40 && line.bytes().all(|b| b.is_ascii_hexdigit())).then(|| line.to_owned())
}

/// `https://github.com/<owner>/<repo>/compare/<base>...<branch>?expand=1`
/// for an https remote whose host is `github.com` (any case, no port, no user)
/// and whose path is two segments (a trailing `.git` or `/` dropped); the base
/// and the branch percent-encoded but for `A-Za-z0-9-._~/`. Else `None`.
pub(crate) fn compare_url(remote: &str, base: &str, branch: &str) -> Option<String> {
    let (scheme, rest) = remote.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let (host, path) = rest.split_once('/')?;
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    // The names GitHub gives; nothing that could carry a query or a path.
    let plain = |part: &str| {
        part.bytes().any(|b| b != b'.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    (plain(owner) && plain(repo)).then(|| {
        format!(
            "https://github.com/{owner}/{repo}/compare/{}...{}?expand=1",
            percent_encoded(base),
            percent_encoded(branch)
        )
    })
}

/// `text` with every byte but `A-Za-z0-9-._~/` as `%XX`.
fn percent_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The last line git printed, with the push token masked; when it printed
/// none, how the run ended.
fn last_line_masked(called: &Called, masker: Option<&Masker>) -> String {
    let line = called.last_line.clone().unwrap_or_else(|| {
        called.status.map_or_else(
            || "it was stopped".to_owned(),
            |status| format!("exit status {status}"),
        )
    });
    masker.map_or_else(|| line.clone(), |masker| masker.mask(&line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::ServiceError;

    #[test]
    fn each_code_has_its_wire_word_status_and_a_quiet_debug() {
        let words: Vec<&str> = ContainerCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            words,
            [
                "container_unavailable",
                "container_image_missing",
                "container_from_branch",
                "container_program_unsupported",
                "container_sign_in_needs_token",
                "container_env_collision",
                "container_work_missing",
                "container_clone_failed",
                "needs_remote",
                "remote_not_https",
                "undelivered_work",
                "needs_container",
                "nothing_to_deliver",
                "delivery_credential_missing",
                "delivery_failed",
                "image_building"
            ]
        );
        for c in ContainerCode::ALL {
            let bad_gateway = matches!(
                c,
                ContainerCode::CloneFailed | ContainerCode::DeliveryFailed
            );
            assert_eq!(
                c.status(),
                if bad_gateway {
                    StatusCode::BAD_GATEWAY
                } else {
                    StatusCode::CONFLICT
                }
            );
        }
        let e = ServiceError::Container(ContainerRefusal::new(
            ContainerCode::EnvCollision,
            env_collision("SA_SECRET_NAME"),
        ));
        assert_eq!(
            e.status_and_code(),
            (StatusCode::CONFLICT, "container_env_collision")
        );
        assert_eq!(
            e.to_string(),
            "The variable SA_SECRET_NAME is one the container engine's command needs here, so an agent in a container cannot be given it. Use another name."
        );
        assert_eq!(e.logged(), "refused: container_env_collision");
        assert!(!format!("{e:?}").contains("SA_SECRET_NAME"));
        assert_eq!(
            program_unsupported(AgentProgram::Agy),
            "agy does not run in a container yet. Choose Claude Code, or a worktree."
        );
        assert_eq!(
            clone_failed(&"x".repeat(300)).len(),
            "The clone of the repository failed: .".len() + 200
        );
        assert_eq!(
            delivery_failed("fatal: Authentication failed"),
            "The push to origin failed: fatal: Authentication failed."
        );
        assert_eq!(
            clone_failed("fatal: Could not read from remote repository."),
            "The clone of the repository failed: fatal: Could not read from remote repository."
        );
    }

    #[test]
    fn the_fixed_sentences_are_the_design_s() {
        assert_eq!(
            FROM_BRANCH,
            "A container starts from the remote's default branch, not from a branch of this computer."
        );
        assert_eq!(
            NEEDS_REMOTE,
            "A container delivers its work as a pull request, so the repository needs a remote. This one has none."
        );
        assert_eq!(
            REMOTE_NOT_HTTPS,
            "A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree."
        );
        assert_eq!(
            HOST_HINT,
            " [container_git]'s token is given only to its host (github.com unless the table names another)."
        );
        assert_eq!(
            SIGN_IN_NEEDS_TOKEN,
            "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a container cannot use. Give it a token: add CLAUDE_CODE_OAUTH_TOKEN to [agent_env] in secrets.toml (claude setup-token prints one)."
        );
        assert_eq!(
            WORK_MISSING,
            "The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent."
        );
        assert_eq!(
            UNDELIVERED_WORK,
            "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work."
        );
        assert_eq!(
            NEEDS_CONTAINER,
            "Only an agent in a container delivers by a push."
        );
        assert_eq!(NOTHING_TO_DELIVER, "This agent has no commits to deliver.");
        assert_eq!(
            DELIVERY_HOST_NOT_PLAIN,
            "Delivering needs a token, and a token is given only to a host named with no port."
        );
        assert_eq!(NOT_IN_TIME, "it did not finish in time");
    }

    #[test]
    fn deliver_says_how_to_give_a_token_in_each_of_its_forms() {
        let host = "example.invalid";
        let signs = |why: Option<&str>| HeldGit {
            signs_in: Some("Host Plug".into()),
            credential: None,
            why: why.map(str::to_owned),
        };
        let nobody = "Delivering needs a token for example.invalid: add [container_git] with a token to secrets.toml.";
        let someone = "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml.";
        assert_eq!(
            delivery_needs_token(host, &HeldGit::default(), false),
            nobody
        );
        assert_eq!(
            delivery_needs_token(host, &HeldGit::default(), true),
            format!("{nobody}{HOST_HINT}")
        );
        assert_eq!(delivery_needs_token(host, &signs(None), false), someone);
        assert_eq!(
            delivery_needs_token(
                host,
                &signs(Some("Host Plug cannot run now: Set its repositories first")),
                false
            ),
            format!("{someone} Host Plug cannot run now: Set its repositories first.")
        );
        assert_eq!(
            delivery_needs_token(host, &signs(None), true),
            format!("{someone}{HOST_HINT}")
        );
    }

    #[test]
    fn a_remote_s_host_is_lower_case_and_only_an_https_one_has_it() {
        for (url, host) in [
            ("https://github.com/octo/alpha.git", "github.com"),
            ("HTTPS://GitHub.COM/octo/alpha", "github.com"),
            ("https://git.example.org:8443/a/b", "git.example.org:8443"),
            ("https://github.com", "github.com"),
        ] {
            assert!(is_https(url), "{url}");
            assert_eq!(remote_host(url).as_deref(), Some(host), "{url}");
        }
        for url in [
            "http://github.com/octo/alpha",
            "git@github.com:octo/alpha.git",
            "ssh://git@github.com/octo/alpha",
            "",
        ] {
            assert!(!is_https(url) && remote_host(url).is_none(), "{url}");
        }
    }

    /// The `JoinError` of a task that panicked with `what`.
    async fn panicked(what: &'static str) -> tokio::task::JoinError {
        let task = tokio::spawn(async move {
            if !what.is_empty() {
                panic!("{what}");
            }
        });
        task.await
            .expect_err("a task that panics does not end well")
    }

    #[tokio::test]
    async fn a_making_that_panicked_panics_again() {
        let e = panicked("the making panicked").await;
        assert!(e.is_panic());
        let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| join_failed(e)))
            .expect_err("a panic is raised again, not answered");
        assert_eq!(
            again.downcast_ref::<String>().map(String::as_str),
            Some("the making panicked")
        );
    }

    #[tokio::test]
    async fn a_making_that_was_cancelled_answers_neutrally_not_with_the_engine_s_sentence() {
        let task = tokio::spawn(std::future::pending::<()>());
        task.abort();
        let e = task.await.expect_err("an aborted task is cancelled");
        assert!(e.is_cancelled());
        let Err(refused) = join_failed(e) else {
            panic!("a cancelled making made no agent")
        };
        assert_eq!(
            refused.status_and_code(),
            (StatusCode::CONFLICT, "container_unavailable")
        );
        assert_eq!(refused.to_string(), DAEMON_STOPPING);
        assert_ne!(refused.to_string(), NOT_RUNNING);
    }

    #[test]
    fn compare_url_is_github_s_only() {
        let compare = |remote: &str, branch: &str| compare_url(remote, "main", branch);
        let want = "https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1";
        for remote in [
            "https://github.com/octo/alpha.git",
            "https://github.com/octo/alpha",
            "https://GitHub.com/octo/alpha/",
            "https://github.com/octo/alpha.git/",
        ] {
            assert_eq!(
                compare(remote, "agent/mercury-1a2b3c4d").as_deref(),
                Some(want),
                "{remote}"
            );
        }
        assert_eq!(
            compare("https://github.com/octo/alpha.git", "agent/a b#c").as_deref(),
            Some("https://github.com/octo/alpha/compare/main...agent/a%20b%23c?expand=1")
        );
        assert_eq!(
            compare_url("https://github.com/octo/alpha", "release/1.x", "agent/é").as_deref(),
            Some("https://github.com/octo/alpha/compare/release/1.x...agent/%C3%A9?expand=1")
        );
        for remote in [
            "https://github.com:8443/octo/alpha",
            "https://example.invalid/octo/alpha",
            "https://github.com/octo",
            "https://github.com/octo/alpha/tree",
            "http://github.com/octo/alpha",
            "https://user@github.com/octo/alpha",
            "https://github.com//alpha",
            "https://github.com/octo/alpha?x=1",
            "git@github.com:octo/alpha.git",
            "",
        ] {
            assert_eq!(compare(remote, "agent/x"), None, "{remote}");
        }
    }

    #[test]
    fn a_refusal_debug_prints_the_code_only() {
        let r = ContainerRefusal::new(
            ContainerCode::ImageMissing,
            "The image secret-image is gone",
        );
        let shown = format!("{r:?}");
        assert!(shown.contains("container_image_missing") && !shown.contains("secret-image"));
    }
}
