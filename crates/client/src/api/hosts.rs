//! A repository's git host.

use smithagents_core::hosts::RepoHost;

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
}
