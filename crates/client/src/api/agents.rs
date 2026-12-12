//! Repository, agent, and message endpoints.

use std::path::Path;

use smithagents_core::agent::{
    AddRepoRequest, AddSourceControl, Agent, AgentProgram, ChatMessage, CloseAgentRequest,
    CreateAgentRequest, DeliverAnswer, Repo, RepoMatch, SendMessageRequest,
    SetSourceControlRequest, SwitchSourceControl, TurnMode,
};
use smithagents_core::ids::{AgentId, RepoId};

use super::chat::{keep_last, MAX_TAIL_PAGES, TAIL_PAGE};
use super::{Client, MAX_ANSWER_BYTES, MAX_MESSAGE_PAGES, MESSAGE_PAGE};
use crate::error::ClientError;

impl Client {
    /// Adds the folder at `path` as a repository, with the source control
    /// `choice` says: none, the git repository it is in, or a new one.
    pub async fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> Result<Repo, ClientError> {
        let body = AddRepoRequest {
            path: path.to_path_buf(),
            source_control: Some(choice),
            clone_from: None,
        };
        self.fetch_mutation(self.http.post(self.url("/v1/repos")).json(&body))
            .await
    }

    /// Clones the repository at `clone_from` (an https address) into the folder at
    /// `path`, and adds it as a git repository. A long operation: a clone can take minutes.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`invalid_clone_source`, `clone_not_https`, `clone_in_progress`,
    /// `clone_hooks_would_run`, `clone_refused`, `clone_failed`, and the add's own codes),
    /// or the transport's.
    pub async fn clone_repo(&self, path: &Path, clone_from: &str) -> Result<Repo, ClientError> {
        let body = AddRepoRequest {
            path: path.to_path_buf(),
            source_control: Some(AddSourceControl::Clone),
            clone_from: Some(clone_from.to_owned()),
        };
        self.fetch_long_op(self.http.post(self.url("/v1/repos")).json(&body))
            .await
    }

    /// Turns source control on (git) or off for repository `id`; answered
    /// with the repository as it then is.
    pub async fn set_source_control(&self, id: RepoId, on: bool) -> Result<Repo, ClientError> {
        let body = SetSourceControlRequest {
            source_control: if on {
                SwitchSourceControl::Git
            } else {
                SwitchSourceControl::None
            },
        };
        self.fetch_mutation(
            self.http
                .patch(self.url(&format!("/v1/repos/{id}")))
                .json(&body),
        )
        .await
    }

    pub async fn list_repos(&self) -> Result<Vec<Repo>, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/repos"))).await
    }

    /// Which source repository has the `origin` the identity `repository`
    /// (`<host>/<owner>/<name>`) names, and whether it has the local branch
    /// `branch`.
    pub async fn repo_match(
        &self,
        repository: &str,
        branch: &str,
    ) -> Result<RepoMatch, ClientError> {
        let mut url = self.parse_url("/v1/repos/match")?;
        url.query_pairs_mut()
            .append_pair("repository", repository)
            .append_pair("branch", branch);
        self.fetch_read(self.http.get(url)).await
    }

    pub async fn create_agent(&self, repo_id: RepoId) -> Result<Agent, ClientError> {
        self.create_agent_with(&CreateAgentRequest {
            repo_id,
            base: None,
            program: None,
            isolation: None,
            sandbox: None,
        })
        .await
    }

    /// An idle agent on a new branch cut from the local branch `base` of
    /// repository `repo_id`.
    pub async fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> Result<Agent, ClientError> {
        self.create_agent_with(&CreateAgentRequest {
            repo_id,
            base: Some(base.to_owned()),
            program: None,
            isolation: None,
            sandbox: None,
        })
        .await
    }

    /// An idle agent that runs as `program`, as [`Self::create_agent`] makes one.
    pub async fn create_agent_with_program(
        &self,
        repo_id: RepoId,
        program: AgentProgram,
    ) -> Result<Agent, ClientError> {
        self.create_agent_with(&CreateAgentRequest {
            repo_id,
            base: None,
            program: Some(program),
            isolation: None,
            sandbox: None,
        })
        .await
    }

    /// Creates an agent from a full [`CreateAgentRequest`] (supporting both `base` and `program`).
    /// Read as a long operation: a container agent's clone may take longer than a mutation.
    pub async fn create_agent_with(&self, req: &CreateAgentRequest) -> Result<Agent, ClientError> {
        self.fetch_long_op(self.http.post(self.url("/v1/agents")).json(req))
            .await
    }

    pub async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, ClientError> {
        let url = self.url(&format!("/v1/agents?include_closed={include_closed}"));
        self.fetch_read(self.http.get(url)).await
    }

    pub async fn get_agent(&self, id: AgentId) -> Result<Agent, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}"));
        self.fetch_read(self.http.get(url)).await
    }

    pub async fn close_agent(&self, id: AgentId) -> Result<(), ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/close"));
        self.send_mutation(self.http.post(url)).await
    }

    /// Closes an agent, discarding a container agent's work that was not
    /// delivered: `POST /v1/agents/{id}/close` with `discard_undelivered`.
    ///
    /// # Errors
    ///
    /// The daemon's refusal, or the transport's.
    pub async fn close_agent_discarding(&self, id: AgentId) -> Result<(), ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/close"));
        let body = CloseAgentRequest {
            discard_undelivered: true,
        };
        self.send_mutation(self.http.post(url).json(&body)).await
    }

    /// Pushes a container agent's branch: `POST /v1/agents/{id}/deliver`. Read as a long
    /// operation: a push may take longer than a mutation.
    ///
    /// # Errors
    ///
    /// The daemon's refusal, or the transport's.
    pub async fn deliver_agent(&self, id: AgentId) -> Result<DeliverAnswer, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/deliver"));
        self.fetch_long_op(self.http.post(url)).await
    }

    /// Queues `text` for the agent and returns the stored user message; the
    /// turn runs in the daemon and reports through [`Client::events`].
    pub async fn send_message(&self, id: AgentId, text: &str) -> Result<ChatMessage, ClientError> {
        self.post_message(id, text, None).await
    }

    /// As [`Client::send_message`], its turn to run in `mode`; the stored
    /// user message carries it.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`ClientError::Api`, e.g. 409 `turn_in_progress`,
    /// 400 `mode_unsupported`, 409 `mode_unavailable`), or no connection.
    pub async fn send_message_as(
        &self,
        id: AgentId,
        text: &str,
        mode: TurnMode,
    ) -> Result<ChatMessage, ClientError> {
        self.post_message(id, text, Some(mode)).await
    }

    /// Posts `text` to the agent's messages, with `mode` when one is given
    /// (none: the body has no `mode`, so the daemon runs Agent).
    async fn post_message(
        &self,
        id: AgentId,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/messages"));
        let body = SendMessageRequest {
            text: text.to_owned(),
            mode,
        };
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    /// One page of messages for `id` with `seq > after_seq`, up to `limit` items.
    pub async fn messages_page(
        &self,
        id: AgentId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        let url = self.url(&format!(
            "/v1/agents/{id}/messages?after={after_seq}&limit={limit}"
        ));
        self.fetch_read(self.http.get(url)).await
    }

    /// The last `keep` messages of the agent, oldest first: every page is read, only the tail is kept.
    ///
    /// # Errors
    ///
    /// A failed page read; more than `MAX_TAIL_PAGES` pages.
    pub async fn last_messages(
        &self,
        id: AgentId,
        keep: usize,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        keep_last(
            |after| self.messages_page(id, after, TAIL_PAGE as u32),
            TAIL_PAGE,
            keep,
            MAX_TAIL_PAGES,
        )
        .await
    }

    /// Every message of the agent with `seq > after_seq`, oldest first,
    /// fetched page by page up to [`MAX_MESSAGE_PAGES`] pages and cumulative
    /// [`MAX_ANSWER_BYTES`].
    pub async fn messages(
        &self,
        id: AgentId,
        after_seq: u64,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        let mut all = Vec::new();
        let mut after = after_seq;
        let mut total_bytes = 0usize;
        for page_index in 0..MAX_MESSAGE_PAGES {
            let url = self.url(&format!(
                "/v1/agents/{id}/messages?after={after}&limit={MESSAGE_PAGE}"
            ));
            let (page, bytes): (Vec<ChatMessage>, usize) = self
                .fetch_raw_with_timeout(self.http.get(url), self.timeouts.read)
                .await?;
            total_bytes = total_bytes.saturating_add(bytes);
            if total_bytes > MAX_ANSWER_BYTES {
                return Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_ANSWER_BYTES,
                });
            }
            let full = page.len() == MESSAGE_PAGE;
            let last_seq = page.last().map_or(after, |m| m.seq);
            all.extend(page);
            if !full || last_seq <= after {
                return Ok(all);
            }
            if page_index + 1 == MAX_MESSAGE_PAGES {
                return Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_ANSWER_BYTES,
                });
            }
            after = last_seq;
        }
        Ok(all)
    }
}
