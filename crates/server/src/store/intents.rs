//! Intent and intent-version persistence, projections, and keyset pagination.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, Utc};
use smithagents_core::ids::{IntentId, RepoId};
use smithagents_core::intent::{Intent, IntentFilter, IntentOrigin, IntentVersion};
use smithagents_core::plugin::RecordRef;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

use super::{
    corrupt, enum_from_str, enum_to_str, opt_ts, parse_id, parse_ts, ts, Store, StoreError,
};

/// How many intents with an unreadable origin a store remembers having
/// warned about.
const MAX_WARNED_ORIGINS: usize = 1024;

/// The intents whose stored origin could not be read and was warned about,
/// shared by a store's clones, so each is warned about once while the store
/// is open rather than at every read. It holds at most
/// [`MAX_WARNED_ORIGINS`]: past that, an intent it does not hold is warned
/// about at each read, so no unreadable origin goes unreported.
#[derive(Clone, Default)]
pub(super) struct UnreadableOrigins(Arc<Mutex<HashSet<IntentId>>>);

impl UnreadableOrigins {
    /// Whether to warn about intent `id` now: at its first unreadable read,
    /// and at every one while the set is full and does not hold it.
    fn first_sight(&self, id: IntentId) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(&id) {
            return false;
        }
        if seen.len() < MAX_WARNED_ORIGINS {
            seen.insert(id);
        }
        true
    }
}

fn intent_from_row(r: &SqliteRow, warned: &UnreadableOrigins) -> Result<Intent, StoreError> {
    let id = parse_id(r.try_get("id")?)?;
    Ok(Intent {
        id,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        slug: r.try_get("slug")?,
        state: enum_from_str(r.try_get("state")?)?,
        phase: serde_json::from_str(r.try_get("phase_json")?).map_err(corrupt)?,
        seed: serde_json::from_str(r.try_get("seed_json")?).map_err(corrupt)?,
        content: serde_json::from_str(r.try_get("content_json")?).map_err(corrupt)?,
        agent_id: r
            .try_get::<Option<String>, _>("agent_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
        queued_at: opt_ts(r, "queued_at")?,
        sent_at: opt_ts(r, "sent_at")?,
        resolved_at: opt_ts(r, "resolved_at")?,
        last_start_error: r.try_get("last_start_error")?,
        base_branch: r.try_get("base_branch")?,
        origin: origin_from_column(id, r.try_get("origin_json")?, warned),
        program: r
            .try_get::<Option<String>, _>("program")?
            .as_deref()
            .map(enum_from_str)
            .transpose()?,
    })
}

/// `intents.program`: the program's wire word, `NULL` for the default program.
fn program_column(intent: &Intent) -> Result<Option<String>, StoreError> {
    intent.program.as_ref().map(enum_to_str).transpose()
}

/// `intents.origin_json`: the JSON of `IntentOrigin`, `NULL` for none. A
/// value that is not one (edited by hand, cut short, or of a kind a later
/// build added) reads as no origin, so that one unreadable column neither
/// hides the intent nor stops the daemon's start. The row keeps the value:
/// a save never replaces a stored origin with none ([`update_intent`]). The
/// warning names the intent and never the value, once per intent while the
/// store is open ([`UnreadableOrigins`]).
fn origin_from_column(
    id: IntentId,
    stored: Option<String>,
    warned: &UnreadableOrigins,
) -> Option<IntentOrigin> {
    match serde_json::from_str(&stored?) {
        Ok(origin) => Some(origin),
        Err(e) => {
            if warned.first_sight(id) {
                tracing::warn!(intent_id = %id, category = ?e.classify(), "the stored origin of an intent cannot be read, so it reads as none");
            }
            None
        }
    }
}

pub(super) fn version_from_row(r: &SqliteRow) -> Result<IntentVersion, StoreError> {
    Ok(IntentVersion {
        intent_id: parse_id(r.try_get("intent_id")?)?,
        version: u32::try_from(r.try_get::<i64, _>("version")?).map_err(corrupt)?,
        author: enum_from_str(r.try_get("author")?)?,
        content: serde_json::from_str(r.try_get("content_json")?).map_err(corrupt)?,
        at: parse_ts(r.try_get("at")?)?,
    })
}

pub(super) fn origin_json(intent: &Intent) -> Result<Option<String>, StoreError> {
    intent
        .origin
        .as_ref()
        .map(|o| serde_json::to_string(o).map_err(corrupt))
        .transpose()
}

fn map_intent_conflict(e: sqlx::Error) -> StoreError {
    match e {
        sqlx::Error::Database(d)
            if d.is_unique_violation()
                && d.message().contains("intents.repo_id")
                && d.message().contains("intents.slug") =>
        {
            StoreError::Conflict("an intent with this slug already exists in the repo".into())
        }
        e => e.into(),
    }
}

async fn insert_version(
    tx: &mut SqliteConnection,
    v: &IntentVersion,
    number: i64,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO intent_versions (intent_id, version, author, content_json, at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(v.intent_id.to_string())
    .bind(number)
    .bind(enum_to_str(&v.author)?)
    .bind(serde_json::to_string(&v.content).map_err(corrupt)?)
    .bind(ts(v.at))
    .execute(tx)
    .await?;
    Ok(())
}

async fn next_version(tx: &mut SqliteConnection, intent_id: IntentId) -> Result<i64, StoreError> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM intent_versions WHERE intent_id = ?",
    )
    .bind(intent_id.to_string())
    .fetch_one(tx)
    .await?)
}

/// Full row update, except that an intent without an origin keeps whatever
/// origin the row holds: one is there only when this build could not read
/// it ([`origin_from_column`]), since nothing clears an origin once stored.
async fn update_intent(conn: &mut SqliteConnection, intent: &Intent) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE intents SET repo_id = ?, slug = ?, state = ?, phase_json = ?, \
         seed_json = ?, content_json = ?, agent_id = ?, created_at = ?, updated_at = ?, \
         queued_at = ?, sent_at = ?, resolved_at = ?, last_start_error = ?, \
         base_branch = ?, origin_json = COALESCE(?, origin_json), program = ? WHERE id = ?",
    )
    .bind(intent.repo_id.to_string())
    .bind(&intent.slug)
    .bind(enum_to_str(&intent.state)?)
    .bind(serde_json::to_string(&intent.phase).map_err(corrupt)?)
    .bind(serde_json::to_string(&intent.seed).map_err(corrupt)?)
    .bind(serde_json::to_string(&intent.content).map_err(corrupt)?)
    .bind(intent.agent_id.map(|a| a.to_string()))
    .bind(ts(intent.created_at))
    .bind(ts(intent.updated_at))
    .bind(intent.queued_at.map(ts))
    .bind(intent.sent_at.map(ts))
    .bind(intent.resolved_at.map(ts))
    .bind(intent.last_start_error.as_deref())
    .bind(intent.base_branch.as_deref())
    .bind(origin_json(intent)?)
    .bind(program_column(intent)?)
    .bind(intent.id.to_string())
    .execute(conn)
    .await
    .map_err(map_intent_conflict)?;
    Ok(())
}

impl Store {
    /// Inserts the intent and its first version in one transaction. A
    /// duplicate `(repo_id, slug)` is a `StoreError::Conflict`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] on duplicate `(repo_id, slug)`, or
    /// [`StoreError::Corrupt`] / [`StoreError::Sqlx`] on failure.
    pub async fn insert_intent(
        &self,
        intent: &Intent,
        first_version: &IntentVersion,
    ) -> Result<(), StoreError> {
        let mut tx = self.state.begin_write().await?;
        sqlx::query(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
             content_json, agent_id, created_at, updated_at, queued_at, sent_at, \
             resolved_at, last_start_error, base_branch, origin_json, program) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(intent.id.to_string())
        .bind(intent.repo_id.to_string())
        .bind(&intent.slug)
        .bind(enum_to_str(&intent.state)?)
        .bind(serde_json::to_string(&intent.phase).map_err(corrupt)?)
        .bind(serde_json::to_string(&intent.seed).map_err(corrupt)?)
        .bind(serde_json::to_string(&intent.content).map_err(corrupt)?)
        .bind(intent.agent_id.map(|a| a.to_string()))
        .bind(ts(intent.created_at))
        .bind(ts(intent.updated_at))
        .bind(intent.queued_at.map(ts))
        .bind(intent.sent_at.map(ts))
        .bind(intent.resolved_at.map(ts))
        .bind(intent.last_start_error.as_deref())
        .bind(intent.base_branch.as_deref())
        .bind(origin_json(intent)?)
        .bind(program_column(intent)?)
        .execute(&mut *tx)
        .await
        .map_err(map_intent_conflict)?;
        insert_version(&mut tx, first_version, i64::from(first_version.version)).await?;
        tx.commit().await?;
        Ok(())
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn get_intent(&self, id: IntentId) -> Result<Option<Intent>, StoreError> {
        let row = sqlx::query("SELECT * FROM intents WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.state.reader())
            .await?;
        row.as_ref()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .transpose()
    }

    /// Newest `updated_at` first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn list_intents(&self, filter: IntentFilter) -> Result<Vec<Intent>, StoreError> {
        let state = filter.state.as_ref().map(enum_to_str).transpose()?;
        let repo_id = filter.repo_id.map(|r| r.to_string());
        let rows = match (state, repo_id) {
            (None, None) => {
                sqlx::query("SELECT * FROM intents ORDER BY updated_at DESC, id")
                    .fetch_all(self.state.reader())
                    .await?
            }
            (Some(state), None) => {
                sqlx::query("SELECT * FROM intents WHERE state = ? ORDER BY updated_at DESC, id")
                    .bind(state)
                    .fetch_all(self.state.reader())
                    .await?
            }
            (None, Some(repo_id)) => {
                sqlx::query("SELECT * FROM intents WHERE repo_id = ? ORDER BY updated_at DESC, id")
                    .bind(repo_id)
                    .fetch_all(self.state.reader())
                    .await?
            }
            (Some(state), Some(repo_id)) => {
                sqlx::query(
                    "SELECT * FROM intents WHERE repo_id = ? AND state = ? \
                     ORDER BY updated_at DESC, id",
                )
                .bind(repo_id)
                .bind(state)
                .fetch_all(self.state.reader())
                .await?
            }
        };
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    /// Keyset-paginated listing of intents ordered by `(updated_at DESC, id)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn list_intents_page(
        &self,
        filter: IntentFilter,
        after: Option<(DateTime<Utc>, IntentId)>,
        limit: u32,
    ) -> Result<Vec<Intent>, StoreError> {
        let state = filter.state.as_ref().map(enum_to_str).transpose()?;
        let repo_id = filter.repo_id.map(|r| r.to_string());
        let cursor = after.map(|(updated_at, id)| (ts(updated_at), id.to_string()));
        let limit = i64::from(limit);
        let rows =
            match (state, repo_id, cursor) {
                (None, None, None) => {
                    sqlx::query("SELECT * FROM intents ORDER BY updated_at DESC, id LIMIT ?")
                        .bind(limit)
                        .fetch_all(self.state.reader())
                        .await?
                }
                (Some(state), None, None) => sqlx::query(
                    "SELECT * FROM intents WHERE state = ? ORDER BY updated_at DESC, id LIMIT ?",
                )
                .bind(state)
                .bind(limit)
                .fetch_all(self.state.reader())
                .await?,
                (None, Some(repo_id), None) => sqlx::query(
                    "SELECT * FROM intents WHERE repo_id = ? ORDER BY updated_at DESC, id LIMIT ?",
                )
                .bind(repo_id)
                .bind(limit)
                .fetch_all(self.state.reader())
                .await?,
                (Some(state), Some(repo_id), None) => {
                    sqlx::query(
                        "SELECT * FROM intents WHERE repo_id = ? AND state = ? \
                     ORDER BY updated_at DESC, id LIMIT ?",
                    )
                    .bind(repo_id)
                    .bind(state)
                    .bind(limit)
                    .fetch_all(self.state.reader())
                    .await?
                }
                (None, None, Some((at, id))) => {
                    sqlx::query(
                        "SELECT * FROM intents WHERE updated_at <= ?1 \
                     AND (updated_at < ?1 OR id > ?2) \
                     ORDER BY updated_at DESC, id LIMIT ?3",
                    )
                    .bind(at)
                    .bind(id)
                    .bind(limit)
                    .fetch_all(self.state.reader())
                    .await?
                }
                (Some(state), None, Some((at, id))) => {
                    sqlx::query(
                        "SELECT * FROM intents WHERE state = ?1 AND updated_at <= ?2 \
                     AND (updated_at < ?2 OR id > ?3) \
                     ORDER BY updated_at DESC, id LIMIT ?4",
                    )
                    .bind(state)
                    .bind(at)
                    .bind(id)
                    .bind(limit)
                    .fetch_all(self.state.reader())
                    .await?
                }
                (None, Some(repo_id), Some((at, id))) => {
                    sqlx::query(
                        "SELECT * FROM intents WHERE repo_id = ?1 AND updated_at <= ?2 \
                     AND (updated_at < ?2 OR id > ?3) \
                     ORDER BY updated_at DESC, id LIMIT ?4",
                    )
                    .bind(repo_id)
                    .bind(at)
                    .bind(id)
                    .bind(limit)
                    .fetch_all(self.state.reader())
                    .await?
                }
                (Some(state), Some(repo_id), Some((at, id))) => {
                    sqlx::query(
                        "SELECT * FROM intents WHERE repo_id = ?1 AND state = ?2 \
                     AND updated_at <= ?3 AND (updated_at < ?3 OR id > ?4) \
                     ORDER BY updated_at DESC, id LIMIT ?5",
                    )
                    .bind(repo_id)
                    .bind(state)
                    .bind(at)
                    .bind(id)
                    .bind(limit)
                    .fetch_all(self.state.reader())
                    .await?
                }
            };
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    /// Full row update, except that a stored origin is kept when the intent
    /// has none; touches no timestamp itself.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] on duplicate `(repo_id, slug)`, or
    /// [`StoreError::Corrupt`] / [`StoreError::Sqlx`] on failure.
    pub async fn save_intent(&self, intent: &Intent) -> Result<(), StoreError> {
        let mut conn = self.state.writer().acquire().await?;
        update_intent(&mut conn, intent).await
    }

    /// Stores `v` under the next version number (max + 1, computed inside a
    /// `BEGIN IMMEDIATE` transaction so concurrent callers serialize) and
    /// returns that number. `v.version` is ignored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn append_version(&self, v: &IntentVersion) -> Result<u32, StoreError> {
        let mut tx = self.state.begin_write().await?;
        let next = next_version(&mut tx, v.intent_id).await?;
        insert_version(&mut tx, v, next).await?;
        tx.commit().await?;
        u32::try_from(next).map_err(corrupt)
    }

    /// [`Self::save_intent`] and [`Self::append_version`] in one
    /// transaction: both are stored or neither is. Returns the version number.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] on duplicate `(repo_id, slug)`, or
    /// [`StoreError::Corrupt`] / [`StoreError::Sqlx`] on failure.
    pub async fn save_intent_with_version(
        &self,
        intent: &Intent,
        v: &IntentVersion,
    ) -> Result<u32, StoreError> {
        let mut tx = self.state.begin_write().await?;
        update_intent(&mut tx, intent).await?;
        let next = next_version(&mut tx, v.intent_id).await?;
        insert_version(&mut tx, v, next).await?;
        tx.commit().await?;
        u32::try_from(next).map_err(corrupt)
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn list_versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, StoreError> {
        let rows =
            sqlx::query("SELECT * FROM intent_versions WHERE intent_id = ? ORDER BY version")
                .bind(id.to_string())
                .fetch_all(self.state.reader())
                .await?;
        rows.iter().map(version_from_row).collect()
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    pub async fn slug_exists(&self, repo_id: RepoId, slug: &str) -> Result<bool, StoreError> {
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM intents WHERE repo_id = ? AND slug = ?")
                .bind(repo_id.to_string())
                .bind(slug)
                .fetch_one(self.state.reader())
                .await?;
        Ok(n > 0)
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn intents_in_phase_polishing(&self) -> Result<Vec<Intent>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM intents WHERE json_extract(phase_json, '$.kind') = 'polishing' \
             ORDER BY created_at, id",
        )
        .fetch_all(self.state.reader())
        .await?;
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    /// `(id, pass)` of every intent currently in `Phase::Polishing`, ordered
    /// by `(created_at, id)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn polishing_intent_ids(&self) -> Result<Vec<(IntentId, u8)>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, CAST(json_extract(phase_json, '$.pass') AS INTEGER) AS pass \
             FROM intents WHERE json_extract(phase_json, '$.kind') = 'polishing' \
             ORDER BY created_at, id",
        )
        .fetch_all(self.state.reader())
        .await?;
        rows.iter()
            .map(|r| {
                let id: IntentId = parse_id(r.try_get("id")?)?;
                let pass: i64 = r
                    .try_get::<Option<i64>, _>("pass")?
                    .ok_or_else(|| corrupt("missing polishing pass"))?;
                let pass = u8::try_from(pass).map_err(corrupt)?;
                Ok((id, pass))
            })
            .collect()
    }

    /// Queued intents, oldest `queued_at` first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn queued_intents(&self) -> Result<Vec<Intent>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM intents INDEXED BY intents_queued \
             WHERE state = 'queued' ORDER BY queued_at, id",
        )
        .fetch_all(self.state.reader())
        .await?;
        rows.iter()
            .map(|r| intent_from_row(r, &self.unreadable_origins))
            .collect()
    }

    /// Ids of every `Resolved` intent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn resolved_intent_ids(&self) -> Result<HashSet<IntentId>, StoreError> {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM intents WHERE state = 'resolved'")
                .fetch_all(self.state.reader())
                .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    /// Returns whether `repo_id` has any non-resolved intent with a feedback
    /// origin.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn has_open_feedback_intent_in_repo(
        &self,
        repo_id: RepoId,
    ) -> Result<bool, StoreError> {
        let rows = sqlx::query(
            "SELECT id, origin_json FROM intents \
             WHERE repo_id = ? AND state != 'resolved' AND origin_json IS NOT NULL",
        )
        .bind(repo_id.to_string())
        .fetch_all(self.state.reader())
        .await?;
        for r in &rows {
            let id: IntentId = parse_id(r.try_get("id")?)?;
            let origin =
                origin_from_column(id, r.try_get("origin_json")?, &self.unreadable_origins);
            if matches!(origin, Some(IntentOrigin::Feedback(_))) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The ids of the intents made from `record` ([`IntentOrigin::Record`],
    /// in any state), newest first, at most `limit`. A row whose origin does
    /// not parse matches nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn intents_from_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<Vec<IntentId>, StoreError> {
        // `json_valid` guards the extraction, so a malformed row matches
        // nothing instead of failing the query.
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM intents WHERE origin_json IS NOT NULL AND \
             CASE WHEN json_valid(origin_json) THEN \
             json_extract(origin_json, '$.record.plugin_id') = ? AND \
             json_extract(origin_json, '$.record.resource') = ? AND \
             json_extract(origin_json, '$.record.id') = ? ELSE 0 END \
             ORDER BY created_at DESC, id DESC LIMIT ?",
        )
        .bind(&record.plugin_id)
        .bind(&record.resource)
        .bind(&record.id)
        .bind(i64::from(limit))
        .fetch_all(self.state.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use smithagents_core::feedback::FeedbackOrigin;
    use smithagents_core::intent::{IntentFilter, IntentOrigin, IntentState, Phase};

    use super::super::tests::{intent, repo, store_with_repo, version};
    use super::*;

    #[tokio::test]
    async fn intent_round_trips_with_first_version() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(i.clone()));
        assert!(store.get_intent(IntentId::new()).await.unwrap().is_none());
        let vs = store.list_versions(i.id).await.unwrap();
        assert_eq!(vs.len(), 1);
        assert_eq!(vs[0].version, 1);
        assert_eq!(vs[0].content, i.content);

        let mut j = i.clone();
        j.state = IntentState::Sent;
        j.phase = Phase::Review;
        j.last_start_error = None;
        j.sent_at = Some(Utc::now());
        store.save_intent(&j).await.unwrap();
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(j));
    }

    #[tokio::test]
    async fn duplicate_slug_is_conflict_and_rolls_back() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "same");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let dup = intent(r.id, "same");
        let err = store
            .insert_intent(&dup, &version(&dup, 1))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Conflict(_)), "got {err:?}");
        assert!(store.get_intent(dup.id).await.unwrap().is_none());
        assert!(store.slug_exists(r.id, "same").await.unwrap());
        assert!(!store.slug_exists(r.id, "other").await.unwrap());
        // Same slug in another repo is fine.
        let r2 = repo("/repos/j");
        store.insert_repo(&r2).await.unwrap();
        let ok = intent(r2.id, "same");
        store.insert_intent(&ok, &version(&ok, 1)).await.unwrap();
    }

    #[tokio::test]
    async fn concurrent_append_version_has_no_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sa.db")).await.unwrap();
        let r = repo("/repos/i");
        store.insert_repo(&r).await.unwrap();
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let handles: Vec<_> = (0..10)
            .map(|_| {
                let s = store.clone();
                let v = version(&i, 0);
                tokio::spawn(async move { s.append_version(&v).await })
            })
            .collect();
        let mut got = Vec::new();
        for h in handles {
            got.push(h.await.unwrap().unwrap());
        }
        got.sort_unstable();
        assert_eq!(got, (2..=11).collect::<Vec<u32>>());
        let vs = store.list_versions(i.id).await.unwrap();
        assert_eq!(
            vs.iter().map(|v| v.version).collect::<Vec<_>>(),
            (1..=11).collect::<Vec<u32>>()
        );
    }

    #[tokio::test]
    async fn append_version_numbers_sequentially() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        assert_eq!(store.append_version(&version(&i, 0)).await.unwrap(), 2);
        assert_eq!(store.append_version(&version(&i, 0)).await.unwrap(), 3);
    }

    #[tokio::test]
    async fn save_with_version_stores_both_or_neither() {
        let (store, r) = store_with_repo().await;
        let i = intent(r.id, "one");
        store.insert_intent(&i, &version(&i, 1)).await.unwrap();
        let mut sent = i.clone();
        sent.state = IntentState::Sent;
        sent.sent_at = Some(Utc::now());
        let n = store
            .save_intent_with_version(&sent, &version(&sent, 0))
            .await
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(sent.clone()));
        assert_eq!(store.list_versions(i.id).await.unwrap().len(), 2);

        // A failing save (slug taken) appends no version.
        let other = intent(r.id, "two");
        store
            .insert_intent(&other, &version(&other, 1))
            .await
            .unwrap();
        let mut clash = sent.clone();
        clash.slug = "two".into();
        let err = store
            .save_intent_with_version(&clash, &version(&clash, 0))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Conflict(_)), "got {err:?}");
        assert_eq!(store.get_intent(i.id).await.unwrap(), Some(sent));
        assert_eq!(store.list_versions(i.id).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn list_intents_filters_and_orders_by_update() {
        let (store, r) = store_with_repo().await;
        let r2 = repo("/repos/j");
        store.insert_repo(&r2).await.unwrap();
        let base = Utc::now();
        let mut made = Vec::new();
        for (n, (repo_id, state)) in [
            (r.id, IntentState::Draft),
            (r.id, IntentState::Queued),
            (r2.id, IntentState::Draft),
        ]
        .into_iter()
        .enumerate()
        {
            let mut i = intent(repo_id, &format!("s{n}"));
            i.state = state;
            i.updated_at = base + chrono::Duration::seconds(n as i64);
            store.insert_intent(&i, &version(&i, 1)).await.unwrap();
            made.push(i);
        }
        let all = store.list_intents(IntentFilter::default()).await.unwrap();
        let ids: Vec<_> = all.iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![made[2].id, made[1].id, made[0].id]);
        let drafts = store
            .list_intents(IntentFilter {
                state: Some(IntentState::Draft),
                repo_id: None,
            })
            .await
            .unwrap();
        assert_eq!(drafts.len(), 2);
        let both = store
            .list_intents(IntentFilter {
                state: Some(IntentState::Draft),
                repo_id: Some(r.id),
            })
            .await
            .unwrap();
        assert_eq!(
            both.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![made[0].id]
        );
    }

    #[tokio::test]
    async fn queued_polishing_and_resolved_queries() {
        let (store, r) = store_with_repo().await;
        let base = Utc::now();
        let mut ids = Vec::new();
        for (n, offset) in [30i64, 10, 20].into_iter().enumerate() {
            let mut i = intent(r.id, &format!("q{n}"));
            i.state = IntentState::Queued;
            i.phase = Phase::Review;
            i.queued_at = Some(base + chrono::Duration::seconds(offset));
            store.insert_intent(&i, &version(&i, 1)).await.unwrap();
            ids.push(i.id);
        }
        let mut polishing = intent(r.id, "p");
        polishing.phase = Phase::Polishing { pass: 2 };
        store
            .insert_intent(&polishing, &version(&polishing, 1))
            .await
            .unwrap();
        let mut resolved = intent(r.id, "res");
        resolved.state = IntentState::Resolved;
        resolved.phase = Phase::Review;
        store
            .insert_intent(&resolved, &version(&resolved, 1))
            .await
            .unwrap();

        let q = store.queued_intents().await.unwrap();
        assert_eq!(
            q.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![ids[1], ids[2], ids[0]]
        );
        let p = store.intents_in_phase_polishing().await.unwrap();
        assert_eq!(
            p.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![polishing.id]
        );
        assert_eq!(
            store.polishing_intent_ids().await.unwrap(),
            vec![(polishing.id, 2)]
        );
        assert_eq!(
            store.resolved_intent_ids().await.unwrap(),
            HashSet::from([resolved.id])
        );
    }

    #[tokio::test]
    async fn has_open_feedback_intent_in_repo_checks_origin_and_state() {
        let (store, r) = store_with_repo().await;
        assert!(!store.has_open_feedback_intent_in_repo(r.id).await.unwrap());

        // Record-origin intent does not count.
        let mut rec = intent(r.id, "rec");
        rec.origin = Some(IntentOrigin::Record(RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "1".into(),
        }));
        store.insert_intent(&rec, &version(&rec, 1)).await.unwrap();
        assert!(!store.has_open_feedback_intent_in_repo(r.id).await.unwrap());

        // Resolved feedback intent does not count.
        let mut fb = intent(r.id, "fb");
        fb.state = IntentState::Resolved;
        fb.origin = Some(IntentOrigin::Feedback(FeedbackOrigin {
            folder: "f".into(),
            branch: "b".into(),
            commit: "c".into(),
            idea: None,
        }));
        store.insert_intent(&fb, &version(&fb, 1)).await.unwrap();
        assert!(!store.has_open_feedback_intent_in_repo(r.id).await.unwrap());

        // Non-resolved feedback intent counts.
        fb.state = IntentState::Draft;
        store.save_intent(&fb).await.unwrap();
        assert!(store.has_open_feedback_intent_in_repo(r.id).await.unwrap());
    }

    #[tokio::test]
    async fn intents_made_from_a_record_are_found_newest_first() {
        let (store, r) = store_with_repo().await;
        let record = |id: &str| RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: id.into(),
        };
        let base = Utc::now();
        let mut made = Vec::new();
        for (n, origin) in [
            Some(IntentOrigin::Record(record("#7"))),
            Some(IntentOrigin::Record(record("#7"))),
            Some(IntentOrigin::Record(record("#8"))),
            Some(IntentOrigin::Feedback(FeedbackOrigin {
                folder: "f".into(),
                branch: "b".into(),
                commit: "c".into(),
                idea: None,
            })),
            None,
            Some(IntentOrigin::Record(record("#7"))),
            // Its origin is spoilt below.
            Some(IntentOrigin::Record(record("#7"))),
        ]
        .into_iter()
        .enumerate()
        {
            let mut i = intent(r.id, &format!("s{n}"));
            i.origin = origin;
            i.created_at = base + chrono::Duration::seconds(i64::try_from(n).unwrap_or(0));
            store.insert_intent(&i, &version(&i, 1)).await.unwrap();
            made.push(i);
        }
        sqlx::query("UPDATE intents SET origin_json = '{not json' WHERE id = ?")
            .bind(made[6].id.to_string())
            .execute(store.state.writer())
            .await
            .unwrap();

        let from = |id: &str, limit: u32| {
            let store = store.clone();
            let record = record(id);
            async move { store.intents_from_record(&record, limit).await.unwrap() }
        };
        assert_eq!(
            from("#7", 20).await,
            vec![made[5].id, made[1].id, made[0].id]
        );
        assert_eq!(from("#7", 2).await, vec![made[5].id, made[1].id]);
        assert_eq!(from("#8", 20).await, vec![made[2].id]);
        assert_eq!(from("#9", 20).await, Vec::<IntentId>::new());
    }

    #[test]
    fn an_unreadable_origin_is_warned_about_once_while_there_is_room() {
        let warned = UnreadableOrigins::default();
        let first = IntentId::new();
        assert!(warned.first_sight(first));
        assert!(!warned.first_sight(first));
        assert!(!warned.clone().first_sight(first), "the clones share it");
        for _ in 1..MAX_WARNED_ORIGINS {
            assert!(warned.first_sight(IntentId::new()));
        }
        // Full: one more is warned about at each read; those it holds, not.
        let past = IntentId::new();
        assert!(warned.first_sight(past));
        assert!(warned.first_sight(past));
        assert!(!warned.first_sight(first));
    }
}
