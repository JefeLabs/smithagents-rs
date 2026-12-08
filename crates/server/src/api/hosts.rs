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
