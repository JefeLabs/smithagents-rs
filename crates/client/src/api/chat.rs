//! `POST /v1/agents/{id}/chat`: a message sent, its reply read as it streams.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::{Stream, StreamExt};
use smithagents_core::agent::{ChatMessage, SendMessageRequest, TurnMode};
use smithagents_core::ids::AgentId;

use super::{Client, MAX_ANSWER_BYTES};
use crate::error::{from_reqwest, ClientError};

/// How long the reply may stay silent before it counts as lost: three missed keep-alives.
pub const REPLY_SILENCE: Duration = Duration::from_secs(45);
/// The most one event of the reply may hold.
const MAX_EVENT_BYTES: usize = 1024 * 1024;
/// Rows per page of the tail walk: small, since each page's body is bounded at `MAX_ANSWER_BYTES` (32 MiB) and a
/// transcript too large to read whole has large messages.
pub(super) const TAIL_PAGE: usize = 100;
/// The most pages the tail walk reads (200,000 messages).
pub(super) const MAX_TAIL_PAGES: usize = 2_000;

/// One piece of a reply, as `POST /v1/agents/{id}/chat` streams it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyChunk {
    Text(String),
    Error(String),
    Finish,
}

/// The reply's chunks; ends after `[DONE]`, or with an error.
pub struct ReplyStream {
    inner: Pin<Box<dyn Stream<Item = Result<ReplyChunk, ClientError>> + Send>>,
}

impl Stream for ReplyStream {
    type Item = Result<ReplyChunk, ClientError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

/// Cuts the reply's bytes into events at each blank line and reads the ones that carry a chunk.
#[derive(Default)]
struct UiStreamDecoder {
    buffer: Vec<u8>,
    /// How much of the buffer holds no blank line, so a scan does not start over.
    scanned: usize,
    done: bool,
}

impl UiStreamDecoder {
    /// The chunks the events completed by `bytes` hold. After `[DONE]`, an error or an event over the bound
    /// nothing more is read.
    fn push(&mut self, bytes: &[u8]) -> Vec<Result<ReplyChunk, ClientError>> {
        let mut chunks = Vec::new();
        if self.done {
            return chunks;
        }
        self.buffer.extend_from_slice(bytes);
        while let Some((end, gap)) = self.next_event() {
            if end > MAX_EVENT_BYTES {
                self.finish();
                chunks.push(Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_EVENT_BYTES,
                }));
                return chunks;
            }
            let event: Vec<u8> = self.buffer.drain(..end + gap).take(end).collect();
            self.scanned = 0;
            match read_event(&event) {
                Ok(Some(Event::Chunk(chunk))) => chunks.push(Ok(chunk)),
                Ok(Some(Event::Done)) => {
                    self.finish();
                    return chunks;
                }
                Ok(None) => {}
                Err(error) => {
                    self.finish();
                    chunks.push(Err(error));
                    return chunks;
                }
            }
        }
        if self.buffer.len() > MAX_EVENT_BYTES {
            self.finish();
            chunks.push(Err(ClientError::ResponseTooLarge {
                limit_bytes: MAX_EVENT_BYTES,
            }));
        }
        chunks
    }

    fn is_done(&self) -> bool {
        self.done
    }

    fn finish(&mut self) {
        self.done = true;
        self.buffer = Vec::new();
    }

    /// Where the first complete event ends, and how long the blank line after it is.
    fn next_event(&mut self) -> Option<(usize, usize)> {
        let from = self.scanned.saturating_sub(3);
        let found = self.buffer[from..]
            .windows(2)
            .enumerate()
            .find_map(|(i, w)| {
                let at = from + i;
                if w == b"\n\n" {
                    Some((at, 2))
                } else if w == b"\r\n" && self.buffer[at..].starts_with(b"\r\n\r\n") {
                    Some((at, 4))
                } else {
                    None
                }
            });
        if found.is_none() {
            self.scanned = self.buffer.len();
        }
        found
    }
}

enum Event {
    Chunk(ReplyChunk),
    Done,
}

fn decode_error(message: &str) -> ClientError {
    ClientError::Decode {
        path: "/chat".to_owned(),
        message: message.to_owned(),
    }
}

/// What one event holds: its `data` lines joined, read as a chunk. Comment lines and chunk types the chat
/// does not use hold nothing.
fn read_event(event: &[u8]) -> Result<Option<Event>, ClientError> {
    let mut data: Option<String> = None;
    for line in event.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let line = std::str::from_utf8(line)
            .map_err(|_| decode_error("a line of the reply is not UTF-8"))?;
        let Some(value) = line.strip_prefix("data:") else {
            continue;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match &mut data {
            Some(joined) => {
                joined.push('\n');
                joined.push_str(value);
            }
            None => data = Some(value.to_owned()),
        }
    }
    let Some(data) = data else {
        return Ok(None);
    };
    if data == "[DONE]" {
        return Ok(Some(Event::Done));
    }
    let part: serde_json::Value =
        serde_json::from_str(&data).map_err(|e| decode_error(&e.to_string()))?;
    let text = |key: &str| {
        part.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| decode_error("a chunk of the reply lacks its text"))
    };
    match part.get("type").and_then(serde_json::Value::as_str) {
        Some("text-delta") => Ok(Some(Event::Chunk(ReplyChunk::Text(text("delta")?)))),
        Some("error") => Ok(Some(Event::Chunk(ReplyChunk::Error(text("errorText")?)))),
        Some("finish") => Ok(Some(Event::Chunk(ReplyChunk::Finish))),
        _ => Ok(None),
    }
}

/// The state `reply_stream` carries from one chunk to the next.
struct Reading<S> {
    bytes: Pin<Box<S>>,
    decoder: UiStreamDecoder,
    silence: Duration,
    pending: VecDeque<Result<ReplyChunk, ClientError>>,
    finished: bool,
    ended: bool,
}

impl<S, B> Reading<S>
where
    S: Stream<Item = Result<B, ClientError>>,
    B: AsRef<[u8]>,
{
    /// The next item, or `None` at the end.
    async fn next(&mut self) -> Option<Result<ReplyChunk, ClientError>> {
        loop {
            if let Some(item) = self.pending.pop_front() {
                match &item {
                    Ok(ReplyChunk::Finish) => self.finished = true,
                    Err(_) => self.ended = true,
                    Ok(_) => {}
                }
                return Some(item);
            }
            if self.ended || self.decoder.is_done() {
                return None;
            }
            match tokio::time::timeout(self.silence, self.bytes.next()).await {
                Err(_) => {
                    let seconds = self.silence.as_secs();
                    self.pending.push_back(Err(ClientError::Transport(format!(
                        "no data on the reply for {seconds} s"
                    ))));
                }
                Ok(None) if self.finished => return None,
                Ok(None) => {
                    self.pending.push_back(Err(ClientError::Transport(
                        "the reply ended before it finished".to_owned(),
                    )));
                }
                Ok(Some(Err(error))) => self.pending.push_back(Err(error)),
                Ok(Some(Ok(bytes))) => self.pending.extend(self.decoder.push(bytes.as_ref())),
            }
        }
    }
}

/// The chunks `bytes` carry, until `[DONE]`. A body that ends before `finish`, or stays silent for `silence`,
/// ends with a lost connection.
fn reply_stream<S, B>(bytes: S, silence: Duration) -> ReplyStream
where
    S: Stream<Item = Result<B, ClientError>> + Send + 'static,
    B: AsRef<[u8]> + Send + 'static,
{
    let reading = Reading {
        bytes: Box::pin(bytes),
        decoder: UiStreamDecoder::default(),
        silence,
        pending: VecDeque::new(),
        finished: false,
        ended: false,
    };
    let items = futures::stream::unfold(reading, |mut reading| async move {
        let item = reading.next().await?;
        Some((item, reading))
    });
    ReplyStream {
        inner: Box::pin(items),
    }
}

/// `fetch(after)` gives the page after `after`, of at most `page` rows. Every page is read; the last `keep`
/// rows are kept. It stops at a page shorter than `page`, or whose last `seq` does not rise.
///
/// # Errors
///
/// A failed `fetch`; more than `max_pages` pages.
pub(super) async fn keep_last<F, Fut>(
    mut fetch: F,
    page: usize,
    keep: usize,
    max_pages: usize,
) -> Result<Vec<ChatMessage>, ClientError>
where
    F: FnMut(u64) -> Fut,
    Fut: Future<Output = Result<Vec<ChatMessage>, ClientError>>,
{
    let mut tail: VecDeque<ChatMessage> = VecDeque::new();
    let mut after = 0;
    for _ in 0..max_pages {
        let rows = fetch(after).await?;
        let full = rows.len() >= page;
        let last = rows.last().map_or(after, |m| m.seq);
        for row in rows {
            if keep > 0 {
                if tail.len() >= keep {
                    tail.pop_front();
                }
                tail.push_back(row);
            }
        }
        if !full || last <= after {
            return Ok(tail.into());
        }
        after = last;
    }
    Err(ClientError::ResponseTooLarge {
        limit_bytes: MAX_ANSWER_BYTES,
    })
}

impl Client {
    /// Sends `text` to the agent, its turn to run in `mode`, and reads its reply as it streams.
    ///
    /// # Errors
    ///
    /// A refusal before the stream (`ClientError::Api`, e.g. 409 `turn_in_progress`, 400 `mode_unsupported`), or
    /// no answer within the long-operation total (`ClientError::Timeout`), or no connection.
    pub async fn chat(
        &self,
        id: AgentId,
        text: &str,
        mode: TurnMode,
    ) -> Result<ReplyStream, ClientError> {
        let request = self
            .http
            .post(self.url(&format!("/v1/agents/{id}/chat")))
            .json(&SendMessageRequest {
                text: text.to_owned(),
                mode: Some(mode),
            });
        let response = tokio::time::timeout(self.timeouts.long_total, self.send_inner(request))
            .await
            .map_err(|_| ClientError::Timeout)??;
        let bytes = response
            .bytes_stream()
            .map(|chunk| chunk.map_err(from_reqwest));
        Ok(reply_stream(bytes, REPLY_SILENCE))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::Utc;
    use smithagents_core::agent::Role;
    use smithagents_core::ids::MessageId;

    use super::*;

    const GOLDEN: &str = include_str!("../../../server/tests/fixtures/ui_stream_golden.sse");

    fn the_golden_chunks() -> Vec<Result<ReplyChunk, String>> {
        vec![
            Ok(ReplyChunk::Text("Hello".to_owned())),
            Ok(ReplyChunk::Text(" \"world\"\nCafé".to_owned())),
            Ok(ReplyChunk::Finish),
        ]
    }

    /// The chunks as comparable values: an error as its text.
    fn shown(items: Vec<Result<ReplyChunk, ClientError>>) -> Vec<Result<ReplyChunk, String>> {
        items
            .into_iter()
            .map(|item| item.map_err(|e| e.to_string()))
            .collect()
    }

    #[test]
    fn the_golden_stream_is_its_text_then_finish() {
        let mut decoder = UiStreamDecoder::default();
        assert_eq!(shown(decoder.push(GOLDEN.as_bytes())), the_golden_chunks());
        assert!(decoder.is_done());
    }

    #[test]
    fn the_golden_stream_split_at_every_byte_is_the_same() {
        let mut decoder = UiStreamDecoder::default();
        let mut chunks = Vec::new();
        for byte in GOLDEN.as_bytes() {
            chunks.extend(decoder.push(&[*byte]));
        }
        assert_eq!(shown(chunks), the_golden_chunks());
        assert!(decoder.is_done());
    }

    #[test]
    fn crlf_lines_are_the_same() {
        let crlf = GOLDEN.replace('\n', "\r\n");
        let mut decoder = UiStreamDecoder::default();
        assert_eq!(shown(decoder.push(crlf.as_bytes())), the_golden_chunks());
        assert!(decoder.is_done());
    }

    #[test]
    fn keep_alives_and_unknown_chunk_types_give_nothing() {
        let mut decoder = UiStreamDecoder::default();
        assert!(decoder.push(b": keep-alive\n\n").is_empty());
        let reasoning = b"data: {\"type\":\"reasoning-delta\",\"id\":\"r\",\"delta\":\"x\"}\n\n";
        assert!(decoder.push(reasoning).is_empty());
        assert!(decoder
            .push(b"data: {\"type\":\"start\",\"messageId\":\"m\"}\n\n")
            .is_empty());
        // The decoder still reads what follows them.
        let delta = b"data: {\"type\":\"text-delta\",\"id\":\"t\",\"delta\":\"Hi\"}\n\n";
        assert_eq!(
            shown(decoder.push(delta)),
            [Ok(ReplyChunk::Text("Hi".to_owned()))]
        );
    }

    #[test]
    fn an_error_chunk_gives_its_text() {
        let mut decoder = UiStreamDecoder::default();
        let event =
            b"data: {\"type\":\"error\",\"errorText\":\"The agent stopped unexpectedly.\"}\n\n";
        assert_eq!(
            shown(decoder.push(event)),
            [Ok(ReplyChunk::Error(
                "The agent stopped unexpectedly.".to_owned()
            ))]
        );
    }

    #[test]
    fn a_data_line_that_is_not_json_is_a_decode_error() {
        let mut decoder = UiStreamDecoder::default();
        let mut items = decoder.push(b"data: {nope\n\n");
        assert_eq!(items.len(), 1);
        assert!(
            matches!(items.remove(0), Err(ClientError::Decode { .. })),
            "a decode error"
        );
    }

    #[test]
    fn an_event_over_the_bound_is_too_large() {
        let mut decoder = UiStreamDecoder::default();
        let mut event = b"data: ".to_vec();
        event.resize(event.len() + MAX_EVENT_BYTES + 1, b'x');
        let mut items = decoder.push(&event);
        assert_eq!(items.len(), 1);
        assert!(
            matches!(
                items.remove(0),
                Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_EVENT_BYTES
                })
            ),
            "too large, at the event bound"
        );
        assert!(decoder.is_done());
    }

    #[test]
    fn a_whole_event_over_the_bound_in_one_push_is_too_large() {
        let mut decoder = UiStreamDecoder::default();
        let mut event = b"data: ".to_vec();
        event.resize(event.len() + MAX_EVENT_BYTES + 1, b'x');
        event.extend_from_slice(b"\n\n");
        let mut items = decoder.push(&event);
        assert_eq!(items.len(), 1);
        assert!(
            matches!(
                items.remove(0),
                Err(ClientError::ResponseTooLarge {
                    limit_bytes: MAX_EVENT_BYTES
                })
            ),
            "too large, at the event bound"
        );
        assert!(decoder.is_done());
    }

    #[test]
    fn a_text_delta_without_its_delta_ends_the_stream_with_a_decode_error() {
        let mut decoder = UiStreamDecoder::default();
        let mut items = decoder.push(b"data: {\"type\":\"text-delta\",\"id\":\"t\"}\n\n");
        assert_eq!(items.len(), 1);
        assert!(
            matches!(items.remove(0), Err(ClientError::Decode { .. })),
            "a decode error"
        );
        assert!(decoder.is_done());
    }

    #[test]
    fn an_error_without_its_error_text_ends_the_stream_with_a_decode_error() {
        let mut decoder = UiStreamDecoder::default();
        let mut items = decoder.push(b"data: {\"type\":\"error\"}\n\n");
        assert_eq!(items.len(), 1);
        assert!(
            matches!(items.remove(0), Err(ClientError::Decode { .. })),
            "a decode error"
        );
        assert!(decoder.is_done());
    }

    #[test]
    fn nothing_after_done_is_read() {
        let mut decoder = UiStreamDecoder::default();
        assert!(decoder.push(b"data: [DONE]\n\n").is_empty());
        assert!(decoder.is_done());
        let late = b"data: {\"type\":\"text-delta\",\"id\":\"t\",\"delta\":\"late\"}\n\n";
        assert!(decoder.push(late).is_empty());
    }

    fn body(parts: &[&str]) -> impl Stream<Item = Result<Vec<u8>, ClientError>> + Send + 'static {
        let parts: Vec<_> = parts.iter().map(|p| Ok(p.as_bytes().to_vec())).collect();
        futures::stream::iter(parts)
    }

    #[tokio::test]
    async fn a_body_that_ends_before_finish_is_a_lost_connection() {
        let delta = "data: {\"type\":\"text-delta\",\"id\":\"t\",\"delta\":\"Hi\"}\n\n";
        let mut stream = reply_stream(body(&[delta]), REPLY_SILENCE);
        assert!(matches!(
            stream.next().await,
            Some(Ok(ReplyChunk::Text(text))) if text == "Hi"
        ));
        let ended = stream.next().await;
        assert!(
            matches!(&ended, Some(Err(e)) if e.is_connection_lost()),
            "a lost connection"
        );
        assert!(stream.next().await.is_none());
    }

    /// A body that sends `: keep-alive` every 15 s, `count` times, then nothing, never ending.
    fn keep_alives(count: usize) -> impl Stream<Item = Result<Vec<u8>, ClientError>> + Send {
        futures::stream::unfold(0usize, move |sent| async move {
            if sent == count {
                return futures::future::pending().await;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
            Some((Ok(b": keep-alive\n\n".to_vec()), sent + 1))
        })
    }

    #[tokio::test(start_paused = true)]
    async fn silence_past_the_limit_is_a_lost_connection() {
        let mut stream = reply_stream(keep_alives(8), REPLY_SILENCE);
        let quiet = tokio::time::timeout(Duration::from_secs(120), stream.next()).await;
        assert!(quiet.is_err(), "keep-alives give nothing and no error");
        let silent = stream.next().await;
        assert!(
            matches!(&silent, Some(Err(e)) if e.is_connection_lost()),
            "silence is a lost connection"
        );
        assert!(stream.next().await.is_none());
    }

    fn message(seq: u64) -> ChatMessage {
        ChatMessage {
            id: MessageId::new(),
            agent_id: AgentId::new(),
            seq,
            role: Role::User,
            text: format!("m{seq}"),
            created_at: Utc::now(),
            mode: None,
        }
    }

    #[tokio::test]
    async fn keep_last_walks_every_page_and_keeps_the_tail() {
        let fetches = Cell::new(0);
        let fetch = |after: u64| {
            fetches.set(fetches.get() + 1);
            let rows: Vec<_> = (after + 1..=7).take(3).map(message).collect();
            async move { Ok(rows) }
        };
        let kept = keep_last(fetch, 3, 4, 10).await.unwrap();
        let seqs: Vec<_> = kept.iter().map(|m| m.seq).collect();
        assert_eq!(seqs, [4, 5, 6, 7]);
        assert_eq!(fetches.get(), 3);
    }

    #[tokio::test]
    async fn keep_last_of_nothing_keeps_nothing() {
        let fetch = |after: u64| {
            let rows: Vec<_> = (after + 1..=7).take(3).map(message).collect();
            async move { Ok(rows) }
        };
        let kept = keep_last(fetch, 3, 0, 10).await.unwrap();
        assert!(kept.is_empty());
    }

    #[tokio::test]
    async fn keep_last_stops_at_its_page_bound() {
        let fetches = Cell::new(0);
        let fetch = |after: u64| {
            fetches.set(fetches.get() + 1);
            let rows: Vec<_> = (after + 1..=after + 3).map(message).collect();
            async move { Ok(rows) }
        };
        let answer = keep_last(fetch, 3, 4, 5).await;
        assert!(
            matches!(answer, Err(ClientError::ResponseTooLarge { .. })),
            "too large"
        );
        assert_eq!(fetches.get(), 5);
    }
}
