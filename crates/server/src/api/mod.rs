//! HTTP and WebSocket API.
//!
//! Every route, including `/v1/health` and `/v1/events` before its upgrade, sits
//! behind one bearer-token middleware. Mutating service calls run in a spawned
//! task that is awaited: hyper cancels a handler future when the client
//! disconnects, which would otherwise abort the call midway and leave partial
//! state (a created worktree without an agent, a message without a turn). The
//! three plugin reads run the same way, so that a caller that gives up does not
//! end a command's version check before its answer is kept.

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
use axum::extract::{
    DefaultBodyLimit, FromRequest, FromRequestParts, Multipart, Path, Request, State,
};
use axum::http::request::Parts;
use axum::http::{header, Extensions, HeaderMap, HeaderValue, Method, StatusCode, Uri, Version};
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
    AddRepoRequest, Agent, AgentProgram, AgentState, ChatMessage, CloseAgentRequest,
    CreateAgentRequest, DeliverAnswer, ListAgentsQuery, ListMessagesQuery, Repo, RepoMatchQuery,
    SendMessageRequest, SetSourceControlRequest, SwitchSourceControl, TurnMode,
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
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{
    Catalog, ItemsPage, ItemsQuery, PluginState, PluginStatus, RecordLinks, RecordLinksQuery,
    RecordRef, ToolInfo, ValuesPage, ValuesQuery,
};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::secrets::{
    AgentVariable, CheckRequest, PointerInput, SecretStatus, SecretsOverview,
};
use smithagents_core::sign_ins::{SignInCheckRequest, SignInSettingsRequest, SignInsOverview};
use smithagents_plugin_host::InstallError;
use smithagents_plugin_protocol::MAX_FILTER_BYTES;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast::{self, error::RecvError};
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::events::{BusError, DeltaHub, DeltaRx, EventBus, Subscription, TurnDelta};
use crate::feedback::{upload, FeedbackError, FeedbackService};
use crate::git;
use crate::intents::{AgentDefaultsRequest, IntentError, IntentService};
use crate::limits::LimitsMonitor;
use crate::monitors::MonitorService;
use crate::plugins::{clean_message, ItemsRequest, LoadedIcon, ManagerError, PluginManager};
use crate::programs::ProgramService;
use crate::secrets::{CheckScope, SecretsError, SecretsService, COMMAND_BY_HAND};
use crate::service::{AgentService, ServiceError};
use crate::sign_ins::{SignInError, SignInService};
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;
use crate::ui_stream::{Chunk, DONE_SSE, STREAM_HEADER};

pub(super) const MAX_BODY_BYTES: usize = 1024 * 1024;
pub(super) const COMPRESSION_MIN_BYTES: u64 = 1024;
pub(super) const MAX_MESSAGE_LIMIT: u32 = 1000;
pub(super) const DEFAULT_LIST_LIMIT: u32 = 200;
pub(super) const MAX_LIST_LIMIT: u32 = 1000;
pub(super) const WS_MAX_MESSAGE_BYTES: usize = 64 * 1024;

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
    pub sign_ins: Option<SignInService>,
    /// The monitors; routes answer `503 monitors_unavailable` where it is
    /// `None`.
    pub monitors: Option<MonitorService>,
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
/// remote clients address the listener by its host or IP). `/v1/identify` is
/// never unauthenticated on the remote HTTPS listener.
pub fn https_router(state: AppState) -> Router {
    // CORS is added after (so outside) auth: preflights carry no token and
    // must be answered before `authenticate` runs, and 401s still get the
    // CORS headers so an allowed origin can read them.
    routes(&state, false).layer(cors_layer()).with_state(state)
}

/// Every route, behind the token check (an unknown path and a method a
/// route does not take included: the layer wraps the fallbacks too).
pub(super) fn routes(state: &AppState, allow_identify: bool) -> Router<AppState> {
    Router::new()
        .route("/v1/identify", get(identify))
        .route("/v1/health", get(health))
        .route("/v1/repos", post(add_repo).get(list_repos))
        .route("/v1/repos/match", get(repo_match))
        .route("/v1/repos/hosts", get(repo_hosts))
        .route("/v1/repos/{id}", patch(set_source_control))
        .route("/v1/agents", post(create_agent).get(list_agents))
        .route("/v1/agents/{id}", get(get_agent))
        .route("/v1/agents/{id}/close", post(close_agent))
        .route("/v1/agents/{id}/deliver", post(deliver_agent))
        .route(
            "/v1/agents/{id}/messages",
            post(send_message).get(list_messages),
        )
        .route("/v1/agents/{id}/sandbox-records", get(list_sandbox_records))
        .route(
            "/v1/agents/{id}/sandbox-records/{record}",
            get(get_sandbox_record),
        )
        .route(
            "/v1/agents/{id}/pull-request",
            get(agent_pull_request_draft).post(open_agent_pull_request),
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
        .route("/v1/programs/{program}/try-again", post(try_again_program))
        .route("/v1/container-image/build", post(build_container_image))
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
            "/v1/plugins/{id}/vocabulary",
            get(get_plugin_vocabulary).put(put_plugin_vocabulary),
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
            "/v1/plugins/{id}/resources/{kind}/links",
            get(record_links_route),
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
        .route("/v1/sign-ins", get(get_sign_ins))
        .route("/v1/sign-ins/check", post(check_sign_ins))
        .route("/v1/sign-ins/settings", put(put_sign_in_settings))
        .route("/v1/sign-ins/agents/{program}", put(put_sign_in_agents))
        .route(
            "/v1/sign-ins/agents/{program}/sign-out",
            post(post_sign_in_agents_sign_out),
        )
        // A monitor's body is at most 16 KiB: inside the router's 1 MiB
        // limit, so it replaces it for these two routes.
        .route(
            "/v1/monitors",
            post(create_monitor)
                .get(list_monitors)
                .layer(DefaultBodyLimit::max(MAX_MONITOR_BODY_BYTES)),
        )
        .route(
            "/v1/monitors/{id}",
            get(get_monitor)
                .put(update_monitor)
                .delete(delete_monitor)
                .layer(DefaultBodyLimit::max(MAX_MONITOR_BODY_BYTES)),
        )
        .route("/v1/monitors/{id}/enable", post(enable_monitor))
        .route("/v1/monitors/{id}/disable", post(disable_monitor))
        .route("/v1/monitors/{id}/mute", post(mute_monitor))
        .route("/v1/monitors/{id}/unmute", post(unmute_monitor))
        .route("/v1/alerts", get(list_alerts))
        .route("/v1/alerts/{id}/mute", post(mute_alert))
        .route("/v1/alerts/{id}/unmute", post(unmute_alert))
        .route("/v1/records", get(records_by_shape_route))
        .route("/v1/events", get(events))
        .fallback(not_found)
        .layer(middleware::from_fn(map_method_not_allowed))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(compression_layer())
        .layer(middleware::from_fn_with_state(
            AuthConfig {
                token: Arc::clone(&state.token),
                allow_identify,
            },
            authenticate,
        ))
}

/// Compresses eligible API responses (`gzip` or `zstd`) at or above
/// [`COMPRESSION_MIN_BYTES`] when `Accept-Encoding` permits.
///
/// Never compresses WebSocket upgrades (`/v1/events`), SSE / streaming chat
/// responses (`text/event-stream` or `x-vercel-ai-ui-message-stream`), or
/// binary payloads (`image/png`, `image/jpeg`, `image/webp`, `image/gif`,
/// `application/octet-stream`, etc.). Compresses `application/json`, `text/*`
/// (except `text/event-stream`), and `image/svg+xml`.
pub(super) fn compression_layer() -> CompressionLayer<impl Predicate> {
    let predicate = SizeAbove::new(COMPRESSION_MIN_BYTES)
        .and(NotForContentType::GRPC)
        .and(NotForContentType::IMAGES)
        .and(NotForContentType::SSE)
        .and(compressible_response);
    CompressionLayer::new()
        .gzip(true)
        .zstd(true)
        .compress_when(predicate)
}

fn compressible_response(
    status: StatusCode,
    _version: Version,
    headers: &HeaderMap,
    _extensions: &Extensions,
) -> bool {
    if status == StatusCode::SWITCHING_PROTOCOLS || headers.contains_key(header::UPGRADE) {
        return false;
    }
    if headers.contains_key(STREAM_HEADER.0) {
        return false;
    }
    let Some(content_type) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if media_type.eq_ignore_ascii_case("text/event-stream") {
        return false;
    }
    media_type.eq_ignore_ascii_case("application/json")
        || media_type.eq_ignore_ascii_case("image/svg+xml")
        || media_type
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("text/"))
}

pub(super) fn cors_layer() -> CorsLayer {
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

pub(super) fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

pub(super) fn is_valid_loopback_host(raw: &str) -> bool {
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

pub(super) fn is_loopback_or_app_origin(origin: &HeaderValue, _parts: &Parts) -> bool {
    let Ok(s) = origin.to_str() else {
        return false;
    };
    if s == "smithagents://app" {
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

pub(super) async fn require_loopback_host(req: Request<Body>, next: Next) -> Response {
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

pub(super) async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "not found")
}

pub(super) async fn map_method_not_allowed(req: Request<Body>, next: Next) -> Response {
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

pub(super) struct ApiBytes(pub(super) Bytes);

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

pub(super) struct ApiPath<T>(pub(super) T);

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

pub(super) struct ApiWs(pub(super) WebSocketUpgrade);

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

mod actions;
mod auth;
mod container_image;
mod error;
mod events;
mod feedback;
mod hosts;
mod intents;
mod monitors;
mod plugins;
mod repos_agents;
mod sandbox_records;
mod secrets;
mod sign_ins;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
use actions::*;
#[allow(unused_imports)]
use auth::*;
#[allow(unused_imports)]
use container_image::*;
#[allow(unused_imports)]
use events::*;
#[allow(unused_imports)]
use feedback::*;
#[allow(unused_imports)]
use hosts::*;
#[allow(unused_imports)]
use intents::*;
#[allow(unused_imports)]
use monitors::*;
#[allow(unused_imports)]
use plugins::*;
#[allow(unused_imports)]
use repos_agents::*;
#[allow(unused_imports)]
use sandbox_records::*;
#[allow(unused_imports)]
use secrets::*;
#[allow(unused_imports)]
use sign_ins::*;

pub use auth::carries_token;
pub use error::ApiError;
#[allow(unused_imports)]
pub(super) use error::*;
#[cfg(test)]
pub(crate) use events::{serve_socket, Liveness};
pub use events::{WS_PING_EVERY, WS_SILENCE_LIMIT};
