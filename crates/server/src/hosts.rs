//! A repository's git host and the plugin that serves it: one resolution, which every route
//! that needs a repository's host calls. It names no provider.
//!
//! A repository's host is the one its `origin` names ([`read_identity`]); the plugin that
//! serves it is the one that holds it ([`PluginManager::host_holder`]), whatever its enabled
//! state. Nothing here logs an identity, an address or a path.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use axum::http::StatusCode;
use futures::StreamExt;
use smithagents_core::action::StartRunsRequest;
use smithagents_core::agent::{Isolation, Repo, MAX_BRANCH_BYTES};
use smithagents_core::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
    MAX_CLOSES_TITLE_CHARS, MAX_DRAFT_BODY_BYTES, MAX_PULL_REQUEST_BODY_BYTES,
    MAX_PULL_REQUEST_TITLE_CHARS,
};
use smithagents_core::ids::AgentId;
use smithagents_core::intent::{Intent, IntentOrigin, ItemStatus};
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_core::sign_ins::{SignIn, SignInKind, SignInState};
use smithagents_core::text::{hidden, keep_lines, line};
use smithagents_plugin_protocol::PullRequestBinding;
use tokio::time::Instant;

use crate::git;
use crate::plugins::{HostHolder, ManagerError, PluginManager};
use crate::repo_identity::{
    read_identity, IdentityRead, ALL_REMOTES_TIMEOUT, READS_AT_ONCE, REMOTE_READ_TIMEOUT,
};
use crate::service::ServiceError;
use crate::store::{Store, StoreError};

mod clone;
mod compare;
pub use clone::*;
pub use compare::*;

/// `no_remote`'s sentence.
pub const NO_REMOTE: &str = "This repository has no remote named origin on a host.";
/// `unreadable`'s sentence.
pub const REMOTE_UNREADABLE: &str = "This repository's remote could not be read in time.";
/// `no_remote`'s sentence for an `origin` holding a hidden character.
pub const REMOTE_HIDDEN: &str = "This repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host cannot be read. Set origin to its plain address, then try again.";

/// `repo`'s host: its `origin` read for at most [`REMOTE_READ_TIMEOUT`].
pub async fn host_of(plugins: &PluginManager, repo: &Repo) -> RepoHost {
    host_until(plugins, repo, Instant::now() + REMOTE_READ_TIMEOUT).await
}

/// Every repository with source control, in [`Store::list_repos`]' order, each as [`host_of`]
/// reads it: at most [`READS_AT_ONCE`] at a time, each for at most [`REMOTE_READ_TIMEOUT`],
/// all ending [`ALL_REMOTES_TIMEOUT`] after the first starts. The limits bound the reads of
/// `origin` only: the holder's status and its record are read after, once per repository.
///
/// # Errors
///
/// The store's, listing the repositories.
pub async fn repo_hosts(
    store: &Store,
    plugins: &PluginManager,
) -> Result<Vec<RepoHost>, StoreError> {
    repo_hosts_within(store, plugins, REMOTE_READ_TIMEOUT, ALL_REMOTES_TIMEOUT).await
}

/// [`repo_hosts`] with its two limits given.
pub(crate) async fn repo_hosts_within(
    store: &Store,
    plugins: &PluginManager,
    limit: Duration,
    overall: Duration,
) -> Result<Vec<RepoHost>, StoreError> {
    let repos = store
        .list_repos()
        .await?
        .into_iter()
        .filter(|repo| !repo.is_plain());
    let end = Instant::now() + overall;
    let hosts = futures::stream::iter(repos)
        .map(|repo| async move {
            // Run when a place is free, so its own limit starts then.
            let until = (Instant::now() + limit).min(end);
            host_until(plugins, &repo, until).await
        })
        // In the order of the list.
        .buffered(READS_AT_ONCE)
        .collect()
        .await;
    Ok(hosts)
}

/// `repo`'s host, its `origin` read until `until`.
async fn host_until(plugins: &PluginManager, repo: &Repo, until: Instant) -> RepoHost {
    host_read_until(plugins, repo, until).await.into_host()
}

/// What reading a repository's host found, so a caller that needs the holder's binding does
/// not ask the manager a second time.
pub(crate) enum HostRead {
    /// A plugin holds the host, whatever its state.
    Held(HeldHost),
    /// No plugin holds it, or its remote has no host to read: the host as it is told, and
    /// why a pull request from it is refused.
    Unheld(RepoHost, HostRefusal),
}

impl HostRead {
    /// The host as it is told.
    fn into_host(self) -> RepoHost {
        match self {
            HostRead::Held(held) => held.host,
            HostRead::Unheld(host, _) => host,
        }
    }
}

/// A host a plugin holds: the host as it is told, and what its pull request needs of the
/// holder.
pub(crate) struct HeldHost {
    host: RepoHost,
    holder: HostHolder,
    /// The repository's identity, in lower case.
    identity: String,
    /// The holder's name.
    plugin_name: String,
}

/// `repo`'s host, its `origin` read until `until`, and the plugin that holds it.
pub(crate) async fn host_read_until(
    plugins: &PluginManager,
    repo: &Repo,
    until: Instant,
) -> HostRead {
    let identity = match read_identity(repo, until).await {
        IdentityRead::Identity(identity) => identity,
        IdentityRead::NoRemote => {
            return no_host(repo, RepoHostState::NoRemote, HostCode::NoRemote, NO_REMOTE)
        }
        IdentityRead::Hidden => {
            return no_host(
                repo,
                RepoHostState::NoRemote,
                HostCode::NoRemote,
                REMOTE_HIDDEN,
            )
        }
        IdentityRead::Unreadable => {
            return no_host(
                repo,
                RepoHostState::Unreadable,
                HostCode::RemoteUnreadable,
                REMOTE_UNREADABLE,
            )
        }
    };
    // An identity has a path of at least two parts after its host.
    let host = identity.split('/').next().unwrap_or(&identity).to_owned();
    let Some(served) = served(plugins, &host).await else {
        let message = format!("No plugin serves {host}.");
        let refusal = HostRefusal::new(HostCode::NoHostPlugin, message.clone());
        let unserved = RepoHost {
            identity: Some(identity),
            ..unheld(repo, RepoHostState::NoPlugin, message)
        };
        return HostRead::Unheld(unserved, refusal);
    };
    let Served {
        holder,
        name,
        state,
        message,
    } = served;
    let ready = state == RepoHostState::Ready;
    let bound = holder.pull_request.as_ref();
    let listed = match bound {
        Some(binding) if ready => {
            is_listed(plugins, &holder.plugin_id, &binding.resource, &identity).await
        }
        _ => false,
    };
    let told = RepoHost {
        repo_id: repo.id,
        identity: Some(identity.clone()),
        plugin_id: Some(holder.plugin_id.clone()),
        plugin_name: Some(name.clone()),
        state,
        message,
        pull_requests: ready && bound.is_some(),
        listed,
    };
    HostRead::Held(HeldHost {
        host: told,
        holder,
        identity,
        plugin_name: name,
    })
}

/// A host with no plugin and no identity: `state` and its sentence, and the refusal of a
/// pull request from it, `code` with the same sentence.
fn no_host(repo: &Repo, state: RepoHostState, code: HostCode, message: &str) -> HostRead {
    HostRead::Unheld(
        unheld(repo, state, message.into()),
        HostRefusal::new(code, message),
    )
}

/// The plugin holding a host, as every route reads it: see [`served`].
pub(crate) struct Served {
    pub(crate) holder: HostHolder,
    /// The holder's name.
    pub(crate) name: String,
    /// `Ready`, `PluginOff` (turned off, or disabled) or `Unavailable`.
    pub(crate) state: RepoHostState,
    /// The state's sentence; `None` when ready.
    pub(crate) message: Option<String>,
}

/// The plugin holding `host` (in lower case), its name, and whether it can serve now, as
/// every route reads it: `Ready`, `PluginOff` (turned off, or disabled) or `Unavailable`,
/// with that state's sentence (`None` when ready). `None` when no plugin holds the host.
pub(crate) async fn served(plugins: &PluginManager, host: &str) -> Option<Served> {
    let holder = plugins.host_holder(host)?;
    let status = plugins.get(&holder.plugin_id).await?;
    let (state, message) = holder_state(&status, host);
    Some(Served {
        holder,
        name: status.name,
        state,
        message,
    })
}

/// A host with no plugin, and no identity: `state` and its sentence.
fn unheld(repo: &Repo, state: RepoHostState, message: String) -> RepoHost {
    RepoHost {
        repo_id: repo.id,
        identity: None,
        plugin_id: None,
        plugin_name: None,
        state,
        message: Some(message),
        pull_requests: false,
        listed: false,
    }
}

/// Which state the holder's status reads as, and its sentence (none for `ready`).
fn holder_state(status: &PluginStatus, host: &str) -> (RepoHostState, Option<String>) {
    let name = &status.name;
    let turned_off = || {
        (
            RepoHostState::PluginOff,
            Some(format!(
                "{name} serves {host} and is turned off. Turn on {name} to open pull requests and clone with its sign-in."
            )),
        )
    };
    if !status.enabled {
        return turned_off();
    }
    match &status.state {
        PluginState::Ready => (RepoHostState::Ready, None),
        // A status reads `Disabled` only for a plugin that is not enabled.
        PluginState::Disabled => turned_off(),
        PluginState::NeedsAuth { message, .. }
        | PluginState::NeedsSettings { message }
        | PluginState::NeedsSetup { message, .. }
        | PluginState::Failed { message }
        | PluginState::LoadFailed { message } => (
            RepoHostState::Unavailable,
            Some(format!("{name} cannot run now: {message}")),
        ),
    }
}

/// Whether the holder `plugin` stores, in `resource`, the record whose id is `identity` (in
/// lower case) and whose `repository` value reads the same in lower case. A record that cannot
/// be read is not listed, with a debug line naming the plugin's id only. A record the plugin
/// does not store is not listed and says nothing: that is the ordinary case.
async fn is_listed(plugins: &PluginManager, plugin: &str, resource: &str, identity: &str) -> bool {
    match plugins.link_keys(plugin, resource, identity).await {
        Ok(keys) => keys.repository.as_deref() == Some(identity),
        Err(ManagerError::UnknownRecord) => false,
        Err(_) => {
            tracing::debug!(plugin_id = %plugin, "a repository's record could not be read from its host's plugin");
            false
        }
    }
}

/// `no_branch`'s sentence.
const NO_BRANCH: &str = "This agent works in its folder, with no branch, so there is nothing to open a pull request from.";
/// `idea_pull_request`'s sentence.
const IDEA_PULL_REQUEST: &str = "This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.";

/// `not_delivered`'s sentence: an agent in a container has its work in the container until
/// it is delivered.
const NOT_DELIVERED: &str =
    "Deliver this agent's work first: a pull request is opened from a branch on the host.";

/// `invalid_pull_request`'s first sentence: what a request holds that is not a pull request.
pub const INVALID_PULL_REQUEST: &str = "A pull request needs a title of 1 to 256 characters on one line, a description of at most 64 KiB and a branch to merge into.";
/// `invalid_pull_request`'s second sentence: a character that is not shown.
pub const HIDDEN_IN_PULL_REQUEST: &str = "The title or the description holds a character that is not shown, such as a joiner or a variation selector in an emoji, so the request could not be shown as it would be sent. Remove it, then try again.";

/// Why an agent's pull request is refused: its code on the wire and its HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostCode {
    NoBranch,
    IdeaPullRequest,
    NotDelivered,
    NoRemote,
    RemoteUnreadable,
    NoHostPlugin,
    HostPluginOff,
    HostUnavailable,
    HostOpensNoPullRequests,
    HostSignedOut,
    RepositoryNotListed,
    PullRequestWaiting,
    InvalidPullRequest,
}

impl HostCode {
    /// Every code: the draft's checks in their order, then the start's two.
    pub const ALL: [HostCode; 13] = [
        HostCode::NoBranch,
        HostCode::IdeaPullRequest,
        HostCode::NotDelivered,
        HostCode::NoRemote,
        HostCode::RemoteUnreadable,
        HostCode::NoHostPlugin,
        HostCode::HostPluginOff,
        HostCode::HostUnavailable,
        HostCode::HostOpensNoPullRequests,
        HostCode::HostSignedOut,
        HostCode::RepositoryNotListed,
        HostCode::PullRequestWaiting,
        HostCode::InvalidPullRequest,
    ];

    /// The code on the wire.
    pub fn code(self) -> &'static str {
        match self {
            HostCode::NoBranch => "no_branch",
            HostCode::IdeaPullRequest => "idea_pull_request",
            HostCode::NotDelivered => "not_delivered",
            HostCode::NoRemote => "no_remote",
            HostCode::RemoteUnreadable => "remote_unreadable",
            HostCode::NoHostPlugin => "no_host_plugin",
            HostCode::HostPluginOff => "host_plugin_off",
            HostCode::HostUnavailable => "host_unavailable",
            HostCode::HostOpensNoPullRequests => "host_opens_no_pull_requests",
            HostCode::HostSignedOut => "host_signed_out",
            HostCode::RepositoryNotListed => "repository_not_listed",
            HostCode::PullRequestWaiting => "pull_request_waiting",
            HostCode::InvalidPullRequest => "invalid_pull_request",
        }
    }

    /// The answer's status: 400 for a request that is not a pull request, else a state that
    /// refuses.
    pub fn status(self) -> StatusCode {
        match self {
            HostCode::InvalidPullRequest => StatusCode::BAD_REQUEST,
            _ => StatusCode::CONFLICT,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only: a sentence may name a
/// repository or a plugin's own words.
#[derive(Clone, PartialEq, Eq)]
pub struct HostRefusal {
    pub code: HostCode,
    pub sentence: String,
    /// The id of the plugin that holds the host, once the checks have found it.
    pub plugin_id: Option<String>,
}

impl HostRefusal {
    pub fn new(code: HostCode, sentence: impl Into<String>) -> HostRefusal {
        HostRefusal {
            code,
            sentence: sentence.into(),
            plugin_id: None,
        }
    }

    /// This refusal, naming the plugin `id` that holds the host.
    #[must_use]
    pub fn with_plugin(mut self, id: impl Into<String>) -> HostRefusal {
        self.plugin_id = Some(id.into());
        self
    }
}

impl fmt::Debug for HostRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HostRefusal")
            .field(&self.code.code())
            .finish()
    }
}

/// The draft, and what the start needs of the holder. `Debug` prints the plugin's id and the
/// action's only: the folder's path and the draft's text are the person's.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PullRequestChecked {
    pub draft: PullRequestDraft,
    pub binding: PullRequestBinding,
    /// The repository's folder, where git reads a branch name.
    pub repo_root: PathBuf,
}

impl fmt::Debug for PullRequestChecked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PullRequestChecked")
            .field("plugin_id", &self.draft.plugin_id)
            .field("action", &self.binding.action)
            .finish_non_exhaustive()
    }
}

/// What the checks found of the host that serves a repository, once it is ready.
struct Target {
    identity: String,
    plugin_id: String,
    plugin_name: String,
    binding: PullRequestBinding,
}

fn refused(code: HostCode, sentence: impl Into<String>) -> ServiceError {
    ServiceError::Host(HostRefusal::new(code, sentence))
}

/// Agent `agent`'s pull request drafted, after the checks in this order: `agent_not_found`,
/// `no_branch`, `idea_pull_request`, `not_delivered`, the repository's host (`host_of`'s states but `ready`),
/// `host_opens_no_pull_requests`, `host_signed_out` (the holder's row in `sign_ins`, when it
/// has one, reads `signed_out` or `refused`), `repository_not_listed`. Runs git only to read
/// `origin`; changes nothing.
///
/// # Errors
///
/// `ServiceError::AgentNotFound`, `ServiceError::RepoNotFound`, `ServiceError::Host` with
/// the first refusal, or the store's.
pub async fn check_pull_request(
    store: &Store,
    plugins: &PluginManager,
    sign_ins: &[SignIn],
    agent: AgentId,
) -> Result<PullRequestChecked, ServiceError> {
    let agent = store
        .get_agent(agent)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    let Some(head) = agent.branch.clone() else {
        return Err(refused(HostCode::NoBranch, NO_BRANCH));
    };
    // An intent the store no longer has reads as no intent.
    let intent = match agent.intent_id {
        Some(id) => store.get_intent(id).await?,
        None => None,
    };
    let idea = intent
        .as_ref()
        .and_then(Intent::feedback_origin)
        .is_some_and(|origin| origin.idea.is_some());
    if idea {
        return Err(refused(HostCode::IdeaPullRequest, IDEA_PULL_REQUEST));
    }
    if agent.isolation == Isolation::Container && agent.delivery.is_none() {
        return Err(refused(HostCode::NotDelivered, NOT_DELIVERED));
    }
    let repo = store
        .get_repo(agent.repo_id)
        .await?
        .ok_or(ServiceError::RepoNotFound)?;
    let read = host_read_until(plugins, &repo, Instant::now() + REMOTE_READ_TIMEOUT).await;
    let target = ready_target(sign_ins, read).map_err(ServiceError::Host)?;
    let base = intent
        .as_ref()
        .and_then(|intent| intent.base_branch.clone())
        .unwrap_or_else(|| repo.default_branch().unwrap_or_default().to_owned());
    let criteria: Vec<&str> = intent
        .iter()
        .flat_map(|intent| &intent.content.criteria)
        .filter(|item| item.status == ItemStatus::Accepted)
        .map(|item| item.text.as_str())
        .collect();
    let closes = closes_of(plugins, &target, intent.as_ref()).await;
    let draft = PullRequestDraft {
        agent_id: agent.id,
        repository: target.identity,
        plugin_id: target.plugin_id,
        plugin_name: target.plugin_name,
        title: draft_title(intent.as_ref().map(|i| i.content.title.as_str()), &head),
        body: draft_body(&criteria),
        head,
        base,
        draft: false,
        offers_draft: target.binding.draft,
        closes,
    };
    Ok(PullRequestChecked {
        draft,
        binding: target.binding,
        repo_root: repo.path,
    })
}

/// `body` read as an [`OpenPullRequest`], in this order: its shape (not JSON, a member it
/// does not know, a member of another type, no `title` or `base`), its bounds (`title` 1 to
/// 256 characters, not only white space, with no `\n`, `\r`, U+0085, U+2028 or U+2029; `body`
/// at most 65,536 bytes; `base` 1 to [`MAX_BRANCH_BYTES`] bytes, not starting with `-`), each
/// refused with [`INVALID_PULL_REQUEST`]; then a character `text::hidden` names in `title` or
/// `base`, or in `body` but a `\n` and the `\r` of a `\r\n`, refused with
/// [`HIDDEN_IN_PULL_REQUEST`]. Never quotes what was sent.
///
/// # Errors
///
/// `invalid_pull_request` with one of the two sentences.
pub fn read_open_request(body: &[u8]) -> Result<OpenPullRequest, HostRefusal> {
    let invalid = || HostRefusal::new(HostCode::InvalidPullRequest, INVALID_PULL_REQUEST);
    let req: OpenPullRequest = serde_json::from_slice(body).map_err(|_| invalid())?;
    let breaks = |c: char| matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let shaped = (1..=MAX_PULL_REQUEST_TITLE_CHARS).contains(&req.title.chars().count())
        && !req.title.trim().is_empty()
        && !req.title.chars().any(breaks)
        && req.body.len() <= MAX_PULL_REQUEST_BODY_BYTES
        && (1..=MAX_BRANCH_BYTES).contains(&req.base.len())
        && !req.base.starts_with('-');
    if !shaped {
        return Err(invalid());
    }
    if req.title.chars().any(hidden) || req.base.chars().any(hidden) || !shows_as_sent(&req.body) {
        return Err(HostRefusal::new(
            HostCode::InvalidPullRequest,
            HIDDEN_IN_PULL_REQUEST,
        ));
    }
    Ok(req)
}

/// Whether `body` holds no character `text::hidden` names but its `\n` and the `\r` of a
/// `\r\n`.
fn shows_as_sent(body: &str) -> bool {
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        let line_break = c == '\n' || (c == '\r' && chars.peek() == Some(&'\n'));
        if !line_break && hidden(c) {
            return false;
        }
    }
    true
}

/// What `start_runs` is asked: `resource` the binding's, `targets` `[<identity>]`, `inputs`
/// `head` (the draft's), `base`, `title`, `body`, `draft` when the action declares it, and
/// `closes` (the draft's `closes` id) when asked. `base` is first read by git in
/// `repo_root`; `closes: true` with no draft `closes` is refused.
///
/// # Errors
///
/// `ServiceError::Host` (`invalid_pull_request`, [`INVALID_PULL_REQUEST`]) for a base git does
/// not take or a `closes` there is nothing to close; `ServiceError::Git` when git cannot run.
pub async fn start_request(
    checked: &PullRequestChecked,
    req: &OpenPullRequest,
) -> Result<StartRunsRequest, ServiceError> {
    let invalid = || refused(HostCode::InvalidPullRequest, INVALID_PULL_REQUEST);
    if !git::is_valid_branch_name(&checked.repo_root, &req.base).await? {
        return Err(invalid());
    }
    let draft = &checked.draft;
    let mut inputs = serde_json::json!({
        "head": draft.head,
        "base": req.base,
        "title": req.title,
        "body": req.body,
    });
    if checked.binding.draft {
        inputs["draft"] = req.draft.into();
    }
    if req.closes {
        let closes = draft.closes.as_ref().ok_or_else(invalid)?;
        inputs["closes"] = closes.id.clone().into();
    }
    Ok(StartRunsRequest {
        resource: Some(checked.binding.resource.clone()),
        targets: vec![draft.repository.clone()],
        inputs,
    })
}

/// `pull_request_waiting` for `identity`.
pub fn waiting(identity: &str) -> HostRefusal {
    HostRefusal::new(
        HostCode::PullRequestWaiting,
        format!("A pull request for {identity} is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again."),
    )
}

/// The host's checks, in order: its state, `host_opens_no_pull_requests`, `host_signed_out`
/// and `repository_not_listed`.
fn ready_target(sign_ins: &[SignIn], read: HostRead) -> Result<Target, HostRefusal> {
    let held = match read {
        HostRead::Held(held) => held,
        HostRead::Unheld(_, refusal) => return Err(refusal),
    };
    let HeldHost {
        host,
        holder,
        identity,
        plugin_name,
    } = held;
    // The holder, its name and its binding all come from the one reading that made `host`.
    if let Some(refusal) = refusal_of(&host) {
        return Err(refusal.with_plugin(&holder.plugin_id));
    }
    let plugin_id = holder.plugin_id;
    let name = identity.split('/').next().unwrap_or(&identity);
    let binding = holder.pull_request.filter(|_| host.pull_requests);
    let Some(binding) = binding else {
        return Err(HostRefusal::new(
            HostCode::HostOpensNoPullRequests,
            format!("{plugin_name} serves {name} but opens no pull requests."),
        )
        .with_plugin(&plugin_id));
    };
    if let Some(refusal) = signed_out(sign_ins, &plugin_id, &plugin_name) {
        return Err(refusal.with_plugin(&plugin_id));
    }
    if !host.listed {
        return Err(HostRefusal::new(
            HostCode::RepositoryNotListed,
            format!(
                "{identity} is not among the repositories {plugin_name} lists on this runtime. Check {plugin_name}'s settings, then try again."
            ),
        )
        .with_plugin(&plugin_id));
    }
    Ok(Target {
        identity,
        plugin_id,
        plugin_name,
        binding,
    })
}

/// A sign-in state in the words the app shows for it, in lower case.
pub(crate) fn sign_in_words(state: SignInState) -> &'static str {
    match state {
        SignInState::SignedIn => "signed in",
        SignInState::SignedOut => "signed out",
        SignInState::Refused => "refused",
        SignInState::OtherSignIn => "another sign-in",
        SignInState::Unknown => "cannot tell",
        SignInState::Unchecked => "not checked",
    }
}

/// `host_signed_out`, when the holder's row in `sign_ins` reads `signed_out` or `refused`.
fn signed_out(sign_ins: &[SignIn], plugin_id: &str, plugin_name: &str) -> Option<HostRefusal> {
    let row = sign_ins.iter().find(|row| {
        row.kind == SignInKind::Plugin && row.plugin_id.as_deref() == Some(plugin_id)
    })?;
    let reading = match row.state {
        SignInState::SignedOut | SignInState::Refused => sign_in_words(row.state),
        SignInState::SignedIn
        | SignInState::OtherSignIn
        | SignInState::Unknown
        | SignInState::Unchecked => return None,
    };
    let said = row.message.as_deref().unwrap_or(reading);
    Some(HostRefusal::new(
        HostCode::HostSignedOut,
        format!("{plugin_name} is not signed in on this runtime: {said}"),
    ))
}

/// A host's state as the refusal it is; `None` for `ready`.
fn refusal_of(host: &RepoHost) -> Option<HostRefusal> {
    let code = match host.state {
        RepoHostState::Ready => return None,
        RepoHostState::NoRemote => HostCode::NoRemote,
        RepoHostState::Unreadable => HostCode::RemoteUnreadable,
        RepoHostState::NoPlugin => HostCode::NoHostPlugin,
        RepoHostState::PluginOff => HostCode::HostPluginOff,
        RepoHostState::Unavailable => HostCode::HostUnavailable,
    };
    Some(HostRefusal::new(
        code,
        host.message.clone().unwrap_or_default(),
    ))
}

/// The intent's title as one line, or `Changes from <head>` when it has none to show.
fn draft_title(intent_title: Option<&str>, head: &str) -> String {
    intent_title
        .map(|title| line(title, MAX_PULL_REQUEST_TITLE_CHARS))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| {
            line(
                &format!("Changes from {head}"),
                MAX_PULL_REQUEST_TITLE_CHARS,
            )
        })
}

/// The accepted criteria as a list under `## Acceptance criteria` (empty for none, or when
/// not even the first fits), cut at the end of a line to fit [`MAX_DRAFT_BODY_BYTES`].
fn draft_body(criteria: &[&str]) -> String {
    if criteria.is_empty() {
        return String::new();
    }
    let mut text = String::from(CRITERIA_HEADING);
    for criterion in criteria {
        text.push_str("- ");
        text.push_str(criterion);
        text.push('\n');
    }
    let mut text = keep_lines(&text);
    if text.len() > MAX_DRAFT_BODY_BYTES {
        let mut end = MAX_DRAFT_BODY_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(text[..end].rfind('\n').map_or(0, |at| at + 1));
        // Not even the first criterion fits: no heading over nothing.
        if text == CRITERIA_HEADING {
            text.clear();
        }
    }
    text
}

/// The line over the criteria in a draft's description.
const CRITERIA_HEADING: &str = "## Acceptance criteria\n\n";

/// The ticket the intent was made from, when the binding takes one, it is a record of the
/// holder's own resource for it and it names this repository (in lower case); else `None`,
/// whatever the reason.
async fn closes_of(
    plugins: &PluginManager,
    target: &Target,
    intent: Option<&Intent>,
) -> Option<ClosesIssue> {
    let resource = target.binding.closes.as_deref()?;
    let Some(IntentOrigin::Record(record)) = intent.and_then(|intent| intent.origin.as_ref())
    else {
        return None;
    };
    if record.plugin_id != target.plugin_id || record.resource != resource {
        return None;
    }
    let ticket = plugins
        .ticket(&target.plugin_id, resource, &record.id)
        .await
        .ok()?;
    let repository = ticket.repository.as_ref().map(|r| r.to_lowercase());
    if repository.as_deref() != Some(target.identity.as_str()) {
        return None;
    }
    Some(ClosesIssue {
        id: record.id.clone(),
        reference: ticket.reference.unwrap_or_else(|| record.id.clone()),
        title: line(&ticket.title, MAX_CLOSES_TITLE_CHARS),
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;

    use chrono::{DateTime, TimeDelta, Utc};
    use smithagents_core::agent::SourceControl;
    use smithagents_core::ids::RepoId;
    use smithagents_plugin_host::{CommandFinder, StaticSecrets};
    use tempfile::TempDir;

    use super::*;
    use crate::events::EventBus;
    use crate::plugins::ManagerConfig;

    /// Awaits `read` for at most 30 s: a read that does not end in its own limit fails the
    /// test, by name, and does not hang the test binary.
    async fn ending<T>(what: &str, read: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(30), read)
            .await
            .unwrap_or_else(|_| panic!("{what} did not end in its own limit"))
    }

    /// A manager over no plugin; its finder searches only `scratch`, the test's own empty
    /// folder.
    async fn manager(scratch: &Path) -> PluginManager {
        PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            Vec::new(),
            ManagerConfig {
                commands: CommandFinder::new(vec![scratch.to_path_buf()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap()
    }

    /// Runs git in `dir` with a fixed identity, panicking on failure.
    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A git repository at `<tmp>/<name>` with one commit, and `origin` at `remote` when there
    /// is one (a made-up address, never fetched from).
    fn repo_dir(tmp: &TempDir, name: &str, remote: Option<&str>) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        if let Some(remote) = remote {
            git(&dir, &["remote", "add", "origin", remote]);
        }
        dir
    }

    /// Makes the repository at `dir` stop on a pipe nobody writes to: git opens the included
    /// file to read it, and the pipe holds it there.
    fn include_a_pipe(dir: &Path, pipe: &Path) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(".git/config"))
            .unwrap()
            .write_all(format!("[include]\n\tpath = {}\n", pipe.display()).as_bytes())
            .unwrap();
    }

    /// A pipe nobody writes to, in `tmp`.
    fn never_written(tmp: &TempDir) -> PathBuf {
        let pipe = tmp.path().join("never-written");
        let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
        assert!(made.success());
        pipe
    }

    /// Stores `dir`, `age` seconds after a fixed time, with source control when `git` is true.
    async fn add(store: &Store, dir: PathBuf, age: i64, git: bool) -> Repo {
        let start: DateTime<Utc> = "2026-11-01T00:00:00Z".parse().unwrap();
        let repo = Repo {
            id: RepoId::new(),
            path: dir,
            source_control: git.then(|| SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: start + TimeDelta::seconds(age),
        };
        store.insert_repo(&repo).await.unwrap();
        repo
    }

    #[tokio::test]
    async fn a_remote_that_does_not_answer_reads_unreadable_in_its_time() {
        let tmp = TempDir::new().unwrap();
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        let pipe = never_written(&tmp);
        let stuck = repo_dir(&tmp, "stuck", None);
        include_a_pipe(&stuck, &pipe);
        add(&store, stuck, 0, true).await;
        let fine = repo_dir(&tmp, "fine", Some("https://git.example.org/team/fine.git"));
        add(&store, fine, 1, true).await;
        let began = std::time::Instant::now();
        let hosts = ending(
            "the reads",
            repo_hosts_within(
                &store,
                &manager,
                Duration::from_secs(5),
                Duration::from_secs(60),
            ),
        )
        .await
        .unwrap();
        // The stuck read is cut at its own limit, well before the overall one.
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(
            (
                hosts[0].state,
                hosts[0].identity.as_deref(),
                hosts[0].message.as_deref()
            ),
            (RepoHostState::Unreadable, None, Some(REMOTE_UNREADABLE))
        );
        assert_eq!(hosts[1].state, RepoHostState::NoPlugin);
        assert_eq!(
            hosts[1].message.as_deref(),
            Some("No plugin serves git.example.org.")
        );
    }

    #[tokio::test]
    async fn the_reads_end_together_at_their_overall_limit() {
        let tmp = TempDir::new().unwrap();
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        let pipe = never_written(&tmp);
        // Three repositories whose remote never answers, each with a limit of 5 s, all of 500 ms.
        for (age, name) in [(0, "one"), (1, "two"), (2, "three")] {
            let dir = repo_dir(&tmp, name, None);
            include_a_pipe(&dir, &pipe);
            add(&store, dir, age, true).await;
        }
        let began = std::time::Instant::now();
        let hosts = ending(
            "the reads",
            repo_hosts_within(
                &store,
                &manager,
                Duration::from_secs(5),
                Duration::from_millis(500),
            ),
        )
        .await
        .unwrap();
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(hosts.len(), 3);
        assert!(
            hosts.iter().all(|h| h.state == RepoHostState::Unreadable),
            "{hosts:?}"
        );
    }

    #[tokio::test]
    async fn a_folder_without_source_control_reads_no_remote_and_runs_no_git() {
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        // A plain repository row whose path does not exist: git would fail on it.
        let plain = add(&store, PathBuf::from("/no/such/folder"), 0, false).await;
        let host = host_of(&manager, &plain).await;
        assert_eq!(
            (host.state, host.message.as_deref()),
            (RepoHostState::NoRemote, Some(NO_REMOTE))
        );
        assert_eq!(host.identity, None);
        // The list leaves it out.
        let hosts = repo_hosts(&store, &manager).await.unwrap();
        assert!(hosts.is_empty(), "{hosts:?}");
    }

    #[test]
    fn the_title_is_one_line_and_falls_back_to_the_branch() {
        assert_eq!(
            draft_title(Some("  Parser\nreads  "), "agent/a"),
            "Parser reads"
        );
        assert_eq!(
            draft_title(Some("\u{200b}\u{fe0f}"), "agent/a"),
            "Changes from agent/a"
        );
        assert_eq!(draft_title(None, "agent/a"), "Changes from agent/a");
        assert_eq!(
            draft_title(Some(&"t".repeat(300)), "agent/a")
                .chars()
                .count(),
            MAX_PULL_REQUEST_TITLE_CHARS
        );
    }

    #[test]
    fn the_body_lists_the_criteria_and_is_cut_at_a_line_s_end() {
        assert_eq!(draft_body(&[]), "");
        assert_eq!(
            draft_body(&["One", "Two\u{200d}"]),
            "## Acceptance criteria\n\n- One\n- Two \n"
        );
        let long = "c".repeat(1_000);
        let many: Vec<&str> = std::iter::repeat_n(long.as_str(), 70).collect();
        let body = draft_body(&many);
        assert!(body.len() <= MAX_DRAFT_BODY_BYTES, "{}", body.len());
        assert!(body.ends_with(&format!("- {long}\n")));
    }

    #[test]
    fn a_cut_never_splits_a_character_and_leaves_no_lone_heading() {
        // Two-byte characters, so that byte 61,440 falls inside one.
        let wide = "\u{e9}".repeat(499);
        let many: Vec<&str> = std::iter::repeat_n(wide.as_str(), 70).collect();
        let body = draft_body(&many);
        assert!(body.len() <= MAX_DRAFT_BODY_BYTES, "{}", body.len());
        assert!(body.ends_with(&format!("- {wide}\n")));
        assert_eq!(body.matches("- ").count(), 61);
        // Not even the first criterion fits.
        let huge = "c".repeat(MAX_DRAFT_BODY_BYTES + 1);
        assert_eq!(draft_body(&[huge.as_str(), "Two"]), "");
    }

    #[test]
    fn each_host_state_but_ready_is_its_refusal() {
        let host = |state: RepoHostState, message: Option<&str>| RepoHost {
            repo_id: RepoId::new(),
            identity: None,
            plugin_id: None,
            plugin_name: None,
            state,
            message: message.map(Into::into),
            pull_requests: false,
            listed: false,
        };
        assert_eq!(refusal_of(&host(RepoHostState::Ready, None)), None);
        for (state, code) in [
            (RepoHostState::NoRemote, HostCode::NoRemote),
            (RepoHostState::Unreadable, HostCode::RemoteUnreadable),
            (RepoHostState::NoPlugin, HostCode::NoHostPlugin),
            (RepoHostState::PluginOff, HostCode::HostPluginOff),
            (RepoHostState::Unavailable, HostCode::HostUnavailable),
        ] {
            assert_eq!(
                refusal_of(&host(state, Some("its sentence"))),
                Some(HostRefusal::new(code, "its sentence")),
                "{state:?}"
            );
        }
    }

    #[test]
    fn each_code_is_named_and_has_its_status() {
        // Each code beside its name and its status, written out: the conflicts, and the one
        // code that is the caller's mistake.
        let table = [
            (HostCode::NoBranch, "no_branch", 409),
            (HostCode::IdeaPullRequest, "idea_pull_request", 409),
            (HostCode::NotDelivered, "not_delivered", 409),
            (HostCode::NoRemote, "no_remote", 409),
            (HostCode::RemoteUnreadable, "remote_unreadable", 409),
            (HostCode::NoHostPlugin, "no_host_plugin", 409),
            (HostCode::HostPluginOff, "host_plugin_off", 409),
            (HostCode::HostUnavailable, "host_unavailable", 409),
            (
                HostCode::HostOpensNoPullRequests,
                "host_opens_no_pull_requests",
                409,
            ),
            (HostCode::HostSignedOut, "host_signed_out", 409),
            (HostCode::RepositoryNotListed, "repository_not_listed", 409),
            (HostCode::PullRequestWaiting, "pull_request_waiting", 409),
            (HostCode::InvalidPullRequest, "invalid_pull_request", 400),
        ];
        assert_eq!(table.len(), HostCode::ALL.len());
        for (code, name, status) in table {
            assert_eq!(code.code(), name, "{code:?}");
            assert_eq!(code.status().as_u16(), status, "{code:?}");
        }
        assert_eq!(HostCode::ALL, table.map(|(code, _, _)| code));
        let refusal = HostRefusal::new(HostCode::NoBranch, "names git.example.com/octo/alpha");
        assert_eq!(format!("{refusal:?}"), "HostRefusal(\"no_branch\")");
        assert_eq!(ServiceError::Host(refusal).logged(), "refused: no_branch");
    }

    #[test]
    fn a_body_is_never_quoted_in_its_refusal() {
        let refusal =
            read_open_request(br#"{"title": "T", "base": "main", "secret-member": "quoted?"}"#)
                .unwrap_err();
        assert_eq!(
            (refusal.code, refusal.sentence.as_str()),
            (HostCode::InvalidPullRequest, INVALID_PULL_REQUEST)
        );
    }

    #[tokio::test]
    async fn an_origin_holding_a_hidden_character_reads_no_remote_with_its_own_sentence() {
        let tmp = TempDir::new().unwrap();
        let scratch = TempDir::new().unwrap();
        let manager = manager(scratch.path()).await;
        let store = Store::open_in_memory().await.unwrap();
        let joined = repo_dir(
            &tmp,
            "joined",
            Some("https://git.example.com/octo/al\u{200b}pha.git"),
        );
        let joined = add(&store, joined, 0, true).await;
        // A control character reads the same: a tab inside the path.
        let tabbed = repo_dir(
            &tmp,
            "tabbed",
            Some("https://git.example.com/octo/al\tpha.git"),
        );
        let tabbed = add(&store, tabbed, 1, true).await;
        for repo in [&joined, &tabbed] {
            let host = host_of(&manager, repo).await;
            assert_eq!(
                (
                    host.state,
                    host.identity.as_deref(),
                    host.message.as_deref()
                ),
                (RepoHostState::NoRemote, None, Some(REMOTE_HIDDEN))
            );
        }
    }
}
