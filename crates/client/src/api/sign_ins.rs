//! Sign-in endpoints.

use smithagents_core::sign_ins::SignInsOverview;

use super::Client;
use crate::error::ClientError;

impl Client {
    /// The sign-ins of the daemon's runtime, as it holds them: it runs
    /// nothing for this.
    ///
    /// # Errors
    /// The client's, as for every read.
    pub async fn sign_ins(&self) -> Result<SignInsOverview, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/sign-ins")))
            .await
    }
}
