//! HTTP and WebSocket client for the daemon API.
//!
//! The daemon listens on 127.0.0.1 only (or a private Unix-domain socket for a
//! local relay). Every request carries the lockfile's token as
//! `Authorization: Bearer <token>`, including the events WebSocket upgrade (the
//! token never goes in a URL).

pub mod actions;
pub mod agents;
mod chat;
pub mod events;
pub mod feedback;
pub mod hosts;
pub mod intents;
pub mod monitors;
pub mod plugins;
pub mod programs;
pub mod secrets;
pub mod sign_ins;

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use futures::{Stream, StreamExt};
use reqwest::RequestBuilder;
use serde::de::DeserializeOwned;
use smithagents_core::daemon::{DaemonInfo, DaemonToken, ErrorBody};
use smithagents_core::text;
use tokio::time::Instant;

use crate::error::{from_reqwest, ClientError};

pub use api_types::{Health, PluginItemsParams};
pub use chat::{ReplyChunk, ReplyStream, REPLY_SILENCE};
pub use events::EventStream;
pub use feedback::FeedbackFile;
pub use monitors::{AlertFilter, AlertStates, ShapeQuery};

mod api_types {
    pub use smithagents_core::daemon::Health;
    pub use smithagents_core::plugin::PluginItemsParams;
}

/// Bounds connecting, so a port nobody answers on cannot stall a call.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A kept-alive connection idle this long is closed, not reused. A
/// daemon's HTTPS listener closes a connection whose next request has not
/// begun within 10 s, so a connection the relay carries there is let go of
/// by the client first and is never cut between two requests.
const POOL_IDLE: Duration = Duration::from_secs(5);
/// Bounds the events WebSocket handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Default timeout for standard `GET` requests.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Default timeout for standard mutating requests (`POST`/`PUT`/`PATCH`/`DELETE`).
pub const MUTATION_TIMEOUT: Duration = Duration::from_secs(120);
/// Chunk-idle timeout while reading the response of a long-running operation.
pub const LONG_OP_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Total timeout for a long-running operation (`submit_feedback`,
/// `retry_feedback`, `open_pull_request`, `create_implementation_intent`,
/// `install_plugin_command`, `clone_repo`, `create_agent_with` and `deliver_agent`).
///
/// `clone_repo`: a clone's ten minutes fit in the thirty, and the idle limit is on the
/// body, which comes whole after the daemon's handler ends.
///
/// Every create is bounded by it, a worktree create's too: the client cannot tell a
/// container create from a worktree create when the request leaves the isolation to the
/// daemon's default. A create the app gave up on can stay open up to this long on the
/// link's runtime, where it ended at [`MUTATION_TIMEOUT`].
pub const LONG_OP_TOTAL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Bounds an icon file's request and its body read.
pub const ICON_TIMEOUT: Duration = Duration::from_secs(10);
/// Messages fetched per request: the daemon's maximum page size.
pub const MESSAGE_PAGE: usize = 1000;
/// Maximum pages walked by `Client::messages` (100k messages).
pub const MAX_MESSAGE_PAGES: usize = 100;
/// The most a JSON answer of the daemon may hold, an error's answer too: a
/// daemon on another machine is not trusted to keep its answers small.
pub const MAX_ANSWER_BYTES: usize = 32 * 1024 * 1024;
/// The most characters of a remote daemon's error message the client keeps.
const MAX_ERROR_MESSAGE_CHARS: usize = 500;
/// The longest error code of a remote daemon's the client keeps.
const MAX_ERROR_CODE_CHARS: usize = 64;

#[derive(Debug, Clone, Copy)]
struct Timeouts {
    read: Duration,
    mutation: Duration,
    long_idle: Duration,
    long_total: Duration,
    icon: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            read: READ_TIMEOUT,
            mutation: MUTATION_TIMEOUT,
            long_idle: LONG_OP_IDLE_TIMEOUT,
            long_total: LONG_OP_TOTAL_TIMEOUT,
            icon: ICON_TIMEOUT,
        }
    }
}

/// A client for one daemon, as described by its lockfile. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    pub(crate) http: reqwest::Client,
    pub(crate) port: u16,
    pub(crate) unix_socket: Option<PathBuf>,
    pub(crate) token: DaemonToken,
    /// Its daemon runs on another machine: its error answers are bounded
    /// ([`Client::from_another_machine`]).
    pub(crate) another_machine: bool,
    timeouts: Timeouts,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the token or socket path.
        f.debug_struct("Client")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Client {
    pub fn new(info: &DaemonInfo) -> Client {
        Self::with_pool_idle(info, POOL_IDLE)
    }

    /// Builds a plain loopback HTTP client pool (no OS proxy, bounded connect & idle).
    pub(crate) fn build_http(idle: Duration) -> reqwest::Client {
        reqwest::Client::builder()
            // Loopback only: an HTTP(S)_PROXY from the environment must not apply.
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_idle_timeout(idle)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }

    /// [`Client::new`] with another idle time for its kept-alive connections
    /// than its 5 s (a test passes a short one).
    pub fn with_pool_idle(info: &DaemonInfo, idle: Duration) -> Client {
        Self::with_http(info, Self::build_http(idle))
    }

    /// Creates a client reusing an existing `reqwest::Client` connection pool.
    pub(crate) fn with_http(info: &DaemonInfo, http: reqwest::Client) -> Client {
        Client {
            http,
            port: info.port,
            unix_socket: None,
            token: info.token.clone(),
            another_machine: false,
            timeouts: Timeouts::default(),
        }
    }

    /// Creates a client whose HTTP and WebSocket connections go through the
    /// Unix-domain socket `socket`, while still reporting `info.port`.
    #[cfg(unix)]
    pub(crate) fn over_unix(info: &DaemonInfo, socket: PathBuf) -> Client {
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_idle_timeout(POOL_IDLE)
            .unix_socket(socket.as_path())
            .build()
            .unwrap_or_else(|_| Self::build_http(POOL_IDLE));
        Client {
            http,
            port: info.port,
            unix_socket: Some(socket),
            token: info.token.clone(),
            another_machine: false,
            timeouts: Timeouts::default(),
        }
    }

    /// Overrides the read and mutation timeouts (useful in tests).
    pub fn with_timeouts(mut self, read: Duration, mutation: Duration) -> Self {
        self.timeouts.read = read;
        self.timeouts.mutation = mutation;
        self
    }

    /// Overrides the long-operation idle and total timeouts (useful in tests).
    pub fn with_long_op_timeouts(mut self, idle: Duration, total: Duration) -> Self {
        self.timeouts.long_idle = idle;
        self.timeouts.long_total = total;
        self
    }

    /// For a daemon on another machine: every `ClientError::Api` it makes has its message as
    /// `text::line(message, MAX_ERROR_MESSAGE_CHARS)`, and its code only when it is 1 to 64
    /// of `a-z 0-9 _`, else `http_<status>`.
    pub fn from_another_machine(self) -> Client {
        Client {
            another_machine: true,
            ..self
        }
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub(crate) fn parse_url(&self, path: &str) -> Result<reqwest::Url, ClientError> {
        reqwest::Url::parse(&self.url(path)).map_err(|e| ClientError::Transport(e.to_string()))
    }

    pub async fn health(&self) -> Result<Health, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/health"))).await
    }

    /// [`Client::health`], giving up after `timeout`.
    pub(crate) async fn health_within(&self, timeout: Duration) -> Result<Health, ClientError> {
        self.fetch_with_timeout(self.http.get(self.url("/v1/health")), timeout)
            .await
    }

    /// What the daemon's limits monitor knows now.
    pub async fn limits(&self) -> Result<smithagents_core::limits::LimitsStatus, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/limits"))).await
    }

    /// `<base>/<segments>?<params>`, each segment percent-encoded; an empty,
    /// `.` or `..` segment returns `ClientError::InvalidPathSegment`.
    pub(crate) fn segments_url(
        &self,
        base: &str,
        segments: &[&str],
        params: &[(&str, &str)],
    ) -> Result<reqwest::Url, ClientError> {
        if segments.iter().any(|s| matches!(*s, "" | "." | "..")) {
            return Err(ClientError::InvalidPathSegment);
        }
        let mut url = self.parse_url(base)?;
        if let Ok(mut path) = url.path_segments_mut() {
            path.extend(segments);
        }
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(params);
        }
        Ok(url)
    }

    pub(crate) async fn fetch_read<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, ClientError> {
        self.fetch_with_timeout(request, self.timeouts.read).await
    }

    pub(crate) async fn fetch_mutation<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, ClientError> {
        self.fetch_with_timeout(request, self.timeouts.mutation)
            .await
    }

    pub(crate) async fn send_mutation(&self, request: RequestBuilder) -> Result<(), ClientError> {
        self.send_with_timeout(request, self.timeouts.mutation)
            .await
            .map(drop)
    }

    pub(crate) async fn fetch_with_timeout<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        timeout: Duration,
    ) -> Result<T, ClientError> {
        let (value, _) = self.fetch_raw_with_timeout(request, timeout).await?;
        Ok(value)
    }

    pub(crate) async fn fetch_raw_with_timeout<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        timeout: Duration,
    ) -> Result<(T, usize), ClientError> {
        let fut = async {
            let response = self.send_inner(request.timeout(timeout)).await?;
            let path = response.url().path().to_owned();
            let body = answer_body(response, None).await?;
            let len = body.len();
            let decoded = serde_json::from_slice::<T>(&body).map_err(|e| {
                self.bound_error(ClientError::Decode {
                    path,
                    message: e.to_string(),
                })
            })?;
            Ok((decoded, len))
        };
        match tokio::time::timeout(timeout, fut).await {
            Ok(res) => res,
            Err(_) => Err(ClientError::Timeout),
        }
    }

    pub(crate) async fn fetch_long_op<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, ClientError> {
        let total = self.timeouts.long_total;
        let idle = self.timeouts.long_idle;
        let fut = async {
            let response = self.send_inner(request.timeout(total)).await?;
            let path = response.url().path().to_owned();
            let body = answer_body(response, Some(idle)).await?;
            serde_json::from_slice::<T>(&body).map_err(|e| {
                self.bound_error(ClientError::Decode {
                    path,
                    message: e.to_string(),
                })
            })
        };
        match tokio::time::timeout(total, fut).await {
            Ok(res) => res,
            Err(_) => Err(ClientError::Timeout),
        }
    }

    pub(crate) async fn send_with_timeout(
        &self,
        request: RequestBuilder,
        timeout: Duration,
    ) -> Result<reqwest::Response, ClientError> {
        match tokio::time::timeout(timeout, self.send_inner(request.timeout(timeout))).await {
            Ok(res) => res,
            Err(_) => Err(ClientError::Timeout),
        }
    }

    async fn send_inner(&self, request: RequestBuilder) -> Result<reqwest::Response, ClientError> {
        let response = request
            .bearer_auth(self.token.expose())
            .send()
            .await
            .map_err(from_reqwest)?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let body = answer_body(response, None).await?;
        Err(self.error_answer(status.as_u16(), &String::from_utf8_lossy(&body)))
    }

    /// [`api_error`] of an error answer, bounded when the daemon runs on another machine.
    pub(crate) fn error_answer(&self, status: u16, body: &str) -> ClientError {
        self.bound_error(api_error(status, body))
    }

    pub(crate) fn bound_error(&self, error: ClientError) -> ClientError {
        if self.another_machine {
            bounded(error)
        } else {
            error
        }
    }
}

/// The body of `response`, at most [`MAX_ANSWER_BYTES`].
async fn answer_body(
    response: reqwest::Response,
    chunk_idle: Option<Duration>,
) -> Result<Vec<u8>, ClientError> {
    let length = response.content_length();
    let chunks = response
        .bytes_stream()
        .map(|chunk| chunk.map_err(from_reqwest));
    capped(length, chunks, chunk_idle).await
}

/// [`answer_body`]'s rule for an answer whose head says `length`, its body in `chunks`.
async fn capped<C: AsRef<[u8]>>(
    length: Option<u64>,
    chunks: impl Stream<Item = Result<C, ClientError>>,
    chunk_idle: Option<Duration>,
) -> Result<Vec<u8>, ClientError> {
    if length.is_some_and(|length| length > MAX_ANSWER_BYTES as u64) {
        return Err(ClientError::ResponseTooLarge {
            limit_bytes: MAX_ANSWER_BYTES,
        });
    }
    at_most(MAX_ANSWER_BYTES, chunks, chunk_idle)
        .await?
        .ok_or(ClientError::ResponseTooLarge {
            limit_bytes: MAX_ANSWER_BYTES,
        })
}

/// The body `chunks` give, or `None` once they hold more than `limit` bytes:
/// no more than `limit + 1` are kept, and no chunk is read after that.
pub(crate) async fn at_most<C: AsRef<[u8]>, E>(
    limit: usize,
    chunks: impl Stream<Item = Result<C, E>>,
    chunk_idle: Option<Duration>,
) -> Result<Option<Vec<u8>>, E>
where
    E: From<ClientError>,
{
    let mut chunks = std::pin::pin!(chunks);
    let mut body = Vec::new();
    loop {
        let next = match chunk_idle {
            Some(idle) => match tokio::time::timeout(idle, chunks.next()).await {
                Ok(item) => item,
                Err(_) => return Err(ClientError::Timeout.into()),
            },
            None => chunks.next().await,
        };
        let Some(chunk) = next else {
            return Ok(Some(body));
        };
        let chunk = chunk?;
        let chunk = chunk.as_ref();
        let room = limit + 1 - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() > limit {
            return Ok(None);
        }
    }
}

/// Same as `at_most` without idle timeout mapping for generic `E` without `From<ClientError>`.
pub(crate) async fn at_most_bytes<C: AsRef<[u8]>, E>(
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

/// `error` as the client keeps a remote daemon's.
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
        ClientError::Decode { path, message } => ClientError::Decode {
            path,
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

#[allow(dead_code)]
fn _deadline_unused(_: Instant) {}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test]
    async fn a_body_is_read_no_further_than_the_limit_and_one_chunk() {
        let read = Cell::new(0);
        let chunks = futures::stream::iter((0..1024).map(|_| Ok::<_, ()>(vec![b' '; 1024])))
            .inspect(|_| read.set(read.get() + 1));
        assert_eq!(at_most_bytes(32 * 1024, chunks).await, Ok(None));
        assert_eq!(read.get(), 33, "32 KiB and one byte, in 1 KiB chunks");

        let fits = futures::stream::iter([Ok::<_, ()>(b"ab".to_vec()), Ok(b"c".to_vec())]);
        assert_eq!(at_most_bytes(3, fits).await, Ok(Some(b"abc".to_vec())));
        let over = futures::stream::iter([Ok::<_, ()>(b"abcd".to_vec())]);
        assert_eq!(at_most_bytes(3, over).await, Ok(None));
        let broken = futures::stream::iter([Ok(b"a".to_vec()), Err("broken")]);
        assert_eq!(at_most_bytes(3, broken).await, Err("broken"));
    }

    fn is_too_large(answer: &Result<Vec<u8>, ClientError>) -> bool {
        matches!(
            answer,
            Err(ClientError::ResponseTooLarge {
                limit_bytes: MAX_ANSWER_BYTES
            })
        )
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

        assert!(is_too_large(&capped(None, chunks(40), None).await));
        assert_eq!(read.get(), 33, "32 MiB and one chunk of 40");

        read.set(0);
        let length = Some(MAX_ANSWER_BYTES as u64 + 1);
        assert!(is_too_large(&capped(length, chunks(40), None).await));
        assert_eq!(read.get(), 0, "none read when Content-Length is over");

        let exact = capped(Some(MAX_ANSWER_BYTES as u64), chunks(32), None).await;
        assert_eq!(exact.unwrap().len(), MAX_ANSWER_BYTES);
    }
}
