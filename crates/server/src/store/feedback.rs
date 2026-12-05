//! Feedback submission persistence.

use chrono::{DateTime, Utc};
use smithagents_core::feedback::{FeedbackRequest, SubmissionId};
use smithagents_core::ids::{IntentId, RepoId};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::{corrupt, parse_id, parse_ts, ts, Store, StoreError};

/// One feedback submission: the request as sent and how far it got.
#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    pub id: SubmissionId,
    pub repo_id: RepoId,
    pub request: FeedbackRequest,
    pub title: String,
    pub branch: String,
    pub commit: String,
    pub folder: String,
    pub pushed: bool,
    pub intent_id: Option<IntentId>,
    pub issue_url: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn submission_from_row(r: &SqliteRow) -> Result<Submission, StoreError> {
    Ok(Submission {
        id: parse_id(r.try_get("id")?)?,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        request: serde_json::from_str(r.try_get("request_json")?).map_err(corrupt)?,
        title: r.try_get("title")?,
        branch: r.try_get("branch")?,
        commit: r.try_get("commit_sha")?,
        folder: r.try_get("folder")?,
        pushed: r.try_get("pushed")?,
        intent_id: r
            .try_get::<Option<String>, _>("intent_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        issue_url: r.try_get("issue_url")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
    })
}

impl Store {
    /// Stores a new submission. A second insert of an id is a
    /// `StoreError::Conflict`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if `s.id` already exists, or
    /// [`StoreError::Corrupt`] / [`StoreError::Sqlx`] on failure.
    pub async fn insert_submission(&self, s: &Submission) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO feedback_submissions (id, repo_id, request_json, title, branch, \
             commit_sha, folder, pushed, intent_id, issue_url, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(s.id.to_string())
        .bind(s.repo_id.to_string())
        .bind(serde_json::to_string(&s.request).map_err(corrupt)?)
        .bind(&s.title)
        .bind(&s.branch)
        .bind(&s.commit)
        .bind(&s.folder)
        .bind(s.pushed)
        .bind(s.intent_id.map(|i| i.to_string()))
        .bind(s.issue_url.as_deref())
        .bind(ts(s.created_at))
        .bind(ts(s.updated_at))
        .execute(self.state.writer())
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                StoreError::Conflict("this submission already exists".into())
            }
            e => e.into(),
        })?;
        Ok(())
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn get_submission(&self, id: SubmissionId) -> Result<Option<Submission>, StoreError> {
        let row = sqlx::query("SELECT * FROM feedback_submissions WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.state.reader())
            .await?;
        row.as_ref().map(submission_from_row).transpose()
    }

    /// Updates `pushed`, `intent_id`, `issue_url` and `updated_at`; the rest
    /// of a submission is fixed when it is inserted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn save_submission(&self, s: &Submission) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE feedback_submissions SET pushed = ?, intent_id = ?, issue_url = ?, \
             updated_at = ? WHERE id = ?",
        )
        .bind(s.pushed)
        .bind(s.intent_id.map(|i| i.to_string()))
        .bind(s.issue_url.as_deref())
        .bind(ts(s.updated_at))
        .bind(s.id.to_string())
        .execute(self.state.writer())
        .await?;
        Ok(())
    }
}
