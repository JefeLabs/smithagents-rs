use super::*;

// ------------------------------------------------------------- websocket

pub(super) async fn events(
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
pub(super) struct ClientGuard(pub(super) Arc<AtomicUsize>);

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
pub(super) fn written(write: Result<Result<(), axum::Error>, tokio::time::error::Elapsed>) -> bool {
    matches!(write, Ok(Ok(())))
}

/// Sends `event` as a text frame.
///
/// An event that cannot be written as JSON is left out, and logged: the only
/// such value is a path that is not UTF-8, which the daemon refuses as its
/// home when it starts. Ending the socket instead would not help the client,
/// which would resume into the same event.
pub(super) async fn send_event(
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
