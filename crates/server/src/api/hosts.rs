use std::path::PathBuf;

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

/// `POST /v1/agents/{id}/pull-request`: asks the host's plugin to plan the pull request as the
/// person left it, after the same checks as the draft's, run again. The run it answers waits
/// for a decision in Changes. It logs the agent's id, the plugin's id and the code or the
/// run's id, and nothing else.
pub(super) async fn open_agent_pull_request(
    State(s): State<AppState>,
    Path(raw): Path<String>,
    body: Bytes,
) -> Result<Json<ActionBatch>, ApiError> {
    let id = agent_id(&raw)?;
    let req = crate::hosts::read_open_request(&body).map_err(|r| refused(id, None, r))?;
    let rows = sign_in_rows(&s).await;
    let checked = match crate::hosts::check_pull_request(&s.store, &s.plugins, &rows, id).await {
        Err(ServiceError::Host(refusal)) => return Err(refused(id, None, refusal)),
        checked => checked?,
    };
    let plugin = checked.draft.plugin_id.as_str();
    let request = match crate::hosts::start_request(&checked, &req).await {
        Err(ServiceError::Host(refusal)) => return Err(refused(id, Some(plugin), refusal)),
        request => request?,
    };
    let batch = match s
        .plugins
        .start_runs(plugin, &checked.binding.action, request)
        .await
    {
        Err(ManagerError::ActionInProgress) => {
            let waiting = crate::hosts::waiting(&checked.draft.repository);
            return Err(refused(id, Some(plugin), waiting));
        }
        batch => batch?,
    };
    if let Some(run) = batch.runs.first() {
        tracing::info!(agent = %id, plugin, run = %run.id, "an agent's pull request was asked for");
    }
    Ok(Json(batch))
}

/// A refusal of the pull request of agent `agent`, logged by its code and the plugin's id
/// (when the checks found it) only, as the answer.
fn refused(agent: AgentId, plugin: Option<&str>, refusal: crate::hosts::HostRefusal) -> ApiError {
    let code = refusal.code.code();
    let plugin = refusal.plugin_id.as_deref().or(plugin).unwrap_or("-");
    tracing::info!(agent = %agent, plugin, code, "an agent's pull request was refused");
    ServiceError::Host(refusal).into()
}

/// `POST /v1/repos` with the choice `clone`: run apart from the request (a client that
/// goes does not stop it), as every add is. The sign-in rows are read first, outside the
/// clone, so a refusal can name the holder's row.
pub(super) async fn add_clone(
    s: AppState,
    path: PathBuf,
    clone_from: Option<String>,
) -> Result<Json<Repo>, ApiError> {
    let rows = sign_in_rows(&s).await;
    let (coord, plugins, secrets) = (
        s.service.repo_coord().clone(),
        s.plugins.clone(),
        s.secrets.clone(),
    );
    detached(&s.tasks, async move {
        crate::hosts::clone_repo(
            &coord,
            &plugins,
            &secrets,
            &rows,
            &path,
            clone_from.as_deref(),
        )
        .await
    })
    .await
    .map(Json)
}

/// The sign-in rows the daemon holds now: none when it has no sign-in service.
async fn sign_in_rows(s: &AppState) -> Vec<SignIn> {
    match &s.sign_ins {
        Some(service) => service.overview().await.sign_ins,
        None => Vec::new(),
    }
}
