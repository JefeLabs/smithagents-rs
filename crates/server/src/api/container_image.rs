use super::*;

// -------------------------------------------------- the agent image's build

/// Builds SmithAgents' agent image, always `smithagents-agent:1`, even when
/// an image of the owner's is named under Isolation: that image is never
/// built here, and while this build runs the status's image is
/// `smithagents-agent:1`, `building`, until the check after it.
///
/// Answers 202 at once with the status; the build is a task of the daemon's
/// scope, so it keeps a daemon with no app up and ends with the daemon.
/// Reads no body. Detached, as the program checks are: a client that gives
/// up must not leave the build half started.
pub(super) async fn build_container_image(
    State(s): State<AppState>,
) -> Result<(StatusCode, Json<ProgramsStatus>), ApiError> {
    let programs = program_status(&s)?;
    let tasks = s.tasks.clone();
    let home = s.intents.paths().home.clone();
    let status = detached(&s.tasks, async move {
        programs
            .build_image(&tasks, home)
            .await
            .map_err(ServiceError::Container)
    })
    .await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}
