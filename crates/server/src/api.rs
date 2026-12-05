//! HTTP and WebSocket API.
//!
//! Every route, including `/v1/health` and `/v1/events` before its upgrade, sits
//! behind one bearer-token middleware. Mutating service calls run in a spawned
//! task that is awaited: hyper cancels a handler future when the client
//! disconnects, which would otherwise abort the call midway and leave partial
//! state (a created worktree without an agent, a message without a turn). The
//! three plugin reads run the same way, so that a caller that gives up does not
//! end a command's version check before its answer is kept.

use smithagents_core::agent::AgentState;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::multipart::MultipartRejection;
use axum::extract::rejection::BytesRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Multipart, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use hmac::{Hmac, Mac};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use sha2::Sha256;
use smithagents_core::action::{
    ActionBatch, ActionRun, ApproveBatch, RunFilter, RunState, StartRunsRequest,
};
use smithagents_core::agent::{
    AddRepoRequest, Agent, ChatMessage, CreateAgentRequest, ListAgentsQuery, ListMessagesQuery,
    Repo, RepoMatchQuery, SendMessageRequest, SetSourceControlRequest, SwitchSourceControl,
};
use smithagents_core::daemon::{
    ErrorBody, EventsQuery, Health, HostInfo, IdentifyQuery, IdentifyResponse,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::{
    FeedbackOutcome, FeedbackSettings, FeedbackTargets, SubmissionId,
};
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use smithagents_core::ids::{AgentId, IntentId, ItemId, MessageId, QuestionId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, EditItemRequest, IdeaActionRequest, Intent,
    IntentFilter, IntentState, IntentVersion, ListIntentsQuery, Patch, ReviewAction,
    SetIntentProgramRequest,
};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::plugin::{
    Catalog, ItemsPage, ItemsQuery, PluginState, PluginStatus, ToolInfo, ValuesPage, ValuesQuery,
};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::secrets::{
    AgentVariable, CheckRequest, PointerInput, SecretStatus, SecretsOverview,
};
use smithagents_plugin_host::InstallError;
use smithagents_plugin_protocol::MAX_FILTER_BYTES;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast::{self, error::RecvError};
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::events::{BusError, DeltaHub, DeltaRx, EventBus, Subscription, TurnDelta};
use crate::feedback::{upload, FeedbackError, FeedbackService};
use crate::git;
use crate::intents::{AgentDefaultsRequest, IntentError, IntentService};
use crate::limits::LimitsMonitor;
use crate::plugins::{clean_message, ItemsRequest, LoadedIcon, ManagerError, PluginManager};
use crate::programs::ProgramService;
use crate::secrets::{CheckScope, SecretsError, SecretsService, COMMAND_BY_HAND};
use crate::service::{AgentService, ServiceError};
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;
use crate::ui_stream::{Chunk, DONE_SSE, STREAM_HEADER};

const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_MESSAGE_LIMIT: u32 = 1000;
const DEFAULT_LIST_LIMIT: u32 = 200;
const MAX_LIST_LIMIT: u32 = 1000;
const WS_MAX_MESSAGE_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub service: AgentService,
    pub intents: IntentService,
    pub feedback: FeedbackService,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub store: Store,
    pub plugins: PluginManager,
    pub secrets: SecretsService,
    pub limits: Option<LimitsMonitor>,
    pub programs: Option<ProgramService>,
    pub tasks: TaskScope,
    pub token: Arc<str>,
    /// Identifies this daemon process; see `lifecycle::generate_instance_id`.
    pub instance_id: Arc<str>,
    pub ws_clients: Arc<AtomicUsize>,
    pub started_at: Instant,
}

/// The API as the loopback port serves it: every route behind the token
/// check, with CORS and the loopback `Host` header check outside it.
pub fn router(state: AppState) -> Router {
    routes(&state, true)
        .layer(cors_layer())
        .layer(middleware::from_fn(require_loopback_host))
        .with_state(state)
}

/// The API as the HTTPS listener serves it: every route behind the token
/// check, with strict CORS outside it (and no loopback `Host` check, since
/// remote clients address the listener by its host or IP).
/// `/v1/identify` still requires the bearer token here.
pub fn https_router(state: AppState) -> Router {
    // CORS is added after (so outside) auth: preflights carry no token and
    // must be answered before `authenticate` runs, and 401s still get the
    // CORS headers so an allowed origin can read them.
    routes(&state, false).layer(cors_layer()).with_state(state)
}

/// Every route, behind the token check (an unknown path and a method a
/// route does not take included: the layer wraps the fallbacks too).
fn routes(state: &AppState, allow_identify: bool) -> Router<AppState> {
    Router::new()
        .route("/v1/identify", get(identify))
        .route("/v1/health", get(health))
        .route("/v1/repos", post(add_repo).get(list_repos))
        .route("/v1/repos/match", get(repo_match))
        .route("/v1/repos/{id}", patch(set_source_control))
        .route("/v1/agents", post(create_agent).get(list_agents))
        .route("/v1/agents/{id}/close", post(close_agent))
        .route(
            "/v1/agents/{id}/messages",
            post(send_message).get(list_messages),
        )
        .route("/v1/agents/{id}/chat", post(chat))
        .route("/v1/intents", post(create_intent).get(list_intents))
        .route("/v1/intents/from-record", post(create_intent_from_record))
        .route("/v1/intents/{id}", get(get_intent).patch(patch_intent))
        .route("/v1/intents/{id}/versions", get(intent_versions))
        .route(
            "/v1/intents/{id}/questions/{qid}/answer",
            post(answer_question),
        )
        .route("/v1/intents/{id}/polish/retry", post(retry_polish))
        .route("/v1/intents/{id}/items/{iid}/accept", post(accept_item))
        .route("/v1/intents/{id}/items/{iid}/drop", post(drop_item))
        .route("/v1/intents/{id}/items/{iid}/edit", post(edit_item))
        .route("/v1/intents/{id}/send", post(send_intent))
        .route("/v1/intents/{id}/resolve", post(resolve_intent))
        .route("/v1/intents/{id}/program", put(set_intent_program))
        .route("/v1/intents/{id}/pull-request", post(open_pull_request))
        .route(
            "/v1/intents/{id}/implementation",
            post(create_implementation_intent),
        )
        .route(
            "/v1/settings/agent-defaults",
            get(get_agent_defaults).put(put_agent_defaults),
        )
        .route("/v1/limits", get(get_limits))
        .route("/v1/programs", get(get_programs))
        .route("/v1/programs/check", post(check_programs))
        .route(
            "/v1/settings/feedback",
            get(get_feedback_settings).put(put_feedback_settings),
        )
        .route("/v1/feedback/targets", get(feedback_targets))
        // Inside the router's 1 MiB limit, so it replaces it for this route.
        .route(
            "/v1/feedback",
            post(submit_feedback)
                .layer(DefaultBodyLimit::max(state.feedback.limits().body_limit())),
        )
        .route("/v1/feedback/{submission_id}/retry", post(retry_feedback))
        .route("/v1/plugins", get(list_plugins))
        .route("/v1/tools", get(list_tools))
        .route("/v1/catalog", get(catalog))
        .route("/v1/plugins/{id}", get(get_plugin))
        .route("/v1/plugins/{id}/icon", get(plugin_icon))
        .route("/v1/plugins/{id}/tools/{tool}/icon", get(tool_icon))
        .route("/v1/plugins/{id}/enable", post(enable_plugin))
        .route("/v1/plugins/{id}/disable", post(disable_plugin))
        .route(
            "/v1/plugins/{id}/settings",
            get(get_plugin_settings).put(put_plugin_settings),
        )
        .route(
            "/v1/plugins/{id}/resources/{kind}/sync",
            post(sync_plugin_resource),
        )
        .route("/v1/plugins/{id}/resources/{kind}/items", get(plugin_items))
        .route(
            "/v1/plugins/{id}/resources/{kind}/values",
            get(plugin_values),
        )
        .route(
            "/v1/plugins/{id}/commands/{name}/install",
            get(plugin_install_plan).post(install_plugin_command),
        )
        .route(
            "/v1/plugins/{id}/actions/{action}/runs",
            post(start_action_runs),
        )
        .route("/v1/action-runs", get(list_action_runs))
        .route("/v1/action-runs/{id}", get(get_action_run))
        .route("/v1/action-runs/{id}/approve", post(approve_action_run))
        .route("/v1/action-runs/{id}/cancel", post(cancel_action_run))
        .route(
            "/v1/action-batches/{id}/approve",
            post(approve_action_batch),
        )
        .route("/v1/action-batches/{id}/cancel", post(cancel_action_batch))
        .route("/v1/secrets", get(get_secrets))
        .route("/v1/secrets/check", post(check_secrets))
        .route(
            "/v1/secrets/plugins/{plugin_id}/{key}",
            put(put_plugin_secret).delete(delete_plugin_secret),
        )
        .route(
            "/v1/secrets/agent-env/{name}",
            put(put_agent_variable).delete(delete_agent_variable),
        )
        .route("/v1/events", get(events))
        .fallback(not_found)
        .layer(middleware::from_fn(map_method_not_allowed))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            AuthConfig {
                token: Arc::clone(&state.token),
                allow_identify,
            },
            authenticate,
        ))
}

fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(is_loopback_or_app_origin))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
        .max_age(Duration::from_secs(600))
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_valid_loopback_host(raw: &str) -> bool {
    if raw.is_empty()
        || raw.contains('@')
        || raw.contains('/')
        || raw.chars().any(char::is_whitespace)
    {
        return false;
    }
    if let Some(after_bracket) = raw.strip_prefix("[::1]") {
        return match after_bracket {
            "" => true,
            rest => rest.strip_prefix(':').is_some_and(is_valid_port),
        };
    }
    let (host, port) = match raw.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (raw, None),
    };
    let host_ok = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
    host_ok && port.is_none_or(is_valid_port)
}

fn is_loopback_or_app_origin(origin: &HeaderValue, _parts: &Parts) -> bool {
    let Ok(s) = origin.to_str() else {
        return false;
    };
    if s == "smithagents://app"
        || s == "tauri://localhost"
        || s == "http://tauri.localhost"
        || s == "https://tauri.localhost"
    {
        return true;
    }
    let Some(rest) = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"))
    else {
        return false;
    };
    is_valid_loopback_host(rest)
}

async fn require_loopback_host(req: Request<Body>, next: Next) -> Response {
    let allowed = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(is_valid_loopback_host);
    if !allowed {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden_host",
            "host header is not allowed",
        )
        .into_response();
    }
    next.run(req).await
}

async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "not found")
}

async fn map_method_not_allowed(req: Request<Body>, next: Next) -> Response {
    let res = next.run(req).await;
    if res.status() != StatusCode::METHOD_NOT_ALLOWED {
        return res;
    }
    let allow = res.headers().get(header::ALLOW).cloned();
    let mut out = ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "method not allowed",
    )
    .into_response();
    if let Some(allow) = allow {
        out.headers_mut().insert(header::ALLOW, allow);
    }
    out
}

struct ApiBytes(Bytes);

impl<S: Send + Sync> FromRequest<S> for ApiBytes {
    type Rejection = ApiError;

    async fn from_request(req: Request<Body>, state: &S) -> Result<Self, Self::Rejection> {
        match Bytes::from_request(req, state).await {
            Ok(bytes) => Ok(Self(bytes)),
            Err(BytesRejection::FailedToBufferBody(err)) => {
                let status = err.status();
                if status == StatusCode::PAYLOAD_TOO_LARGE {
                    Err(ApiError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "payload_too_large",
                        "request body is too large",
                    ))
                } else {
                    Err(ApiError::new(
                        status,
                        "bad_request",
                        "could not read request body",
                    ))
                }
            }
            Err(_) => Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "could not read request body",
            )),
        }
    }
}

struct ApiPath<T>(T);

impl<S, T> FromRequestParts<S> for ApiPath<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(val)) => Ok(Self(val)),
            Err(rejection) => {
                let _ = rejection.into_response();
                Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "invalid path parameter",
                ))
            }
        }
    }
}

struct ApiWs(WebSocketUpgrade);

impl<S: Send + Sync> FromRequestParts<S> for ApiWs {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match WebSocketUpgrade::from_request_parts(parts, state).await {
            Ok(ws) => Ok(Self(ws)),
            Err(err) => {
                let status = match err {
                    WebSocketUpgradeRejection::MethodNotGet(_) => StatusCode::METHOD_NOT_ALLOWED,
                    _ => StatusCode::BAD_REQUEST,
                };
                let code = if status == StatusCode::METHOD_NOT_ALLOWED {
                    "method_not_allowed"
                } else {
                    "bad_request"
                };
                Err(ApiError::new(status, code, err.body_text()))
            }
        }
    }
}

// ---------------------------------------------------------------- errors

/// JSON error `{ "error": <code>, "message": <text> }`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    /// One of the daemon's own codes (a feedback step's is a `String`).
    code: Cow<'static, str>,
    message: String,
}

impl ApiError {
    fn new(
        status: StatusCode,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: self.code.into_owned(),
            message: self.message,
        };
        (self.status, Json(body)).into_response()
    }
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

impl From<IntentError> for ApiError {
    fn from(e: IntentError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

impl From<FeedbackError> for ApiError {
    fn from(e: FeedbackError) -> Self {
        let status = e.status();
        if status.is_server_error() {
            // The system's own words (an `io_error`'s source) go to the log
            // only: the answer is the fixed sentence. A wrapped intent error
            // is logged as the intent service's own are.
            match (&e, std::error::Error::source(&e)) {
                (FeedbackError::Intent(inner), _) => {
                    tracing::error!("request failed: {}", inner.logged());
                }
                (_, Some(source)) => tracing::error!("request failed: {e}: {source}"),
                (_, None) => tracing::error!("request failed: {e}"),
            }
        }
        Self::new(status, e.code().to_owned(), e.to_string())
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        ServiceError::Store(e).into()
    }
}

/// Runs `fut` to completion on `tasks` so a dropped request cannot cancel it.
impl<E: Into<ApiError>> From<crate::tasks::DetachedError<E>> for ApiError {
    fn from(e: crate::tasks::DetachedError<E>) -> Self {
        match e {
            crate::tasks::DetachedError::Service(inner) => inner.into(),
            crate::tasks::DetachedError::Panicked | crate::tasks::DetachedError::Cancelled => {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal error",
                )
            }
        }
    }
}

async fn detached<T, E, F>(tasks: &TaskScope, fut: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    E: Into<ApiError> + Send + 'static,
    F: Future<Output = Result<T, E>> + Send + 'static,
{
    tasks.run_detached(fut).await.map_err(ApiError::from)
}

impl From<ManagerError> for ApiError {
    /// For the routes where `Disabled` and `InvalidSettings` have no better
    /// reading than these; the sync route answers them itself.
    fn from(e: ManagerError) -> Self {
        use StatusCode as S;
        match e {
            ManagerError::UnknownPlugin => {
                Self::new(S::NOT_FOUND, "plugin_not_found", "no such plugin")
            }
            ManagerError::UnknownResource => Self::new(
                S::NOT_FOUND,
                "resource_not_found",
                "the plugin has no such resource",
            ),
            ManagerError::Disabled => Self::new(
                S::CONFLICT,
                "plugin_disabled",
                "the plugin is disabled or cannot run",
            ),
            ManagerError::Busy => Self::new(
                S::CONFLICT,
                "sync_in_progress",
                "this resource is syncing now",
            ),
            ManagerError::InvalidSettings(message) => {
                Self::new(S::BAD_REQUEST, "invalid_settings", message)
            }
            ManagerError::NotAllowed => Self::new(
                S::FORBIDDEN,
                "not_allowed",
                "only a built-in plugin's command-line programs can be installed",
            ),
            ManagerError::UnknownCommand => Self::new(
                S::NOT_FOUND,
                "command_not_found",
                "the plugin declares no such command",
            ),
            ManagerError::UnknownTool => Self::new(
                S::NOT_FOUND,
                "tool_not_found",
                "the plugin declares no such tool",
            ),
            ManagerError::NoIconFile => Self::new(
                S::NOT_FOUND,
                "icon_not_found",
                "this icon is not a file the daemon serves: it is a catalog name, \
                 none is named, or its file was refused",
            ),
            ManagerError::InstallInProgress => Self::new(
                S::CONFLICT,
                "install_in_progress",
                "a command-line program is being installed now; try again when it ends",
            ),
            ManagerError::Install(e) => install_error(e),
            // A fixed sentence with an exit status at most: nothing the command
            // printed.
            ManagerError::Command(e) => Self::new(
                S::BAD_GATEWAY,
                "command_failed",
                clean_message(&e.to_string()),
            ),
            // The key and the secrets service's sentence, for the holder of
            // the daemon's token. The sentence can name what secrets.toml
            // points at: it is answered here and never logged.
            ManagerError::CommandSecret { key, sentence } => Self::new(
                S::CONFLICT,
                "plugin_not_ready",
                format!("{key}: {sentence}"),
            ),
            e @ ManagerError::InvalidSort(_) => Self::new(
                S::BAD_REQUEST,
                "invalid_sort",
                clean_message(&e.to_string()),
            ),
            ManagerError::InvalidFilter(e) => Self::new(
                S::BAD_REQUEST,
                "invalid_filter",
                clean_message(&e.to_string()),
            ),
            ManagerError::NotATicket => Self::new(
                S::CONFLICT,
                "not_a_ticket",
                "only a ticket's record can become an intent",
            ),
            ManagerError::UnknownRecord => Self::new(
                S::NOT_FOUND,
                "record_not_found",
                "the plugin has no stored record with that id",
            ),
            ManagerError::Store(StoreError::BadCursor) => {
                Self::new(S::BAD_REQUEST, "bad_cursor", "malformed items cursor")
            }
            // Includes `BadQuery`: the manager checks a listing before the
            // store sees it, so a listing the store refuses after those
            // checks is the daemon's fault, and logged as one.
            ManagerError::Store(e) => {
                tracing::error!("plugin request failed: {e}");
                Self::new(S::INTERNAL_SERVER_ERROR, "internal", "internal error")
            }
            ManagerError::UnknownAction => Self::new(
                S::NOT_FOUND,
                "action_not_found",
                "the plugin declares no such action",
            ),
            ManagerError::InvalidTargets(message) => {
                Self::new(S::BAD_REQUEST, "invalid_targets", message)
            }
            ManagerError::InvalidInputs(message) => {
                Self::new(S::BAD_REQUEST, "invalid_inputs", message)
            }
            ManagerError::ActionInProgress => Self::new(
                S::CONFLICT,
                "action_in_progress",
                "a run of this action on one of these records has not ended",
            ),
            ManagerError::UnknownRun => {
                Self::new(S::NOT_FOUND, "action_run_not_found", "no such action run")
            }
            ManagerError::UnknownBatch => Self::new(
                S::NOT_FOUND,
                "action_batch_not_found",
                "no such batch of action runs",
            ),
            ManagerError::NotCancellable => Self::new(
                S::CONFLICT,
                "not_cancellable",
                "only a run that has not started can be cancelled",
            ),
            ManagerError::NotApprovable => Self::new(
                S::CONFLICT,
                "not_approvable",
                "only a run that awaits a decision can be approved: a proposed run not yet \
                 approved, or a run in conflict that holds a new plan",
            ),
            ManagerError::PlanChanged => Self::new(
                S::CONFLICT,
                "plan_changed",
                "the plan is not the one shown: read the run again and approve what it shows",
            ),
            ManagerError::BadApprovals(message) => {
                Self::new(S::BAD_REQUEST, "bad_request", message)
            }
            // Logged where it was caught, without the panic's text.
            ManagerError::Panicked => {
                Self::new(S::INTERNAL_SERVER_ERROR, "internal", "internal error")
            }
            // The daemon was started with SMITHAGENTS_NO_MISE_INSTALL=1: its
            // sentence says so, and how to install mise.
            ManagerError::MiseTakenAway => {
                Self::new(S::CONFLICT, "mise_missing", crate::plugins::MISE_TAKEN_AWAY)
            }
        }
    }
}

/// The answer to an install mise did not complete. Messages carry mise's
/// exit status at most, never its output.
fn install_error(e: InstallError) -> ApiError {
    use smithagents_core::plugin::InstallItem;
    use smithagents_plugin_host::{MiseInstallError, MISE_INSTALL_URL};
    use StatusCode as S;
    // No mise, and none for this kind of machine.
    let mise_missing = |install_url: &str| {
        (
            S::CONFLICT,
            "mise_missing",
            format!(
                "mise is not installed, and SmithAgents has no mise for this kind of machine \
                 ({} {}); install it from {install_url}, then try again",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        )
    };
    let (status, code, message) = match e {
        InstallError::NoMiseSpec => (
            S::BAD_REQUEST,
            "no_installer",
            "the command has no mise package to install; see its install hints".to_owned(),
        ),
        InstallError::MiseMissing { install_url } => mise_missing(&install_url),
        InstallError::Failed { status: Some(code) } => (
            S::BAD_GATEWAY,
            "install_failed",
            format!("mise failed with exit status {code}"),
        ),
        InstallError::Failed { status: None } => (
            S::BAD_GATEWAY,
            "install_failed",
            "mise failed without an exit status".to_owned(),
        ),
        InstallError::Timeout => (
            S::BAD_GATEWAY,
            "install_failed",
            "mise did not finish within 10 minutes".to_owned(),
        ),
        // Its sentence names the flag, never the file.
        e @ InstallError::Overridden { .. } => (S::CONFLICT, "command_overridden", e.to_string()),
        // Never answered by the plugin host, which says `MiseMissing`.
        InstallError::MiseInstall(MiseInstallError::NoRelease) => mise_missing(MISE_INSTALL_URL),
        // A fixed sentence: nothing the server sent or mise printed, no path
        // but `~/.local/bin`.
        InstallError::MiseInstall(e) => (S::BAD_GATEWAY, "mise_install_failed", e.to_string()),
        // The failure's own status and code; its message names what stays
        // installed.
        InstallError::AfterInstalling { installed, error } => {
            let failed = install_error(*error);
            let items: Vec<String> = installed.iter().map(InstallItem::said).collect();
            let message = format!(
                "{}. Installed before it failed: {}.",
                failed.message,
                items.join(", ")
            );
            return ApiError::new(failed.status, failed.code, clean_message(&message));
        }
        // Node.js, installed first for an `npm:` spec, failed: its sentence
        // names the command, which was not installed.
        e @ (InstallError::NodeFailed { .. } | InstallError::NodeTimeout { .. }) => {
            (S::BAD_GATEWAY, "install_failed", e.to_string())
        }
    };
    ApiError::new(status, code, clean_message(&message))
}

impl From<SecretsError> for ApiError {
    /// Each message is a fixed sentence or the file's own sentence (a table,
    /// a key or a line, never what a line holds), so it is answered as it
    /// is, to the holder of the daemon's token, and never logged: the log
    /// never holds text from `secrets.toml`, and a table or a key can be a
    /// pasted token. The service logged an `Io`'s kind already.
    fn from(e: SecretsError) -> Self {
        use StatusCode as S;
        let (status, code) = match &e {
            SecretsError::UnknownPlugin => (S::NOT_FOUND, "plugin_not_found"),
            SecretsError::NotDeclared => (S::NOT_FOUND, "secret_not_declared"),
            SecretsError::InvalidPointer(_) => (S::BAD_REQUEST, "invalid_pointer"),
            SecretsError::UnknownProvider => (S::BAD_REQUEST, "unknown_provider"),
            SecretsError::FileUnusable(_) => (S::CONFLICT, "secrets_file_unusable"),
            SecretsError::Io => (S::INTERNAL_SERVER_ERROR, "io_error"),
            SecretsError::InvalidVariable(_) => (S::BAD_REQUEST, "invalid_variable"),
            SecretsError::VariableNotFound => (S::NOT_FOUND, "variable_not_found"),
        };
        Self::new(status, code, e.to_string())
    }
}

// ------------------------------------------------------------------ auth

/// Query string `token` is honored only for this path: browsers cannot set
/// headers on WebSocket upgrades.
const EVENTS_PATH: &str = "/v1/events";
/// Zero-secret identity challenge endpoint on loopback only (`GET`).
const IDENTIFY_PATH: &str = "/v1/identify";
const IDENTIFY_NONCE_HEX_LEN: usize = 32;

#[derive(Clone)]
struct AuthConfig {
    token: Arc<str>,
    allow_identify: bool,
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

/// Compares in constant time over the bytes; a length mismatch is simply
/// unauthorized (token length is not secret).
fn token_matches(provided: &str, expected: &str) -> bool {
    provided.as_bytes().ct_eq(expected.as_bytes()).into()
}

/// Whether `req` carries the daemon's `token`: in its `Authorization:
/// Bearer` header or, for `/v1/events` without that header, in its `token`
/// query parameter. Compared in constant time. The one check every route
/// sits behind, and the HTTPS listener's test of a request.
pub fn carries_token<B>(req: &axum::http::Request<B>, token: &str) -> bool {
    let from_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let provided = match from_header {
        Some(t) => Some(t.to_owned()),
        None if req.uri().path() == EVENTS_PATH => {
            query::<TokenQuery>(req.uri()).ok().and_then(|q| q.token)
        }
        None => None,
    };
    provided.is_some_and(|t| token_matches(&t, token))
}

async fn authenticate(State(auth): State<AuthConfig>, req: Request, next: Next) -> Response {
    if auth.allow_identify && req.method() == Method::GET && req.uri().path() == IDENTIFY_PATH {
        return next.run(req).await;
    }
    if carries_token(&req, &auth.token) {
        next.run(req).await
    } else {
        ApiError::unauthorized().into_response()
    }
}

// --------------------------------------------------------------- plugins

/// The body of `PUT /v1/plugins/{id}/settings` is at most this long.
const MAX_SETTINGS_BYTES: usize = 64 * 1024;
const DEFAULT_ITEMS_LIMIT: u32 = 50;
const MAX_ITEMS_LIMIT: u32 = 200;
const MAX_QUERY_CHARS: usize = 256;
/// A listing's `sort` is at most this long: a refusal of it quotes it.
const MAX_SORT_BYTES: usize = 128;
/// A listing's `parent`, a record id, is at most this long. Its `filter`
/// (once decoded) is at most [`MAX_FILTER_BYTES`] long, the bound a view's
/// preset is held to as well.
const MAX_PARENT_BYTES: usize = 4096;
/// An icon is served as an SVG document in UTF-8: the charset given here
/// wins over an `encoding` the file declares, which the daemon's check of
/// it does not read.
const ICON_CONTENT_TYPE: &str = "image/svg+xml; charset=utf-8";
/// Nothing an icon holds may load or run, should a browser ever open it
/// as a document: it gets no origin and no scripts.
const ICON_POLICY: &str = "default-src 'none'; sandbox";

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
async fn list_plugins(State(s): State<AppState>) -> Result<Json<Vec<PluginStatus>>, ApiError> {
    detached(&s.tasks, async move { Ok::<_, ApiError>(s.plugins.list().await) })
        .await
        .map(Json)
}

async fn list_tools(State(s): State<AppState>) -> Json<Vec<ToolInfo>> {
    Json(s.plugins.tools().await)
}

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
async fn catalog(State(s): State<AppState>) -> Result<Json<Catalog>, ApiError> {
    detached(&s.tasks, async move { Ok::<_, ApiError>(s.plugins.catalog().await) })
        .await
        .map(Json)
}

async fn plugin_icon(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Response, ApiError> {
    Ok(icon_response(s.plugins.icon(&id, None)?))
}

async fn tool_icon(
    State(s): State<AppState>,
    ApiPath((id, tool)): ApiPath<(String, String)>,
) -> Result<Response, ApiError> {
    Ok(icon_response(s.plugins.icon(&id, Some(&tool))?))
}

/// The bytes of an icon file, which a plugin's author wrote: never sniffed
/// as another type, never able to load or run anything, and tagged with
/// their version to cache by.
fn icon_response(icon: LoadedIcon) -> Response {
    let headers = [
        (header::CONTENT_TYPE, ICON_CONTENT_TYPE.to_owned()),
        (header::ETAG, format!("\"{}\"", icon.version)),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (header::CONTENT_SECURITY_POLICY, ICON_POLICY.to_owned()),
    ];
    (headers, icon.bytes.to_vec()).into_response()
}

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
async fn get_plugin(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginStatus>, ApiError> {
    detached(&s.tasks, async move {
        s.plugins.get(&id).await.ok_or(ManagerError::UnknownPlugin)
    })
    .await
    .map(Json)
}

async fn enable_plugin(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginStatus>, ApiError> {
    set_plugin_enabled(&s.tasks, s.plugins, id, true).await
}

async fn disable_plugin(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginStatus>, ApiError> {
    set_plugin_enabled(&s.tasks, s.plugins, id, false).await
}

/// Detached: a client that disconnects must not leave the stored flag changed
/// while the live state, the scheduler wake and the event never follow.
async fn set_plugin_enabled(
    tasks: &TaskScope,
    plugins: PluginManager,
    id: String,
    enabled: bool,
) -> Result<Json<PluginStatus>, ApiError> {
    detached(tasks, async move { plugins.set_enabled(&id, enabled).await })
        .await
        .map(Json)
}

async fn get_plugin_settings(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(s.plugins.settings(&id).await?))
}

async fn put_plugin_settings(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<PluginStatus>, ApiError> {
    if body.len() > MAX_SETTINGS_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            format!("settings are at most {MAX_SETTINGS_BYTES} bytes"),
        ));
    }
    let value: serde_json::Value = json_body(&body)?;
    if !value.is_object() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_settings",
            "settings must be a JSON object",
        ));
    }
    let plugins = s.plugins;
    detached(&s.tasks, async move { plugins.set_settings(&id, value).await })
        .await
        .map(Json)
}

/// What the state says is wrong, for the answer to a refused sync.
fn not_ready_message(state: &PluginState) -> String {
    match state {
        PluginState::Disabled => "the plugin is disabled".to_owned(),
        PluginState::Ready => "the plugin cannot run now".to_owned(),
        PluginState::NeedsAuth { message, .. }
        | PluginState::NeedsSettings { message }
        | PluginState::NeedsSetup { message, .. }
        | PluginState::Failed { message }
        | PluginState::LoadFailed { message } => message.clone(),
    }
}

async fn sync_plugin_resource(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let conflict =
        |code: &'static str, message: String| ApiError::new(StatusCode::CONFLICT, code, message);
    match s.plugins.sync_now(&id, &kind).await {
        Ok(()) => Ok(StatusCode::ACCEPTED),
        // `Disabled` also covers a plugin that failed, did not load, or was
        // stopped: say which.
        Err(ManagerError::Disabled) => {
            let status = s
                .plugins
                .get(&id)
                .await
                .ok_or(ManagerError::UnknownPlugin)?;
            if status.enabled {
                Err(conflict(
                    "plugin_not_ready",
                    not_ready_message(&status.state),
                ))
            } else {
                Err(conflict(
                    "plugin_disabled",
                    "the plugin is disabled".to_owned(),
                ))
            }
        }
        Err(ManagerError::InvalidSettings(message)) => Err(conflict("plugin_not_ready", message)),
        Err(
            e @ (ManagerError::UnknownPlugin
            | ManagerError::UnknownResource
            | ManagerError::Busy
            | ManagerError::NotAllowed
            | ManagerError::UnknownCommand
            | ManagerError::UnknownTool
            | ManagerError::NoIconFile
            | ManagerError::InstallInProgress
            | ManagerError::Install(_)
            | ManagerError::Command(_)
            | ManagerError::CommandSecret { .. }
            | ManagerError::InvalidSort(_)
            | ManagerError::InvalidFilter(_)
            | ManagerError::NotATicket
            | ManagerError::UnknownRecord
            | ManagerError::Store(_)
            | ManagerError::UnknownAction
            | ManagerError::InvalidTargets(_)
            | ManagerError::InvalidInputs(_)
            | ManagerError::ActionInProgress
            | ManagerError::UnknownRun
            | ManagerError::UnknownBatch
            | ManagerError::NotCancellable
            | ManagerError::NotApprovable
            | ManagerError::PlanChanged
            | ManagerError::BadApprovals(_)
            | ManagerError::Panicked
            | ManagerError::MiseTakenAway),
        ) => Err(e.into()),
    }
}

/// Installs a built-in plugin's command with mise: the request is the user's
/// approval. Detached: an install that lost its client still finishes, and
/// its result still updates the plugin. Answers the plugin's status after
/// the install and what the install installed, in order (mise, Node.js, the
/// command); whether the command runs is the status's state.
async fn install_plugin_command(
    State(s): State<AppState>,
    ApiPath((id, name)): ApiPath<(String, String)>,
) -> Result<Json<smithagents_core::plugin::InstallAnswer>, ApiError> {
    let plugins = s.plugins;
    detached(&s.tasks, async move { plugins.install_command(&id, &name).await })
        .await
        .map(Json)
}

/// What installing a built-in plugin's command would install now, in order,
/// refused as the install is before it installs anything (and as it is
/// before it would download mise: 502 `mise_install_failed`, its sentence
/// naming why mise could not be written). Installs, downloads and writes
/// nothing, and takes no install lock. Detached, as the other routes that
/// run checks are: a client that gives up during `node --version` must not
/// cut the run short, which would kill `node` alone and leave what it
/// started; the run ends at its own bound, with its process group.
async fn plugin_install_plan(
    State(s): State<AppState>,
    ApiPath((id, name)): ApiPath<(String, String)>,
) -> Result<Json<smithagents_core::plugin::InstallPlan>, ApiError> {
    let plugins = s.plugins;
    detached(&s.tasks, async move { plugins.install_plan(&id, &name).await })
        .await
        .map(Json)
}

fn invalid_sort(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_sort", message)
}

fn invalid_filter(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_filter", message)
}

/// The listing's `sort`, `filter` and `parent` are bounded before they are
/// read, since a refusal may quote them; the manager checks them against the
/// resource's declared fields.
async fn plugin_items(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
    uri: Uri,
) -> Result<Json<ItemsPage>, ApiError> {
    let q: ItemsQuery = query(&uri)?;
    if q.q
        .as_deref()
        .is_some_and(|t| t.chars().count() > MAX_QUERY_CHARS)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            format!("q is at most {MAX_QUERY_CHARS} characters"),
        ));
    }
    if q.sort.as_ref().is_some_and(|t| t.len() > MAX_SORT_BYTES) {
        return Err(invalid_sort(format!(
            "sort is at most {MAX_SORT_BYTES} bytes"
        )));
    }
    if q.filter
        .as_ref()
        .is_some_and(|t| t.len() > MAX_FILTER_BYTES)
    {
        return Err(invalid_filter(format!(
            "filter is at most {MAX_FILTER_BYTES} bytes"
        )));
    }
    if q.parent
        .as_ref()
        .is_some_and(|t| t.len() > MAX_PARENT_BYTES)
    {
        return Err(invalid_filter(format!(
            "parent is at most {MAX_PARENT_BYTES} bytes"
        )));
    }
    let filter = q
        .filter
        .as_deref()
        .map(serde_json::from_str::<serde_json::Value>)
        .transpose()
        .map_err(|_| invalid_filter("filter is not JSON"))?;
    let limit = q
        .limit
        .unwrap_or(DEFAULT_ITEMS_LIMIT)
        .clamp(1, MAX_ITEMS_LIMIT);
    let req = ItemsRequest {
        limit,
        after: q.after,
        q: q.q.filter(|t| !t.is_empty()),
        sort: q.sort,
        filter,
        parent: q.parent,
    };
    let page = s.plugins.items(&id, &kind, req).await?;
    Ok(Json(page))
}

async fn plugin_values(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
    uri: Uri,
) -> Result<Json<ValuesPage>, ApiError> {
    let q: ValuesQuery = query(&uri)?;
    let (values, more) = s.plugins.values(&id, &kind, &q.field).await?;
    Ok(Json(ValuesPage { values, more }))
}

// ----------------------------------------------------------- action runs
//
// The manager runs every call that changes a run on a task of its own, so a
// client that gives up after its request changes nothing: a start still
// plans and stores, an approval is still recorded and carried out. These
// handlers log nothing; the manager's lines name a run's id, plugin, action
// and state. No refusal quotes a value, an id or a body the client sent.

/// A value of the runs' listing query, decoded, is at most this many bytes.
const MAX_RUNS_QUERY_VALUE_BYTES: usize = 4096;
/// The refusal of a start's body that is JSON and not a start. Fixed, as
/// [`CHECK_BODY`] is: a parser's message quotes what it did not expect.
const START_BODY: &str =
    r#"the body must be {"resource": "<kind>", "targets": ["<record id>", ...], "inputs": {...}}"#;
/// The refusal of a listing whose query gives a key it reads twice.
const QUERY_KEY_TWICE: &str = "a key of the query is given twice";
/// The refusal of a listing whose `limit` is not a whole number.
const LIMIT_NOT_A_NUMBER: &str = "limit must be a whole number";
/// The refusal of a listing whose query cannot be read as its pairs.
const QUERY_UNREAD: &str = "the query cannot be read";

/// `POST /v1/plugins/{id}/actions/{action}/runs`: starts a run of the
/// action on each record the body names (one for an action that applies to
/// no record) and answers their batch, without their inputs. A body that is
/// not JSON is refused as every route refuses one; JSON that is not an
/// object of the start's members, or that holds a member a start does not
/// have (a mistyped `inputs`, say), with [`START_BODY`]: a start is read
/// exactly, never with a default in the place of what was mistyped.
async fn start_action_runs(
    State(s): State<AppState>,
    ApiPath((id, action)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<ActionBatch>, ApiError> {
    let value: serde_json::Value = json_body(&body)?;
    let req: StartRunsRequest = value
        .is_object()
        .then(|| serde_json::from_value(value).ok())
        .flatten()
        .ok_or_else(|| ApiError::bad_request(START_BODY))?;
    Ok(Json(s.plugins.start_runs(&id, &action, req).await?))
}

/// `GET /v1/action-runs`: a page of runs, newest proposal first, without
/// their inputs ([`run_filter`] reads the query).
async fn list_action_runs(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<Vec<ActionRun>>, ApiError> {
    let filter = run_filter(&uri)?;
    Ok(Json(s.plugins.action_runs(&filter).await?))
}

/// `GET /v1/action-runs/{id}`: one run with its inputs, the only answer
/// that carries them.
async fn get_action_run(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ActionRun>, ApiError> {
    let run: ActionRunId = path_id(&id, "action run")?;
    Ok(Json(s.plugins.action_run(run).await?))
}

/// `POST /v1/action-runs/{id}/approve` with `{"plan_digest": "<hex>"}`. A
/// digest that is missing, or is not a string, names no plan: the manager
/// answers `plan_changed` and approves nothing (a body that is not JSON is
/// refused first, as every route refuses one).
async fn approve_action_run(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<ActionRun>, ApiError> {
    let run: ActionRunId = path_id(&id, "action run")?;
    let value: serde_json::Value = json_body(&body)?;
    let digest = value.get("plan_digest").and_then(serde_json::Value::as_str);
    Ok(Json(s.plugins.approve_run(run, digest).await?))
}

/// `POST /v1/action-runs/{id}/cancel`: it takes no body.
async fn cancel_action_run(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ActionRun>, ApiError> {
    let run: ActionRunId = path_id(&id, "action run")?;
    Ok(Json(s.plugins.cancel_run(run).await?))
}

/// `POST /v1/action-batches/{id}/approve` with `{"runs": [{"id": "<run
/// id>", "plan_digest": "<hex>"}, ...]}`. A body that is JSON and not that
/// names no run with its digest: the manager refuses it as a body that
/// names none (`name each run to approve with its plan's digest`), and
/// approves nothing.
async fn approve_action_batch(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<ActionBatch>, ApiError> {
    let batch: ActionBatchId = path_id(&id, "action batch")?;
    let value: serde_json::Value = json_body(&body)?;
    let runs = value
        .is_object()
        .then(|| serde_json::from_value::<ApproveBatch>(value).ok())
        .flatten()
        .map(|approval| approval.runs)
        .unwrap_or_default();
    Ok(Json(s.plugins.approve_batch(batch, &runs).await?))
}

/// `POST /v1/action-batches/{id}/cancel`: it takes no body.
async fn cancel_action_batch(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ActionBatch>, ApiError> {
    let batch: ActionBatchId = path_id(&id, "action batch")?;
    Ok(Json(s.plugins.cancel_batch(batch).await?))
}

/// The runs' listing query, read by hand: `state`, `plugin`, `action`,
/// `resource`, `target`, `batch`, `approved`, `before` and `limit`, each at
/// most once;
/// a key it does not know is passed over, as every route passes one over.
/// Every value, decoded, is at most [`MAX_RUNS_QUERY_VALUE_BYTES`]. Each
/// refusal is a fixed sentence: an unknown `state`, an `approved` other
/// than `true` or `false`, a `batch` or a `before` that is not an id, a
/// `limit` that is not a whole number ([`whole_number`]), or a key given
/// twice.
fn run_filter(uri: &Uri) -> Result<RunFilter, ApiError> {
    // Every query string reads as its pairs, each decoded with a byte that
    // is not UTF-8 replaced, so this refuses nothing today. Should it ever
    // fail, the listing is refused, never read as one with no filter.
    let pairs: Vec<(String, String)> = axum::extract::Query::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(QUERY_UNREAD))?;
    if pairs
        .iter()
        .any(|(_, value)| value.len() > MAX_RUNS_QUERY_VALUE_BYTES)
    {
        return Err(ApiError::bad_request(
            "a value of the query is longer than 4 KiB",
        ));
    }
    /// `value` into `slot`, which must not have been filled before.
    fn once<T>(slot: &mut Option<T>, value: T) -> Result<(), ApiError> {
        if slot.is_some() {
            return Err(ApiError::bad_request(QUERY_KEY_TWICE));
        }
        *slot = Some(value);
        Ok(())
    }
    let mut filter = RunFilter::default();
    for (key, value) in pairs {
        match key.as_str() {
            "state" => {
                let state = RunState::parse(&value)
                    .ok_or_else(|| ApiError::bad_request("unknown run state"))?;
                once(&mut filter.state, state)?;
            }
            "plugin" => once(&mut filter.plugin, value)?,
            "action" => once(&mut filter.action, value)?,
            "resource" => once(&mut filter.resource, value)?,
            "target" => once(&mut filter.target, value)?,
            "batch" => once(&mut filter.batch, path_id(&value, "action batch")?)?,
            "approved" => {
                let approved = match value.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err(ApiError::bad_request("approved must be true or false")),
                };
                once(&mut filter.approved, approved)?;
            }
            "before" => once(&mut filter.before, path_id(&value, "action run")?)?,
            "limit" => once(&mut filter.limit, whole_number(&value)?)?,
            _ => {}
        }
    }
    Ok(filter)
}

/// A listing's `limit`: a value of digits alone is a number whatever its
/// size, one beyond what a `u32` holds read as the largest (the store
/// brings every limit into 1 to 200); any other, empty or with a sign
/// included, is refused with [`LIMIT_NOT_A_NUMBER`].
fn whole_number(value: &str) -> Result<u32, ApiError> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad_request(LIMIT_NOT_A_NUMBER));
    }
    // Digits alone fail to parse only when they are too many.
    Ok(value.parse().unwrap_or(u32::MAX))
}

// --------------------------------------------------------------- secrets

/// The refusal of a `PUT` body that is not a pointer the app may set. Fixed,
/// as [`CHECK_BODY`] is: a parser's message quotes what it did not expect,
/// and a person may paste a token into the wrong field.
const POINTER_BODY: &str = r#"the body must be {"kind": "env", "name": ...} or {"kind": "provider", "provider": ..., "reference": ...}"#;
/// The refusal of a check's body that is not a [`CheckRequest`].
const CHECK_BODY: &str = r#"the body must be {}, {"plugin_id": "<id>"} or {"agent_env": true}"#;

/// Runs nothing: the service reads `secrets.toml` when it changed.
async fn get_secrets(State(s): State<AppState>) -> Json<SecretsOverview> {
    Json(s.secrets.overview().await)
}

/// Detached, as every route that changes something: a check runs the
/// commands secrets point to, and records what it found.
///
/// The body names one scope: `{}` is everything (every plugin's secrets and
/// every variable of `[agent_env]`), `{"plugin_id": "<id>"}` that plugin's
/// secrets, `{"agent_env": true}` the variables of `[agent_env]` alone.
/// `"agent_env": false` is the same as no `agent_env`. Any other body, a
/// `null` for either member and a body that names two scopes among them,
/// is refused with [`CHECK_BODY`].
async fn check_secrets(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<SecretsOverview>, ApiError> {
    let refused = || ApiError::bad_request(CHECK_BODY);
    let value: serde_json::Value = json_object(&body).ok_or_else(refused)?;
    // serde reads `null` as an absent `plugin_id`, a check of everything:
    // none of the three forms. (A `null` `agent_env` is no `bool`, and is
    // refused below.)
    if value
        .get("plugin_id")
        .is_some_and(serde_json::Value::is_null)
    {
        return Err(refused());
    }
    let CheckRequest {
        plugin_id,
        agent_env,
    } = serde_json::from_value(value).map_err(|_| refused())?;
    let scope = match (plugin_id, agent_env) {
        (None, false) => CheckScope::All,
        (Some(id), false) => CheckScope::Plugin(id),
        (None, true) => CheckScope::AgentEnv,
        (Some(_), true) => return Err(refused()),
    };
    let secrets = s.secrets;
    detached(&s.tasks, async move { secrets.check(scope).await })
        .await
        .map(Json)
}

async fn put_plugin_secret(
    State(s): State<AppState>,
    ApiPath((plugin_id, key)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<SecretStatus>, ApiError> {
    let pointer = pointer_body(&body)?;
    let secrets = s.secrets;
    detached(&s.tasks, async move {
        secrets.set_pointer(&plugin_id, &key, &pointer).await
    })
    .await
    .map(Json)
}

async fn delete_plugin_secret(
    State(s): State<AppState>,
    ApiPath((plugin_id, key)): ApiPath<(String, String)>,
) -> Result<Json<SecretStatus>, ApiError> {
    let secrets = s.secrets;
    detached(&s.tasks, async move { secrets.remove_pointer(&plugin_id, &key).await })
        .await
        .map(Json)
}

/// Adds the variable `name` of `[agent_env]`, or points it elsewhere, and
/// answers its status after one resolution. The body is read as a plugin
/// secret's `PUT` reads it, first; then the service checks the name, the
/// pointer's rules, the provider and the room for a new name, and writes
/// nothing when one fails (see [`SecretsService::set_variable`]).
///
/// The answer is for the pointer this route wrote: should the owner edit
/// that entry by hand in the same instant, the answer still describes what
/// the route wrote, and the overview shows the owner's entry as
/// `unchecked`. A refusal says the rule the name breaks, never the name.
/// Neither route of a variable logs its name, refused or not: it is a key of
/// `secrets.toml`, or the caller's own text, either of which could be a
/// pasted token.
async fn put_agent_variable(
    State(s): State<AppState>,
    ApiPath(name): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<AgentVariable>, ApiError> {
    let pointer = pointer_body(&body)?;
    let secrets = s.secrets;
    detached(&s.tasks, async move { secrets.set_variable(&name, &pointer).await })
        .await
        .map(Json)
}

/// Removes the variable `name` of `[agent_env]`, and answers 204 with
/// nothing; `variable_not_found` when there is none of that name, which
/// is also the answer for a name no variable can have.
async fn delete_agent_variable(
    State(s): State<AppState>,
    ApiPath(name): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let secrets = s.secrets;
    detached(&s.tasks, async move { secrets.remove_variable(&name).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The pointer a `PUT` body names. A command pointer, which is written in the
/// file by hand, gets its own sentence; anything else that is not a
/// [`PointerInput`] is refused with [`POINTER_BODY`].
fn pointer_body(body: &Bytes) -> Result<PointerInput, ApiError> {
    let refused = || ApiError::bad_request(POINTER_BODY);
    let value: serde_json::Value = json_object(body).ok_or_else(refused)?;
    if value.get("kind").and_then(serde_json::Value::as_str) == Some("command") {
        return Err(SecretsError::InvalidPointer(COMMAND_BY_HAND).into());
    }
    serde_json::from_value(value).map_err(|_| refused())
}

/// `body` as a `T`, when it is a JSON object that is one. Only an object:
/// serde also reads a struct, or an enum tagged inside, from a list of its
/// values (`["env", "NAME"]`), a form no route documents. The parser's
/// message is dropped, since it can quote what it read.
fn json_object<T: DeserializeOwned>(body: &Bytes) -> Option<T> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value).ok()
}

// ------------------------------------------------------------- extractors

fn query<T: DeserializeOwned>(uri: &Uri) -> Result<T, ApiError> {
    axum::extract::Query::<T>::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

fn json_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError::bad_request(format!("invalid JSON: {e}")))
}

fn path_id<T: std::str::FromStr>(raw: &str, what: &str) -> Result<T, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request(format!("invalid {what} id")))
}

fn agent_id(raw: &str) -> Result<AgentId, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request("invalid agent id"))
}

// -------------------------------------------------------------- handlers

/// Proves daemon identity without sending the bearer token: returns
/// `{ pid, hmac: HMAC-SHA256(token, nonce) }` for a 32-hex nonce.
async fn identify(State(s): State<AppState>, uri: Uri) -> Result<Json<IdentifyResponse>, ApiError> {
    use std::fmt::Write as _;

    let IdentifyQuery { nonce } = query(&uri)?;
    if nonce.len() != IDENTIFY_NONCE_HEX_LEN || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request("nonce must be 32 hex characters"));
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(s.token.as_bytes()).map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal error",
        )
    })?;
    mac.update(nonce.as_bytes());
    let tag = mac.finalize().into_bytes();
    let mut hmac = String::with_capacity(tag.len() * 2);
    for byte in tag {
        let _ = write!(hmac, "{byte:02x}");
    }
    Ok(Json(IdentifyResponse {
        pid: std::process::id(),
        hmac,
    }))
}

/// `latest_seq` and `instance_id` let a client tell whether its last seen
/// event seq still means anything: seqs restart with every daemon. `git`
/// says whether git could be run the last time something asked for it, or
/// is `null` before that: nothing here runs git. `host` is the machine the
/// daemon runs on, read at each request; its `user_home` goes to a client
/// that holds the token, as every answer does, and is never logged.
async fn health(State(s): State<AppState>) -> Json<Health> {
    Json(Health {
        version: smithagents_core::VERSION.to_owned(),
        protocol: smithagents_core::PROTOCOL,
        pid: std::process::id(),
        instance_id: (*s.instance_id).to_owned(),
        latest_seq: s.bus.latest_seq(),
        running_agents: s.service.running_agent_count(),
        ws_clients: s.ws_clients.load(Ordering::SeqCst),
        git: git::installed_as_last_found(),
        host: Some(HostInfo::this_machine()),
    })
}

async fn add_repo(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Repo>, ApiError> {
    let AddRepoRequest {
        path,
        source_control,
    } = json_body(&body)?;
    let svc = s.service;
    detached(&s.tasks, async move {
        svc.add_repo(&path, source_control.unwrap_or_default())
            .await
    })
    .await
    .map(Json)
}

async fn set_source_control(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Repo>, ApiError> {
    let id: RepoId = path_id(&id, "repo")?;
    let SetSourceControlRequest { source_control } = json_body(&body)?;
    let on = matches!(source_control, SwitchSourceControl::Git);
    let (svc, feedback) = (s.service, s.feedback);
    detached(&s.tasks, async move {
        let repo = svc.set_source_control(id, on).await?;
        // A plain folder is never the META repository: the choice is
        // cleared before the answer. Also when it was off already, so a
        // request repeated after a failure here clears it.
        if !on {
            feedback.clear_plain_meta_repo().await?;
        }
        Ok::<_, ApiError>(repo)
    })
    .await
    .map(Json)
}

async fn list_repos(State(s): State<AppState>) -> Result<Json<Vec<Repo>>, ApiError> {
    Ok(Json(s.store.list_repos().await?))
}

/// The refusal of a match query that cannot be read (a parameter given
/// twice): fixed, since a parser's message can quote what it read.
const MATCH_QUERY: &str = "the query must be repository=<identity>&branch=<name>";

/// Whether a source repository of this daemon is the record's
/// `repository` (its identity, compared in lower case as an intent from a
/// record compares it) and has the record's `branch` as a local branch
/// ([`crate::repo_identity::repo_match`]). Both values come from a record a
/// stranger may have written: each is required and bounded, a refusal names
/// the parameter and never its value, and neither is logged. It reads, and
/// fetches nothing.
async fn repo_match(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<smithagents_core::agent::RepoMatch>, ApiError> {
    let RepoMatchQuery { repository, branch } = axum::extract::Query::try_from_uri(&uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(MATCH_QUERY))?;
    let repository = match_param(
        repository,
        "repository",
        smithagents_core::agent::MAX_REPOSITORY_BYTES,
    )?;
    let branch = match_param(branch, "branch", smithagents_core::agent::MAX_BRANCH_BYTES)?;
    let found =
        crate::repo_identity::repo_match(&s.store, &repository.to_lowercase(), &branch).await?;
    Ok(Json(found))
}

/// The value of the match route's parameter `name`: present, not empty and
/// at most `max` bytes.
fn match_param(value: Option<String>, name: &str, max: usize) -> Result<String, ApiError> {
    match value {
        Some(value) if value.len() > max => Err(ApiError::bad_request(format!(
            "{name} is at most {max} bytes"
        ))),
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err(ApiError::bad_request(format!("{name} is required"))),
    }
}

async fn create_agent(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Agent>, ApiError> {
    let CreateAgentRequest {
        repo_id,
        base,
        program,
    } = json_body(&body)?;
    let svc = s.service;
    detached(&s.tasks, async move {
        svc.create_agent_with_program(repo_id, base.as_deref(), program)
            .await
    })
    .await
    .map(Json)
}

enum CursorKey<T> {
    TimestampAndId(chrono::DateTime<chrono::Utc>, T),
    IdOnly(T),
}

fn parse_cursor<T: std::str::FromStr>(raw: &str, what: &str) -> Result<CursorKey<T>, ApiError> {
    if let Some((ts_part, id_part)) = raw.split_once(',').or_else(|| raw.split_once('|')) {
        let at = chrono::DateTime::parse_from_rfc3339(ts_part)
            .map_err(|_| ApiError::bad_request(format!("invalid {what} cursor timestamp")))?
            .with_timezone(&chrono::Utc);
        let id: T = id_part
            .parse()
            .map_err(|_| ApiError::bad_request(format!("invalid {what} cursor id")))?;
        return Ok(CursorKey::TimestampAndId(at, id));
    }
    let id: T = raw
        .parse()
        .map_err(|_| ApiError::bad_request(format!("invalid {what} cursor")))?;
    Ok(CursorKey::IdOnly(id))
}

async fn list_agents(State(s): State<AppState>, uri: Uri) -> Result<Json<Vec<Agent>>, ApiError> {
    let q: ListAgentsQuery = query(&uri)?;
    if q.limit.is_none() && q.after.is_none() {
        return Ok(Json(s.store.list_agents(q.include_closed).await?));
    }
    let limit = q
        .limit
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let after = match q.after.as_deref() {
        None => None,
        Some(raw) => match parse_cursor::<AgentId>(raw, "agent")? {
            CursorKey::TimestampAndId(at, id) => Some((at, id)),
            CursorKey::IdOnly(id) => {
                let agent = s
                    .store
                    .get_agent(id)
                    .await?
                    .ok_or(ServiceError::AgentNotFound)?;
                Some((agent.created_at, agent.id))
            }
        },
    };
    Ok(Json(
        s.store
            .list_agents_page(q.include_closed, after, limit)
            .await?,
    ))
}

async fn close_agent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let id = agent_id(&id)?;
    let svc = s.service;
    detached(&s.tasks, async move { svc.close_agent(id).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn send_message(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<ChatMessage>), ApiError> {
    let id = agent_id(&id)?;
    let text = message_text(&body)?;
    let svc = s.service;
    let msg = detached(&s.tasks, async move { svc.send_message(id, text).await }).await?;
    Ok((StatusCode::ACCEPTED, Json(msg)))
}

/// The text of a message to an agent, from the body of either route that
/// sends one. Text of nothing but white space is refused here, before a
/// message is stored or a turn started.
fn message_text(body: &Bytes) -> Result<String, ApiError> {
    let SendMessageRequest { text } = json_body(body)?;
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("text must not be empty"));
    }
    Ok(text)
}

/// Sends a message and streams the reply as an AI SDK UI message stream.
///
/// The stream only observes the event bus; the turn runs in the service's own
/// task, so dropping the response never cancels it. Subscribing happens before
/// `send_message` so no delta is missed.
async fn chat(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Response, ApiError> {
    let id = agent_id(&id)?;
    let text = message_text(&body)?;
    // `subscribe(None)` cannot fail (only resuming with `since` can).
    let sub = s
        .bus
        .subscribe(None)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let deltas = s.deltas.subscribe(id);
    let svc = s.service.clone();
    let msg = detached(&s.tasks, async move { svc.send_message(id, text).await }).await?;
    let svc = s.service;
    let stream = chat_stream(ChatStream::new(
        id,
        msg.id,
        sub.live,
        deltas,
        Box::new(move || svc.turn_in_flight(id)),
    ));
    Ok((
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
            (
                header::HeaderName::from_static(STREAM_HEADER.0),
                STREAM_HEADER.1,
            ),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

const KEEP_ALIVE: Duration = Duration::from_secs(15);
const KEEP_ALIVE_SSE: &str = ": keep-alive\n\n";

/// Observes the event bus and per-agent delta hub for one chat turn and yields SSE strings.
struct ChatStream {
    agent: AgentId,
    live: broadcast::Receiver<Event>,
    deltas: DeltaRx,
    deltas_closed: bool,
    in_flight: Box<dyn Fn() -> bool + Send>,
    pending: VecDeque<String>,
    text_open: bool,
    /// Id of the user message that started this turn. Events of this agent
    /// published before it were published by an earlier turn (it publishes
    /// everything before releasing the agent, and our message is appended
    /// after our reservation), so they are ignored until it is seen.
    fence: MessageId,
    fenced: bool,
    finished: bool,
}

impl ChatStream {
    fn new(
        agent: AgentId,
        fence: MessageId,
        live: broadcast::Receiver<Event>,
        deltas: DeltaRx,
        in_flight: Box<dyn Fn() -> bool + Send>,
    ) -> Self {
        let mut me = Self {
            agent,
            live,
            deltas,
            deltas_closed: false,
            in_flight,
            pending: VecDeque::new(),
            text_open: false,
            fence,
            fenced: false,
            finished: false,
        };
        me.push(&Chunk::Start {
            message_id: uuid::Uuid::new_v4().to_string(),
        });
        me.push(&Chunk::StartStep);
        me
    }

    fn push(&mut self, chunk: &Chunk) {
        self.pending.push_back(chunk.to_sse());
    }

    fn finish(&mut self, error: Option<&str>) {
        if self.text_open {
            self.push(&Chunk::TextEnd { id: TEXT_ID.into() });
            self.text_open = false;
        }
        if let Some(error) = error {
            self.push(&Chunk::Error {
                error_text: error.into(),
            });
        }
        self.push(&Chunk::FinishStep);
        self.push(&Chunk::Finish);
        self.pending.push_back(DONE_SSE.to_string());
        self.finished = true;
    }

    fn on_delta(&mut self, delta: TurnDelta) {
        if delta.agent_id != self.agent || delta.message_id != self.fence || delta.text.is_empty() {
            return;
        }
        if !self.text_open {
            self.push(&Chunk::TextStart { id: TEXT_ID.into() });
            self.text_open = true;
        }
        self.push(&Chunk::TextDelta {
            id: TEXT_ID.into(),
            delta: delta.text,
        });
    }

    fn drain_deltas(&mut self) {
        loop {
            match self.deltas.try_recv() {
                Ok(delta) => self.on_delta(delta),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.finish(Some(LAGGED));
                    return;
                }
                Err(_) => return,
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event.kind {
            EventKind::MessageAppended(m) if m.agent_id == self.agent && m.id == self.fence => {
                self.fenced = true;
            }
            _ if !self.fenced => {}
            EventKind::AgentUpdated(agent) if agent.id == self.agent => match agent.state {
                AgentState::Done => {
                    self.drain_deltas();
                    if !self.finished {
                        self.finish(None);
                    }
                }
                AgentState::Dead => {
                    self.drain_deltas();
                    if !self.finished {
                        self.finish(Some(STOPPED));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

const TEXT_ID: &str = "t1";
const LAGGED: &str = "The stream fell behind; the full reply will appear when the agent finishes.";
const STOPPED: &str = "The agent stopped unexpectedly.";

fn chat_stream(state: ChatStream) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + KEEP_ALIVE, KEEP_ALIVE);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    futures::stream::unfold((state, tick), |(mut st, mut tick)| async move {
        loop {
            if let Some(out) = st.pending.pop_front() {
                return Some((Ok(Bytes::from(out)), (st, tick)));
            }
            if st.finished {
                return None;
            }
            tokio::select! {
                received = st.live.recv() => match received {
                    Ok(event) => st.on_event(event),
                    Err(RecvError::Lagged(_)) => st.finish(Some(LAGGED)),
                    Err(RecvError::Closed) => st.finish(Some("The event stream closed.")),
                },
                received = async {
                    if st.deltas_closed {
                        std::future::pending().await
                    } else {
                        st.deltas.recv().await
                    }
                } => match received {
                    Ok(delta) => st.on_delta(delta),
                    Err(RecvError::Lagged(_)) => st.finish(Some(LAGGED)),
                    Err(RecvError::Closed) => {
                        st.deltas_closed = true;
                    }
                },
                _ = tick.tick() => {
                    // Safety net: a turn that ended without a terminal event
                    // must not leave the stream open forever. Check the turn
                    // first, then drain what is already queued, so a turn
                    // that finished is never mislabeled.
                    if (st.in_flight)() {
                        st.pending.push_back(KEEP_ALIVE_SSE.to_string());
                    } else {
                        st.drain_deltas();
                        while !st.finished {
                            match st.live.try_recv() {
                                Ok(event) => st.on_event(event),
                                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                                    st.finish(Some(LAGGED));
                                }
                                Err(_) => break,
                            }
                        }
                        if !st.finished {
                            st.finish(Some(STOPPED));
                        }
                    }
                }
            }
        }
    })
}

async fn list_messages(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<Vec<ChatMessage>>, ApiError> {
    let id = agent_id(&id)?;
    let q: ListMessagesQuery = query(&uri)?;
    s.store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    let limit = q.limit.clamp(1, MAX_MESSAGE_LIMIT);
    Ok(Json(s.store.list_messages(id, q.after, limit).await?))
}

// --------------------------------------------------------------- intents

async fn create_intent(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Intent>), ApiError> {
    let req: CreateIntentRequest = json_body(&body)?;
    let intent = s.intents.create(req).await?;
    Ok((StatusCode::CREATED, Json(intent)))
}

/// The refusal of a body that is not a `RecordIntentRequest`. Fixed, as
/// [`CHECK_BODY`] is: a parser's message quotes what it did not expect, and
/// the members are a caller's or a plugin's text.
const RECORD_BODY: &str = r#"the body must be {"record": {"plugin_id": ..., "resource": ..., "id": ...}}, with an optional "repo_id""#;

impl From<crate::record_intent::FromRecordError> for ApiError {
    fn from(e: crate::record_intent::FromRecordError) -> Self {
        use crate::record_intent::FromRecordError as E;
        match e {
            E::Plugin(e) => e.into(),
            E::Intent(e) => e.into(),
        }
    }
}

/// An intent from a plugin's ticket: see [`crate::record_intent`] for what
/// the daemon does with a ticket's title and body, which whoever opened it
/// wrote. The address is checked (400 `invalid`), the record read from the
/// store (404 `plugin_not_found`, `resource_not_found`, `record_not_found`;
/// 409 `not_a_ticket`), its repository found by reading remotes with `git`,
/// and the intent made: 201 and the intent, a draft. Making it starts the
/// polish passes, which run the agent program on the ticket's text with
/// read-only tools that read only inside the intent's repository folder, as
/// every intent's passes do, and tell it outside the fences that the text is
/// an outside author's; their answer is shown for review and is what an
/// agent started on the intent is later given, under a note that it was
/// derived from an outside author's ticket. No agent is started and no
/// plugin command is run here.
/// Detached, as every route that changes something.
async fn create_intent_from_record(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Intent>), ApiError> {
    let req: smithagents_core::intent::RecordIntentRequest =
        json_object(&body).ok_or_else(|| ApiError::bad_request(RECORD_BODY))?;
    let (plugins, store, intents) = (s.plugins, s.store, s.intents);
    let made = async move { crate::record_intent::create(&plugins, &store, &intents, req).await };
    let intent = detached(&s.tasks, made).await?;
    Ok((StatusCode::CREATED, Json(intent)))
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
}

async fn list_intents(State(s): State<AppState>, uri: Uri) -> Result<Json<Vec<Intent>>, ApiError> {
    let q: ListIntentsQuery = query(&uri)?;
    let state = q
        .state
        .map(|raw| {
            serde_json::from_value::<IntentState>(serde_json::Value::String(raw.clone()))
                .map_err(|_| invalid(format!("unknown intent state '{raw}'")))
        })
        .transpose()?;
    let repo_id = q
        .repo_id
        .map(|raw| {
            raw.parse::<RepoId>()
                .map_err(|_| invalid("invalid repo id"))
        })
        .transpose()?;
    let filter = IntentFilter { state, repo_id };
    if q.limit.is_none() && q.after.is_none() {
        return Ok(Json(s.intents.list(filter).await?));
    }
    let limit = q
        .limit
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let after = match q.after.as_deref() {
        None => None,
        Some(raw) => match parse_cursor::<IntentId>(raw, "intent")? {
            CursorKey::TimestampAndId(at, id) => Some((at, id)),
            CursorKey::IdOnly(id) => {
                let intent = s.intents.get(id).await?;
                Some((intent.updated_at, intent.id))
            }
        },
    };
    Ok(Json(s.intents.list_page(filter, after, limit).await?))
}

async fn get_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.get(id).await?))
}

async fn intent_versions(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<IntentVersion>>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.versions(id).await?))
}

async fn patch_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let patch: Patch = json_body(&body)?;
    Ok(Json(s.intents.update(id, patch).await?))
}

async fn answer_question(
    State(s): State<AppState>,
    ApiPath((id, qid)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let qid: QuestionId = path_id(&qid, "question")?;
    let answer: AnswerInput = json_body(&body)?;
    Ok(Json(s.intents.answer(id, qid, answer).await?))
}

async fn retry_polish(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.retry_polish(id).await?))
}

async fn review_item(
    s: AppState,
    id: &str,
    iid: &str,
    action: ReviewAction,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(id, "intent")?;
    let iid: ItemId = path_id(iid, "item")?;
    Ok(Json(s.intents.review(id, iid, action).await?))
}

async fn accept_item(
    State(s): State<AppState>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
) -> Result<Json<Intent>, ApiError> {
    review_item(s, &id, &iid, ReviewAction::Accept).await
}

async fn drop_item(
    State(s): State<AppState>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
) -> Result<Json<Intent>, ApiError> {
    review_item(s, &id, &iid, ReviewAction::Drop).await
}

async fn edit_item(
    State(s): State<AppState>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let EditItemRequest { text } = json_body(&body)?;
    review_item(s, &id, &iid, ReviewAction::Edit(text)).await
}

async fn send_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.send(id).await?))
}

async fn resolve_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.resolve(id).await?))
}

async fn set_intent_program(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let SetIntentProgramRequest { program } = json_body(&body)?;
    Ok(Json(s.intents.set_program(id, program).await?))
}

/// An idea action's body: none, or `{}`, is not acknowledged; a body that is
/// not that JSON is the usual 400.
fn idea_action_body(body: &Bytes) -> Result<IdeaActionRequest, ApiError> {
    if body.is_empty() {
        Ok(IdeaActionRequest::default())
    } else {
        json_body(body)
    }
}

/// An idea intent's "Open pull request", with an optional body (no body, or
/// `{}`: not acknowledged). Detached inside `FeedbackService`, so a client that
/// goes away does not stop a push or `gh` half-way.
async fn open_pull_request(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let IdeaActionRequest {
        public_acknowledged,
    } = idea_action_body(&body)?;
    Ok(Json(s.feedback.open_pull_request(id, public_acknowledged).await?))
}

/// An idea intent's "Create implementation intent", with the same optional
/// body as "Open pull request": 201 with the intent (also when it was made
/// before). Detached inside `FeedbackService` like the other mutating routes.
async fn create_implementation_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Intent>), ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let IdeaActionRequest {
        public_acknowledged,
    } = idea_action_body(&body)?;
    let intent = s
        .feedback
        .create_implementation_intent(id, public_acknowledged)
        .await?;
    Ok((StatusCode::CREATED, Json(intent)))
}

async fn get_agent_defaults(State(s): State<AppState>) -> Result<Json<AgentDefaults>, ApiError> {
    Ok(Json(s.intents.agent_defaults().await?))
}

async fn put_agent_defaults(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<AgentDefaults>, ApiError> {
    let request: AgentDefaultsRequest = json_body(&body)?;
    Ok(Json(s.intents.put_agent_defaults(request).await?))
}

/// What the limits monitor knows now, built for this request from its last
/// sample: `limits_updated` is not published for the machine's numbers
/// moving, so this is where a client reads them. The daemon always connects
/// a monitor; a router built without one (tests only) answers 503.
async fn get_limits(State(s): State<AppState>) -> Result<Json<LimitsStatus>, ApiError> {
    let monitor = s.limits.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "limits_unavailable",
            "this daemon does not measure limits",
        )
    })?;
    Ok(Json(monitor.status().await?))
}

/// The program status the daemon connects before it serves; a router built
/// without one (tests only) answers 503.
fn program_status(s: &AppState) -> Result<ProgramService, ApiError> {
    s.programs.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "programs_unavailable",
            "the program status is not connected",
        )
    })
}

/// Every program's status and git's, from the held answers: runs nothing.
async fn get_programs(State(s): State<AppState>) -> Result<Json<ProgramsStatus>, ApiError> {
    Ok(Json(program_status(&s)?.status().await))
}

/// Checks every program and git, then answers the status. Detached: a client
/// that gives up must not end the checks before their answers are kept.
async fn check_programs(State(s): State<AppState>) -> Result<Json<ProgramsStatus>, ApiError> {
    let programs = program_status(&s)?;
    detached(&s.tasks, async move { Ok::<_, ApiError>(programs.check().await) })
        .await
        .map(Json)
}

async fn get_feedback_settings(
    State(s): State<AppState>,
) -> Result<Json<FeedbackSettings>, ApiError> {
    Ok(Json(s.feedback.settings().await?))
}

async fn put_feedback_settings(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FeedbackSettings>, ApiError> {
    let settings: FeedbackSettings = json_body(&body)?;
    Ok(Json(s.feedback.set_settings(settings).await?))
}

async fn feedback_targets(State(s): State<AppState>) -> Result<Json<FeedbackTargets>, ApiError> {
    Ok(Json(s.feedback.targets().await?))
}

/// The upload is staged here, so a request that ends or is dropped while it
/// streams takes its files with it; the commit and what follows run
/// detached inside `FeedbackService`, so once they start, a client that goes
/// away cannot stop them half-way.
async fn submit_feedback(
    State(s): State<AppState>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<FeedbackOutcome>, ApiError> {
    let multipart = multipart.map_err(|_| upload::not_multipart())?;
    let staged = upload::stage(multipart, &s.feedback.staging_root(), &s.feedback.limits()).await?;
    Ok(Json(s.feedback.submit(staged).await?))
}

/// Detached inside `FeedbackService`: a client that goes away does not stop a
/// push or `gh` half-way.
async fn retry_feedback(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<FeedbackOutcome>, ApiError> {
    let id: SubmissionId = path_id(&id, "submission")?;
    Ok(Json(s.feedback.retry(id).await?))
}

// ------------------------------------------------------------- websocket

async fn events(
    State(s): State<AppState>,
    uri: Uri,
    ApiWs(ws): ApiWs,
) -> Result<Response, ApiError> {
    let q: EventsQuery = query(&uri)?;
    // Subscribing before the upgrade lets TooOld be a plain HTTP 410 and leaves
    // no gap between the backlog and the live stream.
    // Both errors mean the same to a client: it cannot resume from `since`,
    // so it refetches the state it shows and subscribes again.
    let sub = s.bus.subscribe(q.since).map_err(|e| match e {
        BusError::TooOld { oldest_retained } => ApiError::new(
            StatusCode::GONE,
            "events_too_old",
            format!(
                "requested events are no longer retained; oldest retained seq is {oldest_retained}"
            ),
        ),
        BusError::FromTheFuture { latest } => ApiError::new(
            StatusCode::GONE,
            "events_too_old",
            format!(
                "requested seq is beyond the latest event ({latest}): the daemon restarted and \
                 its event sequence was reset; refetch the state and subscribe again without `since`"
            ),
        ),
    })?;
    let clients = s.ws_clients;
    Ok(ws
        .max_message_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| serve_socket(socket, sub, clients, Liveness::DAEMON)))
}

/// How often the daemon pings each events socket.
pub const WS_PING_EVERY: Duration = Duration::from_secs(20);
/// An events socket from which no frame of any kind (a pong, a ping, a
/// message) has come for this long is closed: its peer is gone.
pub const WS_SILENCE_LIMIT: Duration = Duration::from_secs(45);

/// How an events socket finds out that its peer is gone: a ping every
/// `ping_every`, and a close once nothing has come for `silence_limit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Liveness {
    pub(crate) ping_every: Duration,
    pub(crate) silence_limit: Duration,
}

impl Liveness {
    /// [`WS_PING_EVERY`] and [`WS_SILENCE_LIMIT`].
    pub(crate) const DAEMON: Self = Self {
        ping_every: WS_PING_EVERY,
        silence_limit: WS_SILENCE_LIMIT,
    };
}

/// Decrements the connected-client count on every exit path.
struct ClientGuard(Arc<AtomicUsize>);

impl ClientGuard {
    fn new(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter)
    }
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves one events socket: the backlog, then live events, until the
/// client leaves, lags or is gone.
///
/// The client is pinged every `liveness.ping_every`, and the socket is
/// closed once no frame of any kind (a pong, a ping, a message) has come from
/// it for `liveness.silence_limit`: a client that vanished without closing
/// (a laptop asleep, a changed network) no longer counts as connected, so it
/// holds neither the idle exit nor, on the HTTPS listener, a slot. Only what
/// comes from the client moves that deadline, and every write is given up
/// at it, so events written to a peer that is gone do not keep the socket.
pub(crate) async fn serve_socket(
    mut socket: WebSocket,
    sub: Subscription,
    clients: Arc<AtomicUsize>,
    liveness: Liveness,
) {
    let _guard = ClientGuard::new(clients);
    let Subscription { backlog, mut live } = sub;
    let opened = tokio::time::Instant::now();
    let mut heard_by = opened + liveness.silence_limit;
    for event in backlog {
        if !written(tokio::time::timeout_at(heard_by, send_event(&mut socket, &event)).await) {
            return;
        }
    }
    let mut pings = tokio::time::interval_at(opened + liveness.ping_every, liveness.ping_every);
    pings.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            // In this order. A frame that has already arrived counts before
            // the silence is judged, even after a stall that made both ready.
            // Then the silence, then a ping (due once an interval), then the
            // events. Neither the read nor the ping can stay ready for ever
            // and keep the events waiting: each frame read is consumed, and
            // a ping is due once an interval. A client that sends without
            // pause delays only its own events.
            biased;
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                // Any frame says the client is there. Its pings are answered
                // with pongs by the protocol layer.
                Some(Ok(_)) => heard_by = tokio::time::Instant::now() + liveness.silence_limit,
            },
            () = tokio::time::sleep_until(heard_by) => return,
            _ = pings.tick() => {
                let ping = socket.send(Message::Ping(Bytes::new()));
                if !written(tokio::time::timeout_at(heard_by, ping).await) {
                    return;
                }
            }
            received = live.recv() => match received {
                Ok(event) => {
                    let sent = send_event(&mut socket, &event);
                    if !written(tokio::time::timeout_at(heard_by, sent).await) {
                        return;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    // The client resubscribes with its last seen seq.
                    let close = socket.send(Message::Close(Some(CloseFrame {
                        code: close_code::AGAIN,
                        reason: "lagged".into(),
                    })));
                    let _ = tokio::time::timeout_at(heard_by, close).await;
                    return;
                }
                Err(RecvError::Closed) => return,
            },
        }
    }
}

/// Whether a write to an events socket went through before its deadline.
fn written(write: Result<Result<(), axum::Error>, tokio::time::error::Elapsed>) -> bool {
    matches!(write, Ok(Ok(())))
}

/// Sends `event` as a text frame.
///
/// An event that cannot be written as JSON is left out, and logged: the only
/// such value is a path that is not UTF-8, which the daemon refuses as its
/// home when it starts. Ending the socket instead would not help the client,
/// which would resume into the same event.
async fn send_event(
    socket: &mut WebSocket,
    event: &smithagents_core::event::Event,
) -> Result<(), axum::Error> {
    let text = match serde_json::to_string(event) {
        Ok(text) => text,
        Err(e) => {
            tracing::error!(
                seq = event.seq,
                kind = event.kind.type_name(),
                "an event could not be written as JSON and was not sent: {e}"
            );
            return Ok(());
        }
    };
    socket.send(Message::Text(text.into())).await
}

#[cfg(test)]
mod tests {
    use smithagents_core::intent::Phase;

    use super::*;
    use crate::git::GitError;

    /// The variant's name. Exhaustive on purpose: a new `IntentError`
    /// variant does not compile here until it is named, and then fails
    /// `every_intent_error_maps_to_a_fixed_status_and_code` until it has a case.
    fn variant(e: &IntentError) -> &'static str {
        match e {
            IntentError::NotFound => "NotFound",
            IntentError::RepoNotFound => "RepoNotFound",
            IntentError::AgentNotFound => "AgentNotFound",
            IntentError::InvalidState { .. } => "InvalidState",
            IntentError::Polishing => "Polishing",
            IntentError::AlreadyAnswered => "AlreadyAnswered",
            IntentError::Invalid(_) => "Invalid",
            IntentError::InvalidModel => "InvalidModel",
            IntentError::DependencyCycle => "DependencyCycle",
            IntentError::DependencyCrossRepo => "DependencyCrossRepo",
            IntentError::EvidenceInRepo => "EvidenceInRepo",
            IntentError::FixedDependency => "FixedDependency",
            IntentError::BaseBranchFailed => "BaseBranchFailed",
            IntentError::NeedsSourceControl => "NeedsSourceControl",
            IntentError::ProgramUnavailable(_) => "ProgramUnavailable",
            IntentError::Service(_) => "Service",
            IntentError::Store(_) => "Store",
            IntentError::Panicked => "Panicked",
        }
    }

    const VARIANTS: [&str; 18] = [
        "NotFound",
        "RepoNotFound",
        "AgentNotFound",
        "InvalidState",
        "Polishing",
        "AlreadyAnswered",
        "Invalid",
        "InvalidModel",
        "DependencyCycle",
        "DependencyCrossRepo",
        "EvidenceInRepo",
        "FixedDependency",
        "BaseBranchFailed",
        "NeedsSourceControl",
        "ProgramUnavailable",
        "Service",
        "Store",
        "Panicked",
    ];

    // A feedback error that wraps an intent error answered 5xx is logged as
    // the intent service's own errors are: git's words name a branch an
    // intent's slug made, which a model's title made.
    #[test]
    fn a_feedback_error_that_wraps_an_intent_error_is_logged_as_that_error_is() {
        let (log, _capturing) = crate::test_log::Log::capture();
        let git = GitError::Command {
            stderr: "fatal: a branch named 'intent/a1-model-named-slug' already exists".into(),
        };
        let wrapped = FeedbackError::Intent(IntentError::Service(ServiceError::Git(git)));
        let answer = ApiError::from(wrapped);
        assert_eq!(
            (answer.status, answer.code.as_ref()),
            (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
        );
        assert_eq!(log.lines("request failed: git failed: git_error").len(), 1);
        assert!(log.lines("a1-model-named").is_empty());
    }

    #[test]
    fn every_intent_error_maps_to_a_fixed_status_and_code() {
        use StatusCode as S;
        let cases = [
            (IntentError::NotFound, S::NOT_FOUND, "intent_not_found"),
            (IntentError::RepoNotFound, S::NOT_FOUND, "repo_not_found"),
            (IntentError::AgentNotFound, S::NOT_FOUND, "agent_not_found"),
            (
                IntentError::InvalidState {
                    expected: "complete",
                    actual: IntentState::Draft,
                    phase: Some(Phase::Review),
                },
                S::CONFLICT,
                "invalid_state",
            ),
            (
                IntentError::InvalidState {
                    expected: "sent",
                    actual: IntentState::Queued,
                    phase: None,
                },
                S::CONFLICT,
                "invalid_state",
            ),
            (IntentError::Polishing, S::CONFLICT, "polishing"),
            (
                IntentError::AlreadyAnswered,
                S::CONFLICT,
                "already_answered",
            ),
            (
                IntentError::Invalid("bad".into()),
                S::BAD_REQUEST,
                "invalid",
            ),
            (IntentError::InvalidModel, S::BAD_REQUEST, "invalid_model"),
            (
                IntentError::DependencyCycle,
                S::CONFLICT,
                "dependency_cycle",
            ),
            (
                IntentError::DependencyCrossRepo,
                S::CONFLICT,
                "dependency_cross_repo",
            ),
            (IntentError::EvidenceInRepo, S::CONFLICT, "evidence_in_repo"),
            (
                IntentError::FixedDependency,
                S::CONFLICT,
                "fixed_dependency",
            ),
            (
                IntentError::BaseBranchFailed,
                S::CONFLICT,
                "base_branch_failed",
            ),
            (
                IntentError::NeedsSourceControl,
                S::CONFLICT,
                "needs_source_control",
            ),
            (
                IntentError::ProgramUnavailable("sentence".into()),
                S::CONFLICT,
                "program_unavailable",
            ),
            // A wrapped agent-service error keeps that error's own mapping.
            (
                IntentError::Service(ServiceError::TurnInProgress),
                S::CONFLICT,
                "turn_in_progress",
            ),
            (
                IntentError::Service(ServiceError::AgentClosed),
                S::CONFLICT,
                "agent_closed",
            ),
            (
                IntentError::Service(ServiceError::Git(GitError::BranchExists("intent/x".into()))),
                S::CONFLICT,
                "branch_exists",
            ),
            (
                IntentError::Store(StoreError::Conflict("taken".into())),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
            ),
            (
                IntentError::Panicked,
                S::INTERNAL_SERVER_ERROR,
                "internal",
            ),
        ];
        let covered: std::collections::BTreeSet<&str> =
            cases.iter().map(|(e, ..)| variant(e)).collect();
        assert_eq!(covered, VARIANTS.into_iter().collect());

        for (e, status, code) in cases {
            let message = e.to_string();
            let api = ApiError::from(e);
            assert_eq!((api.status, api.code.as_ref()), (status, code), "{message}");
            assert_eq!(api.message, message);
        }
    }

    /// Exhaustive on purpose, as [`variant`] is.
    fn feedback_variant(e: &FeedbackError) -> &'static str {
        match e {
            FeedbackError::RepoNotFound => "RepoNotFound",
            FeedbackError::Store(_) => "Store",
            FeedbackError::DefaultBranchMissing(_) => "DefaultBranchMissing",
            FeedbackError::GitIdentityMissing => "GitIdentityMissing",
            FeedbackError::Git { .. } => "Git",
            FeedbackError::NoFreeName => "NoFreeName",
            FeedbackError::NameTaken => "NameTaken",
            FeedbackError::FolderBlocked(_) => "FolderBlocked",
            FeedbackError::BranchBlocked(_) => "BranchBlocked",
            FeedbackError::Io { .. } => "Io",
            FeedbackError::Invalid(_) => "Invalid",
            FeedbackError::UnsupportedFile(_) => "UnsupportedFile",
            FeedbackError::TooLarge(_) => "TooLarge",
            FeedbackError::CommandMissing(_) => "CommandMissing",
            FeedbackError::SubmissionNotFound => "SubmissionNotFound",
            FeedbackError::NoGithubRemote => "NoGithubRemote",
            FeedbackError::GhNotReady(_) => "GhNotReady",
            FeedbackError::Intent(_) => "Intent",
            FeedbackError::NotAnIdea => "NotAnIdea",
            FeedbackError::NotReady(_) => "NotReady",
            FeedbackError::OutOfScope(_) => "OutOfScope",
            FeedbackError::Step(_) => "Step",
            FeedbackError::Unpublished(_) => "Unpublished",
            FeedbackError::IdeaBlocked(_) => "IdeaBlocked",
            FeedbackError::PublicNotAcknowledged(_) => "PublicNotAcknowledged",
            FeedbackError::OriginUnreadable => "OriginUnreadable",
            FeedbackError::NeedsSourceControl => "NeedsSourceControl",
            FeedbackError::Panicked => "Panicked",
        }
    }

    #[test]
    fn every_feedback_error_maps_to_a_fixed_status_code_and_sentence() {
        use StatusCode as S;
        // The system's words are the source: they must not show in the sentence.
        let io = std::io::Error::other("No space left on device (os error 28)");
        let cases = [
            (FeedbackError::RepoNotFound, S::NOT_FOUND, "repo_not_found", "repo not found"),
            (
                FeedbackError::Store(StoreError::Conflict("taken".into())),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "conflict: taken",
            ),
            (
                FeedbackError::DefaultBranchMissing("main".into()),
                S::CONFLICT,
                "default_branch_missing",
                "the repository's default branch main does not exist locally",
            ),
            (
                FeedbackError::GitIdentityMissing,
                S::CONFLICT,
                "git_identity_missing",
                "git has no user.name and user.email set for this repository",
            ),
            (
                FeedbackError::Git {
                    step: "commit the files",
                    status: Some(1),
                },
                S::INTERNAL_SERVER_ERROR,
                "git_failed",
                "git could not commit the files (exit status 1)",
            ),
            (
                FeedbackError::NoFreeName,
                S::CONFLICT,
                "no_free_name",
                "99 issue folders with this name already exist",
            ),
            (
                FeedbackError::NameTaken,
                S::CONFLICT,
                "name_taken",
                "an issue folder or branch of this name was created meanwhile; submit again",
            ),
            (
                FeedbackError::FolderBlocked("docs".into()),
                S::CONFLICT,
                "folder_blocked",
                "docs is a file in this repository, so feedback cannot be stored there.",
            ),
            (
                FeedbackError::BranchBlocked("feedback".into()),
                S::CONFLICT,
                "branch_blocked",
                "a branch named feedback exists in this repository, so no branch can be created under feedback/",
            ),
            (
                FeedbackError::Io {
                    what: crate::feedback::STORE_UPLOAD,
                    source: io,
                },
                S::INTERNAL_SERVER_ERROR,
                "io_error",
                "could not store the upload",
            ),
            (
                FeedbackError::Invalid("the main idea is empty".into()),
                S::BAD_REQUEST,
                "invalid",
                "the main idea is empty",
            ),
            (
                FeedbackError::UnsupportedFile("screenshot 1 is not a png file".into()),
                S::BAD_REQUEST,
                "unsupported_file",
                "screenshot 1 is not a png file",
            ),
            (
                FeedbackError::TooLarge("the submission is larger than 100 MB".into()),
                S::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "the submission is larger than 100 MB",
            ),
            (
                FeedbackError::CommandMissing("agent-browser is not installed".into()),
                S::CONFLICT,
                "command_missing",
                "agent-browser is not installed",
            ),
            (
                FeedbackError::SubmissionNotFound,
                S::NOT_FOUND,
                "submission_not_found",
                "no such submission",
            ),
            (
                FeedbackError::NoGithubRemote,
                S::CONFLICT,
                "no_github_remote",
                "the repository's origin is not a GitHub repository",
            ),
            (
                FeedbackError::GhNotReady("GitHub CLI (gh) is not installed".into()),
                S::CONFLICT,
                "gh_not_ready",
                "GitHub CLI (gh) is not installed",
            ),
            // The intent service's own code and status, also of an error it wraps.
            (
                FeedbackError::Intent(IntentError::NotFound),
                S::NOT_FOUND,
                "intent_not_found",
                "intent not found",
            ),
            (
                FeedbackError::Intent(IntentError::Service(ServiceError::TurnInProgress)),
                S::CONFLICT,
                "turn_in_progress",
                &ServiceError::TurnInProgress.to_string(),
            ),
            (
                FeedbackError::NotAnIdea,
                S::CONFLICT,
                "not_an_idea",
                "this intent is not an idea package",
            ),
            (
                FeedbackError::NotReady("the agent is still working".into()),
                S::CONFLICT,
                "invalid_state",
                "the agent is still working",
            ),
            (
                FeedbackError::OutOfScope("nothing was pushed"),
                S::CONFLICT,
                "idea_out_of_scope",
                "nothing was pushed",
            ),
            // A step's own code and sentence.
            (
                FeedbackError::Step(smithagents_core::feedback::FeedbackFailure {
                    step: smithagents_core::feedback::FeedbackStep::OpenPullRequest,
                    code: "gh_failed".into(),
                    message: "gh could not open the pull request (exit status 1)".into(),
                }),
                S::BAD_GATEWAY,
                "gh_failed",
                "gh could not open the pull request (exit status 1)",
            ),
            (
                FeedbackError::Unpublished(crate::feedback::repo::UNPUSHED_SENTENCE),
                S::CONFLICT,
                "unpushed_commits",
                "The default branch has commits that are not on origin. Push them first, so they are not published with this feedback.",
            ),
            (
                FeedbackError::PublicNotAcknowledged(crate::feedback::PUBLIC_SENTENCE),
                S::CONFLICT,
                "public_not_acknowledged",
                "This repository is public. The screenshots will be visible to anyone. Confirm that before sending.",
            ),
            (
                FeedbackError::IdeaBlocked(crate::feedback::idea::IdeaBlocked::BranchGone),
                S::CONFLICT,
                "idea_branch_missing",
                "the idea agent's branch no longer exists",
            ),
            (
                FeedbackError::OriginUnreadable,
                S::CONFLICT,
                "origin_unreadable",
                "git could not read this repository's settings. Check that its folder is still a git repository.",
            ),
            (
                FeedbackError::NeedsSourceControl,
                S::CONFLICT,
                "needs_source_control",
                "Feedback needs a repository with source control.",
            ),
            (
                FeedbackError::Panicked,
                S::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error",
            ),
        ];
        let covered: std::collections::BTreeSet<&str> =
            cases.iter().map(|(e, ..)| feedback_variant(e)).collect();
        assert_eq!(covered.len(), 28, "{covered:?}");

        for (e, status, code, message) in cases {
            assert_eq!((e.status(), e.code()), (status, code), "{message}");
            let api = ApiError::from(e);
            assert_eq!((api.status, api.code.as_ref()), (status, code), "{message}");
            assert_eq!(api.message, message);
        }
    }

    #[test]
    fn a_command_that_failed_is_a_bad_gateway_with_its_own_sentence() {
        use smithagents_plugin_host::CommandRunError as T;
        for e in [
            T::NotFound,
            T::NotStarted,
            T::OutputLost,
            T::Timeout,
            T::TooMuchOutput,
            T::Failed { status: Some(1) },
            T::Failed { status: None },
        ] {
            let message = e.to_string();
            let api = ApiError::from(ManagerError::Command(e));
            assert_eq!(
                (api.status, api.code.as_ref()),
                (StatusCode::BAD_GATEWAY, "command_failed"),
                "{message}"
            );
            assert_eq!(api.message, message);
        }
        assert_eq!(
            ApiError::from(ManagerError::Command(T::Failed { status: Some(1) })).message,
            "the command failed (exit status 1)"
        );
    }

    // A panic inside the manager's own detached work for an action run is
    // answered as a panic of a route's detached work is.
    #[test]
    fn a_managers_task_that_panicked_is_an_internal_error() {
        let api = ApiError::from(ManagerError::Panicked);
        assert_eq!(
            (api.status, api.code.as_ref(), api.message.as_str()),
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error"
            )
        );
    }

    // The holder of the daemon's token is told the key and the service's
    // sentence; the error itself, as a log would show it, names the key only.
    #[test]
    fn a_command_whose_secret_does_not_resolve_is_not_ready_with_its_sentence() {
        let pasted = "ghp_api5ecret000000000000000000000000000000";
        let e = ManagerError::CommandSecret {
            key: "token".into(),
            sentence: format!("the variable {pasted} is not set"),
        };
        let logged = format!("{e} {e:?} {e:#?}");
        assert!(logged.contains("token"), "{logged}");
        assert!(!logged.contains(pasted), "{logged}");
        let api = ApiError::from(e);
        assert_eq!(
            (api.status, api.code.as_ref()),
            (StatusCode::CONFLICT, "plugin_not_ready")
        );
        assert_eq!(
            api.message,
            format!("token: the variable {pasted} is not set")
        );
    }

    fn updated(agent: AgentId, state: AgentState) -> Event {
        let a = Agent {
            id: agent,
            name: "Mercury".into(),
            color: smithagents_core::palette::AgentColor {
                l: 0.5,
                c: 0.25,
                h: 180.0,
            },
            repo_id: RepoId::new(),
            worktree_path: "/tmp/wt".into(),
            branch: Some("agent/x".into()),
            harness_session_id: None,
            state,
            created_at: chrono::Utc::now(),
            closed_at: None,
            intent_id: None,
            program: smithagents_core::agent::AgentProgram::ClaudeCode,
        };
        Event {
            seq: 1,
            at: chrono::Utc::now(),
            kind: EventKind::AgentUpdated(a),
        }
    }

    fn appended(agent: AgentId, id: MessageId) -> Event {
        Event {
            seq: 1,
            at: chrono::Utc::now(),
            kind: EventKind::MessageAppended(ChatMessage {
                id,
                agent_id: agent,
                seq: 1,
                role: smithagents_core::agent::Role::User,
                text: "hi".into(),
                created_at: chrono::Utc::now(),
            }),
        }
    }

    async fn collect(stream: impl futures::Stream<Item = Result<Bytes, Infallible>>) -> String {
        use futures::StreamExt;
        let parts: Vec<_> = stream.collect().await;
        parts
            .into_iter()
            .map(|p| String::from_utf8(p.unwrap().to_vec()).unwrap())
            .collect()
    }

    fn stream_of(
        id: AgentId,
        fence: MessageId,
        rx: broadcast::Receiver<Event>,
        deltas: DeltaRx,
        in_flight: bool,
    ) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
        chat_stream(ChatStream::new(
            id,
            fence,
            rx,
            deltas,
            Box::new(move || in_flight),
        ))
    }

    #[tokio::test]
    async fn chat_stream_fences_on_its_own_message() {
        let id = AgentId::new();
        let fence = MessageId::new();
        let prev = MessageId::new();
        let (tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        // The previous turn's tail, published before our message was appended.
        hub.publish(id, prev, "stale".into());
        tx.send(updated(id, AgentState::Working)).unwrap();
        tx.send(updated(id, AgentState::Done)).unwrap();
        // Another message of this agent is not the fence.
        tx.send(appended(id, MessageId::new())).unwrap();
        hub.publish(id, MessageId::new(), "stale2".into());
        tx.send(appended(id, fence)).unwrap();
        hub.publish(id, fence, "own".into());
        tx.send(updated(id, AgentState::Done)).unwrap();
        let out = collect(stream_of(id, fence, rx, deltas, true)).await;
        assert!(out.contains(r#""delta":"own""#), "{out}");
        assert!(!out.contains("stale"), "{out}");
        assert!(!out.contains("error"), "{out}");
        assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
    }

    #[tokio::test]
    async fn chat_stream_dead_without_working_ends_immediately() {
        let id = AgentId::new();
        let fence = MessageId::new();
        let (tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        tx.send(appended(id, fence)).unwrap();
        tx.send(updated(id, AgentState::Dead)).unwrap();
        let out = collect(stream_of(id, fence, rx, deltas, true)).await;
        assert!(out.contains("stopped unexpectedly"), "{out}");
        assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
    }

    #[tokio::test]
    async fn chat_stream_skips_other_agents_and_empty_deltas() {
        let id = AgentId::new();
        let fence = MessageId::new();
        let (tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        tx.send(appended(id, fence)).unwrap();
        hub.publish(AgentId::new(), fence, "other".into());
        hub.publish(id, fence, String::new());
        tx.send(updated(AgentId::new(), AgentState::Dead)).unwrap();
        hub.publish(id, fence, "mine".into());
        tx.send(updated(id, AgentState::Done)).unwrap();
        let out = collect(stream_of(id, fence, rx, deltas, true)).await;
        assert!(out.contains(r#""delta":"mine""#), "{out}");
        assert!(!out.contains("other") && !out.contains("error"), "{out}");
        assert_eq!(out.matches("text-delta").count(), 1, "{out}");
    }

    #[tokio::test]
    async fn chat_stream_lag_ends_with_an_error_and_finish_sequence() {
        let id = AgentId::new();
        let fence = MessageId::new();
        let (tx, rx) = broadcast::channel(2);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        for i in 0..6 {
            tx.send(appended(id, MessageId::new())).unwrap();
            let _ = i;
        }
        let out = collect(stream_of(id, fence, rx, deltas, true)).await;
        assert!(out.contains(LAGGED), "{out}");
        assert!(
            out.contains("finish-step") && out.contains(r#""type":"finish""#),
            "{out}"
        );
        assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
    }

    #[tokio::test(start_paused = true)]
    async fn chat_stream_emits_keep_alive_comments_while_idle() {
        use futures::StreamExt;
        let id = AgentId::new();
        let (tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        let mut s = Box::pin(stream_of(id, MessageId::new(), rx, deltas, true));
        let _start = s.next().await;
        let _step = s.next().await;
        let next = s.next().await.unwrap().unwrap();
        assert_eq!(&next[..], b": keep-alive\n\n");
        drop(tx);
    }

    #[tokio::test(start_paused = true)]
    async fn chat_stream_ends_when_the_turn_vanished_without_a_terminal_event() {
        let id = AgentId::new();
        let (_tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        let out = collect(stream_of(id, MessageId::new(), rx, deltas, false)).await;
        assert!(out.contains("stopped unexpectedly"), "{out}");
        assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
    }

    #[tokio::test(start_paused = true)]
    async fn chat_stream_streams_queued_events_even_when_the_turn_is_no_longer_in_flight() {
        let id = AgentId::new();
        let fence = MessageId::new();
        let (tx, rx) = broadcast::channel(16);
        let hub = DeltaHub::new();
        let deltas = hub.subscribe(id);
        let mut st = ChatStream::new(id, fence, rx, deltas, Box::new(|| false));
        // Queued but not yet consumed when the tick finds the turn finished.
        tx.send(appended(id, fence)).unwrap();
        hub.publish(id, fence, "ok".into());
        tx.send(updated(id, AgentState::Done)).unwrap();
        st.pending.clear();
        let out = collect(chat_stream(st)).await;
        assert!(out.contains(r#""delta":"ok""#), "{out}");
        assert!(!out.contains("stopped unexpectedly"), "{out}");
    }

    // ------------------------------------------- events sockets and their peers

    mod liveness {
        use std::time::Duration;

        use futures::StreamExt as _;
        use tokio::net::{TcpSocket, TcpStream};
        use tokio::time::Instant;
        use tokio_tungstenite::tungstenite::Message as WsMessage;
        use tokio_tungstenite::WebSocketStream;

        use super::super::*;

        /// Pings every 500 ms; a socket silent for 2 s is closed. The limit
        /// leaves room for a stall of about a second and a half on the one
        /// test thread that runs both the server and the client: a test
        /// that fails under load costs more than these seconds.
        const QUICK: Liveness = Liveness {
            ping_every: Duration::from_millis(500),
            silence_limit: Duration::from_secs(2),
        };
        /// Far longer than anything here should take; only guards against a hang.
        const PATIENCE: Duration = Duration::from_secs(15);

        /// `/events` on 127.0.0.1, served by [`serve_socket`] over `bus` with
        /// `liveness`, and its count of connected clients.
        async fn events_server(bus: EventBus, liveness: Liveness) -> (u16, Arc<AtomicUsize>) {
            let clients = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&clients);
            let app = Router::new().route(
                "/events",
                get(move |ws: WebSocketUpgrade| {
                    let (bus, clients) = (bus.clone(), Arc::clone(&counted));
                    async move {
                        let sub = bus.subscribe(None).unwrap();
                        ws.on_upgrade(move |socket| serve_socket(socket, sub, clients, liveness))
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            (port, clients)
        }

        /// A client of `/events` at `port` with a small receive window, which
        /// it never reads, so the daemon's writes soon wait.
        async fn silent_client(port: u16) -> WebSocketStream<TcpStream> {
            let socket = TcpSocket::new_v4().unwrap();
            socket.set_recv_buffer_size(4096).unwrap();
            let tcp = socket.connect(([127, 0, 0, 1], port).into()).await.unwrap();
            let url = format!("ws://127.0.0.1:{port}/events");
            tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(url, tcp))
                .await
                .expect("the WebSocket did not open")
                .unwrap()
                .0
        }

        /// Waits until `clients` counts `n`.
        async fn counted(clients: &AtomicUsize, n: usize, what: &str) {
            let deadline = Instant::now() + PATIENCE;
            while clients.load(Ordering::SeqCst) != n {
                assert!(Instant::now() < deadline, "{what}: never {n} clients");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }

        fn delta(size: usize) -> EventKind {
            EventKind::TurnDelta {
                agent_id: AgentId::new(),
                text: "x".repeat(size),
            }
        }

        #[tokio::test]
        async fn a_socket_whose_client_answers_pings_stays_open() {
            let bus = EventBus::new(16);
            let (port, clients) = events_server(bus.clone(), QUICK).await;
            let url = format!("ws://127.0.0.1:{port}/events");
            let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
            // Reading is what answers a ping, as any client of the library does.
            let (texts_tx, mut texts) = tokio::sync::mpsc::unbounded_channel();
            let pings = Arc::new(AtomicUsize::new(0));
            let seen = Arc::clone(&pings);
            tokio::spawn(async move {
                while let Some(Ok(message)) = ws.next().await {
                    match message {
                        WsMessage::Ping(_) => {
                            seen.fetch_add(1, Ordering::SeqCst);
                        }
                        WsMessage::Text(text) => {
                            let _ = texts_tx.send(text.to_string());
                        }
                        _ => {}
                    }
                }
            });

            // Past the silence limit, and six ping intervals.
            tokio::time::sleep(QUICK.silence_limit + QUICK.ping_every * 2).await;
            assert!(pings.load(Ordering::SeqCst) >= 3, "pinged {:?}", pings);
            assert_eq!(clients.load(Ordering::SeqCst), 1, "closed");
            bus.publish(EventKind::AgentClosed {
                agent_id: AgentId::new(),
            });
            let text = tokio::time::timeout(PATIENCE, texts.recv())
                .await
                .expect("no event")
                .expect("the socket ended");
            assert!(text.contains("agent_closed"), "{text}");
        }

        #[tokio::test]
        async fn a_silent_socket_is_closed_and_no_longer_counted() {
            let bus = EventBus::new(16);
            let (port, clients) = events_server(bus, QUICK).await;
            let started = Instant::now();
            let _silent = silent_client(port).await;
            counted(&clients, 1, "connected").await;
            counted(&clients, 0, "the silent socket").await;
            assert!(
                started.elapsed() >= QUICK.silence_limit,
                "closed before the silence limit"
            );
        }

        #[tokio::test]
        async fn events_sent_to_a_silent_peer_do_not_postpone_its_close() {
            // A trickle, every write of which goes through; and a flood, which
            // fills the socket's buffers and the peer's window so that a
            // write waits. Both go on until the socket closes (or for longer
            // than the wait below): about 5 KB/s, and about 16 MB/s, more
            // than any socket buffer holds within the silence limit. Paced,
            // so the socket keeps up with the bus until a write waits, and no
            // lag can close it in place of the silence.
            for (what, size, pause) in [
                ("a trickle", 100, Duration::from_millis(20)),
                ("a flood", 16 * 1024, Duration::from_millis(1)),
            ] {
                let bus = EventBus::new(512);
                let (port, clients) = events_server(bus.clone(), QUICK).await;
                let _silent = silent_client(port).await;
                let opened = Instant::now();
                counted(&clients, 1, what).await;
                let publisher = tokio::spawn(async move {
                    loop {
                        bus.publish(delta(size));
                        tokio::time::sleep(pause).await;
                    }
                });
                counted(&clients, 0, what).await;
                publisher.abort();
                // Not postponed: closed at the silence limit, with room for a
                // stall. (A write left to wait is let through by the system
                // only after seconds: about 5 s on macOS.)
                assert!(
                    opened.elapsed() < QUICK.silence_limit * 3,
                    "{what}: closed {:?} after it opened",
                    opened.elapsed()
                );
            }
        }
    }
}
