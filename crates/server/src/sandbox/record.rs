//! The record a sandbox tool kept of a turn: how much of it is kept, how long
//! it is read for and how long it stays.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;

/// The most entries a stored record holds: every denied one first, then the
/// rest in the tool's order. The summary's counts cover all of them.
pub const MAX_RECORD_ENTRIES: usize = 5_000;

/// The most bytes of a tool's JSON a reader takes in.
pub const RECORD_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The longest a reader waits for a tool's JSON.
pub const RECORD_READ_FOR: Duration = Duration::from_secs(20);

/// How long a record is kept after its turn ended. An agent's being closed
/// changes nothing.
pub const RECORD_RETENTION: TimeDelta = TimeDelta::days(90);

/// How often old records are looked for after the first time, at the start.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Deletes the records whose turn ended more than [`RECORD_RETENTION`] before
/// `now`, and answers how many.
///
/// # Errors
///
/// [`StoreError`] when the store fails.
pub async fn prune(store: &Store, now: DateTime<Utc>) -> Result<u64, StoreError> {
    store
        .prune_sandbox_records_before(now - RECORD_RETENTION)
        .await
}

/// [`prune`] at once, then every 24 hours, until `tasks` is cancelled. A
/// failure is logged by its class, never its text, and tried again next time.
pub fn spawn_pruning(store: Store, tasks: &TaskScope) {
    let cancel = tasks.child_token();
    tasks.spawn(async move {
        let mut every = tokio::time::interval(PRUNE_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // The first tick is at once.
            tokio::select! {
                () = cancel.cancelled() => return,
                _ = every.tick() => {}
            }
            match prune(&store, Utc::now()).await {
                Ok(0) => {}
                Ok(removed) => tracing::info!(removed, "old sandbox records pruned"),
                Err(e) => tracing::warn!(class = e.class(), "sandbox records could not be pruned"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, Utc};
    use serde_json::json;
    use smithagents_core::ids::MessageId;
    use smithagents_core::sandbox::{RecordState, RecordSummary, SandboxKind};

    use super::*;
    use crate::store::tests::seeded;
    use crate::store::{NewSandboxRecord, Store};

    #[tokio::test]
    async fn records_older_than_90_days_are_pruned_and_closed_agents_keep_theirs() {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let agents = seeded(&store, &["amber"]).await;
        let agent = agents[0].id;
        let now = Utc::now();
        // The agent is closed: its records are kept all the same.
        store.close_agent(agent, now).await.unwrap();
        let summary = RecordSummary::default();
        let entries = [json!({"command": "git status"})];
        let mut ids = Vec::new();
        for days in [91, 89, 0] {
            let ended = now - TimeDelta::days(days);
            let record = NewSandboxRecord {
                agent_id: agent,
                message_id: MessageId::new(),
                provider: SandboxKind::StrandsBox,
                started_at: ended - TimeDelta::minutes(5),
                ended_at: ended,
                state: RecordState::Read,
                summary: &summary,
                entries: &entries,
                totals: None,
            };
            ids.push(store.insert_sandbox_record(&record).await.unwrap());
        }

        assert_eq!(prune(&store, now).await.unwrap(), 1);

        let left = store.sandbox_records(agent, None, 100).await.unwrap();
        // Newest first: the one that ended now, then the one 89 days ago.
        assert_eq!(
            left.iter().map(|row| row.id).collect::<Vec<_>>(),
            [ids[2], ids[1]]
        );
        for id in [ids[2], ids[1]] {
            let whole = store.sandbox_record(agent, id).await.unwrap();
            assert_eq!(whole.map(|r| r.entries), Some(entries.to_vec()));
        }
        assert!(store.sandbox_record(agent, ids[0]).await.unwrap().is_none());
        // Nothing more is due, and the cut is the retention itself.
        assert_eq!(prune(&store, now).await.unwrap(), 0);
        assert_eq!(RECORD_RETENTION, TimeDelta::days(90));
    }
}
