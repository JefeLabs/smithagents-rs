use smithagents_core::sign_ins::SignIn;

use super::*;

// ----------------------------------------------------------------- hosts

/// Each repository with source control, its git host and the plugin that serves it
/// ([`crate::hosts::repo_hosts`]): `origin` read as bounded as the other routes that read it,
/// and nothing fetched. The answer holds identities and sentences, never an address or a path.
pub(super) async fn repo_hosts(
    State(s): State<AppState>,
) -> Result<Json<Vec<smithagents_core::hosts::RepoHost>>, ApiError> {
    Ok(Json(crate::hosts::repo_hosts(&s.store, &s.plugins).await?))
}

/// `GET /v1/agents/{id}/pull-request`: the pull request the daemon would ask the host's
/// plugin for ([`crate::hosts::check_pull_request`]). It changes nothing and logs nothing.
pub(super) async fn agent_pull_request_draft(
    State(s): State<AppState>,
    Path(raw): Path<String>,
) -> Result<Json<smithagents_core::hosts::PullRequestDraft>, ApiError> {
    let id = agent_id(&raw)?;
    let rows = sign_in_rows(&s).await;
    let checked = crate::hosts::check_pull_request(&s.store, &s.plugins, &rows, id).await?;
    Ok(Json(checked.draft))
}

/// The sign-in rows the daemon holds now: none when it has no sign-in service.
async fn sign_in_rows(s: &AppState) -> Vec<SignIn> {
    match &s.sign_ins {
        Some(service) => service.overview().await.sign_ins,
        None => Vec::new(),
    }
}
