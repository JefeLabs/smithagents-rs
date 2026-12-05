use super::*;

pub(super) async fn get_feedback_settings(
    State(s): State<AppState>,
) -> Result<Json<FeedbackSettings>, ApiError> {
    Ok(Json(s.feedback.settings().await?))
}

pub(super) async fn put_feedback_settings(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FeedbackSettings>, ApiError> {
    let settings: FeedbackSettings = json_body(&body)?;
    Ok(Json(s.feedback.set_settings(settings).await?))
}

pub(super) async fn feedback_targets(
    State(s): State<AppState>,
) -> Result<Json<FeedbackTargets>, ApiError> {
    Ok(Json(s.feedback.targets().await?))
}

/// The upload is staged here, so a request that ends or is dropped while it
/// streams takes its files with it; the commit and what follows run
/// detached inside `FeedbackService`, so once they start, a client that goes
/// away cannot stop them half-way.
pub(super) async fn submit_feedback(
    State(s): State<AppState>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<FeedbackOutcome>, ApiError> {
    let multipart = multipart.map_err(|_| upload::not_multipart())?;
    let staged = upload::stage(multipart, &s.feedback.staging_root(), &s.feedback.limits()).await?;
    Ok(Json(s.feedback.submit(staged).await?))
}

/// Detached inside `FeedbackService`: a client that goes away does not stop a
/// push or `gh` half-way.
pub(super) async fn retry_feedback(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<FeedbackOutcome>, ApiError> {
    let id: SubmissionId = path_id(&id, "submission")?;
    Ok(Json(s.feedback.retry(id).await?))
}
