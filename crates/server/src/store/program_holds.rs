//! A program's hold: one row per held program, none when it is not held.

use smithagents_core::agent::AgentProgram;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::{corrupt, enum_from_str, enum_to_str, opt_ts, parse_ts, ts, Store, StoreError};
use crate::program_hold::HoldRecord;

fn hold_from_row(r: &SqliteRow) -> Result<(AgentProgram, HoldRecord), StoreError> {
    let program = enum_from_str(r.try_get("program")?)?;
    let backoff: i64 = r.try_get("backoff_mins")?;
    let probing: i64 = r.try_get("probing")?;
    let record = HoldRecord {
        // A word this build does not know reads as `Unrecognised`.
        reason: enum_from_str(r.try_get("reason")?)?,
        since: parse_ts(r.try_get("since")?)?,
        until: opt_ts(r, "until")?,
        backoff_mins: u32::try_from(backoff)
            .map_err(|_| corrupt(format!("back-off out of range: {backoff}")))?,
        probing: probing != 0,
        under: r.try_get("under")?,
    };
    Ok((program, record))
}

/// What the program hold keeps.
impl Store {
    /// Keeps `record` as `program`'s hold, replacing any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn save_program_hold(
        &self,
        program: AgentProgram,
        record: &HoldRecord,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT OR REPLACE INTO program_holds \
             (program, reason, since, until, backoff_mins, probing, under) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(enum_to_str(&program)?)
        .bind(enum_to_str(&record.reason)?)
        .bind(ts(record.since))
        .bind(record.until.map(ts))
        .bind(i64::from(record.backoff_mins))
        .bind(i64::from(record.probing))
        .bind(record.under.as_deref())
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// Every stored hold of a program this build knows, with its program. A row
    /// of a program this build does not know (a newer daemon's) is skipped and
    /// logged by its key only.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`], or [`StoreError::Corrupt`] for a row whose
    /// time or back-off cannot be read (an unknown reason word is not one: it
    /// reads `Unrecognised`).
    pub async fn program_holds(&self) -> Result<Vec<(AgentProgram, HoldRecord)>, StoreError> {
        let rows = sqlx::query("SELECT * FROM program_holds ORDER BY program")
            .fetch_all(self.state.reader())
            .await?;
        let mut holds = Vec::with_capacity(rows.len());
        for row in &rows {
            let key: &str = row.try_get("program")?;
            if enum_from_str::<AgentProgram>(key).is_err() {
                tracing::warn!(
                    program = key,
                    "a stored program hold names a program this build does not know; it is skipped"
                );
                continue;
            }
            holds.push(hold_from_row(row)?);
        }
        Ok(holds)
    }

    /// Removes `program`'s hold; no row is no error.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn delete_program_hold(&self, program: AgentProgram) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM program_holds WHERE program = ?")
            .bind(enum_to_str(&program)?)
            .execute(self.state.writer())
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::agent::AgentProgram;
    use smithagents_core::program::HoldReason;

    use super::super::tests::t;
    use super::super::{Store, StoreError};
    use crate::program_hold::HoldRecord;

    fn record(reason: HoldReason, until: Option<&str>, probing: bool) -> HoldRecord {
        HoldRecord {
            reason,
            since: t("2026-12-05T10:00:00Z"),
            until: until.map(t),
            backoff_mins: 30,
            probing,
            under: Some("a stand-in sign-in".into()),
        }
    }

    #[tokio::test]
    async fn a_hold_row_round_trips_is_replaced_by_program_and_deleted() {
        let store = Store::open_in_memory().await.unwrap();
        assert!(store.program_holds().await.unwrap().is_empty());

        let first = record(HoldReason::Refused, None, true);
        store
            .save_program_hold(AgentProgram::Codex, &first)
            .await
            .unwrap();
        assert_eq!(
            store.program_holds().await.unwrap(),
            [(AgentProgram::Codex, first)]
        );

        let timed = record(HoldReason::Limit, Some("2026-12-05T15:00:00Z"), false);
        store
            .save_program_hold(AgentProgram::Codex, &timed)
            .await
            .unwrap();
        let other = HoldRecord {
            under: None,
            ..record(HoldReason::Failing, Some("2026-12-05T10:15:00Z"), false)
        };
        store
            .save_program_hold(AgentProgram::Agy, &other)
            .await
            .unwrap();
        let mut all = store.program_holds().await.unwrap();
        all.sort_by_key(|(p, _)| format!("{p:?}"));
        assert_eq!(
            all,
            [(AgentProgram::Agy, other), (AgentProgram::Codex, timed)]
        );

        store
            .delete_program_hold(AgentProgram::Codex)
            .await
            .unwrap();
        assert_eq!(store.program_holds().await.unwrap().len(), 1);
        // No row is no error.
        store
            .delete_program_hold(AgentProgram::Codex)
            .await
            .unwrap();
        assert_eq!(store.program_holds().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_stored_reason_this_build_does_not_know_reads_as_unrecognised() {
        let store = Store::open_in_memory().await.unwrap();
        let insert = "INSERT INTO program_holds (program, reason, since, until, backoff_mins, \
                      probing, under) VALUES (?, ?, '2026-12-05T10:00:00.000000000Z', NULL, 15, 0, NULL)";
        sqlx::query(insert)
            .bind("codex")
            .bind("next_reason")
            .execute(store.state.writer())
            .await
            .unwrap();
        let read = store.program_holds().await.unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].0, AgentProgram::Codex);
        assert_eq!(read[0].1.reason, HoldReason::Unrecognised);

        // A program word this build does not know is skipped, not an error:
        // the daemon starts, and the row stays for the daemon that wrote it.
        sqlx::query(insert)
            .bind("some_future_program")
            .bind("limit")
            .execute(store.state.writer())
            .await
            .unwrap();
        let read = store.program_holds().await.unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].0, AgentProgram::Codex);

        // A time that cannot be read is still a corrupt row.
        sqlx::query("UPDATE program_holds SET since = 'never' WHERE program = 'codex'")
            .execute(store.state.writer())
            .await
            .unwrap();
        assert!(matches!(
            store.program_holds().await,
            Err(StoreError::Corrupt(_))
        ));
    }
}
