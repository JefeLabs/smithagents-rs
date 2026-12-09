//! The commands the app sends to the daemon about a repository's host. The one read, `GET
//! /v1/repos/hosts`, tells the model nothing: the hosts watch dispatches the answer it wants
//! kept. Nothing here logs: a host's identity and a plugin's sentence are text the app does
//! not control.

use std::path::Path;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_core::action::ActionBatch;
use smithagents_core::agent::Repo;
use smithagents_core::hosts::{OpenPullRequest, PullRequestDraft, RepoHost};
use smithagents_core::ids::AgentId;

use super::{DaemonLink, LinkError};
use crate::model::Action;

/// The commands of a repository's host. [`DaemonLink`] is the production implementation;
/// headless tests inject a fake through `ShellOptions::host_commands`. The futures are
/// `'static` and need not be `Send`, as for [`AgentCommands`](super::AgentCommands).
pub trait HostCommands {
    /// `GET /v1/repos/hosts`.
    fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>>;
    /// Clones `clone_from` into `path` and adds it; the link tells the UI with
    /// `Action::RepoAdded`.
    fn clone_repo(
        &self,
        path: &Path,
        clone_from: &str,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>>;
    /// `GET /v1/agents/{id}/pull-request`: what the daemon would ask the host's plugin for.
    fn agent_pull_request_draft(
        &self,
        agent: AgentId,
    ) -> LocalBoxFuture<'static, Result<PullRequestDraft, LinkError>>;
    /// `POST /v1/agents/{id}/pull-request`: asks the host's plugin to plan the pull request.
    /// The run it answers is the caller's to put in the model.
    fn open_agent_pull_request(
        &self,
        agent: AgentId,
        req: OpenPullRequest,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>>;
}

impl HostCommands for DaemonLink {
    fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.repo_hosts().await?) })
            .boxed_local()
    }

    fn clone_repo(
        &self,
        path: &Path,
        clone_from: &str,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        let path = path.to_owned();
        let clone_from = clone_from.to_owned();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let repo = c.clone_repo(&path, &clone_from).await?;
                let _ = tx.send(Action::RepoAdded(repo.clone())).await;
                Ok(repo)
            })
            .boxed_local()
    }

    fn agent_pull_request_draft(
        &self,
        agent: AgentId,
    ) -> LocalBoxFuture<'static, Result<PullRequestDraft, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.agent_pull_request_draft(agent).await?) })
            .boxed_local()
    }

    fn open_agent_pull_request(
        &self,
        agent: AgentId,
        req: OpenPullRequest,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.open_agent_pull_request(agent, &req).await?) })
            .boxed_local()
    }
}
