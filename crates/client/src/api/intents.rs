//! Intent and agent-defaults endpoints.

use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::{IntentId, ItemId, QuestionId};
use smithagents_core::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, EditItemRequest, IdeaActionRequest, Intent,
    IntentFilter, IntentVersion, Patch, RecordIntentRequest, SetIntentProgramRequest,
};

use super::Client;
use crate::error::ClientError;

impl Client {
    pub async fn create_intent(&self, req: CreateIntentRequest) -> Result<Intent, ClientError> {
        self.fetch_mutation(self.http.post(self.url("/v1/intents")).json(&req))
            .await
    }

    /// An intent made from a plugin's ticket record.
    pub async fn create_intent_from_record(
        &self,
        req: &RecordIntentRequest,
    ) -> Result<Intent, ClientError> {
        self.fetch_mutation(
            self.http
                .post(self.url("/v1/intents/from-record"))
                .json(req),
        )
        .await
    }

    /// Intents matching `filter`; an absent field matches everything.
    pub async fn list_intents(&self, filter: IntentFilter) -> Result<Vec<Intent>, ClientError> {
        let mut url = self.parse_url("/v1/intents")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(state) = filter.state {
                let name = serde_json::to_value(state)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                pairs.append_pair("state", &name);
            }
            if let Some(repo_id) = filter.repo_id {
                pairs.append_pair("repo_id", &repo_id.to_string());
            }
        }
        self.fetch_read(self.http.get(url)).await
    }

    pub async fn get_intent(&self, id: IntentId) -> Result<Intent, ClientError> {
        self.fetch_read(self.http.get(self.url(&format!("/v1/intents/{id}"))))
            .await
    }

    pub async fn intent_versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, ClientError> {
        self.fetch_read(
            self.http
                .get(self.url(&format!("/v1/intents/{id}/versions"))),
        )
        .await
    }

    pub async fn update_intent(&self, id: IntentId, patch: Patch) -> Result<Intent, ClientError> {
        self.fetch_mutation(
            self.http
                .patch(self.url(&format!("/v1/intents/{id}")))
                .json(&patch),
        )
        .await
    }

    pub async fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/questions/{question}/answer"));
        self.fetch_mutation(self.http.post(url).json(&answer)).await
    }

    pub async fn retry_polish(&self, id: IntentId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/polish/retry"));
        self.fetch_mutation(self.http.post(url)).await
    }

    pub async fn accept_item(&self, id: IntentId, item: ItemId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/items/{item}/accept"));
        self.fetch_mutation(self.http.post(url)).await
    }

    pub async fn drop_item(&self, id: IntentId, item: ItemId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/items/{item}/drop"));
        self.fetch_mutation(self.http.post(url)).await
    }

    /// Replaces the item's text with `text` and accepts the item.
    pub async fn edit_item(
        &self,
        id: IntentId,
        item: ItemId,
        text: &str,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/items/{item}/edit"));
        let body = EditItemRequest {
            text: text.to_owned(),
        };
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    pub async fn send_intent(&self, id: IntentId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/send"));
        self.fetch_mutation(self.http.post(url)).await
    }

    pub async fn resolve_intent(&self, id: IntentId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/resolve"));
        self.fetch_mutation(self.http.post(url)).await
    }

    pub async fn agent_defaults(&self) -> Result<AgentDefaults, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/settings/agent-defaults")))
            .await
    }

    pub async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, ClientError> {
        self.fetch_mutation(
            self.http
                .put(self.url("/v1/settings/agent-defaults"))
                .json(&defaults),
        )
        .await
    }

    /// Names the program an intent's agent runs under (`None`: the daemon's
    /// default one).
    pub async fn set_intent_program(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/program"));
        let body = SetIntentProgramRequest { program };
        self.fetch_mutation(self.http.put(url).json(&body)).await
    }

    /// `POST /v1/intents/{id}/pull-request`: an idea intent's "Open pull request".
    pub async fn open_pull_request(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/pull-request"));
        let body = IdeaActionRequest {
            public_acknowledged,
        };
        self.fetch_long_op(self.http.post(url).json(&body)).await
    }

    /// `POST /v1/intents/{id}/implementation`: an idea intent's "Create
    /// implementation intent".
    pub async fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/implementation"));
        let body = IdeaActionRequest {
            public_acknowledged,
        };
        self.fetch_long_op(self.http.post(url).json(&body)).await
    }
}
