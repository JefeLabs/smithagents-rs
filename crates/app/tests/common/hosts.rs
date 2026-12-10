//! A repository's host for the tests, built by hand as the daemon serves it, and
//! [`FakeHosts`], which stands in for the link's host commands: it records each call and
//! answers it when the test says so. Every value is made up.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_app::link::{HostCommands, LinkError};
use smithagents_client::ClientError;
use smithagents_core::action::ActionBatch;
use smithagents_core::agent::{Repo, SourceControl};
use smithagents_core::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::plugin::{PluginState, PluginStatus};

use super::tools::{field, resource, role, tool, view};

/// One host command, as a view sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCall {
    RepoHosts,
    Clone { path: PathBuf, address: String },
    Draft(AgentId),
    Open(AgentId, OpenPullRequest),
}

/// The answers of one command: queued ones first, then the senders of the calls held.
struct Replies<T> {
    queued: RefCell<VecDeque<Result<T, LinkError>>>,
    held: RefCell<Vec<oneshot::Sender<Result<T, LinkError>>>>,
}

impl<T> Default for Replies<T> {
    fn default() -> Self {
        Self {
            queued: RefCell::default(),
            held: RefCell::default(),
        }
    }
}

impl<T: 'static> Replies<T> {
    /// The next queued answer at once, else a call held until `release` (or for ever).
    fn reply(&self) -> LocalBoxFuture<'static, Result<T, LinkError>> {
        if let Some(answer) = self.queued.borrow_mut().pop_front() {
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.held.borrow_mut().push(tx);
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }

    /// Answers the oldest call held; one given up meanwhile takes nothing.
    fn release(&self, answer: Result<T, LinkError>) {
        let mut held = self.held.borrow_mut();
        assert!(!held.is_empty(), "no call is held");
        let _ = held.remove(0).send(answer);
    }
}

/// Host commands for tests: each call recorded; answered with the next queued result, else
/// held until the test releases it (or for ever).
#[derive(Default)]
pub struct FakeHosts {
    sent: RefCell<Vec<HostCall>>,
    hosts: Replies<Vec<RepoHost>>,
    clone: Replies<Repo>,
    draft: Replies<PullRequestDraft>,
    open: Replies<ActionBatch>,
}

impl FakeHosts {
    /// The daemon's refusal with this status, code and message.
    pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }

    pub fn answer_hosts(&self, answer: Result<Vec<RepoHost>, LinkError>) {
        self.hosts.queued.borrow_mut().push_back(answer);
    }

    /// Answers the oldest hosts read that is held.
    pub fn release_hosts(&self, answer: Result<Vec<RepoHost>, LinkError>) {
        self.hosts.release(answer);
    }

    pub fn answer_clone(&self, answer: Result<Repo, LinkError>) {
        self.clone.queued.borrow_mut().push_back(answer);
    }

    /// Answers the oldest clone that is held.
    pub fn release_clone(&self, answer: Result<Repo, LinkError>) {
        self.clone.release(answer);
    }

    pub fn answer_draft(&self, answer: Result<PullRequestDraft, LinkError>) {
        self.draft.queued.borrow_mut().push_back(answer);
    }

    /// Answers the oldest draft read that is held.
    pub fn release_draft(&self, answer: Result<PullRequestDraft, LinkError>) {
        self.draft.release(answer);
    }

    /// Answers the oldest pull request open that is held.
    pub fn release_open(&self, answer: Result<ActionBatch, LinkError>) {
        self.open.release(answer);
    }

    pub fn answer_open(&self, answer: Result<ActionBatch, LinkError>) {
        self.open.queued.borrow_mut().push_back(answer);
    }

    /// Each clone sent: its folder and its address.
    pub fn clones(&self) -> Vec<(PathBuf, String)> {
        self.sent
            .borrow()
            .iter()
            .filter_map(|call| match call {
                HostCall::Clone { path, address } => Some((path.clone(), address.clone())),
                HostCall::RepoHosts | HostCall::Draft(_) | HostCall::Open(..) => None,
            })
            .collect()
    }

    pub fn sent(&self) -> Vec<HostCall> {
        self.sent.borrow().clone()
    }

    /// How many hosts reads were sent.
    pub fn reads(&self) -> usize {
        self.sent
            .borrow()
            .iter()
            .filter(|c| **c == HostCall::RepoHosts)
            .count()
    }
}

impl HostCommands for FakeHosts {
    fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>> {
        self.sent.borrow_mut().push(HostCall::RepoHosts);
        self.hosts.reply()
    }

    fn clone_repo(
        &self,
        path: &Path,
        clone_from: &str,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        self.sent.borrow_mut().push(HostCall::Clone {
            path: path.to_owned(),
            address: clone_from.to_owned(),
        });
        self.clone.reply()
    }

    fn agent_pull_request_draft(
        &self,
        agent: AgentId,
    ) -> LocalBoxFuture<'static, Result<PullRequestDraft, LinkError>> {
        self.sent.borrow_mut().push(HostCall::Draft(agent));
        self.draft.reply()
    }

    fn open_agent_pull_request(
        &self,
        agent: AgentId,
        req: OpenPullRequest,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.sent.borrow_mut().push(HostCall::Open(agent, req));
        self.open.reply()
    }
}

/// `agent`'s draft for `git.example.com/octo/alpha` by `Host Plug`: head
/// `agent/mercury-1a2b3c4d`, base `main`, title `Parser reads an empty file`, body
/// `Two lines.\nAnd more.`, `offers_draft` as given, and `closes`.
pub fn pull_request_draft(
    agent: AgentId,
    offers_draft: bool,
    closes: Option<ClosesIssue>,
) -> PullRequestDraft {
    PullRequestDraft {
        agent_id: agent,
        repository: "git.example.com/octo/alpha".into(),
        plugin_id: "hostplug".into(),
        plugin_name: "Host Plug".into(),
        head: "agent/mercury-1a2b3c4d".into(),
        base: "main".into(),
        title: "Parser reads an empty file".into(),
        body: "Two lines.\nAnd more.".into(),
        draft: false,
        offers_draft,
        closes,
    }
}

/// A host of `repo` in `state`, held by no plugin.
pub fn repo_host(
    repo_id: RepoId,
    identity: Option<&str>,
    state: RepoHostState,
    message: Option<&str>,
) -> RepoHost {
    RepoHost {
        repo_id,
        identity: identity.map(str::to_owned),
        plugin_id: None,
        plugin_name: None,
        state,
        message: message.map(str::to_owned),
        pull_requests: false,
        listed: false,
    }
}

/// `identity`'s host for `repo`, ready, held by `hostplug` (`Host Plug`), binding pull
/// requests and listing it.
pub fn ready_host(repo_id: RepoId, identity: &str) -> RepoHost {
    RepoHost {
        plugin_id: Some("hostplug".into()),
        plugin_name: Some("Host Plug".into()),
        pull_requests: true,
        listed: true,
        ..repo_host(repo_id, Some(identity), RepoHostState::Ready, None)
    }
}

/// The id the tests' repository `alpha` keeps from one call to the next.
pub const ALPHA_REPO: &str = "6f1c0b2e-2d4a-4c55-9a51-0c3e8f2b7d10";

/// A repository `id` at `path` with git, default branch `main`, made 2026-11-20 09:00 UTC.
pub fn git_repo(id: RepoId, path: &str) -> Repo {
    Repo {
        id,
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: "2026-11-20T09:00:00Z"
            .parse()
            .unwrap_or_else(|e| panic!("a time: {e}")),
    }
}

/// The made-up host plugin `hostplug` (`Host Plug`), ready, enabled, providing `host`, with
/// one tool `hostplug:repos` over its resource `repos` of shape `repository`: the fields
/// `repository` (role `repository`) and `clone_url` (role `clone_url`).
pub fn host_plugin_status() -> PluginStatus {
    let repos = resource(
        "repos",
        "Repositories",
        Some("repository"),
        3600,
        1,
        vec![
            role(field("repository", "Repository", "text"), "repository"),
            role(field("clone_url", "Clone address", "text"), "clone_url"),
        ],
    );
    let repos_view = view("repos", "repos", &["title"], &[], None);
    PluginStatus {
        id: "hostplug".into(),
        name: "Host Plug".into(),
        version: "0.1.0".into(),
        host: "wasm".into(),
        builtin: false,
        enabled: true,
        state: PluginState::Ready,
        hosts: vec!["git.example.com".into()],
        secrets: Vec::new(),
        settings: Vec::new(),
        resources: vec![repos],
        icon: None,
        tools: vec![tool(
            "hostplug",
            "repos",
            "Repositories",
            None,
            "bottom",
            repos_view.clone(),
        )],
        views: vec![repos_view],
        not_honoured: Vec::new(),
        provides: vec!["host".into()],
        git_hosts: Vec::new(),
        actions: Vec::new(),
    }
}
