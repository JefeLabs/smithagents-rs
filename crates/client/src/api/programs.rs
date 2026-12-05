//! Agent program endpoints.

use smithagents_core::program::ProgramsStatus;

use super::Client;
use crate::error::ClientError;

impl Client {
    /// Every agent program's status and git's, as the daemon holds them: it
    /// runs nothing for this.
    pub async fn programs(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/programs")))
            .await
    }

    /// Checks every program and git on the daemon's machine, then answers
    /// the status. Each check takes at most 10 seconds.
    pub async fn check_programs(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch_mutation(
            self.http
                .post(self.url("/v1/programs/check"))
                .json(&serde_json::json!({})),
        )
        .await
    }
}
