//! Transport-agnostic client and event-stream error types.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use tokio_tungstenite::tungstenite;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The request did not complete within its timeout.
    #[error("request to the daemon timed out")]
    Timeout,
    /// Could not establish a TCP or Unix-socket connection to the daemon.
    #[error("could not connect to the daemon: {0}")]
    Connect(String),
    /// The connection was lost or failed while sending the request or reading the response.
    #[error("request to the daemon failed: {0}")]
    Transport(String),
    /// A 2xx response body could not be decoded as the expected JSON type.
    #[error("could not decode response from {path}: {message}")]
    Decode { path: String, message: String },
    /// The client refused an answer or paginated walk because it exceeded `limit_bytes`.
    #[error("daemon response exceeded {limit_bytes} bytes")]
    ResponseTooLarge { limit_bytes: usize },
    /// A non-2xx answer from the daemon. `code` and `message` come from the
    /// daemon's `{"error", "message"}` body; when the body is not one, `code`
    /// is `http_<status>` and `message` is the raw body. From a daemon on
    /// another machine both are bounded first.
    #[error("daemon answered {status} {code}: {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    /// The events WebSocket could not be opened.
    #[error("event stream failed: {0}")]
    WebSocket(String),
    /// The events handshake's answer exceeded tungstenite's bound (64 KiB).
    #[error(
        "event stream failed: the daemon's answer to the event stream's handshake is too large to read"
    )]
    EventsHandshakeTooLarge,
    /// The local file `path` could not be opened for an upload. Nothing was sent.
    #[error("could not open {} to upload: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    /// A caller-supplied path segment was empty, `.`, or `..`.
    #[error("invalid path segment")]
    InvalidPathSegment,
}

impl ClientError {
    /// Whether the request failed due to a timeout.
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout)
    }

    /// Whether establishing the initial connection failed.
    pub fn is_connect(&self) -> bool {
        matches!(self, Self::Connect(_))
    }

    /// Whether decoding a 2xx JSON response failed.
    pub fn is_decode(&self) -> bool {
        matches!(self, Self::Decode { .. })
    }

    /// Whether the client refused an answer or walk for exceeding its size or page limit.
    pub fn is_too_large(&self) -> bool {
        matches!(self, Self::ResponseTooLarge { .. })
    }

    /// Whether a request failed because the connection could not be made or was
    /// lost mid-flight (timeouts and HTTP API errors are not connection loss).
    pub fn is_connection_lost(&self) -> bool {
        matches!(self, Self::Connect(_) | Self::Transport(_))
    }
}

/// Terminal or stream-level error yielded by [`crate::EventStream`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventStreamError {
    #[error("the daemon closed the event stream because this subscriber lagged")]
    Lagged,
    #[error("the daemon closed the event stream ({code}): {reason}")]
    Closed { code: u16, reason: String },
    #[error("no frame arrived on the event stream for {0:?}")]
    Silent(Duration),
    #[error("could not decode event frame: {0}")]
    Decode(String),
    #[error("unexpected binary message on the event stream")]
    UnexpectedBinary,
    #[error("event stream transport failed: {0}")]
    Transport(String),
}

pub(crate) fn from_reqwest(err: reqwest::Error) -> ClientError {
    if err.is_timeout() {
        ClientError::Timeout
    } else if err.is_connect() {
        ClientError::Connect(err.to_string())
    } else {
        ClientError::Transport(err.to_string())
    }
}

pub(crate) fn from_tungstenite(err: tungstenite::Error) -> ClientError {
    match err {
        tungstenite::Error::AttackAttempt => ClientError::EventsHandshakeTooLarge,
        tungstenite::Error::Io(ref io_err) if io_err.kind() == io::ErrorKind::TimedOut => {
            ClientError::Timeout
        }
        other => ClientError::WebSocket(other.to_string()),
    }
}
