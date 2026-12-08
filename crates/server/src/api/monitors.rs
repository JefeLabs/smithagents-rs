use super::*;

use chrono::Utc;
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, AlertState, Monitor, Mute, NewMonitor, ShapeRecords};
use smithagents_plugin_protocol::SortDir;

use crate::monitors::{records_by_shape, MonitorError, ShapeError, ShapeSort, MAX_RECORDS_LIMIT};
use crate::store::AlertsQuery;

// ------------------------------------------------- monitors, alerts, records
//
// Every call that changes a monitor or an alert runs detached: a client that
// gives up must not end a create or a mute midway. These handlers log only
// fixed lines (a store failure); the service's lines name a monitor's id and
// kind. No refusal
// quotes a value, an id or a body the client sent: a body that is not a
// monitor is answered with one fixed sentence, never the parser's.

/// The most a monitor's body is: a monitor is a label, a target and a filter.
pub(super) const MAX_MONITOR_BODY_BYTES: usize = 16 * 1024;
/// The most characters of a filter in `GET /v1/records`.
const MAX_RECORDS_FILTER_BYTES: usize = MAX_FILTER_BYTES;
/// The most alerts one listing answers.
const MAX_ALERTS_LIMIT: u32 = 500;
/// How many alerts a listing answers when it names no `limit`.
const DEFAULT_ALERTS_LIMIT: u32 = 100;
/// How many records `GET /v1/records` answers when it names no `limit`.
const DEFAULT_RECORDS_LIMIT: u32 = 50;

const NOT_JSON: &str = "the body is not JSON";
const NOT_A_MONITOR: &str = "the body is not a monitor: it has a key a monitor does not take, \
                             or lacks or mistypes one it needs";
const NOT_A_MUTE: &str = r#"the body must be {} or {"until": "<a time in RFC 3339>"}"#;
const SHAPE_REQUIRED: &str = "shape is required";
const FILTER_NOT_JSON: &str = "the filter is not valid JSON";
const FILTER_TOO_LONG: &str = "the filter is longer than 4096 bytes";
const BAD_SORT: &str = "sort is title, title:desc, updated_at or updated_at:desc";
/// What a stored row that cannot be read is answered with.
const UNREADABLE_ROW: &str = "a stored monitor or alert cannot be read";

impl From<MonitorError> for ApiError {
    /// The service's own sentences, which quote nothing a client sent. A
    /// failure of the store is answered with a fixed sentence: the store's
    /// own text can hold a row's text, so it is neither answered nor logged.
    fn from(e: MonitorError) -> Self {
        use StatusCode as S;
        let status = match &e {
            MonitorError::Invalid(_) | MonitorError::InvalidMute => S::BAD_REQUEST,
            MonitorError::NotFound | MonitorError::AlertNotFound => S::NOT_FOUND,
            MonitorError::NotEditable | MonitorError::TooMany => S::CONFLICT,
            MonitorError::Store(_) => S::INTERNAL_SERVER_ERROR,
        };
        match e {
            MonitorError::Store(e @ StoreError::Corrupt(_)) => {
                tracing::error!(
                    reason = %e.class(),
                    "a request found a stored monitor or alert it cannot read"
                );
                Self::new(status, "internal", UNREADABLE_ROW)
            }
            MonitorError::Store(e) => {
                tracing::error!(reason = %e.class(), "a monitor request failed in the store");
                Self::new(status, "internal", "internal error")
            }
            other => Self::new(status, other.code(), other.message()),
        }
    }
}

impl From<ShapeError> for ApiError {
    /// A shape or a filter the daemon cannot read is the client's; the
    /// store's failure is the daemon's, answered as a monitor's is.
    fn from(e: ShapeError) -> Self {
        match e {
            ShapeError::UnknownShape => {
                Self::new(StatusCode::BAD_REQUEST, "invalid_shape", "no such shape")
            }
            ShapeError::BadFilter(sentence) => Self::new(
                StatusCode::BAD_REQUEST,
                "invalid_filter",
                clean_message(&sentence),
            ),
            ShapeError::Store(e) => MonitorError::Store(e).into(),
        }
    }
}

/// The service, or `503 monitors_unavailable` for a daemon that does not
/// run monitors.
pub(super) fn monitor_service(s: &AppState) -> Result<MonitorService, ApiError> {
    s.monitors.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "monitors_unavailable",
            "this daemon does not run monitors",
        )
    })
}

/// A body read as JSON, then as `T`; each failure is a fixed sentence.
fn read_body<T: DeserializeOwned>(
    body: &Bytes,
    wrong: impl FnOnce() -> ApiError,
) -> Result<T, ApiError> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "bad_request", NOT_JSON))?;
    serde_json::from_value(value).map_err(|_| wrong())
}

fn monitor_body(body: &Bytes) -> Result<NewMonitor, ApiError> {
    read_body(body, || {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_monitor", NOT_A_MONITOR)
    })
}

/// The end of a mute: none is for ever. An empty body reads as `{}`; a body
/// that is there and is not a mute is refused.
fn mute_body(body: &Bytes) -> Result<Option<chrono::DateTime<Utc>>, ApiError> {
    if body.is_empty() {
        return Ok(None);
    }
    let Mute { until } = read_body(body, || {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_mute", NOT_A_MUTE)
    })?;
    Ok(until)
}

/// The query's pairs, each decoded. A value is at most 4 KiB, except the
/// one of the key `long_ok` (the caller bounds it).
pub(super) fn query_pairs(uri: &Uri, long_ok: &str) -> Result<Vec<(String, String)>, ApiError> {
    let pairs: Vec<(String, String)> = axum::extract::Query::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(QUERY_UNREAD))?;
    if pairs
        .iter()
        .any(|(key, value)| key != long_ok && value.len() > MAX_RUNS_QUERY_VALUE_BYTES)
    {
        return Err(ApiError::bad_request(
            "a value of the query is longer than 4 KiB",
        ));
    }
    Ok(pairs)
}

/// `value` into `slot`, which must not have been filled before.
pub(super) fn once<T>(slot: &mut Option<T>, value: T) -> Result<(), ApiError> {
    if slot.is_some() {
        return Err(ApiError::bad_request(QUERY_KEY_TWICE));
    }
    *slot = Some(value);
    Ok(())
}

fn alert_id(raw: &str) -> Result<AlertId, ApiError> {
    path_id(raw, "alert")
}

// ---------------------------------------------------------------- monitors

/// `GET /v1/monitors?plugin=`: a plugin's declared monitors, then a
/// person's.
pub(super) async fn list_monitors(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<Vec<Monitor>>, ApiError> {
    let monitors = monitor_service(&s)?;
    let mut plugin = None;
    for (key, value) in query_pairs(&uri, "")? {
        if key == "plugin" {
            once(&mut plugin, value)?;
        }
    }
    Ok(Json(monitors.list(plugin.as_deref()).await?))
}

/// `POST /v1/monitors`: makes a person's monitor, on and evaluated.
pub(super) async fn create_monitor(
    State(s): State<AppState>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Monitor>), ApiError> {
    let monitors = monitor_service(&s)?;
    let new = monitor_body(&body)?;
    let made = detached(&s.tasks, async move { monitors.create(new).await }).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// `GET /v1/monitors/{id}`: a plugin's (`github:review-waiting`) or a
/// person's (a UUID).
pub(super) async fn get_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Monitor>, ApiError> {
    Ok(Json(monitor_service(&s)?.get(&id).await?))
}

/// `PUT /v1/monitors/{id}`: replaces a person's monitor.
pub(super) async fn update_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Monitor>, ApiError> {
    let monitors = monitor_service(&s)?;
    let new = monitor_body(&body)?;
    let made = detached(&s.tasks, async move { monitors.update(&id, new).await }).await?;
    Ok(Json(made))
}

/// `DELETE /v1/monitors/{id}`: removes a person's monitor with its alerts.
pub(super) async fn delete_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let monitors = monitor_service(&s)?;
    detached(&s.tasks, async move { monitors.delete(&id).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/monitors/{id}/enable`.
pub(super) async fn enable_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Monitor>, ApiError> {
    set_enabled(&s, id, true).await
}

/// `POST /v1/monitors/{id}/disable`.
pub(super) async fn disable_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Monitor>, ApiError> {
    set_enabled(&s, id, false).await
}

async fn set_enabled(s: &AppState, id: String, enabled: bool) -> Result<Json<Monitor>, ApiError> {
    let monitors = monitor_service(s)?;
    let monitor = detached(
        &s.tasks,
        async move { monitors.set_enabled(&id, enabled).await },
    )
    .await?;
    Ok(Json(monitor))
}

/// `POST /v1/monitors/{id}/mute` with `{"until": "<time>"}`, or `{}` for
/// ever.
pub(super) async fn mute_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Monitor>, ApiError> {
    let monitors = monitor_service(&s)?;
    let until = mute_body(&body)?;
    let monitor = detached(&s.tasks, async move { monitors.mute(&id, until).await }).await?;
    Ok(Json(monitor))
}

/// `POST /v1/monitors/{id}/unmute`: it takes no body.
pub(super) async fn unmute_monitor(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Monitor>, ApiError> {
    let monitors = monitor_service(&s)?;
    let monitor = detached(&s.tasks, async move { monitors.unmute(&id).await }).await?;
    Ok(Json(monitor))
}

// ------------------------------------------------------------------ alerts

/// What `GET /v1/alerts` asks for.
struct AlertParams {
    state: Option<AlertState>,
    monitor: Option<String>,
    before: Option<AlertId>,
    limit: u32,
}

/// The alerts' listing query: `state` (`open`, the default, `recovered` or
/// `all`), `monitor`, `before` (an alert id) and `limit` (1 to 500, 100 by
/// default), each at most once; a key it does not know is passed over.
fn alert_params(uri: &Uri) -> Result<AlertParams, ApiError> {
    let (mut state, mut monitor, mut before, mut limit) = (None, None, None, None);
    for (key, value) in query_pairs(uri, "")? {
        match key.as_str() {
            "state" => {
                let wanted = match value.as_str() {
                    "open" => Some(AlertState::Open),
                    "recovered" => Some(AlertState::Recovered),
                    "all" => None,
                    _ => return Err(ApiError::bad_request("unknown alert state")),
                };
                once(&mut state, wanted)?;
            }
            "monitor" => once(&mut monitor, value)?,
            "before" => once(&mut before, alert_id(&value)?)?,
            "limit" => once(&mut limit, whole_number(&value)?)?,
            _ => {}
        }
    }
    Ok(AlertParams {
        state: state.unwrap_or(Some(AlertState::Open)),
        monitor,
        before,
        limit: limit
            .unwrap_or(DEFAULT_ALERTS_LIMIT)
            .clamp(1, MAX_ALERTS_LIMIT),
    })
}

/// `GET /v1/alerts?state=open|recovered|all&monitor=&before=&limit=`:
/// newest first.
pub(super) async fn list_alerts(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<Vec<Alert>>, ApiError> {
    let monitors = monitor_service(&s)?;
    let params = alert_params(&uri)?;
    let query = AlertsQuery {
        state: params.state,
        monitor: params.monitor.as_deref(),
        // The service fills in the shown monitors when none is named.
        monitors: None,
        before: params.before,
        limit: params.limit,
    };
    Ok(Json(monitors.alerts(&query).await?))
}

/// `POST /v1/alerts/{id}/mute` with `{"until": "<time>"}`, or `{}` for ever.
pub(super) async fn mute_alert(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Alert>, ApiError> {
    let monitors = monitor_service(&s)?;
    let id = alert_id(&id)?;
    let until = mute_body(&body)?;
    let alert = detached(
        &s.tasks,
        async move { monitors.mute_alert(id, until).await },
    )
    .await?;
    Ok(Json(alert))
}

/// `POST /v1/alerts/{id}/unmute`: it takes no body.
pub(super) async fn unmute_alert(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Alert>, ApiError> {
    let monitors = monitor_service(&s)?;
    let id = alert_id(&id)?;
    let alert = detached(&s.tasks, async move { monitors.unmute_alert(id).await }).await?;
    Ok(Json(alert))
}

// ----------------------------------------------------------------- records

/// What `GET /v1/records` asks for.
struct RecordsParams {
    shape: String,
    filter: Option<serde_json::Value>,
    sort: ShapeSort,
    limit: u32,
}

/// `title`, `title:desc`, `updated_at` or `updated_at:desc`; no other.
fn shape_sort(value: &str) -> Result<ShapeSort, ApiError> {
    match value {
        "title" => Ok(ShapeSort::Title(SortDir::Asc)),
        "title:desc" => Ok(ShapeSort::Title(SortDir::Desc)),
        "updated_at" => Ok(ShapeSort::UpdatedAt(SortDir::Asc)),
        "updated_at:desc" => Ok(ShapeSort::UpdatedAt(SortDir::Desc)),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_sort",
            BAD_SORT,
        )),
    }
}

/// A filter as JSON, at most 4096 bytes.
fn records_filter(raw: &str) -> Result<serde_json::Value, ApiError> {
    let refused =
        |sentence: &'static str| ApiError::new(StatusCode::BAD_REQUEST, "invalid_filter", sentence);
    if raw.len() > MAX_RECORDS_FILTER_BYTES {
        return Err(refused(FILTER_TOO_LONG));
    }
    serde_json::from_str(raw).map_err(|_| refused(FILTER_NOT_JSON))
}

/// The records' query: `shape` (required), `filter` (JSON), `sort` and
/// `limit` (1 to 200, 50 by default), each at most once.
fn records_params(uri: &Uri) -> Result<RecordsParams, ApiError> {
    let (mut shape, mut filter, mut sort, mut limit) = (None, None, None, None);
    for (key, value) in query_pairs(uri, "filter")? {
        match key.as_str() {
            "shape" => once(&mut shape, value)?,
            "filter" => once(&mut filter, records_filter(&value)?)?,
            "sort" => once(&mut sort, shape_sort(&value)?)?,
            "limit" => once(&mut limit, whole_number(&value)?)?,
            _ => {}
        }
    }
    Ok(RecordsParams {
        shape: shape.ok_or_else(|| ApiError::bad_request(SHAPE_REQUIRED))?,
        filter,
        sort: sort.unwrap_or(ShapeSort::UpdatedAt(SortDir::Desc)),
        limit: limit
            .unwrap_or(DEFAULT_RECORDS_LIMIT)
            .clamp(1, MAX_RECORDS_LIMIT),
    })
}

/// `GET /v1/records?shape=&filter=&sort=&limit=`: the first records of a
/// shape over every resource of it, and what it left out. It needs no
/// monitor service: it reads the store and the manager.
pub(super) async fn records_by_shape_route(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<ShapeRecords>, ApiError> {
    let params = records_params(&uri)?;
    let (watched, _) = s.plugins.monitor_inputs();
    let answer = records_by_shape(
        &s.store,
        &watched,
        &params.shape,
        params.filter.as_ref(),
        params.sort,
        params.limit,
        Utc::now(),
    )
    .await?;
    Ok(Json(answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_failure_answers_a_fixed_sentence_whatever_the_store_said() {
        for e in [
            StoreError::Corrupt("secret-marker".to_owned()),
            StoreError::Io(std::io::Error::other("secret-marker")),
        ] {
            let corrupt = matches!(e, StoreError::Corrupt(_));
            let answer = ApiError::from(MonitorError::Store(e));
            assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(answer.code, "internal");
            assert_eq!(
                answer.message,
                if corrupt {
                    UNREADABLE_ROW
                } else {
                    "internal error"
                }
            );
        }
    }

    #[test]
    fn a_store_failure_has_a_fixed_class_never_its_text() {
        let classes = [
            (
                StoreError::Corrupt("secret-marker".to_owned()),
                "unreadable",
            ),
            (StoreError::Io(std::io::Error::other("secret-marker")), "io"),
            (StoreError::MonitorOverBound("message"), "over_bound"),
            (StoreError::AlertInconsistent, "inconsistent"),
            (StoreError::Sqlx(sqlx::Error::PoolTimedOut), "database"),
        ];
        for (e, class) in classes {
            assert_eq!(MonitorError::Store(e).reason(), class);
        }
        assert_eq!(MonitorError::NotFound.reason(), "monitor_not_found");
    }

    #[test]
    fn the_records_limit_is_held_to_1_to_200_and_is_50_by_default() {
        let limit = |query: &str| {
            let uri: Uri = format!("/v1/records?shape=ticket{query}")
                .parse()
                .unwrap_or_else(|e| panic!("a test uri did not parse: {e}"));
            records_params(&uri)
                .unwrap_or_else(|_| panic!("a test query was refused"))
                .limit
        };
        assert_eq!(limit("&limit=9999"), 200);
        assert_eq!(limit("&limit=99999999999999"), 200);
        assert_eq!(limit("&limit=0"), 1);
        assert_eq!(limit("&limit=7"), 7);
        assert_eq!(limit(""), 50);
    }
}
