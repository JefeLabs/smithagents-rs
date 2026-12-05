//! Plugin action-run endpoints.

use smithagents_core::action::{
    ActionBatch, ActionRun, ApproveBatch, ApproveRun, RunApproval, RunFilter, RunState,
    StartRunsRequest,
};
use smithagents_core::ids::{ActionBatchId, ActionRunId};

use super::Client;
use crate::error::ClientError;

impl Client {
    /// Starts runs of the plugin's action `action` on the records `req` names.
    pub async fn start_action_runs(
        &self,
        plugin: &str,
        action: &str,
        req: &StartRunsRequest,
    ) -> Result<ActionBatch, ClientError> {
        let url = self.plugin_url(&[plugin, "actions", action, "runs"], &[])?;
        self.fetch_mutation(self.http.post(url).json(req)).await
    }

    /// Approves run `id`, naming `plan_digest`.
    pub async fn approve_action_run(
        &self,
        id: ActionRunId,
        plan_digest: &str,
    ) -> Result<ActionRun, ClientError> {
        let body = ApproveRun {
            plan_digest: Some(plan_digest.to_owned()),
        };
        let url = self.url(&format!("/v1/action-runs/{id}/approve"));
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    /// Cancels run `id`, which must not have started.
    pub async fn cancel_action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError> {
        let url = self.url(&format!("/v1/action-runs/{id}/cancel"));
        self.fetch_mutation(self.http.post(url)).await
    }

    /// Approves the runs of batch `id` that `runs` names.
    pub async fn approve_action_batch(
        &self,
        id: ActionBatchId,
        runs: &[RunApproval],
    ) -> Result<ActionBatch, ClientError> {
        let body = ApproveBatch {
            runs: runs.to_vec(),
        };
        let url = self.url(&format!("/v1/action-batches/{id}/approve"));
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    /// Cancels each run of batch `id` that has not started.
    pub async fn cancel_action_batch(&self, id: ActionBatchId) -> Result<ActionBatch, ClientError> {
        let url = self.url(&format!("/v1/action-batches/{id}/cancel"));
        self.fetch_mutation(self.http.post(url)).await
    }

    /// One page of the runs `filter` asks for.
    pub async fn action_runs(&self, filter: &RunFilter) -> Result<Vec<ActionRun>, ClientError> {
        let batch = filter.batch.map(|id| id.to_string());
        let before = filter.before.map(|id| id.to_string());
        let limit = filter.limit.map(|n| n.to_string());
        let approved = filter
            .approved
            .map(|approved| if approved { "true" } else { "false" });
        let params = [
            ("state", filter.state.map(RunState::name)),
            ("plugin", filter.plugin.as_deref()),
            ("action", filter.action.as_deref()),
            ("resource", filter.resource.as_deref()),
            ("target", filter.target.as_deref()),
            ("batch", batch.as_deref()),
            ("approved", approved),
            ("before", before.as_deref()),
            ("limit", limit.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect::<Vec<_>>();
        let mut url = self.parse_url("/v1/action-runs")?;
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(&params);
        }
        self.fetch_read(self.http.get(url)).await
    }

    /// Run `id` with its inputs, the only answer that carries them.
    pub async fn action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError> {
        let url = self.url(&format!("/v1/action-runs/{id}"));
        self.fetch_read(self.http.get(url)).await
    }
}
