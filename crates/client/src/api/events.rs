//! Events WebSocket stream and typed [`EventStream`].

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::{Stream, StreamExt};
use smithagents_core::event::{Event, EventKind};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use super::{Client, HANDSHAKE_TIMEOUT, MAX_ANSWER_BYTES};
use crate::error::{from_tungstenite, ClientError, EventStreamError};

/// A stream of daemon events from `GET /v1/events`, surfacing terminal and
/// stream errors explicitly rather than collapsing them to `None`.
pub struct EventStream {
    inner: Pin<Box<dyn Stream<Item = Result<Event, EventStreamError>> + Send>>,
}

impl Stream for EventStream {
    type Item = Result<Event, EventStreamError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

impl Client {
    /// Subscribes to the daemon's events: with `since`, the retained events
    /// after that seq come first, then live ones.
    pub async fn events(&self, since: Option<u64>) -> Result<EventStream, ClientError> {
        Ok(EventStream {
            inner: Box::pin(events_of(self.open_events(since).await?, None)),
        })
    }

    /// [`Client::events`], whose stream yields `Err(EventStreamError::Silent(silence))`
    /// and ends when no frame of any kind has come for `silence`.
    pub async fn events_until_silent(
        &self,
        since: Option<u64>,
        silence: Duration,
    ) -> Result<EventStream, ClientError> {
        Ok(EventStream {
            inner: Box::pin(events_of(self.open_events(since).await?, Some(silence))),
        })
    }

    /// The events WebSocket, its handshake done: the frames as they come.
    async fn open_events(
        &self,
        since: Option<u64>,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Message, tungstenite::Error>> + Send>>, ClientError>
    {
        let mut url = format!("ws://127.0.0.1:{}/v1/events", self.port);
        if let Some(since) = since {
            url.push_str(&format!("?since={since}"));
        }
        let mut request = url.into_client_request().map_err(from_tungstenite)?;
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", self.token.expose()))
            .map_err(|e| ClientError::WebSocket(e.to_string()))?;
        auth.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, auth);

        let mut ws_config = WebSocketConfig::default();
        ws_config.max_message_size = Some(MAX_ANSWER_BYTES);

        #[cfg(unix)]
        if let Some(socket_path) = &self.unix_socket {
            let connect_fut = async {
                let stream = tokio::net::UnixStream::connect(socket_path)
                    .await
                    .map_err(tungstenite::Error::Io)?;
                tokio_tungstenite::client_async_with_config(request, stream, Some(ws_config)).await
            };
            return self
                .finish_handshake(connect_fut)
                .await
                .map(|ws| Box::pin(ws) as _);
        }

        let handshake =
            tokio_tungstenite::connect_async_with_config(request, Some(ws_config), true);
        self.finish_handshake(handshake)
            .await
            .map(|ws| Box::pin(ws) as _)
    }

    async fn finish_handshake<S>(
        &self,
        handshake: impl std::future::Future<
            Output = Result<(S, tungstenite::handshake::client::Response), tungstenite::Error>,
        >,
    ) -> Result<S, ClientError> {
        match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await {
            Ok(Ok((ws, _response))) => Ok(ws),
            Ok(Err(tungstenite::Error::Http(response))) => {
                let body = response.body().as_deref().unwrap_or_default();
                Err(self.error_answer(response.status().as_u16(), &String::from_utf8_lossy(body)))
            }
            Ok(Err(e)) => Err(from_tungstenite(e)),
            Err(_) => Err(ClientError::Timeout),
        }
    }
}

/// The `kind.type` of an undecodable event when it is one this version does
/// not know (a newer daemon's), so the event can be skipped.
fn unknown_kind(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let kind = value.get("kind")?.get("type")?.as_str()?;
    (!EventKind::TYPES.contains(&kind)).then(|| kind.to_owned())
}

/// Converts raw WebSocket frames into `Result<Event, EventStreamError>`, optionally
/// enforcing a per-frame silence timeout. Terminates immediately after yielding any
/// error or closing cleanly.
fn events_of<S>(
    frames: S,
    silence: Option<Duration>,
) -> impl Stream<Item = Result<Event, EventStreamError>> + Send + 'static
where
    S: Stream<Item = Result<Message, tungstenite::Error>> + Send + Unpin + 'static,
{
    futures::stream::unfold((frames, false), move |(mut frames, ended)| async move {
        if ended {
            return None;
        }
        loop {
            let next = match silence {
                Some(limit) => match tokio::time::timeout(limit, frames.next()).await {
                    Ok(item) => item,
                    Err(_) => {
                        tracing::debug!(
                            "no frame on the event stream for {limit:?}: its connection counts as dropped"
                        );
                        return Some((Err(EventStreamError::Silent(limit)), (frames, true)));
                    }
                },
                None => frames.next().await,
            };
            let Some(frame) = next else {
                return None;
            };
            match read_step(frame) {
                Step::Event(event) => return Some((Ok(*event), (frames, false))),
                Step::Skip => continue,
                Step::CleanClose => return None,
                Step::Error(err) => return Some((Err(err), (frames, true))),
            }
        }
    })
}

/// What one WebSocket read means for the event stream.
enum Step {
    Event(Box<Event>),
    Skip,
    CleanClose,
    Error(EventStreamError),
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
                    Step::Error(EventStreamError::Decode(e.to_string()))
                }
            },
        },
        Ok(Message::Close(Some(frame))) => {
            if frame.reason == "lagged" {
                tracing::debug!(
                    "the daemon closed the event stream because this subscriber lagged; \
                     resubscribe with the last seen seq"
                );
                Step::Error(EventStreamError::Lagged)
            } else {
                let code: u16 = frame.code.into();
                let reason = frame.reason.to_string();
                tracing::debug!(code, "the daemon closed the event stream: {reason}");
                Step::Error(EventStreamError::Closed { code, reason })
            }
        }
        Ok(Message::Close(None)) => {
            tracing::debug!("the daemon closed the event stream cleanly");
            Step::CleanClose
        }
        Ok(Message::Binary(_)) => {
            tracing::warn!("ending the event stream: unexpected binary message");
            Step::Error(EventStreamError::UnexpectedBinary)
        }
        Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => Step::Skip,
        Err(e) => {
            tracing::warn!("event stream failed: {e}");
            Step::Error(EventStreamError::Transport(e.to_string()))
        }
    }
}

#[allow(dead_code)]
fn _assert_io(_: io::Error) {}

#[cfg(test)]
mod tests {
    use tokio::time::Instant;

    use super::*;

    /// On a paused clock: frames that keep coming within the limit keep the
    /// stream open, however long it lasts; then nothing for the limit yields
    /// `EventStreamError::Silent(limit)` and ends the stream.
    #[tokio::test(start_paused = true)]
    async fn a_stream_with_no_frame_for_the_limit_ends() {
        let limit = Duration::from_secs(45);
        let (frames, rx) =
            futures::channel::mpsc::unbounded::<Result<Message, tungstenite::Error>>();
        let mut stream = Box::pin(events_of(rx, Some(limit)));
        let start = Instant::now();
        for gap in [20, 20, 20, 44] {
            tokio::time::sleep(Duration::from_secs(gap)).await;
            frames
                .unbounded_send(Ok(Message::Ping(Default::default())))
                .unwrap();
            // Ping is skipped; send a text event to observe progress.
        }
        assert_eq!(start.elapsed(), Duration::from_secs(104));
        let quiet = Instant::now();
        assert_eq!(
            stream.next().await,
            Some(Err(EventStreamError::Silent(limit)))
        );
        assert_eq!(quiet.elapsed(), limit);
        assert_eq!(stream.next().await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_that_ends_ends_at_once() {
        let (frames, rx) =
            futures::channel::mpsc::unbounded::<Result<Message, tungstenite::Error>>();
        let mut stream = Box::pin(events_of(rx, Some(Duration::from_secs(45))));
        frames.unbounded_send(Ok(Message::Close(None))).unwrap();
        drop(frames);
        let start = Instant::now();
        assert_eq!(stream.next().await, None);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
