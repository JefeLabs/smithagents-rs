use super::*;

// --------------------------------------------------------------- plugins

/// The body of `PUT /v1/plugins/{id}/settings` is at most this long.
pub(super) const MAX_SETTINGS_BYTES: usize = 64 * 1024;
/// The body of `PUT /v1/plugins/{id}/vocabulary` is at most this long.
pub(super) const MAX_VOCABULARY_BYTES: usize = 64 * 1024;
pub(super) const DEFAULT_ITEMS_LIMIT: u32 = 50;
pub(super) const MAX_ITEMS_LIMIT: u32 = 200;
pub(super) const MAX_QUERY_CHARS: usize = 256;
/// A listing's `sort` is at most this long: a refusal of it quotes it.
pub(super) const MAX_SORT_BYTES: usize = 128;
/// A listing's `parent`, a record id, is at most this long. Its `filter`
/// (once decoded) is at most [`MAX_FILTER_BYTES`] long, the bound a view's
/// preset is held to as well.
pub(super) const MAX_PARENT_BYTES: usize = 4096;
/// An icon is served as an SVG document in UTF-8: the charset given here
/// wins over an `encoding` the file declares, which the daemon's check of
/// it does not read.
pub(super) const ICON_CONTENT_TYPE: &str = "image/svg+xml; charset=utf-8";
/// Nothing an icon holds may load or run, should a browser ever open it
/// as a document: it gets no origin and no scripts.
pub(super) const ICON_POLICY: &str = "default-src 'none'; sandbox";

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
pub(super) async fn list_plugins(
    State(s): State<AppState>,
) -> Result<Json<Vec<PluginStatus>>, ApiError> {
    detached(&s.tasks, async move {
        Ok::<_, ApiError>(s.plugins.list().await)
    })
    .await
    .map(Json)
}

pub(super) async fn list_tools(State(s): State<AppState>) -> Json<Vec<ToolInfo>> {
    Json(s.plugins.tools().await)
}

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
pub(super) async fn catalog(State(s): State<AppState>) -> Result<Json<Catalog>, ApiError> {
    detached(&s.tasks, async move {
        let mut catalog = s.plugins.catalog().await;
        // The monitors of this daemon, when it runs any. A failure reading
        // them leaves the rest of the catalog: `monitors` is then empty,
        // which says "none, or not readable now", never "none exist".
        if let Some(monitors) = &s.monitors {
            match monitors.list(None).await {
                Ok(list) => catalog.monitors = list,
                Err(e) => tracing::warn!(
                    reason = %e.reason(),
                    "the catalog could not read the monitors"
                ),
            }
        }
        Ok::<_, ApiError>(catalog)
    })
    .await
    .map(Json)
}

pub(super) async fn plugin_icon(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Response, ApiError> {
    Ok(icon_response(s.plugins.icon(&id, None)?))
}

pub(super) async fn tool_icon(
    State(s): State<AppState>,
    ApiPath((id, tool)): ApiPath<(String, String)>,
) -> Result<Response, ApiError> {
    Ok(icon_response(s.plugins.icon(&id, Some(&tool))?))
}

/// The bytes of an icon file, which a plugin's author wrote: never sniffed
/// as another type, never able to load or run anything, and tagged with
/// their version to cache by.
pub(super) fn icon_response(icon: LoadedIcon) -> Response {
    let headers = [
        (header::CONTENT_TYPE, ICON_CONTENT_TYPE.to_owned()),
        (header::ETAG, format!("\"{}\"", icon.version)),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (header::CONTENT_SECURITY_POLICY, ICON_POLICY.to_owned()),
    ];
    (headers, icon.bytes.to_vec()).into_response()
}

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
pub(super) async fn get_plugin(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginStatus>, ApiError> {
    detached(&s.tasks, async move {
        s.plugins.get(&id).await.ok_or(ManagerError::UnknownPlugin)
    })
    .await
    .map(Json)
}

pub(super) async fn enable_plugin(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginStatus>, ApiError> {
    set_plugin_enabled(&s.tasks, s.plugins, id, true).await
}

pub(super) async fn disable_plugin(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginStatus>, ApiError> {
    set_plugin_enabled(&s.tasks, s.plugins, id, false).await
}

/// Detached: a client that disconnects must not leave the stored flag changed
/// while the live state, the scheduler wake and the event never follow.
pub(super) async fn set_plugin_enabled(
    tasks: &TaskScope,
    plugins: PluginManager,
    id: String,
    enabled: bool,
) -> Result<Json<PluginStatus>, ApiError> {
    detached(
        tasks,
        async move { plugins.set_enabled(&id, enabled).await },
    )
    .await
    .map(Json)
}

pub(super) async fn get_plugin_settings(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(s.plugins.settings(&id).await?))
}

pub(super) async fn put_plugin_settings(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<PluginStatus>, ApiError> {
    if body.len() > MAX_SETTINGS_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            format!("settings are at most {MAX_SETTINGS_BYTES} bytes"),
        ));
    }
    let value: serde_json::Value = json_body(&body)?;
    if !value.is_object() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_settings",
            "settings must be a JSON object",
        ));
    }
    let plugins = s.plugins;
    detached(
        &s.tasks,
        async move { plugins.set_settings(&id, value).await },
    )
    .await
    .map(Json)
}

/// `GET /v1/plugins/{id}/vocabulary`: this daemon's overrides of the plugin.
pub(super) async fn get_plugin_vocabulary(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PluginVocabulary>, ApiError> {
    Ok(Json(s.plugins.vocabulary(&id)?))
}

/// `PUT /v1/plugins/{id}/vocabulary`: replaces them. Detached, as the
/// settings' `PUT` is: a client that gives up must not leave the row stored
/// while the rebuild and the event never follow.
pub(super) async fn put_plugin_vocabulary(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<PluginVocabulary>, ApiError> {
    if body.len() > MAX_VOCABULARY_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            format!("overrides are at most {MAX_VOCABULARY_BYTES} bytes"),
        ));
    }
    let overrides: VocabularyOverrides = json_body(&body)?;
    let plugins = s.plugins;
    detached(&s.tasks, async move {
        plugins.set_vocabulary(&id, overrides).await
    })
    .await
    .map(Json)
}

/// What the state says is wrong, for the answer to a refused sync.
pub(super) fn not_ready_message(state: &PluginState) -> String {
    match state {
        PluginState::Disabled => "the plugin is disabled".to_owned(),
        PluginState::Ready => "the plugin cannot run now".to_owned(),
        PluginState::NeedsAuth { message, .. }
        | PluginState::NeedsSettings { message }
        | PluginState::NeedsSetup { message, .. }
        | PluginState::Failed { message }
        | PluginState::LoadFailed { message } => message.clone(),
    }
}

pub(super) async fn sync_plugin_resource(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let conflict =
        |code: &'static str, message: String| ApiError::new(StatusCode::CONFLICT, code, message);
    match s.plugins.sync_now(&id, &kind).await {
        Ok(()) => Ok(StatusCode::ACCEPTED),
        // `Disabled` also covers a plugin that failed, did not load, or was
        // stopped: say which.
        Err(ManagerError::Disabled) => {
            let status = s
                .plugins
                .get(&id)
                .await
                .ok_or(ManagerError::UnknownPlugin)?;
            if status.enabled {
                Err(conflict(
                    "plugin_not_ready",
                    not_ready_message(&status.state),
                ))
            } else {
                Err(conflict(
                    "plugin_disabled",
                    "the plugin is disabled".to_owned(),
                ))
            }
        }
        Err(ManagerError::InvalidSettings(message)) => Err(conflict("plugin_not_ready", message)),
        Err(
            e @ (ManagerError::UnknownPlugin
            | ManagerError::UnknownResource
            | ManagerError::Busy
            | ManagerError::NotAllowed
            | ManagerError::UnknownCommand
            | ManagerError::UnknownTool
            | ManagerError::NoIconFile
            | ManagerError::InstallInProgress
            | ManagerError::Install(_)
            | ManagerError::Command(_)
            | ManagerError::CommandSecret { .. }
            | ManagerError::InvalidSort(_)
            | ManagerError::InvalidFilter(_)
            | ManagerError::NotATicket
            | ManagerError::UnknownRecord
            | ManagerError::Store(_)
            | ManagerError::UnknownAction
            | ManagerError::InvalidTargets(_)
            | ManagerError::InvalidInputs(_)
            | ManagerError::ActionInProgress
            | ManagerError::UnknownRun
            | ManagerError::UnknownBatch
            | ManagerError::NotCancellable
            | ManagerError::NotApprovable
            | ManagerError::PlanChanged
            | ManagerError::BadApprovals(_)
            | ManagerError::Panicked
            | ManagerError::MiseTakenAway
            | ManagerError::InvalidVocabulary(_)
            | ManagerError::VocabularyNotRebuilt),
        ) => Err(e.into()),
    }
}

/// Installs a built-in plugin's command with mise: the request is the user's
/// approval. Detached: an install that lost its client still finishes, and
/// its result still updates the plugin. Answers the plugin's status after
/// the install and what the install installed, in order (mise, Node.js, the
/// command); whether the command runs is the status's state.
pub(super) async fn install_plugin_command(
    State(s): State<AppState>,
    ApiPath((id, name)): ApiPath<(String, String)>,
) -> Result<Json<smithagents_core::plugin::InstallAnswer>, ApiError> {
    let plugins = s.plugins;
    detached(&s.tasks, async move {
        plugins.install_command(&id, &name).await
    })
    .await
    .map(Json)
}

/// What installing a built-in plugin's command would install now, in order,
/// refused as the install is before it installs anything (and as it is
/// before it would download mise: 502 `mise_install_failed`, its sentence
/// naming why mise could not be written). Installs, downloads and writes
/// nothing, and takes no install lock. Detached, as the other routes that
/// run checks are: a client that gives up during `node --version` must not
/// cut the run short, which would kill `node` alone and leave what it
/// started; the run ends at its own bound, with its process group.
pub(super) async fn plugin_install_plan(
    State(s): State<AppState>,
    ApiPath((id, name)): ApiPath<(String, String)>,
) -> Result<Json<smithagents_core::plugin::InstallPlan>, ApiError> {
    let plugins = s.plugins;
    detached(
        &s.tasks,
        async move { plugins.install_plan(&id, &name).await },
    )
    .await
    .map(Json)
}

pub(super) fn invalid_sort(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_sort", message)
}

pub(super) fn invalid_filter(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_filter", message)
}

/// The listing's `sort`, `filter` and `parent` are bounded before they are
/// read, since a refusal may quote them; the manager checks them against the
/// resource's declared fields.
pub(super) async fn plugin_items(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
    uri: Uri,
) -> Result<Json<ItemsPage>, ApiError> {
    let q: ItemsQuery = query(&uri)?;
    if q.q
        .as_deref()
        .is_some_and(|t| t.chars().count() > MAX_QUERY_CHARS)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid",
            format!("q is at most {MAX_QUERY_CHARS} characters"),
        ));
    }
    if q.sort.as_ref().is_some_and(|t| t.len() > MAX_SORT_BYTES) {
        return Err(invalid_sort(format!(
            "sort is at most {MAX_SORT_BYTES} bytes"
        )));
    }
    if q.filter
        .as_ref()
        .is_some_and(|t| t.len() > MAX_FILTER_BYTES)
    {
        return Err(invalid_filter(format!(
            "filter is at most {MAX_FILTER_BYTES} bytes"
        )));
    }
    if q.parent
        .as_ref()
        .is_some_and(|t| t.len() > MAX_PARENT_BYTES)
    {
        return Err(invalid_filter(format!(
            "parent is at most {MAX_PARENT_BYTES} bytes"
        )));
    }
    let filter = q
        .filter
        .as_deref()
        .map(serde_json::from_str::<serde_json::Value>)
        .transpose()
        .map_err(|_| invalid_filter("filter is not JSON"))?;
    let limit = q
        .limit
        .unwrap_or(DEFAULT_ITEMS_LIMIT)
        .clamp(1, MAX_ITEMS_LIMIT);
    let req = ItemsRequest {
        limit,
        after: q.after,
        q: q.q.filter(|t| !t.is_empty()),
        sort: q.sort,
        filter,
        parent: q.parent,
    };
    let page = s.plugins.items(&id, &kind, req).await?;
    Ok(Json(page))
}

/// The answer to a links query that does not read.
pub(super) const LINKS_QUERY: &str = "the query must be item=<record id>";

/// `GET /v1/plugins/{id}/resources/{kind}/links?item=`: the open agents and
/// intents of this daemon the stored record links to.
pub(super) async fn record_links_route(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
    uri: Uri,
) -> Result<Json<RecordLinks>, ApiError> {
    let q: RecordLinksQuery = axum::extract::Query::try_from_uri(&uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(LINKS_QUERY))?;
    let item = match_param(q.item, "item", crate::record_intent::MAX_RECORD_ID_BYTES)?;
    let keys = s.plugins.link_keys(&id, &kind, &item).await?;
    let record = RecordRef {
        plugin_id: id,
        resource: kind,
        id: item,
    };
    let links = crate::record_links::links(&s.store, &record, &keys)
        .await
        .map_err(|e| ApiError::from(ManagerError::Store(e)))?;
    Ok(Json(links))
}

pub(super) async fn plugin_values(
    State(s): State<AppState>,
    ApiPath((id, kind)): ApiPath<(String, String)>,
    uri: Uri,
) -> Result<Json<ValuesPage>, ApiError> {
    let q: ValuesQuery = query(&uri)?;
    let (values, more) = s.plugins.values(&id, &kind, &q.field).await?;
    Ok(Json(ValuesPage { values, more }))
}
