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

    /// Asks the daemon to check one sign-in (`Some(id)`) or all; it answers
    /// before the checks end, and `sign_ins_updated` follows each change.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `sign_in_not_found`, or the
    /// client's own.
    pub async fn check_sign_ins(&self, id: Option<&str>) -> Result<(), ClientError> {
        let body = match id {
            Some(id) => serde_json::json!({ "id": id }),
            None => serde_json::json!({}),
        };
        self.send_mutation(self.http.post(self.url("/v1/sign-ins/check")).json(&body))
            .await
    }

    /// Sets how often the daemon checks: one of 5, 15, 30, 60, 240, 1440
    /// minutes, or `None` for only when asked.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 400 `invalid_interval` or 500
    /// `io_error`, or the client's own.
    pub async fn set_sign_in_interval(
        &self,
        interval_mins: Option<u32>,
    ) -> Result<(), ClientError> {
        let body = serde_json::json!({ "interval_mins": interval_mins });
        self.send_mutation(self.http.put(self.url("/v1/sign-ins/settings")).json(&body))
            .await
    }
}
