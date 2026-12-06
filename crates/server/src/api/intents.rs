use super::*;

// --------------------------------------------------------------- intents

pub(super) async fn create_intent(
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
pub(super) const RECORD_BODY: &str = r#"the body must be {"record": {"plugin_id": ..., "resource": ..., "id": ...}}, with an optional "repo_id""#;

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
pub(super) async fn create_intent_from_record(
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

pub(super) fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
}

pub(super) async fn list_intents(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<Vec<Intent>>, ApiError> {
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

pub(super) async fn get_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.get(id).await?))
}

pub(super) async fn intent_versions(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<IntentVersion>>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.versions(id).await?))
}

pub(super) async fn patch_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let patch: Patch = json_body(&body)?;
    Ok(Json(s.intents.update(id, patch).await?))
}

pub(super) async fn answer_question(
    State(s): State<AppState>,
    ApiPath((id, qid)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let qid: QuestionId = path_id(&qid, "question")?;
    let answer: AnswerInput = json_body(&body)?;
    Ok(Json(s.intents.answer(id, qid, answer).await?))
}

pub(super) async fn retry_polish(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.retry_polish(id).await?))
}

pub(super) async fn review_item(
    s: AppState,
    id: &str,
    iid: &str,
    action: ReviewAction,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(id, "intent")?;
    let iid: ItemId = path_id(iid, "item")?;
    Ok(Json(s.intents.review(id, iid, action).await?))
}

pub(super) async fn accept_item(
    State(s): State<AppState>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
) -> Result<Json<Intent>, ApiError> {
    review_item(s, &id, &iid, ReviewAction::Accept).await
}

pub(super) async fn drop_item(
    State(s): State<AppState>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
) -> Result<Json<Intent>, ApiError> {
    review_item(s, &id, &iid, ReviewAction::Drop).await
}

pub(super) async fn edit_item(
    State(s): State<AppState>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let EditItemRequest { text } = json_body(&body)?;
    review_item(s, &id, &iid, ReviewAction::Edit(text)).await
}

pub(super) async fn send_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.send(id).await?))
}

pub(super) async fn resolve_intent(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.resolve(id).await?))
}

pub(super) async fn set_intent_program(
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
pub(super) fn idea_action_body(body: &Bytes) -> Result<IdeaActionRequest, ApiError> {
    if body.is_empty() {
        Ok(IdeaActionRequest::default())
    } else {
        json_body(body)
    }
}

/// An idea intent's "Open pull request", with an optional body (no body, or
/// `{}`: not acknowledged). Detached inside `FeedbackService`, so a client that
/// goes away does not stop a push or `gh` half-way.
pub(super) async fn open_pull_request(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let IdeaActionRequest {
        public_acknowledged,
    } = idea_action_body(&body)?;
    Ok(Json(
        s.feedback
            .open_pull_request(id, public_acknowledged)
            .await?,
    ))
}

/// An idea intent's "Create implementation intent", with the same optional
/// body as "Open pull request": 201 with the intent (also when it was made
/// before). Detached inside `FeedbackService` like the other mutating routes.
pub(super) async fn create_implementation_intent(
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

pub(super) async fn get_agent_defaults(
    State(s): State<AppState>,
) -> Result<Json<AgentDefaults>, ApiError> {
    Ok(Json(s.intents.agent_defaults().await?))
}

pub(super) async fn put_agent_defaults(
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
pub(super) async fn get_limits(State(s): State<AppState>) -> Result<Json<LimitsStatus>, ApiError> {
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
pub(super) fn program_status(s: &AppState) -> Result<ProgramService, ApiError> {
    s.programs.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "programs_unavailable",
            "the program status is not connected",
        )
    })
}

/// Every program's status and git's, from the held answers: runs nothing.
pub(super) async fn get_programs(
    State(s): State<AppState>,
) -> Result<Json<ProgramsStatus>, ApiError> {
    Ok(Json(program_status(&s)?.status().await))
}

/// Checks every program and git, then answers the status. Detached: a client
/// that gives up must not end the checks before their answers are kept.
pub(super) async fn check_programs(
    State(s): State<AppState>,
) -> Result<Json<ProgramsStatus>, ApiError> {
    let programs = program_status(&s)?;
    detached(&s.tasks, async move {
        Ok::<_, ApiError>(programs.check().await)
    })
    .await
    .map(Json)
}

/// Ends a program's hold and starts its probe, then answers the status; the
/// same status when the program is not held or its reason is not one Try
/// again lifts. Reads no body. The answer to an unknown program is a fixed
/// sentence that never repeats the word. Detached, as the check is: a client
/// that gives up must not leave the hold half changed.
pub(super) async fn try_again_program(
    State(s): State<AppState>,
    ApiPath(word): ApiPath<String>,
) -> Result<Json<ProgramsStatus>, ApiError> {
    let program = AgentProgram::from_adapter(&word).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "unknown_program",
            "The program is claude_code, agy or codex.",
        )
    })?;
    let programs = program_status(&s)?;
    detached(&s.tasks, async move { programs.try_again(program).await })
        .await
        .map(Json)
}
