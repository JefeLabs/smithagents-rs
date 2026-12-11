//! Chat message persistence and bounded range queries.

use chrono::Utc;
use smithagents_core::agent::{ChatMessage, Role};
use smithagents_core::ids::{AgentId, MessageId};
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite};

use super::{corrupt, enum_from_str, enum_to_str, parse_id, parse_ts, ts, Store, StoreError};

fn message_from_row(r: &SqliteRow) -> Result<ChatMessage, StoreError> {
    Ok(ChatMessage {
        id: parse_id(r.try_get("id")?)?,
        agent_id: parse_id(r.try_get("agent_id")?)?,
        seq: u64::try_from(r.try_get::<i64, _>("seq")?).map_err(corrupt)?,
        role: enum_from_str(r.try_get("role")?)?,
        text: r.try_get("text")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        mode: None,
    })
}

impl Store {
    /// Appends a message, assigning the next per-agent `seq` (starting at 1)
    /// inside a `BEGIN IMMEDIATE` transaction so concurrent writers serialize.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn append_message(
        &self,
        agent_id: AgentId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, StoreError> {
        let msg_id = MessageId::new();
        let created_at = Utc::now();
        let mut tx = self.state.begin_write().await?;
        let seq: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE agent_id = ?")
                .bind(agent_id.to_string())
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query(
            "INSERT INTO messages (id, agent_id, seq, role, text, created_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(msg_id.to_string())
        .bind(agent_id.to_string())
        .bind(seq)
        .bind(enum_to_str(&role)?)
        .bind(text)
        .bind(ts(created_at))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ChatMessage {
            id: msg_id,
            agent_id,
            seq: u64::try_from(seq).map_err(corrupt)?,
            role,
            text: text.to_owned(),
            created_at,
            mode: None,
        })
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn list_messages(
        &self,
        agent_id: AgentId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        // The number is the client's. No stored seq is above `i64::MAX`, so
        // nothing follows a larger one.
        let after = i64::try_from(after_seq).unwrap_or(i64::MAX);
        let rows = sqlx::query(
            "SELECT * FROM messages WHERE agent_id = ? AND seq > ? ORDER BY seq LIMIT ?",
        )
        .bind(agent_id.to_string())
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(self.state.reader())
        .await?;
        rows.iter().map(message_from_row).collect()
    }

    /// Reads messages for `agent_id` in `[from_seq..=to_seq]` (inclusive),
    /// optionally filtered to `roles` and capped by `limit`, ordered by `seq`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn list_messages_range(
        &self,
        agent_id: AgentId,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
        roles: Option<&[Role]>,
        limit: Option<u32>,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        if let (Some(f), Some(t)) = (from_seq, to_seq) {
            if f > t {
                return Ok(Vec::new());
            }
        }
        if roles.is_some_and(<[Role]>::is_empty) || limit == Some(0) {
            return Ok(Vec::new());
        }
        let from_bound = match from_seq {
            Some(f) => match i64::try_from(f) {
                Ok(v) => Some(v),
                Err(_) => return Ok(Vec::new()),
            },
            None => None,
        };
        let to_bound = to_seq.map(|t| i64::try_from(t).unwrap_or(i64::MAX));

        let mut sql = QueryBuilder::<Sqlite>::new("SELECT * FROM messages WHERE agent_id = ");
        sql.push_bind(agent_id.to_string());
        if let Some(f) = from_bound {
            sql.push(" AND seq >= ").push_bind(f);
        }
        if let Some(t) = to_bound {
            sql.push(" AND seq <= ").push_bind(t);
        }
        if let Some(roles) = roles {
            sql.push(" AND role IN (");
            let mut list = sql.separated(", ");
            for role in roles {
                list.push_bind(enum_to_str(role)?);
            }
            list.push_unseparated(")");
        }
        sql.push(" ORDER BY seq");
        if let Some(limit) = limit {
            sql.push(" LIMIT ").push_bind(i64::from(limit));
        }
        let rows = sql
            .build()
            .persistent(false)
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(message_from_row).collect()
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::agent::Role;

    use super::super::tests::{repo, seeded};
    use super::*;

    #[tokio::test]
    async fn messages_after_a_seq_no_message_can_have_are_none() {
        // A seq is kept as an i64; a client may ask for what follows a
        // larger one. That is an empty page, not a corrupt store.
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        store.append_message(a.id, Role::User, "one").await.unwrap();
        let largest = i64::MAX.unsigned_abs();
        for after in [largest, largest + 1, u64::MAX] {
            let page = store.list_messages(a.id, after, 10).await.unwrap();
            assert!(page.is_empty(), "after {after}: {page:?}");
        }
    }

    #[tokio::test]
    async fn message_seq_is_monotonic_per_agent() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Earth", "Mars"]).await;
        let (a, b) = (agents[0].id, agents[1].id);
        let mut seqs = (Vec::new(), Vec::new());
        for i in 0..3 {
            seqs.0.push(
                store
                    .append_message(a, Role::User, &format!("a{i}"))
                    .await
                    .unwrap()
                    .seq,
            );
            seqs.1.push(
                store
                    .append_message(b, Role::Assistant, &format!("b{i}"))
                    .await
                    .unwrap()
                    .seq,
            );
        }
        assert_eq!(seqs.0, vec![1, 2, 3]);
        assert_eq!(seqs.1, vec![1, 2, 3]);

        let after = store.list_messages(a, 1, 10).await.unwrap();
        assert_eq!(after.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(after[0].text, "a1");
        assert_eq!(after[0].role, Role::User);
        let limited = store.list_messages(b, 0, 2).await.unwrap();
        assert_eq!(limited.len(), 2);
        assert!(limited.iter().all(|m| m.agent_id == b));
    }

    #[tokio::test]
    async fn concurrent_appends_get_unique_seqs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sa.db")).await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        let handles: Vec<_> = (0..20)
            .map(|i| {
                let s = store.clone();
                tokio::spawn(async move { s.append_message(a, Role::User, &format!("m{i}")).await })
            })
            .collect();
        let mut seqs = Vec::new();
        for h in handles {
            seqs.push(h.await.unwrap().unwrap().seq);
        }
        seqs.sort_unstable();
        assert_eq!(seqs, (1..=20).collect::<Vec<u64>>());
    }

    #[tokio::test]
    async fn list_messages_range_filters_seq_and_roles() {
        let store = Store::open_in_memory().await.unwrap();
        let _ = repo("/repos/unused");
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        store.append_message(a, Role::User, "u1").await.unwrap();
        store.append_message(a, Role::Tool, "t2").await.unwrap();
        store
            .append_message(a, Role::Assistant, "a3")
            .await
            .unwrap();
        store.append_message(a, Role::Tool, "t4").await.unwrap();
        store.append_message(a, Role::User, "u5").await.unwrap();

        let filtered = store
            .list_messages_range(
                a,
                Some(2),
                Some(5),
                Some(&[Role::User, Role::Assistant]),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            filtered
                .iter()
                .map(|m| (m.seq, m.role, m.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(3, Role::Assistant, "a3"), (5, Role::User, "u5")]
        );

        let limited = store
            .list_messages_range(a, None, None, Some(&[Role::User, Role::Assistant]), Some(2))
            .await
            .unwrap();
        assert_eq!(
            limited.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![1, 3]
        );

        assert!(store
            .list_messages_range(a, Some(4), Some(2), None, None)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .list_messages_range(a, None, None, Some(&[]), None)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .list_messages_range(a, Some(u64::MAX), None, None, None)
            .await
            .unwrap()
            .is_empty());
    }
}
