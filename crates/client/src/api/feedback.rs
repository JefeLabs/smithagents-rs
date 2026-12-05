//! Feedback endpoints.

use std::path::PathBuf;

use reqwest::multipart::{Form, Part};
use smithagents_core::feedback::{
    FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets, SubmissionId,
};

use super::Client;
use crate::error::{from_reqwest, ClientError};

/// A file of a feedback upload: the local file at `path`, sent as the part
/// `part` (`file-<i>` or `annotated-<i>`, `i` the attachment's 1-based
/// position). The local file name is never sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackFile {
    pub part: String,
    pub path: PathBuf,
}

impl Client {
    pub async fn feedback_settings(&self) -> Result<FeedbackSettings, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/settings/feedback")))
            .await
    }

    pub async fn set_feedback_settings(
        &self,
        settings: &FeedbackSettings,
    ) -> Result<FeedbackSettings, ClientError> {
        self.fetch_mutation(
            self.http
                .put(self.url("/v1/settings/feedback"))
                .json(settings),
        )
        .await
    }

    /// The repositories Submit can choose from, the meta repository and
    /// whether `gh` and `agent-browser` are ready.
    pub async fn feedback_targets(&self) -> Result<FeedbackTargets, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/feedback/targets")))
            .await
    }

    /// `POST /v1/feedback`: the part `request` (JSON) first, then each file,
    /// streamed from disk and named by its part.
    pub async fn submit_feedback(
        &self,
        request: &FeedbackRequest,
        files: &[FeedbackFile],
    ) -> Result<FeedbackOutcome, ClientError> {
        let json = serde_json::to_string(request).map_err(|e| ClientError::Decode {
            path: "/v1/feedback".to_owned(),
            message: e.to_string(),
        })?;
        let part = Part::text(json)
            .mime_str("application/json")
            .map_err(from_reqwest)?;
        let mut form = Form::new().part("request", part);
        for file in files {
            let part = Part::file(&file.path)
                .await
                .map_err(|source| ClientError::File {
                    path: file.path.clone(),
                    source,
                })?
                .file_name(file.part.clone());
            form = form.part(file.part.clone(), part);
        }
        self.fetch_long_op(self.http.post(self.url("/v1/feedback")).multipart(form))
            .await
    }

    /// `POST /v1/feedback/{id}/retry`: runs the steps of a recorded
    /// submission that did not succeed.
    pub async fn retry_feedback(&self, id: SubmissionId) -> Result<FeedbackOutcome, ClientError> {
        let url = self.url(&format!("/v1/feedback/{id}/retry"));
        self.fetch_long_op(self.http.post(url)).await
    }
}
