use super::*;

use smithagents_core::sandbox::{SandboxRecord, SandboxRecordRow};

// ------------------------------------------------------- sandbox records
//
// What a sandbox tool kept of each turn of a sandboxed agent. These handlers
// log nothing, and no refusal quotes a value or an id the client sent.

/// The most records one listing answers.
const MAX_RECORDS_PAGE: u32 = 100;
/// How many records a listing answers when it names no `limit`.
const DEFAULT_RECORDS_PAGE: u32 = 100;
/// The refusal of a record number that is not a whole number from 1 up.
const RECORD_NOT_A_NUMBER: &str = "a record's number is a whole number from 1 up";

/// A record's number: digits only, from 1 up. A number beyond what the store
/// holds reads as the largest, which names no record.
fn record_id(value: &str) -> Result<i64, ApiError> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad_request(RECORD_NOT_A_NUMBER));
    }
    match value.parse::<i64>() {
        Ok(0) => Err(ApiError::bad_request(RECORD_NOT_A_NUMBER)),
        Ok(id) => Ok(id),
        // Digits alone fail to parse only when they are too many.
        Err(_) => Ok(i64::MAX),
    }
}

/// The listing's query: `before` (a record's number) and `limit` (1 to 100,
/// 100 by default), each at most once; a key it does not know is passed over.
fn page_params(uri: &Uri) -> Result<(Option<i64>, u32), ApiError> {
    let (mut before, mut limit) = (None, None);
    for (key, value) in query_pairs(uri, "")? {
        match key.as_str() {
            "before" => once(&mut before, record_id(&value)?)?,
            "limit" => once(&mut limit, whole_number(&value)?)?,
            _ => {}
        }
    }
    let limit = limit
        .unwrap_or(DEFAULT_RECORDS_PAGE)
        .clamp(1, MAX_RECORDS_PAGE);
    Ok((before, limit))
}

/// `GET /v1/agents/{id}/sandbox-records?before=&limit=`: the records a
/// sandbox tool kept of the agent's turns, newest first, without their
/// entries.
pub(super) async fn list_sandbox_records(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<Vec<SandboxRecordRow>>, ApiError> {
    let id = agent_id(&id)?;
    let (before, limit) = page_params(&uri)?;
    s.store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    Ok(Json(s.store.sandbox_records(id, before, limit).await?))
}

/// `GET /v1/agents/{id}/sandbox-records/{record}`: one record whole. A record
/// of another agent, or none, is a 404.
pub(super) async fn get_sandbox_record(
    State(s): State<AppState>,
    ApiPath((id, record)): ApiPath<(String, String)>,
) -> Result<Json<SandboxRecord>, ApiError> {
    let id = agent_id(&id)?;
    let record = record_id(&record)?;
    s.store
        .get_agent(id)
        .await?
        .ok_or(ServiceError::AgentNotFound)?;
    match s.store.sandbox_record(id, record).await? {
        Some(found) => Ok(Json(found)),
        None => Err(not_found().await),
    }
}
