//! HTTP and WebSocket client for the daemon API.
//!
//! The daemon listens on 127.0.0.1 only. Every request carries the lockfile's
//! token as `Authorization: Bearer <token>`, including the events WebSocket
//! upgrade (the token never goes in a URL).

use std::fmt;
use std::future::ready;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::{Stream, StreamExt};
use reqwest::multipart::{Form, Part};
use reqwest::RequestBuilder;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use smithagents_core::action::{
    ActionBatch, ActionRun, ApproveBatch, ApproveRun, RunApproval, RunFilter, RunState,
    StartRunsRequest,
};
use smithagents_core::agent::RepoMatch;
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, ChatMessage, Repo};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, HostInfo};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::{
    FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets, SubmissionId,
};
use smithagents_core::icon::MAX_ICON_BYTES;
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_core::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use smithagents_core::intent::RecordIntentRequest;
use smithagents_core::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, Intent, IntentFilter, IntentVersion, Patch,
};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::plugin::{Catalog, ItemsPage, PluginStatus, ToolInfo, ValuesPage};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::secrets::{
    AgentVariable, CheckRequest, PointerInput, SecretStatus, SecretsOverview,
};
use smithagents_core::text;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message};

/// Bounds connecting, so a port nobody answers on cannot stall a call.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A kept-alive connection idle this long is closed, not reused. A
/// daemon's HTTPS listener closes a connection whose next request has not
/// begun within 10 s, so a connection the relay carries there is let go of
/// by the client first and is never cut between two requests. (One that is
/// found closed before its request was written is retried on a fresh one
/// by the HTTP library itself.)
const POOL_IDLE: Duration = Duration::from_secs(5);
/// Bounds the events WebSocket handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Messages fetched per request: the daemon's maximum page size.
const MESSAGE_PAGE: usize = 1000;
/// Bounds an icon file's request, its body read.
const ICON_TIMEOUT: Duration = Duration::from_secs(10);
/// The code of the error an icon file over [`MAX_ICON_BYTES`] gives.
const ICON_TOO_LARGE: &str = "icon_too_large";
/// The most a JSON answer of the daemon may hold, an error's answer too: a
/// daemon on another machine is not trusted to keep its answers small.
const MAX_ANSWER_BYTES: usize = 32 * 1024 * 1024;
/// The code of the error an answer over [`MAX_ANSWER_BYTES`] gives.
const ANSWER_TOO_LARGE: &str = "answer_too_large";
/// Its message: a fixed sentence, never what the answer held.
const ANSWER_TOO_LARGE_TEXT: &str = "the daemon's answer is larger than 32 MiB";
/// The most characters of a remote daemon's error message the client keeps.
const MAX_ERROR_MESSAGE_CHARS: usize = 500;
/// The longest error code of a remote daemon's the client keeps.
const MAX_ERROR_CODE_CHARS: usize = 64;

/// `GET /v1/health`.
///
/// Fields added after the first version are defaulted when absent, so the
/// answer of a daemon of another version still decodes and is reported as a
/// version mismatch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Health {
    pub version: String,
    /// The wire protocol the daemon speaks (`smithagents_core::PROTOCOL` of
    /// its build); 0 from a daemon built before it reported one.
    #[serde(default)]
    pub protocol: u32,
    pub pid: u32,
    /// Identifies this daemon process. It changes when the daemon restarts,
    /// and with it the event sequence: seqs seen before are then void.
    #[serde(default)]
    pub instance_id: String,
    /// Seq of the latest event this daemon published (0 before the first).
    #[serde(default)]
    pub latest_seq: u64,
    pub running_agents: usize,
    pub ws_clients: usize,
    /// Whether the daemon could run git the last time something asked for
    /// git (adding or switching a repository); `None` until then, since the
    /// daemon runs no git before it is asked to.
    #[serde(default)]
    pub git: Option<bool>,
    /// The machine the daemon runs on; `None` from a daemon built before it
    /// said so. Its `user_home` is a path on that machine.
    #[serde(default)]
    pub host: Option<HostInfo>,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The request could not be sent or the answer could not be read or decoded.
    #[error("request to the daemon failed: {0}")]
    Http(#[from] reqwest::Error),
    /// A non-2xx answer. `code` and `message` come from the daemon's
    /// `{"error", "message"}` body; when the body is not one (some errors are
    /// plain text), `code` is `http_<status>` and `message` is the raw body.
    /// From a daemon on another machine both are bounded first (see
    /// [`Client::from_another_machine`]).
    #[error("daemon answered {status} {code}: {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    /// The events WebSocket could not be opened.
    #[error("event stream failed: {0}")]
    Ws(#[from] tungstenite::Error),
    /// The local file `path` could not be opened for an upload. Nothing was
    /// sent.
    #[error("could not open {} to upload: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    /// tungstenite refused the events handshake's answer for its size or its pieces
    /// (`tungstenite::Error::AttackAttempt`): a text of the client's own, none of the library's.
    #[error("event stream failed: the daemon's answer to the event stream's handshake is too large to read")]
    EventsHandshakeTooLarge,
}

impl ClientError {
    /// The client refused an answer of the daemon for its size: more than
    /// 32 MiB. Its status is the answer's, not a refusal of the daemon's.
    pub fn is_too_large(&self) -> bool {
        matches!(self, ClientError::Api { code, .. } if code == ANSWER_TOO_LARGE)
    }
}

/// A file of a feedback upload: the local file at `path`, sent as the part
/// `part` (`file-<i>` or `annotated-<i>`, `i` the attachment's 1-based
/// position). The local file name is never sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackFile {
    pub part: String,
    pub path: PathBuf,
}

/// What [`Client::plugin_items`] asks of a listing; each part is optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginItemsParams {
    /// Items a page: 1 to 200, 50 when absent.
    pub limit: Option<u32>,
    /// The `next` of the previous page of the same query.
    pub after: Option<String>,
    /// Text the title holds, ignoring case.
    pub q: Option<String>,
    /// `field` (ascending), `field:asc` or `field:desc`, where `field` is
    /// `title`, `updated_at` or a sortable field. Newest first when absent.
    pub sort: Option<String>,
    /// An object of field key to condition, in the filter grammar.
    pub filter: Option<serde_json::Value>,
    /// A record id: only the records whose parent it is.
    pub parent: Option<String>,
}

/// A client for one daemon, as described by its lockfile. Cheap to clone.
///
/// Connecting is bounded (5 s); whole requests are not, since some calls
/// (creating an agent's worktree in a large repo) can legitimately take long.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    port: u16,
    token: DaemonToken,
    /// Its daemon runs on another machine: its error answers are bounded
    /// ([`Client::from_another_machine`]).
    another_machine: bool,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the token.
        f.debug_struct("Client")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Client {
    pub fn new(info: &DaemonInfo) -> Client {
        Self::with_pool_idle(info, POOL_IDLE)
    }

    /// [`Client::new`] with another idle time for its kept-alive connections
    /// than its 5 s (a test passes a short one).
    pub fn with_pool_idle(info: &DaemonInfo, idle: Duration) -> Client {
        let http = reqwest::Client::builder()
            // Loopback only: an HTTP(S)_PROXY from the environment must not apply.
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_idle_timeout(idle)
            .build()
            // Without TLS backends or a custom resolver there is nothing to fail.
            .expect("plain HTTP client builds");
        Client {
            http,
            port: info.port,
            token: info.token.clone(),
            another_machine: false,
        }
    }

    /// For a daemon on another machine: every `ClientError::Api` it makes has its message as
    /// `text::line(message, MAX_ERROR_MESSAGE_CHARS)`, and its code only when it is 1 to 64
    /// of `a-z 0-9 _`, else `http_<status>`. `is_too_large` still reads the client's own code.
    ///
    /// That machine's text then reaches no sentence, view or log line with
    /// a control character, a line break or a character that reorders or
    /// hides the words around it, nor longer than that bound. A client of a
    /// daemon on this computer keeps the daemon's texts as they are.
    pub fn from_another_machine(self) -> Client {
        Client {
            another_machine: true,
            ..self
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub async fn health(&self) -> Result<Health, ClientError> {
        self.fetch(self.http.get(self.url("/v1/health"))).await
    }

    /// [`Client::health`], giving up after `timeout`.
    pub(crate) async fn health_within(&self, timeout: Duration) -> Result<Health, ClientError> {
        self.fetch(self.http.get(self.url("/v1/health")).timeout(timeout))
            .await
    }

    /// Adds the folder at `path` as a repository, with the source control
    /// `choice` says: none, the git repository it is in, or a new one.
    pub async fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> Result<Repo, ClientError> {
        // Typed, not `json!`: a non-UTF-8 path is an error here, not a panic.
        #[derive(Serialize)]
        struct Body<'a> {
            path: &'a Path,
            source_control: AddSourceControl,
        }
        let body = Body {
            path,
            source_control: choice,
        };
        self.fetch(self.http.post(self.url("/v1/repos")).json(&body))
            .await
    }

    /// Turns source control on (git) or off for repository `id`; answered
    /// with the repository as it then is.
    pub async fn set_source_control(&self, id: RepoId, on: bool) -> Result<Repo, ClientError> {
        let to = if on {
            AddSourceControl::Git
        } else {
            AddSourceControl::None
        };
        self.fetch(
            self.http
                .patch(self.url(&format!("/v1/repos/{id}")))
                .json(&json!({ "source_control": to })),
        )
        .await
    }

    pub async fn list_repos(&self) -> Result<Vec<Repo>, ClientError> {
        self.fetch(self.http.get(self.url("/v1/repos"))).await
    }

    /// Which source repository has the `origin` the identity `repository`
    /// (`<host>/<owner>/<name>`) names, and whether it has the local branch
    /// `branch`. It only reads: nothing is fetched. Fails with code
    /// `bad_request` when either is empty or too long.
    pub async fn repo_match(
        &self,
        repository: &str,
        branch: &str,
    ) -> Result<RepoMatch, ClientError> {
        // An address of the form `http://127.0.0.1:<port>/<path>` always parses.
        let mut url =
            reqwest::Url::parse(&self.url("/v1/repos/match")).expect("the daemon's URL parses");
        url.query_pairs_mut()
            .append_pair("repository", repository)
            .append_pair("branch", branch);
        self.fetch(self.http.get(url)).await
    }

    pub async fn create_agent(&self, repo_id: RepoId) -> Result<Agent, ClientError> {
        let body = json!({ "repo_id": repo_id });
        self.fetch(self.http.post(self.url("/v1/agents")).json(&body))
            .await
    }

    /// An idle agent on a new branch cut from the local branch `base` of
    /// repository `repo_id`, as that branch is now, in a new worktree on the
    /// machine the daemon runs on: nothing is fetched, no hook runs on the
    /// branch's files, and nothing is sent to the agent. Fails with code
    /// `invalid_branch`, `branch_not_found` (the repository has no local
    /// branch of that name), `needs_source_control` (a plain folder),
    /// `branch_not_fetched` (some of the branch's files are not in the
    /// repository, a partial clone, and nothing is downloaded for a start)
    /// or `checkout_not_safe` (the daemon could not make sure that no git
    /// hook would run on the branch's files, so nothing was checked out).
    pub async fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> Result<Agent, ClientError> {
        let body = json!({ "repo_id": repo_id, "base": base });
        self.fetch(self.http.post(self.url("/v1/agents")).json(&body))
            .await
    }

    pub async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, ClientError> {
        let url = self.url(&format!("/v1/agents?include_closed={include_closed}"));
        self.fetch(self.http.get(url)).await
    }

    pub async fn close_agent(&self, id: AgentId) -> Result<(), ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/close"));
        self.send(self.http.post(url)).await.map(drop)
    }

    /// Queues `text` for the agent and returns the stored user message; the
    /// turn runs in the daemon and reports through [`Client::events`].
    pub async fn send_message(&self, id: AgentId, text: &str) -> Result<ChatMessage, ClientError> {
        let url = self.url(&format!("/v1/agents/{id}/messages"));
        self.fetch(self.http.post(url).json(&json!({ "text": text })))
            .await
    }

    /// Every message of the agent with `seq > after_seq`, oldest first,
    /// fetched page by page.
    pub async fn messages(
        &self,
        id: AgentId,
        after_seq: u64,
    ) -> Result<Vec<ChatMessage>, ClientError> {
        let mut all = Vec::new();
        let mut after = after_seq;
        loop {
            let url = self.url(&format!(
                "/v1/agents/{id}/messages?after={after}&limit={MESSAGE_PAGE}"
            ));
            let page: Vec<ChatMessage> = self.fetch(self.http.get(url)).await?;
            let full = page.len() == MESSAGE_PAGE;
            let last_seq = page.last().map_or(after, |m| m.seq);
            all.extend(page);
            // A page that does not move forward ends the walk rather than loop.
            if !full || last_seq <= after {
                return Ok(all);
            }
            after = last_seq;
        }
    }

    // ------------------------------------------------------------ intents

    pub async fn create_intent(&self, req: CreateIntentRequest) -> Result<Intent, ClientError> {
        self.fetch(self.http.post(self.url("/v1/intents")).json(&req))
            .await
    }

    /// An intent made from a plugin's ticket record. The daemon reads the
    /// seed from the record it stores; the request names only the record and
    /// the repository to use when none of this daemon's source repositories
    /// is the record's own.
    pub async fn create_intent_from_record(
        &self,
        req: &RecordIntentRequest,
    ) -> Result<Intent, ClientError> {
        self.fetch(
            self.http
                .post(self.url("/v1/intents/from-record"))
                .json(req),
        )
        .await
    }

    /// Intents matching `filter`; an absent field matches everything.
    pub async fn list_intents(&self, filter: IntentFilter) -> Result<Vec<Intent>, ClientError> {
        let mut query = Vec::new();
        if let Some(state) = filter.state {
            // The daemon expects the snake_case name serde gives the state.
            let name = serde_json::to_value(state)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            query.push(format!("state={name}"));
        }
        if let Some(repo_id) = filter.repo_id {
            query.push(format!("repo_id={repo_id}"));
        }
        // Snake_case names and uuids need no escaping.
        let mut url = self.url("/v1/intents");
        if !query.is_empty() {
            url.push('?');
            url.push_str(&query.join("&"));
        }
        self.fetch(self.http.get(url)).await
    }

    pub async fn get_intent(&self, id: IntentId) -> Result<Intent, ClientError> {
        self.fetch(self.http.get(self.url(&format!("/v1/intents/{id}"))))
            .await
    }

    pub async fn intent_versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, ClientError> {
        self.fetch(
            self.http
                .get(self.url(&format!("/v1/intents/{id}/versions"))),
        )
        .await
    }

    pub async fn update_intent(&self, id: IntentId, patch: Patch) -> Result<Intent, ClientError> {
        self.fetch(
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
        self.fetch(self.http.post(url).json(&answer)).await
    }

    pub async fn retry_polish(&self, id: IntentId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/polish/retry"));
        self.fetch(self.http.post(url)).await
    }

    pub async fn accept_item(&self, id: IntentId, item: ItemId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/items/{item}/accept"));
        self.fetch(self.http.post(url)).await
    }

    pub async fn drop_item(&self, id: IntentId, item: ItemId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/items/{item}/drop"));
        self.fetch(self.http.post(url)).await
    }

    /// Replaces the item's text with `text` and accepts the item (an edit is
    /// a decision, like accept); a depends-on item is checked as for accept.
    pub async fn edit_item(
        &self,
        id: IntentId,
        item: ItemId,
        text: &str,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/items/{item}/edit"));
        self.fetch(self.http.post(url).json(&json!({ "text": text })))
            .await
    }

    pub async fn send_intent(&self, id: IntentId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/send"));
        self.fetch(self.http.post(url)).await
    }

    pub async fn resolve_intent(&self, id: IntentId) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/resolve"));
        self.fetch(self.http.post(url)).await
    }

    pub async fn agent_defaults(&self) -> Result<AgentDefaults, ClientError> {
        self.fetch(self.http.get(self.url("/v1/settings/agent-defaults")))
            .await
    }

    pub async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, ClientError> {
        self.fetch(
            self.http
                .put(self.url("/v1/settings/agent-defaults"))
                .json(&defaults),
        )
        .await
    }

    /// What the daemon's limits monitor knows now: the machine as last
    /// sampled, the day's and the week's usage, the plan's readings and what
    /// holds the queue. `limits_updated` says when the holds, the usage or
    /// the plan change; the machine's numbers are read here.
    pub async fn limits(&self) -> Result<LimitsStatus, ClientError> {
        self.fetch(self.http.get(self.url("/v1/limits"))).await
    }

    // ----------------------------------------------------- agent programs

    /// Every agent program's status and git's, as the daemon holds them: it
    /// runs nothing for this.
    pub async fn programs(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch(self.http.get(self.url("/v1/programs"))).await
    }

    /// An idle agent that runs as `program`, as [`Self::create_agent`] makes
    /// one. Fails with code `program_unavailable` (409, the program's own
    /// sentence as the message) when that program cannot run on the
    /// daemon's runtime; nothing is made then.
    pub async fn create_agent_with_program(
        &self,
        repo_id: RepoId,
        program: AgentProgram,
    ) -> Result<Agent, ClientError> {
        let body = json!({ "repo_id": repo_id, "program": program });
        self.fetch(self.http.post(self.url("/v1/agents")).json(&body))
            .await
    }

    /// Names the program an intent's agent runs under (`None`: the daemon's
    /// default one), while the intent is a draft, Complete or Queued. Fails
    /// with code `invalid_state` (409) once it is Sent or Resolved.
    pub async fn set_intent_program(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/program"));
        self.fetch(self.http.put(url).json(&json!({ "program": program })))
            .await
    }

    /// Checks every program and git on the daemon's machine, then answers
    /// the status. Each check takes at most 10 seconds.
    pub async fn check_programs(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch(
            self.http
                .post(self.url("/v1/programs/check"))
                .json(&json!({})),
        )
        .await
    }

    pub async fn feedback_settings(&self) -> Result<FeedbackSettings, ClientError> {
        self.fetch(self.http.get(self.url("/v1/settings/feedback")))
            .await
    }

    pub async fn set_feedback_settings(
        &self,
        settings: &FeedbackSettings,
    ) -> Result<FeedbackSettings, ClientError> {
        self.fetch(
            self.http
                .put(self.url("/v1/settings/feedback"))
                .json(settings),
        )
        .await
    }

    /// The repositories Submit can choose from, the meta repository and
    /// whether `gh` and `agent-browser` are ready.
    pub async fn feedback_targets(&self) -> Result<FeedbackTargets, ClientError> {
        self.fetch(self.http.get(self.url("/v1/feedback/targets")))
            .await
    }

    /// `POST /v1/feedback`: the part `request` (JSON) first, then each file,
    /// streamed from disk and named by its part (its own name stays here).
    /// No timeout: an upload of up to 100 MB and a commit can take long.
    /// Sending the same request again continues it (see the daemon).
    pub async fn submit_feedback(
        &self,
        request: &FeedbackRequest,
        files: &[FeedbackFile],
    ) -> Result<FeedbackOutcome, ClientError> {
        // Strings, numbers (a NaN is `null`), booleans and lists: nothing to fail.
        let json = serde_json::to_string(request).expect("a feedback request serializes");
        let mut form = Form::new().part("request", Part::text(json).mime_str("application/json")?);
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
        self.fetch(self.http.post(self.url("/v1/feedback")).multipart(form))
            .await
    }

    /// `POST /v1/feedback/{id}/retry`: runs the steps of a recorded
    /// submission that did not succeed (the intent, or the push and the
    /// issue) and answers as Submit does. No timeout: a push and `gh` can
    /// take minutes.
    pub async fn retry_feedback(&self, id: SubmissionId) -> Result<FeedbackOutcome, ClientError> {
        let url = self.url(&format!("/v1/feedback/{id}/retry"));
        self.fetch(self.http.post(url)).await
    }

    /// `POST /v1/intents/{id}/pull-request`: an idea intent's "Open pull
    /// request" (the push and `gh`), answered with the intent.
    /// `public_acknowledged`: the user confirmed that a public repository
    /// shows the screenshots to anyone (the daemon refuses a public or
    /// possibly public one without it). No timeout: a push and `gh` can take
    /// minutes.
    pub async fn open_pull_request(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/pull-request"));
        let body = json!({ "public_acknowledged": public_acknowledged });
        self.fetch(self.http.post(url).json(&body)).await
    }

    /// `POST /v1/intents/{id}/implementation`: an idea intent's "Create
    /// implementation intent", answered with the new (or the earlier) one.
    /// `public_acknowledged` as for [`Self::open_pull_request`]: its agent's
    /// pull request carries the idea's screenshots and explainer.
    pub async fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> Result<Intent, ClientError> {
        let url = self.url(&format!("/v1/intents/{id}/implementation"));
        let body = json!({ "public_acknowledged": public_acknowledged });
        self.fetch(self.http.post(url).json(&body)).await
    }

    /// `/v1/plugins/<segments>?<params>`, each segment percent-encoded, so an
    /// id with `/`, `..`, `?` or `#` names no other route.
    ///
    /// A URL cannot carry an empty, `.` or `..` segment (they would be
    /// resolved away), so such a name is answered here as not found.
    fn plugin_url(
        &self,
        segments: &[&str],
        params: &[(&str, &str)],
    ) -> Result<reqwest::Url, ClientError> {
        self.segments_url(
            "/v1/plugins",
            segments,
            params,
            "no such plugin or resource",
        )
    }

    /// `/v1/secrets/plugins/<plugin id>/<key>`, built as [`Self::plugin_url`]
    /// builds its paths.
    fn plugin_secret_url(&self, plugin_id: &str, key: &str) -> Result<reqwest::Url, ClientError> {
        self.segments_url(
            "/v1/secrets/plugins",
            &[plugin_id, key],
            &[],
            "no such plugin or secret",
        )
    }

    /// `/v1/secrets/agent-env/<name>`, the name one segment, built as
    /// [`Self::plugin_url`] builds its paths.
    fn agent_variable_url(&self, name: &str) -> Result<reqwest::Url, ClientError> {
        self.segments_url(
            "/v1/secrets/agent-env",
            &[name],
            &[],
            "no variable of that name",
        )
    }

    /// `<base>/<segments>?<params>`, each segment percent-encoded; an empty,
    /// `.` or `..` segment is answered here as not found, with `not_found`.
    fn segments_url(
        &self,
        base: &str,
        segments: &[&str],
        params: &[(&str, &str)],
        not_found: &str,
    ) -> Result<reqwest::Url, ClientError> {
        if segments.iter().any(|s| matches!(*s, "" | "." | "..")) {
            return Err(ClientError::Api {
                status: 404,
                code: "not_found".into(),
                message: not_found.into(),
            });
        }
        // An address of the form `http://127.0.0.1:<port>/<path>` always parses.
        let mut url = reqwest::Url::parse(&self.url(base)).expect("the daemon's URL parses");
        if let Ok(mut path) = url.path_segments_mut() {
            path.extend(segments);
        }
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(params);
        }
        Ok(url)
    }

    // ------------------------------------------------------------ plugins

    pub async fn plugins(&self) -> Result<Vec<PluginStatus>, ClientError> {
        self.fetch(self.http.get(self.url("/v1/plugins"))).await
    }

    pub async fn plugin(&self, id: &str) -> Result<PluginStatus, ClientError> {
        self.fetch(self.http.get(self.plugin_url(&[id], &[])?))
            .await
    }

    pub async fn set_plugin_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<PluginStatus, ClientError> {
        let action = if enabled { "enable" } else { "disable" };
        self.fetch(self.http.post(self.plugin_url(&[id, action], &[])?))
            .await
    }

    /// The settings as the user gave them, without declared defaults.
    pub async fn plugin_settings(&self, id: &str) -> Result<serde_json::Value, ClientError> {
        self.fetch(self.http.get(self.plugin_url(&[id, "settings"], &[])?))
            .await
    }

    /// Replaces the settings; `value` must be a JSON object. Fails with code
    /// `invalid_settings` when the plugin's manifest refuses it.
    pub async fn set_plugin_settings(
        &self,
        id: &str,
        value: &serde_json::Value,
    ) -> Result<PluginStatus, ClientError> {
        self.fetch(
            self.http
                .put(self.plugin_url(&[id, "settings"], &[])?)
                .json(value),
        )
        .await
    }

    /// Asks for a sync of one resource now; it runs in the daemon and reports
    /// through the events. Fails with code `sync_in_progress`,
    /// `plugin_disabled` or `plugin_not_ready` when it cannot be queued.
    pub async fn sync_plugin_resource(&self, id: &str, kind: &str) -> Result<(), ClientError> {
        let url = self.plugin_url(&[id, "resources", kind, "sync"], &[])?;
        self.send(self.http.post(url)).await.map(drop)
    }

    /// Installs one of a built-in plugin's command-line programs with mise and
    /// answers the plugin's status after its commands are checked again, with
    /// what the install installed. `installed` names what the install
    /// installed, in order (mise, Node.js, the command);
    /// whether the command itself now runs is the plugin's status in the same
    /// answer: the install did not make the command usable when that status
    /// is `needs_setup` and names the command; any other status that is not
    /// `ready` (such as a plugin that is turned off, or one that waits for a
    /// sign-in or a setting) says why the plugin does not run although the
    /// command was installed. It may take up to 30 minutes, plus its version
    /// checks, and the client
    /// sets no time limit: an `Http` error means the answer was lost, not
    /// that the install failed. The install goes on in the daemon; a `POST`
    /// meanwhile answers `install_in_progress`, and the plugin's status tells
    /// the outcome. An older daemon's answer, the plugin's status alone, reads
    /// as `installed: []`. Fails with code `not_allowed` (an installed
    /// plugin), `command_not_found`, `install_in_progress` (another install
    /// runs: one at a time), `no_installer` (the command has no mise
    /// package), `command_overridden` (a daemon flag gives the command),
    /// `mise_missing` (mise is not installed and this kind of machine has
    /// none to install, or the daemon may not install it: the message says
    /// which), `mise_install_failed` (mise could not be downloaded, did not
    /// match its SHA-256, could not be written to `~/.local/bin`, or was
    /// written there but did not prove that it runs: the message says which)
    /// or `install_failed`.
    pub async fn install_plugin_command(
        &self,
        id: &str,
        name: &str,
    ) -> Result<smithagents_core::plugin::InstallAnswer, ClientError> {
        use smithagents_core::plugin::InstallAnswer;
        /// The two shapes of the answer, the newer first.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Answer {
            Now(InstallAnswer),
            Older(PluginStatus),
        }
        let url = self.plugin_url(&[id, "commands", name, "install"], &[])?;
        Ok(match self.fetch(self.http.post(url)).await? {
            Answer::Now(answer) => answer,
            Answer::Older(plugin) => InstallAnswer {
                plugin,
                installed: Vec::new(),
            },
        })
    }

    /// What installing `id`'s command `name` would install now. Fails as the
    /// install does before it installs anything (`plugin_not_found`,
    /// `command_not_found`, `not_allowed`, `no_installer`,
    /// `command_overridden`, `mise_missing`, and `mise_install_failed` when
    /// mise would be installed but could not be written to `~/.local/bin`:
    /// the daemon has no home folder, something named mise is there, other
    /// users can write a folder on the way, the daemon's user may not write
    /// the folder it would write into, or the file system refuses); a daemon
    /// older than this route answers 405 (`http_405`). What only writing can
    /// tell (no space left, a quota, what a sandbox refuses) and everything
    /// from mise's download on, the install alone answers.
    pub async fn install_plan(
        &self,
        id: &str,
        name: &str,
    ) -> Result<smithagents_core::plugin::InstallPlan, ClientError> {
        let url = self.plugin_url(&[id, "commands", name, "install"], &[])?;
        self.fetch(self.http.get(url)).await
    }

    /// One page of a resource's items, as `params` asks. Fails with code
    /// `bad_cursor` for an `after` made for another query, `invalid_sort` or
    /// `invalid_filter` for a sort, filter or parent the resource's fields
    /// do not allow.
    pub async fn plugin_items(
        &self,
        id: &str,
        kind: &str,
        params: &PluginItemsParams,
    ) -> Result<ItemsPage, ClientError> {
        let limit = params.limit.map(|n| n.to_string());
        let filter = params.filter.as_ref().map(serde_json::Value::to_string);
        let params = [
            ("limit", limit.as_deref()),
            ("after", params.after.as_deref()),
            ("q", params.q.as_deref()),
            ("sort", params.sort.as_deref()),
            ("filter", filter.as_deref()),
            ("parent", params.parent.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect::<Vec<_>>();
        let url = self.plugin_url(&[id, "resources", kind, "items"], &params)?;
        self.fetch(self.http.get(url)).await
    }

    /// The distinct values of a filterable text, enum, tags, link or ref
    /// field of a resource, for a filter's menu: at most 200. Fails with
    /// code `invalid_filter` for any other field.
    pub async fn plugin_values(
        &self,
        id: &str,
        kind: &str,
        field: &str,
    ) -> Result<ValuesPage, ClientError> {
        let url = self.plugin_url(&[id, "resources", kind, "values"], &[("field", field)])?;
        self.fetch(self.http.get(url)).await
    }

    /// The tools of every enabled plugin, in the rail's order.
    pub async fn tools(&self) -> Result<Vec<ToolInfo>, ClientError> {
        self.fetch(self.http.get(self.url("/v1/tools"))).await
    }

    /// Everything that can be composed: the enabled plugins' resources,
    /// fields and views, and the vocabulary.
    pub async fn catalog(&self) -> Result<Catalog, ClientError> {
        self.fetch(self.http.get(self.url("/v1/catalog"))).await
    }

    /// The plugin's own icon file: its bytes, an SVG document, and its
    /// version, which [`IconRef::File`](smithagents_core::plugin::IconRef)
    /// names. Fails with code `icon_not_found` when the icon is a catalog
    /// name, absent, or a file that was refused.
    pub async fn plugin_icon(&self, id: &str) -> Result<(Vec<u8>, String), ClientError> {
        self.icon(self.plugin_url(&[id, "icon"], &[])?).await
    }

    /// The icon file the tool shows, as [`Self::plugin_icon`]: its own, or,
    /// when it names none or its file was refused, the plugin's. Its version
    /// is the one the tool's `icon` names. Fails with `icon_not_found` when
    /// the tool shows a catalog name or no icon, and with `tool_not_found`
    /// for a tool the plugin does not declare.
    pub async fn tool_icon(&self, id: &str, tool: &str) -> Result<(Vec<u8>, String), ClientError> {
        self.icon(self.plugin_url(&[id, "tools", tool, "icon"], &[])?)
            .await
    }

    /// The bytes at `url` and the version its `ETag` names; an empty version
    /// if it names none. The app does not call it yet: it draws no icon file
    /// (decision 14 of `docs/superpowers/plans/2026-11-29-plugin-tools-in-the-app.md`).
    ///
    /// An icon file is at most [`MAX_ICON_BYTES`], and its request, the body
    /// read, at most [`ICON_TIMEOUT`] (a timeout is `ClientError::Http`). An
    /// answer whose length says more, or whose body (an error's too) grows
    /// past the limit, is refused after reading no more than the limit and
    /// one chunk, as `ClientError::Api` with the answer's status and the code
    /// `icon_too_large`: it comes from the client, not from the daemon's body.
    async fn icon(&self, url: reqwest::Url) -> Result<(Vec<u8>, String), ClientError> {
        let response = self
            .http
            .get(url)
            .timeout(ICON_TIMEOUT)
            .bearer_auth(self.token.expose())
            .send()
            .await?;
        let status = response.status();
        let too_large = || ClientError::Api {
            status: status.as_u16(),
            code: ICON_TOO_LARGE.to_owned(),
            message: format!("the answer is larger than {} KiB", MAX_ICON_BYTES / 1024),
        };
        if response
            .content_length()
            .is_some_and(|length| length > MAX_ICON_BYTES as u64)
        {
            return Err(too_large());
        }
        let version = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|tag| tag.to_str().ok())
            .map(|tag| tag.trim_matches('"').to_owned())
            .unwrap_or_default();
        let body = at_most(MAX_ICON_BYTES, response.bytes_stream())
            .await?
            .ok_or_else(too_large)?;
        if !status.is_success() {
            return Err(self.error_answer(status.as_u16(), &String::from_utf8_lossy(&body)));
        }
        Ok((body, version))
    }

    // -------------------------------------------------------- action runs

    /// Starts runs of the plugin's action `action` on the records `req`
    /// names, a run each (one for an action that applies to no record), and
    /// answers their batch, in the order named, without their inputs. A
    /// remote run is `proposed` with `awaits_decision`, its plan as shown
    /// and its `plan_digest`, and nothing is sent until it is approved; a
    /// local one is `proposed` with `approved_at`, and is carried out once
    /// one of its plugin's four places is free. The daemon finishes a start
    /// whose caller gave up.
    ///
    /// A start is not idempotent: sent again, it starts new runs. After an
    /// answer that was lost, list the runs ([`Self::action_runs`], by
    /// `plugin`, `action` and the record) before starting again: the first
    /// start's runs may be stored, and a local one may already have run.
    ///
    /// Fails with `plugin_not_found`,
    /// `action_not_found`, `plugin_disabled`, `invalid_settings`,
    /// `invalid_targets`, `invalid_inputs`, `record_not_found` or
    /// `action_in_progress` (a run of the action on one of the records has
    /// not ended).
    pub async fn start_action_runs(
        &self,
        plugin: &str,
        action: &str,
        req: &StartRunsRequest,
    ) -> Result<ActionBatch, ClientError> {
        let url = self.plugin_url(&[plugin, "actions", action, "runs"], &[])?;
        self.fetch(self.http.post(url).json(req)).await
    }

    /// Approves run `id`, naming `plan_digest`, the digest of the plan its
    /// approver was shown, and answers the run as it then is: `proposed`,
    /// approved, carried out once one of its plugin's places is free. An
    /// approval sent again after its answer was lost sends nothing more.
    /// Fails with `action_run_not_found`, `not_approvable` (the run awaits
    /// no decision: approved already, or ended; or it has awaited one for
    /// 24 hours, and this call then cancels it, so the run read again is
    /// `cancelled`), `plan_changed` (the digest
    /// is not the plan's now: read the run again and approve what it shows)
    /// or `plugin_disabled`.
    pub async fn approve_action_run(
        &self,
        id: ActionRunId,
        plan_digest: &str,
    ) -> Result<ActionRun, ClientError> {
        let body = ApproveRun {
            plan_digest: Some(plan_digest.to_owned()),
        };
        let url = self.url(&format!("/v1/action-runs/{id}/approve"));
        self.fetch(self.http.post(url).json(&body)).await
    }

    /// Cancels run `id`, which must not have started, and answers it
    /// `cancelled`; nothing is sent. Fails with `action_run_not_found` or
    /// `not_cancellable` (it is running or has ended).
    pub async fn cancel_action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError> {
        let url = self.url(&format!("/v1/action-runs/{id}/cancel"));
        self.fetch(self.http.post(url)).await
    }

    /// Approves the runs of batch `id` that `runs` names, each with the
    /// digest of the plan its approver was shown, and no other: all of them
    /// or none. Answers every run of the batch, newest proposal first.
    /// Fails with `action_batch_not_found`, `bad_request` (`runs` names no
    /// run, or a run of another batch), or the first refusal of a run
    /// named, as [`Self::approve_action_run`]'s.
    pub async fn approve_action_batch(
        &self,
        id: ActionBatchId,
        runs: &[RunApproval],
    ) -> Result<ActionBatch, ClientError> {
        let body = ApproveBatch {
            runs: runs.to_vec(),
        };
        let url = self.url(&format!("/v1/action-batches/{id}/approve"));
        self.fetch(self.http.post(url).json(&body)).await
    }

    /// Cancels each run of batch `id` that has not started, leaves the
    /// others as they are, and answers every run of the batch. Fails with
    /// `action_batch_not_found`.
    pub async fn cancel_action_batch(&self, id: ActionBatchId) -> Result<ActionBatch, ClientError> {
        let url = self.url(&format!("/v1/action-batches/{id}/cancel"));
        self.fetch(self.http.post(url)).await
    }

    /// One page of the runs `filter` asks for, newest proposal first, at
    /// most `limit` (1 to 200, 50 when absent), without their inputs.
    ///
    /// A page can be short while runs remain: to read them all, ask again
    /// with `before` the last run returned, until a page comes back empty.
    /// Fails with `bad_request` for a value over 4 KiB, and with
    /// `action_run_not_found` when `before` names no run.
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
        // An address of the form `http://127.0.0.1:<port>/<path>` always
        // parses; the path has no segment a caller gave.
        let mut url =
            reqwest::Url::parse(&self.url("/v1/action-runs")).expect("the daemon's URL parses");
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(&params);
        }
        self.fetch(self.http.get(url)).await
    }

    /// Run `id` with its inputs, the only answer that carries them. Fails
    /// with `action_run_not_found`.
    pub async fn action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError> {
        let url = self.url(&format!("/v1/action-runs/{id}"));
        self.fetch(self.http.get(url)).await
    }

    // ------------------------------------------------------------ secrets

    /// Where each loaded plugin's secrets point and how the last check or use
    /// found them, and whether `secrets.toml` can be used; never a value.
    /// The daemon runs nothing to answer. `secrets_updated` says when it
    /// changes.
    pub async fn secrets(&self) -> Result<SecretsOverview, ClientError> {
        self.fetch(self.http.get(self.url("/v1/secrets"))).await
    }

    /// Resolves the plugin's secrets now, `None`: every plugin's, running the
    /// commands they point to, and answers the overview. One check runs at a
    /// time in the daemon. Fails with `plugin_not_found` for an unknown id.
    pub async fn check_secrets(
        &self,
        plugin_id: Option<&str>,
    ) -> Result<SecretsOverview, ClientError> {
        let body = CheckRequest {
            plugin_id: plugin_id.map(str::to_owned),
            agent_env: false,
        };
        self.fetch(self.http.post(self.url("/v1/secrets/check")).json(&body))
            .await
    }

    /// Points the plugin's secret `key` at a variable of the daemon or a
    /// provider's reference, in the daemon's `secrets.toml`, and answers the
    /// secret's status after one resolution. Fails with `invalid_pointer`,
    /// `unknown_provider`, `plugin_not_found`, `secret_not_declared`,
    /// `secrets_file_unusable` (the message is the file's sentence) or
    /// `io_error`.
    pub async fn set_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
        pointer: &PointerInput,
    ) -> Result<SecretStatus, ClientError> {
        let url = self.plugin_secret_url(plugin_id, key)?;
        self.fetch(self.http.put(url).json(pointer)).await
    }

    /// Removes the plugin's entry for `key` from the daemon's `secrets.toml`
    /// (nothing is written when there is none), and answers the secret's
    /// status after one resolution, by whatever applies now. Fails with
    /// `plugin_not_found`, `secret_not_declared`, `secrets_file_unusable`
    /// (the message is the file's sentence) or `io_error`.
    pub async fn remove_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> Result<SecretStatus, ClientError> {
        let url = self.plugin_secret_url(plugin_id, key)?;
        self.fetch(self.http.delete(url)).await
    }

    /// Resolves every variable of the daemon's `[agent_env]` now, the
    /// variables every agent's process is given, and answers the overview.
    /// Runs no plugin's secret.
    pub async fn check_agent_env(&self) -> Result<SecretsOverview, ClientError> {
        let body = CheckRequest {
            plugin_id: None,
            agent_env: true,
        };
        self.fetch(self.http.post(self.url("/v1/secrets/check")).json(&body))
            .await
    }

    /// Adds the variable `name` to the daemon's `[agent_env]`, or points it
    /// elsewhere, at a variable of the daemon or a provider's reference,
    /// and answers its status after one resolution. Fails with
    /// `invalid_variable` (a name that is no variable's, one of the
    /// daemon's, or a 65th variable), `invalid_pointer`, `unknown_provider`,
    /// `secrets_file_unusable` (the message is the file's sentence) or
    /// `io_error`. The name is one path segment, whatever it holds; an
    /// empty, `.` or `..` name, which a URL cannot carry, is answered here,
    /// 404 `not_found`.
    pub async fn set_agent_variable(
        &self,
        name: &str,
        pointer: &PointerInput,
    ) -> Result<AgentVariable, ClientError> {
        let url = self.agent_variable_url(name)?;
        self.fetch(self.http.put(url).json(pointer)).await
    }

    /// Removes the variable `name` from the daemon's `[agent_env]`. Fails
    /// with `variable_not_found` when there is none of that name,
    /// `secrets_file_unusable` (the message is the file's sentence) or
    /// `io_error`. The name is one path segment, as for
    /// [`Self::set_agent_variable`].
    pub async fn remove_agent_variable(&self, name: &str) -> Result<(), ClientError> {
        let url = self.agent_variable_url(name)?;
        self.send(self.http.delete(url)).await.map(drop)
    }

    /// Subscribes to the daemon's events: with `since`, the retained events
    /// after that seq come first, then live ones.
    ///
    /// Fails with `ClientError::Api { status: 410, code: "events_too_old", .. }`
    /// when events after `since` are no longer retained, or when `since` is
    /// beyond the daemon's latest seq because the daemon restarted (seqs
    /// restart with it; see [`Health::instance_id`]). Either way the caller
    /// refetches the state it shows and subscribes again without `since`.
    ///
    /// The stream ends when the connection does. In particular the daemon
    /// closes it (reason `lagged`) when this subscriber falls too far behind;
    /// callers resubscribe with the last seq they saw. An event whose
    /// `kind.type` this version does not know (one a newer daemon added) is
    /// skipped, logged at debug level; any other event that cannot be decoded
    /// ends the stream, with a warning logged through `tracing`.
    pub async fn events(
        &self,
        since: Option<u64>,
    ) -> Result<impl Stream<Item = Event> + Send + Unpin + 'static, ClientError> {
        Ok(events_of(self.open_events(since).await?))
    }

    /// [`Client::events`], whose stream also ends when no frame of any kind
    /// (an event, or the daemon's ping) has come for `silence`. The daemon
    /// pings each events socket every 20 s; through a relay, a daemon whose
    /// machine vanished leaves the socket open with nothing coming, and
    /// nothing else would end it. The stream is read for as long as it
    /// lasts, which is also what answers the pings.
    pub async fn events_until_silent(
        &self,
        since: Option<u64>,
        silence: Duration,
    ) -> Result<impl Stream<Item = Event> + Send + Unpin + 'static, ClientError> {
        Ok(events_of(until_silent(
            self.open_events(since).await?,
            silence,
        )))
    }

    /// The events WebSocket, its handshake done: the frames as they come.
    async fn open_events(
        &self,
        since: Option<u64>,
    ) -> Result<
        impl Stream<Item = Result<Message, tungstenite::Error>> + Send + Unpin + 'static,
        ClientError,
    > {
        let mut url = format!("ws://127.0.0.1:{}/v1/events", self.port);
        if let Some(since) = since {
            url.push_str(&format!("?since={since}"));
        }
        let mut request = url.into_client_request()?;
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", self.token.expose()))
            .map_err(tungstenite::Error::from)?;
        auth.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, auth);

        let handshake = tokio_tungstenite::connect_async(request);
        let ws = match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await {
            Ok(Ok((ws, _response))) => ws,
            Ok(Err(tungstenite::Error::Http(response))) => {
                // The body is whatever arrived with the response head.
                let body = response.body().as_deref().unwrap_or_default();
                return Err(
                    self.error_answer(response.status().as_u16(), &String::from_utf8_lossy(body))
                );
            }
            // An answer head over the library's bound (64 KiB), or in too
            // many pieces: the library's own text says "Attack attempt".
            Ok(Err(tungstenite::Error::AttackAttempt)) => {
                return Err(ClientError::EventsHandshakeTooLarge)
            }
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                let timed_out = io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the daemon did not complete the WebSocket handshake",
                );
                return Err(tungstenite::Error::Io(timed_out).into());
            }
        };
        Ok(ws)
    }

    /// Sends `request` with the token and returns the decoded 2xx body, read
    /// through [`MAX_ANSWER_BYTES`] ([`answer_body`]).
    async fn fetch<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, ClientError> {
        let response = self.send(request).await?;
        let url = response.url().clone();
        let body = answer_body(response).await?;
        // Decoded as the HTTP library decodes a whole answer (the `http` types
        // are the ones it uses), so one that is not a `T` is the same
        // `ClientError::Http` as before, naming the same address.
        let whole = reqwest::Response::from(tungstenite::http::Response::new(body));
        Ok(whole.json().await.map_err(|e| e.with_url(url))?)
    }

    /// Sends `request` with the token; a non-2xx answer becomes
    /// `ClientError::Api`, its body read through [`MAX_ANSWER_BYTES`].
    async fn send(&self, request: RequestBuilder) -> Result<reqwest::Response, ClientError> {
        let response = request.bearer_auth(self.token.expose()).send().await?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        // As the HTTP library reads a text without a charset: lossy UTF-8.
        let body = answer_body(response).await?;
        Err(self.error_answer(status.as_u16(), &String::from_utf8_lossy(&body)))
    }

    /// [`api_error`] of an error answer, bounded ([`bounded`]) when the
    /// daemon runs on another machine.
    fn error_answer(&self, status: u16, body: &str) -> ClientError {
        let error = api_error(status, body);
        if self.another_machine {
            bounded(error)
        } else {
            error
        }
    }
}

/// The body of `response`, at most [`MAX_ANSWER_BYTES`]. An answer whose
/// length says more is refused before a byte of its body is read, and one
/// that grows past the limit once no more than the limit and one chunk are
/// held. Either is `ClientError::Api` with the answer's status, the code
/// [`ANSWER_TOO_LARGE`] and [`ANSWER_TOO_LARGE_TEXT`]: it comes from the
/// client, never from the body. A body that breaks off is the
/// `ClientError::Http` reading it whole gave (a decode error naming the
/// address).
async fn answer_body(response: reqwest::Response) -> Result<Vec<u8>, ClientError> {
    let status = response.status().as_u16();
    let length = response.content_length();
    let url = response.url().clone();
    let chunks = response
        .bytes_stream()
        .map(move |chunk| chunk.map_err(|e| e.with_url(url.clone())));
    capped(status, length, chunks).await
}

/// [`answer_body`]'s rule, for an answer of `status` whose head says
/// `length`, its body in `chunks`.
async fn capped<C: AsRef<[u8]>, E>(
    status: u16,
    length: Option<u64>,
    chunks: impl Stream<Item = Result<C, E>>,
) -> Result<Vec<u8>, ClientError>
where
    ClientError: From<E>,
{
    let too_large = || ClientError::Api {
        status,
        code: ANSWER_TOO_LARGE.to_owned(),
        message: ANSWER_TOO_LARGE_TEXT.to_owned(),
    };
    if length.is_some_and(|length| length > MAX_ANSWER_BYTES as u64) {
        return Err(too_large());
    }
    at_most(MAX_ANSWER_BYTES, chunks)
        .await?
        .ok_or_else(too_large)
}

/// The body `chunks` give, or `None` once they hold more than `limit`
/// bytes: no more than `limit + 1` are kept, and no chunk is read after
/// that.
async fn at_most<C: AsRef<[u8]>, E>(
    limit: usize,
    chunks: impl Stream<Item = Result<C, E>>,
) -> Result<Option<Vec<u8>>, E> {
    let mut chunks = std::pin::pin!(chunks);
    let mut body = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        let chunk = chunk.as_ref();
        let room = limit + 1 - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() > limit {
            return Ok(None);
        }
    }
    Ok(Some(body))
}

/// `ClientError::Api` from an error answer, falling back to `http_<status>`
/// and the raw text when the body is not the daemon's JSON error.
fn api_error(status: u16, body: &str) -> ClientError {
    #[derive(Deserialize)]
    struct ErrorBody {
        error: String,
        message: String,
    }
    match serde_json::from_str::<ErrorBody>(body) {
        Ok(e) => ClientError::Api {
            status,
            code: e.error,
            message: e.message,
        },
        Err(_) => ClientError::Api {
            status,
            code: format!("http_{status}"),
            message: body.to_owned(),
        },
    }
}

/// `error` as the client keeps a remote daemon's: a `ClientError::Api`'s
/// message as one line of at most [`MAX_ERROR_MESSAGE_CHARS`]
/// ([`text::line`]), and its code only when it is a plain one
/// ([`is_plain_code`]), else `http_<status>`. The client's own errors are
/// such already.
fn bounded(error: ClientError) -> ClientError {
    match error {
        ClientError::Api {
            status,
            code,
            message,
        } => ClientError::Api {
            status,
            code: if is_plain_code(&code) {
                code
            } else {
                format!("http_{status}")
            },
            message: text::line(&message, MAX_ERROR_MESSAGE_CHARS),
        },
        other => other,
    }
}

/// 1 to [`MAX_ERROR_CODE_CHARS`] of `a-z 0-9 _`, as the daemon's codes are.
fn is_plain_code(code: &str) -> bool {
    (1..=MAX_ERROR_CODE_CHARS).contains(&code.len())
        && code
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

/// The `kind.type` of an undecodable event when it is one this version does
/// not know (a newer daemon's), so the event can be skipped; `None` when the
/// text is not JSON, has no such type, or has a known type (then it is
/// malformed).
fn unknown_kind(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let kind = value.get("kind")?.get("type")?.as_str()?;
    (!EventKind::TYPES.contains(&kind)).then(|| kind.to_owned())
}

/// The events in `frames`, until a frame ends the stream (see
/// [`Client::events`]).
fn events_of(
    frames: impl Stream<Item = Result<Message, tungstenite::Error>> + Send + Unpin + 'static,
) -> impl Stream<Item = Event> + Send + Unpin + 'static {
    frames
        .map(read_step)
        .take_while(|step| ready(!matches!(step, Step::End)))
        .filter_map(|step| {
            ready(match step {
                Step::Event(event) => Some(*event),
                Step::Skip | Step::End => None,
            })
        })
}

/// `frames`, ended when none has come for `silence`. Once ended it yields
/// nothing more.
fn until_silent<S>(
    frames: S,
    silence: Duration,
) -> impl Stream<Item = S::Item> + Send + Unpin + 'static
where
    S: Stream + Send + Unpin + 'static,
    S::Item: Send + 'static,
{
    let frames = futures::stream::unfold(frames, move |mut frames| async move {
        match tokio::time::timeout(silence, frames.next()).await {
            Ok(Some(frame)) => Some((frame, frames)),
            Ok(None) => None,
            Err(_) => {
                tracing::debug!(
                    "no frame on the event stream for {silence:?}: its connection counts as dropped"
                );
                None
            }
        }
    });
    Box::pin(frames.fuse())
}

/// What one WebSocket read means for the event stream.
enum Step {
    Event(Box<Event>),
    Skip,
    End,
}

fn read_step(read: Result<Message, tungstenite::Error>) -> Step {
    match read {
        Ok(Message::Text(text)) => match serde_json::from_str(&text) {
            Ok(event) => Step::Event(Box::new(event)),
            Err(e) => match unknown_kind(&text) {
                Some(kind) => {
                    tracing::debug!("skipping an event of unknown type {kind:?}");
                    Step::Skip
                }
                None => {
                    tracing::warn!("ending the event stream: undecodable event: {e}");
                    Step::End
                }
            },
        },
        Ok(Message::Close(frame)) => {
            match frame {
                Some(frame) if frame.reason == "lagged" => tracing::debug!(
                    "the daemon closed the event stream because this subscriber lagged; \
                     resubscribe with the last seen seq"
                ),
                frame => tracing::debug!("the daemon closed the event stream: {frame:?}"),
            }
            Step::End
        }
        Ok(Message::Binary(_)) => {
            tracing::warn!("ending the event stream: unexpected binary message");
            Step::End
        }
        Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => Step::Skip,
        Err(e) => {
            tracing::warn!("event stream failed: {e}");
            Step::End
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tokio::time::Instant;

    use super::*;

    /// On a paused clock: frames that keep coming within the limit keep the
    /// stream open, however long it lasts; then nothing for the limit ends
    /// it, and not before.
    #[tokio::test(start_paused = true)]
    async fn a_stream_with_no_frame_for_the_limit_ends() {
        let limit = Duration::from_secs(45);
        let (frames, rx) = futures::channel::mpsc::unbounded::<u32>();
        let mut stream = until_silent(rx, limit);
        let start = Instant::now();
        // A ping every 20 s, as the daemon sends them, then one just before
        // the limit.
        for (n, gap) in [20, 20, 20, 44].into_iter().enumerate() {
            tokio::time::sleep(Duration::from_secs(gap)).await;
            frames.unbounded_send(n as u32).unwrap();
            assert_eq!(stream.next().await, Some(n as u32));
        }
        assert_eq!(start.elapsed(), Duration::from_secs(104));
        let quiet = Instant::now();
        assert_eq!(stream.next().await, None, "no frame for 45 s");
        assert_eq!(quiet.elapsed(), limit);
        // Ended: it let go of what it read from, and yields nothing more.
        assert!(
            frames.unbounded_send(9).is_err(),
            "the frames are still held"
        );
        assert_eq!(stream.next().await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_that_ends_ends_at_once() {
        let (frames, rx) = futures::channel::mpsc::unbounded::<u32>();
        let mut stream = until_silent(rx, Duration::from_secs(45));
        frames.unbounded_send(1).unwrap();
        drop(frames);
        let start = Instant::now();
        assert_eq!(stream.next().await, Some(1));
        assert_eq!(stream.next().await, None);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn a_body_is_read_no_further_than_the_limit_and_one_chunk() {
        let read = Cell::new(0);
        let chunks = futures::stream::iter((0..1024).map(|_| Ok::<_, ()>(vec![b' '; 1024])))
            .inspect(|_| read.set(read.get() + 1));
        assert_eq!(at_most(32 * 1024, chunks).await, Ok(None));
        assert_eq!(read.get(), 33, "32 KiB and one byte, in 1 KiB chunks");

        let fits = futures::stream::iter([Ok::<_, ()>(b"ab".to_vec()), Ok(b"c".to_vec())]);
        assert_eq!(at_most(3, fits).await, Ok(Some(b"abc".to_vec())));
        let over = futures::stream::iter([Ok::<_, ()>(b"abcd".to_vec())]);
        assert_eq!(at_most(3, over).await, Ok(None));
        let broken = futures::stream::iter([Ok(b"a".to_vec()), Err("broken")]);
        assert_eq!(at_most(3, broken).await, Err("broken"));
    }

    fn is_too_large(answer: &Result<Vec<u8>, ClientError>, status: u16) -> bool {
        matches!(answer, Err(ClientError::Api { status: s, code, message })
            if *s == status && code == ANSWER_TOO_LARGE && message == ANSWER_TOO_LARGE_TEXT)
    }

    /// 40 MiB in 1 MiB chunks: refused once the limit and one chunk are read,
    /// the rest never read; with a length that says more than the limit,
    /// refused before a chunk is read. The limit itself is read whole.
    #[tokio::test]
    async fn an_answer_over_the_limit_is_read_no_further_than_the_limit_and_one_chunk() {
        const MIB: usize = 1024 * 1024;
        let read = Cell::new(0);
        let chunks = |count: usize| {
            futures::stream::iter((0..count).map(|_| Ok::<_, ClientError>(vec![b' '; MIB])))
                .inspect(|_| read.set(read.get() + 1))
        };

        assert!(is_too_large(&capped(200, None, chunks(40)).await, 200));
        assert_eq!(read.get(), 33, "32 MiB and one chunk of 40");

        read.set(0);
        let length = Some(MAX_ANSWER_BYTES as u64 + 1);
        assert!(is_too_large(&capped(500, length, chunks(40)).await, 500));
        assert_eq!(read.get(), 0, "refused by its length alone");

        read.set(0);
        let exact = capped(200, Some(MAX_ANSWER_BYTES as u64), chunks(32)).await;
        assert_eq!(exact.map(|body| body.len()).ok(), Some(MAX_ANSWER_BYTES));
        assert_eq!(read.get(), 32);
    }
}
