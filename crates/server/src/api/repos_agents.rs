use super::*;

// ------------------------------------------------------------- extractors

pub(super) fn query<T: DeserializeOwned>(uri: &Uri) -> Result<T, ApiError> {
    axum::extract::Query::<T>::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

pub(super) fn json_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError::bad_request(format!("invalid JSON: {e}")))
}

pub(super) fn path_id<T: std::str::FromStr>(raw: &str, what: &str) -> Result<T, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request(format!("invalid {what} id")))
}

pub(super) fn agent_id(raw: &str) -> Result<AgentId, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request("invalid agent id"))
}

// -------------------------------------------------------------- handlers

/// Proves daemon identity without sending the bearer token: returns
/// `{ pid, hmac: HMAC-SHA256(token, nonce) }` for a 32-hex nonce.
pub(super) async fn identify(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<IdentifyResponse>, ApiError> {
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
pub(super) async fn health(State(s): State<AppState>) -> Json<Health> {
    Json(Health {
        version: smithagents_core::VERSION.to_owned(),
        protocol: smithagents_core::PROTOCOL,
        schema_hash: Some(smithagents_core::WIRE_SCHEMA_HASH.to_owned()),
        pid: std::process::id(),
        instance_id: (*s.instance_id).to_owned(),
        latest_seq: s.bus.latest_seq(),
        running_agents: s.service.running_agent_count(),
        ws_clients: s.ws_clients.load(Ordering::SeqCst),
        git: git::installed_as_last_found(),
        host: Some(HostInfo::this_machine()),
    })
}

pub(super) async fn add_repo(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Repo>, ApiError> {
    let AddRepoRequest {
        path,
        source_control,
        clone_from,
    } = json_body(&body)?;
    let choice = source_control.unwrap_or_default();
    if choice == smithagents_core::agent::AddSourceControl::Clone {
        return add_clone(s, path, clone_from).await;
    }
    if clone_from.is_some() {
        return Err(ApiError::bad_request(CLONE_FROM_WITHOUT_CLONE));
    }
    let svc = s.service;
    detached(&s.tasks, async move { svc.add_repo(&path, choice).await })
        .await
        .map(Json)
}

/// The refusal of a `clone_from` that comes with any choice but `clone`.
pub(super) const CLONE_FROM_WITHOUT_CLONE: &str = "clone_from is taken only with the choice clone.";

pub(super) async fn set_source_control(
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

pub(super) async fn list_repos(State(s): State<AppState>) -> Result<Json<Vec<Repo>>, ApiError> {
    Ok(Json(s.store.list_repos().await?))
}

/// The refusal of a match query that cannot be read (a parameter given
/// twice): fixed, since a parser's message can quote what it read.
pub(super) const MATCH_QUERY: &str = "the query must be repository=<identity>&branch=<name>";

/// Whether a source repository of this daemon is the record's
/// `repository` (its identity, compared in lower case as an intent from a
/// record compares it) and has the record's `branch` as a local branch
/// ([`crate::repo_identity::repo_match`]). Both values come from a record a
/// stranger may have written: each is required and bounded, a refusal names
/// the parameter and never its value, and neither is logged. It reads, and
/// fetches nothing.
pub(super) async fn repo_match(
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
pub(super) fn match_param(
    value: Option<String>,
    name: &str,
    max: usize,
) -> Result<String, ApiError> {
    match value {
        Some(value) if value.len() > max => Err(ApiError::bad_request(format!(
            "{name} is at most {max} bytes"
        ))),
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err(ApiError::bad_request(format!("{name} is required"))),
    }
}

pub(super) async fn create_agent(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Agent>, ApiError> {
    let CreateAgentRequest {
        repo_id,
        base,
        program,
        isolation,
        sandbox,
    } = json_body(&body)?;
    let svc = s.service;
    detached(&s.tasks, async move {
        svc.create_agent_with_sandbox(repo_id, base.as_deref(), program, isolation, sandbox)
            .await
    })
    .await
    .map(Json)
}

pub(super) enum CursorKey<T> {
    TimestampAndId(chrono::DateTime<chrono::Utc>, T),
    IdOnly(T),
}

pub(super) fn parse_cursor<T: std::str::FromStr>(
    raw: &str,
    what: &str,
) -> Result<CursorKey<T>, ApiError> {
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

pub(super) async fn list_agents(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<Vec<Agent>>, ApiError> {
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

pub(super) async fn get_agent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Agent>, ApiError> {
    let id = agent_id(&id)?;
    let agent = s
        .store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    Ok(Json(agent))
}

/// Closes an agent. The body is optional: an old client sends none, which
/// closes as ever (`discard_undelivered` false).
pub(super) async fn close_agent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let id = agent_id(&id)?;
    // An empty or whitespace-only body is no body (the old route read none).
    let req: CloseAgentRequest = if body.iter().all(u8::is_ascii_whitespace) {
        CloseAgentRequest::default()
    } else {
        json_body(&body)?
    };
    let svc = s.service;
    detached(&s.tasks, async move {
        svc.close_agent_with(id, req.discard_undelivered).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Pushes a container agent's branch. Takes no body; runs detached, so a
/// client that goes away leaves neither a half-made push nor a delivery
/// that was not saved.
pub(super) async fn deliver_agent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<DeliverAnswer>, ApiError> {
    let id = agent_id(&id)?;
    let svc = s.service;
    let answer = detached(&s.tasks, async move { svc.deliver(id).await }).await?;
    Ok(Json(answer))
}

pub(super) async fn send_message(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<ChatMessage>), ApiError> {
    let id = agent_id(&id)?;
    let (text, mode) = message_body(&body)?;
    let svc = s.service;
    let msg = detached(&s.tasks, async move {
        svc.send_message_as(id, text, mode).await
    })
    .await?;
    Ok((StatusCode::ACCEPTED, Json(msg)))
}

/// The text and the mode of a message to an agent, from the body of either
/// route that sends one; a body without a mode is Agent. Text of nothing but
/// white space is refused here, before a message is stored or a turn
/// started, and a mode word this build does not know is a body that does
/// not read.
pub(super) fn message_body(body: &Bytes) -> Result<(String, TurnMode), ApiError> {
    let SendMessageRequest { text, mode } = json_body(body)?;
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("text must not be empty"));
    }
    Ok((text, mode.unwrap_or(TurnMode::Agent)))
}

/// Sends a message and streams the reply as an AI SDK UI message stream.
///
/// The stream only observes the event bus; the turn runs in the service's own
/// task, so dropping the response never cancels it. Subscribing happens before
/// `send_message` so no delta is missed.
pub(super) async fn chat(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Response, ApiError> {
    let id = agent_id(&id)?;
    let (text, mode) = message_body(&body)?;
    // `subscribe(None)` cannot fail (only resuming with `since` can).
    let sub = s
        .bus
        .subscribe(None)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let deltas = s.deltas.subscribe(id);
    let svc = s.service.clone();
    let msg = detached(&s.tasks, async move {
        svc.send_message_as(id, text, mode).await
    })
    .await?;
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

pub(super) const KEEP_ALIVE: Duration = Duration::from_secs(15);
pub(super) const KEEP_ALIVE_SSE: &str = ": keep-alive\n\n";

/// Observes the event bus and per-agent delta hub for one chat turn and yields SSE strings.
pub(super) struct ChatStream {
    agent: AgentId,
    live: broadcast::Receiver<Event>,
    deltas: DeltaRx,
    deltas_closed: bool,
    in_flight: Box<dyn Fn() -> bool + Send>,
    pub(super) pending: VecDeque<String>,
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
    pub(super) fn new(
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

pub(super) const TEXT_ID: &str = "t1";
pub(super) const LAGGED: &str =
    "The stream fell behind; the full reply will appear when the agent finishes.";
pub(super) const STOPPED: &str = "The agent stopped unexpectedly.";

pub(super) fn chat_stream(
    state: ChatStream,
) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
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

pub(super) async fn list_messages(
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
