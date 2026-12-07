//! Sign-in endpoints.

use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::{SignInChoice, SignInsOverview};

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

    /// Assigns a sign-in to `program`'s agents: `choice`, the label a person
    /// gave it and the day it was assigned (`YYYY-MM-DD`, today when the
    /// choice changed and none is given). The daemon checks the program's
    /// row again at once; a change to or from the program's own folder
    /// forgets the sessions of its open agents.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 400 `invalid_label`, `invalid_date`,
    /// `bad_request` or `unknown_program`, 409 `sign_in_assigned_in_file`,
    /// `own_folder_not_offered` or `turn_in_progress`, or 500 `io_error`, or
    /// the client's own.
    pub async fn assign_agents(
        &self,
        program: AgentProgram,
        choice: SignInChoice,
        label: Option<&str>,
        assigned_on: Option<&str>,
    ) -> Result<(), ClientError> {
        let body = serde_json::json!({
            "choice": choice,
            "label": label,
            "assigned_on": assigned_on,
        });
        let url = self.url(&format!("/v1/sign-ins/agents/{}", program.adapter()));
        self.send_mutation(self.http.put(url).json(&body)).await
    }

    /// Signs `program` out of the daemon's own sign-in folder (Claude Code's
    /// `claude auth logout`, run in that folder) and returns once it ended;
    /// the daemon then checks the program's row again at once, and holds the
    /// program when it reads signed out.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 400 `unknown_program` or
    /// `bad_request`; 409 `not_own_folder` (the choice is not the daemon's own
    /// folder), `program_unavailable` (a program the daemon cannot run) or
    /// `agent_env_unresolved`; 500 `io_error`; 502 `command_failed`; or the
    /// client's own.
    pub async fn sign_agents_out(&self, program: AgentProgram) -> Result<(), ClientError> {
        let url = self.url(&format!(
            "/v1/sign-ins/agents/{}/sign-out",
            program.adapter()
        ));
        self.send_mutation(self.http.post(url).json(&serde_json::json!({})))
            .await
    }
}
