//! Repository persistence and plain-folder hold queries.

use std::collections::HashSet;
use std::path::Path;

use smithagents_core::agent::{Repo, SourceControl};
use smithagents_core::ids::RepoId;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::{corrupt, parse_id, parse_ts, ts, Store, StoreError};

fn repo_from_row(r: &SqliteRow) -> Result<Repo, StoreError> {
    Ok(Repo {
        id: parse_id(r.try_get("id")?)?,
        path: r.try_get::<String, _>("path")?.into(),
        source_control: r
            .try_get::<Option<String>, _>("source_control")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(corrupt)?,
        created_at: parse_ts(r.try_get("created_at")?)?,
    })
}

/// `repos.source_control`: the JSON of `SourceControl`, `NULL` for a plain folder.
pub(super) fn source_control_json(
    to: Option<&SourceControl>,
) -> Result<Option<String>, StoreError> {
    to.map(|s| serde_json::to_string(s).map_err(corrupt))
        .transpose()
}

impl Store {
    /// # Errors
    ///
    /// Returns [`StoreError::DuplicateRepoPath`] if a repository with `repo.path`
    /// already exists, or [`StoreError::Sqlx`] on a database error.
    pub async fn insert_repo(&self, repo: &Repo) -> Result<(), StoreError> {
        let res = sqlx::query(
            "INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(repo.id.to_string())
        .bind(repo.path.to_string_lossy().into_owned())
        .bind(source_control_json(repo.source_control.as_ref())?)
        .bind(ts(repo.created_at))
        .execute(self.state.writer())
        .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e))
                if e.is_unique_violation() && e.message().contains("repos.path") =>
            {
                Err(StoreError::DuplicateRepoPath)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Records the source control of repository `id`; `None` makes it a plain
    /// folder.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] if serializing
    /// or updating fails.
    pub async fn set_repo_source_control(
        &self,
        id: RepoId,
        to: Option<&SourceControl>,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(source_control_json(to)?)
            .bind(id.to_string())
            .execute(self.state.writer())
            .await?;
        Ok(())
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.state.reader())
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn list_repos(&self) -> Result<Vec<Repo>, StoreError> {
        let rows = sqlx::query("SELECT * FROM repos ORDER BY created_at, id")
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(repo_from_row).collect()
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn repo_by_path(&self, path: &Path) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE path = ?")
            .bind(path.to_string_lossy().into_owned())
            .fetch_optional(self.state.reader())
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    /// Ids of all plain-folder repositories (`source_control IS NULL`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError> {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM repos WHERE source_control IS NULL")
                .fetch_all(self.state.reader())
                .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    /// Ids of plain-folder repositories that currently have a `sent` intent
    /// attached to an open (`closed_at IS NULL`) agent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn held_plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT i.repo_id \
             FROM intents i \
             JOIN repos r ON r.id = i.repo_id \
             JOIN agents a ON a.id = i.agent_id \
             WHERE r.source_control IS NULL \
               AND i.state = 'sent' \
               AND a.closed_at IS NULL",
        )
        .fetch_all(self.state.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }
}

#[cfg(test)]
impl Store {
    /// For a test of what a failed listing does: while `spoiled`, a
    /// repository row that cannot be read is in the table, so listing the
    /// repositories fails, as with a damaged database.
    pub(crate) async fn spoil_repos(&self, spoiled: bool) {
        let sql = if spoiled {
            "INSERT INTO repos (id, path, created_at) \
             VALUES ('not an id', '/spoiled', 'not a time')"
        } else {
            "DELETE FROM repos WHERE id = 'not an id'"
        };
        sqlx::query(sql).execute(self.state.writer()).await.unwrap();
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use smithagents_core::agent::Repo;
    use smithagents_core::intent::IntentState;

    use super::super::tests::{agent, git, intent, repo, version};
    use super::*;

    #[tokio::test]
    async fn duplicate_repo_path_is_rejected() {
        let store = Store::open_in_memory().await.unwrap();
        store.insert_repo(&repo("/repos/a")).await.unwrap();
        let err = store.insert_repo(&repo("/repos/a")).await.unwrap_err();
        assert!(matches!(err, StoreError::DuplicateRepoPath), "got {err:?}");
    }

    #[tokio::test]
    async fn plain_and_held_plain_repo_ids_match_state() {
        let store = Store::open_in_memory().await.unwrap();
        let plain1 = Repo {
            source_control: None,
            ..repo("/repos/plain1")
        };
        let plain2 = Repo {
            source_control: None,
            ..repo("/repos/plain2")
        };
        let git_repo = repo("/repos/git");
        for r in [&plain1, &plain2, &git_repo] {
            store.insert_repo(r).await.unwrap();
        }
        assert_eq!(
            store.plain_repo_ids().await.unwrap(),
            HashSet::from([plain1.id, plain2.id])
        );
        assert!(store.held_plain_repo_ids().await.unwrap().is_empty());

        // Sent intent on plain1 with an open agent holds plain1.
        let a1 = agent(plain1.id, "Mercury");
        store.insert_agent(&a1).await.unwrap();
        let mut i1 = intent(plain1.id, "sent-open");
        i1.state = IntentState::Sent;
        i1.agent_id = Some(a1.id);
        store.insert_intent(&i1, &version(&i1, 1)).await.unwrap();

        // Sent intent on plain2 with a closed agent does NOT hold plain2.
        let mut a2 = agent(plain2.id, "Venus");
        a2.closed_at = Some(Utc::now());
        store.insert_agent(&a2).await.unwrap();
        let mut i2 = intent(plain2.id, "sent-closed");
        i2.state = IntentState::Sent;
        i2.agent_id = Some(a2.id);
        store.insert_intent(&i2, &version(&i2, 1)).await.unwrap();

        // Sent intent on git_repo with an open agent does NOT show in held_plain_repo_ids.
        let a3 = agent(git_repo.id, "Earth");
        store.insert_agent(&a3).await.unwrap();
        let mut i3 = intent(git_repo.id, "sent-git");
        i3.state = IntentState::Sent;
        i3.agent_id = Some(a3.id);
        store.insert_intent(&i3, &version(&i3, 1)).await.unwrap();

        assert_eq!(
            store.held_plain_repo_ids().await.unwrap(),
            HashSet::from([plain1.id])
        );

        // Switching plain1 to git clears it from both plain_repo_ids and held_plain_repo_ids.
        store
            .set_repo_source_control(plain1.id, Some(&git("main")))
            .await
            .unwrap();
        assert_eq!(
            store.plain_repo_ids().await.unwrap(),
            HashSet::from([plain2.id])
        );
        assert!(store.held_plain_repo_ids().await.unwrap().is_empty());
    }
}
