use super::*;

// -------------------------------------------------------------- sign-ins

/// The refusal of a check's body that is not a [`SignInCheckRequest`]. Fixed:
/// a parser's message quotes what it did not expect. (`secrets.rs` has its
/// own `CHECK_BODY`; both modules are `use`d whole.)
pub(super) const SIGN_IN_CHECK_BODY: &str = r#"the body must be {} or {"id": "<sign-in id>"}"#;
/// The refusal of a settings body that is not a [`SignInSettingsRequest`].
pub(super) const SIGN_IN_SETTINGS_BODY: &str =
    r#"the body must be {"interval_mins": <minutes or null>}"#;

/// The sign-in service the daemon connects before it serves; a router built
/// without one (tests only) answers 503.
pub(super) fn sign_in_service(s: &AppState) -> Result<SignInService, ApiError> {
    s.sign_ins.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "sign_ins_unavailable",
            "the sign-in service is not connected",
        )
    })
}

/// Every sign-in of this daemon's runtime, as it holds them: runs no check.
pub(super) async fn get_sign_ins(
    State(s): State<AppState>,
) -> Result<Json<SignInsOverview>, ApiError> {
    Ok(Json(sign_in_service(&s)?.overview().await))
}

/// Marks the rows `checking` and answers 202 with no body; the checks run
/// on their own. `{}` is every row, `{"id": "<id>"}` one. Any other body,
/// and a `null` id, is refused with [`SIGN_IN_CHECK_BODY`].
pub(super) async fn check_sign_ins(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let service = sign_in_service(&s)?;
    let refused = || ApiError::bad_request(SIGN_IN_CHECK_BODY);
    let value: serde_json::Value = json_object(&body).ok_or_else(refused)?;
    // serde reads `null` as an absent `id`, a check of every row: neither
    // form the route documents.
    if value.get("id").is_some_and(serde_json::Value::is_null) {
        return Err(refused());
    }
    let SignInCheckRequest { id } = serde_json::from_value(value).map_err(|_| refused())?;
    service.request_check(id.as_deref()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Sets how often the daemon checks and answers 204. The member is
/// required; a number that is not a choice is `invalid_interval`. Detached,
/// as every write of `secrets.rs`: a client that gives up mid-request
/// cannot cancel a save half way.
pub(super) async fn put_sign_in_settings(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let service = sign_in_service(&s)?;
    let refused = || ApiError::bad_request(SIGN_IN_SETTINGS_BODY);
    let value: serde_json::Value = json_object(&body).ok_or_else(refused)?;
    if value.get("interval_mins").is_none() {
        return Err(refused());
    }
    let SignInSettingsRequest { interval_mins } =
        serde_json::from_value(value).map_err(|_| refused())?;
    detached(&s.tasks, async move {
        service.set_interval(interval_mins).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

impl From<SignInError> for ApiError {
    /// Each message is a fixed sentence. A failed save is logged by the kind
    /// of the store's error alone: its text can hold a path.
    fn from(e: SignInError) -> Self {
        use StatusCode as S;
        let (status, code) = match &e {
            SignInError::NotFound => (S::NOT_FOUND, "sign_in_not_found"),
            SignInError::InvalidInterval => (S::BAD_REQUEST, "invalid_interval"),
            SignInError::Save(inner) => {
                let kind = match inner {
                    StoreError::Sqlx(_) => "database",
                    StoreError::Io(_) => "file",
                    _ => "other",
                };
                tracing::error!(kind, "the sign-in settings could not be saved");
                (S::INTERNAL_SERVER_ERROR, "io_error")
            }
        };
        Self::new(status, code, e.to_string())
    }
}
