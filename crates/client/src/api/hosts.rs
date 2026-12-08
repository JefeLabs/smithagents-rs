//! A repository's git host.

use smithagents_core::hosts::{PullRequestDraft, RepoHost};
use smithagents_core::ids::AgentId;

use super::Client;
use crate::error::ClientError;

impl Client {
    /// `GET /v1/repos/hosts`: each repository with source control, its host and the plugin
    /// that serves it.
    ///
    /// # Errors
    ///
    /// The daemon's refusal, or the transport's.
    pub async fn repo_hosts(&self) -> Result<Vec<RepoHost>, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/repos/hosts")))
            .await
    }

    /// `GET /v1/agents/{id}/pull-request`: the pull request the daemon would ask for.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`ClientError::Api` with its code), or the transport's.
    pub async fn agent_pull_request_draft(
        &self,
        agent: AgentId,
    ) -> Result<PullRequestDraft, ClientError> {
        let url = self.url(&format!("/v1/agents/{agent}/pull-request"));
        self.fetch_read(self.http.get(url)).await
    }
}
