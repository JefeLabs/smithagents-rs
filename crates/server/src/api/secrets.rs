use super::*;

// --------------------------------------------------------------- secrets

/// The refusal of a `PUT` body that is not a pointer the app may set. Fixed,
/// as [`CHECK_BODY`] is: a parser's message quotes what it did not expect,
/// and a person may paste a token into the wrong field.
pub(super) const POINTER_BODY: &str = r#"the body must be {"kind": "env", "name": ...} or {"kind": "provider", "provider": ..., "reference": ...}"#;
/// The refusal of a check's body that is not a [`CheckRequest`].
pub(super) const CHECK_BODY: &str =
    r#"the body must be {}, {"plugin_id": "<id>"} or {"agent_env": true}"#;

/// Runs nothing: the service reads `secrets.toml` when it changed.
pub(super) async fn get_secrets(State(s): State<AppState>) -> Json<SecretsOverview> {
    Json(s.secrets.overview().await)
}

/// Detached, as every route that changes something: a check runs the
/// commands secrets point to, and records what it found.
///
/// The body names one scope: `{}` is everything (every plugin's secrets and
/// every variable of `[agent_env]`), `{"plugin_id": "<id>"}` that plugin's
/// secrets, `{"agent_env": true}` the variables of `[agent_env]` alone.
/// `"agent_env": false` is the same as no `agent_env`. Any other body, a
/// `null` for either member and a body that names two scopes among them,
/// is refused with [`CHECK_BODY`].
pub(super) async fn check_secrets(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<SecretsOverview>, ApiError> {
    let refused = || ApiError::bad_request(CHECK_BODY);
    let value: serde_json::Value = json_object(&body).ok_or_else(refused)?;
    // serde reads `null` as an absent `plugin_id`, a check of everything:
    // none of the three forms. (A `null` `agent_env` is no `bool`, and is
    // refused below.)
    if value
        .get("plugin_id")
        .is_some_and(serde_json::Value::is_null)
    {
        return Err(refused());
    }
    let CheckRequest {
        plugin_id,
        agent_env,
    } = serde_json::from_value(value).map_err(|_| refused())?;
    let scope = match (plugin_id, agent_env) {
        (None, false) => CheckScope::All,
        (Some(id), false) => CheckScope::Plugin(id),
        (None, true) => CheckScope::AgentEnv,
        (Some(_), true) => return Err(refused()),
    };
    let secrets = s.secrets;
    detached(&s.tasks, async move { secrets.check(scope).await })
        .await
        .map(Json)
}

pub(super) async fn put_plugin_secret(
    State(s): State<AppState>,
    ApiPath((plugin_id, key)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<SecretStatus>, ApiError> {
    let pointer = pointer_body(&body)?;
    let secrets = s.secrets;
    detached(&s.tasks, async move {
        secrets.set_pointer(&plugin_id, &key, &pointer).await
    })
    .await
    .map(Json)
}

pub(super) async fn delete_plugin_secret(
    State(s): State<AppState>,
    ApiPath((plugin_id, key)): ApiPath<(String, String)>,
) -> Result<Json<SecretStatus>, ApiError> {
    let secrets = s.secrets;
    detached(&s.tasks, async move {
        secrets.remove_pointer(&plugin_id, &key).await
    })
    .await
    .map(Json)
}

/// Adds the variable `name` of `[agent_env]`, or points it elsewhere, and
/// answers its status after one resolution. The body is read as a plugin
/// secret's `PUT` reads it, first; then the service checks the name, the
/// pointer's rules, the provider and the room for a new name, and writes
/// nothing when one fails (see [`SecretsService::set_variable`]).
///
/// The answer is for the pointer this route wrote: should the owner edit
/// that entry by hand in the same instant, the answer still describes what
/// the route wrote, and the overview shows the owner's entry as
/// `unchecked`. A refusal says the rule the name breaks, never the name.
/// Neither route of a variable logs its name, refused or not: it is a key of
/// `secrets.toml`, or the caller's own text, either of which could be a
/// pasted token.
pub(super) async fn put_agent_variable(
    State(s): State<AppState>,
    ApiPath(name): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<AgentVariable>, ApiError> {
    let pointer = pointer_body(&body)?;
    let secrets = s.secrets;
    detached(&s.tasks, async move {
        secrets.set_variable(&name, &pointer).await
    })
    .await
    .map(Json)
}

/// Removes the variable `name` of `[agent_env]`, and answers 204 with
/// nothing; `variable_not_found` when there is none of that name, which
/// is also the answer for a name no variable can have.
pub(super) async fn delete_agent_variable(
    State(s): State<AppState>,
    ApiPath(name): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let secrets = s.secrets;
    detached(
        &s.tasks,
        async move { secrets.remove_variable(&name).await },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The pointer a `PUT` body names. A command pointer, which is written in the
/// file by hand, gets its own sentence; anything else that is not a
/// [`PointerInput`] is refused with [`POINTER_BODY`].
pub(super) fn pointer_body(body: &Bytes) -> Result<PointerInput, ApiError> {
    let refused = || ApiError::bad_request(POINTER_BODY);
    let value: serde_json::Value = json_object(body).ok_or_else(refused)?;
    if value.get("kind").and_then(serde_json::Value::as_str) == Some("command") {
        return Err(SecretsError::InvalidPointer(COMMAND_BY_HAND).into());
    }
    serde_json::from_value(value).map_err(|_| refused())
}

/// `body` as a `T`, when it is a JSON object that is one. Only an object:
/// serde also reads a struct, or an enum tagged inside, from a list of its
/// values (`["env", "NAME"]`), a form no route documents. The parser's
/// message is dropped, since it can quote what it read.
pub(super) fn json_object<T: DeserializeOwned>(body: &Bytes) -> Option<T> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value).ok()
}
