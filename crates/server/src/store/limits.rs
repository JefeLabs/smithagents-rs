//! Run usage and plan-window persistence, plus 30-day retention pruning.

use std::sync::atomic::Ordering;

use chrono::{DateTime, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::limits::{PeriodUsage, PlanWindow, TurnUsage};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::{
    corrupt, enum_from_str, enum_to_str, opt_ts, parse_id, parse_ts, ts, Store, StoreError,
};

/// What kind of run reported a usage row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    /// A turn of an agent.
    Turn,
    /// A polish pass of an intent.
    Polish,
}

/// The usage one run reported, with the agent or intent it ran for and when
/// it reported.
#[derive(Debug, Clone, PartialEq)]
pub struct RunUsageRow {
    /// The program the run was of.
    pub program: AgentProgram,
    pub kind: RunKind,
    pub agent_id: Option<AgentId>,
    pub intent_id: Option<IntentId>,
    pub ended_at: DateTime<Utc>,
    pub usage: TurnUsage,
}

impl RunKind {
    fn as_str(self) -> &'static str {
        match self {
            RunKind::Turn => "turn",
            RunKind::Polish => "polish",
        }
    }

    fn parse(s: &str) -> Result<RunKind, StoreError> {
        match s {
            "turn" => Ok(RunKind::Turn),
            "polish" => Ok(RunKind::Polish),
            other => Err(corrupt(format!("unknown run kind {other:?}"))),
        }
    }
}

/// A token count as stored: SQLite's integers are `i64`, and a count past
/// the largest is stored as the largest.
fn stored_count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn count_from_row(r: &SqliteRow, col: &str) -> Result<u64, StoreError> {
    let n: i64 = r.try_get(col)?;
    u64::try_from(n).map_err(|_| corrupt(format!("negative {col}: {n}")))
}

fn usage_from_row(r: &SqliteRow) -> Result<TurnUsage, StoreError> {
    Ok(TurnUsage {
        input_tokens: count_from_row(r, "input_tokens")?,
        output_tokens: count_from_row(r, "output_tokens")?,
        cache_creation_tokens: count_from_row(r, "cache_creation_tokens")?,
        cache_read_tokens: count_from_row(r, "cache_read_tokens")?,
        cost_usd: r.try_get("cost_usd")?,
    })
}

fn run_usage_from_row(r: &SqliteRow) -> Result<RunUsageRow, StoreError> {
    Ok(RunUsageRow {
        program: enum_from_str(r.try_get("program")?)?,
        kind: RunKind::parse(r.try_get("kind")?)?,
        agent_id: r
            .try_get::<Option<&str>, _>("agent_id")?
            .map(parse_id)
            .transpose()?,
        intent_id: r
            .try_get::<Option<&str>, _>("intent_id")?
            .map(parse_id)
            .transpose()?,
        ended_at: parse_ts(r.try_get("ended_at")?)?,
        usage: usage_from_row(r)?,
    })
}

fn plan_window_from_row(r: &SqliteRow) -> Result<PlanWindow, StoreError> {
    Ok(PlanWindow {
        program: enum_from_str(r.try_get("program")?)?,
        window: r.try_get("window")?,
        status: enum_from_str(r.try_get("status")?)?,
        utilization: r.try_get("utilization")?,
        resets_at: opt_ts(r, "resets_at")?,
        seen_at: parse_ts(r.try_get("seen_at")?)?,
    })
}

/// The usage runs reported and the plan's windows, for the limits.
impl Store {
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn insert_run_usage(&self, row: &RunUsageRow) -> Result<(), StoreError> {
        let u = &row.usage;
        sqlx::query(
            "INSERT INTO run_usage (program, kind, agent_id, intent_id, ended_at, input_tokens, \
             output_tokens, cache_creation_tokens, cache_read_tokens, cost_usd) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(enum_to_str(&row.program)?)
        .bind(row.kind.as_str())
        .bind(row.agent_id.map(|id| id.to_string()))
        .bind(row.intent_id.map(|id| id.to_string()))
        .bind(ts(row.ended_at))
        .bind(stored_count(u.input_tokens))
        .bind(stored_count(u.output_tokens))
        .bind(stored_count(u.cache_creation_tokens))
        .bind(stored_count(u.cache_read_tokens))
        .bind(u.cost_usd)
        .execute(self.state.writer())
        .await?;
        self.usage_generation.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    /// Every row, oldest `ended_at` first (ties: insertion order).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn run_usage_rows(&self) -> Result<Vec<RunUsageRow>, StoreError> {
        let rows = sqlx::query("SELECT * FROM run_usage ORDER BY ended_at, id")
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(run_usage_from_row).collect()
    }

    /// The sums of the rows with `from <= ended_at < to`, `counted_tokens` by
    /// `TurnUsage::counted_tokens` of the sums; `cost_usd` `None` when no row had one.
    ///
    /// The rows are added up here rather than by SQLite's `SUM`, which fails
    /// on an overflow: a sum past the largest count stops there.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn usage_between(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<PeriodUsage, StoreError> {
        // `ts` writes every time in one fixed-width form, so text order is
        // time order.
        let rows = sqlx::query(
            "SELECT input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens, \
             cost_usd FROM run_usage WHERE ended_at >= ? AND ended_at < ? ORDER BY ended_at, id",
        )
        .bind(ts(from))
        .bind(ts(to))
        .fetch_all(self.state.reader())
        .await?;
        let mut sum = TurnUsage::default();
        for r in &rows {
            let u = usage_from_row(r)?;
            sum.input_tokens = sum.input_tokens.saturating_add(u.input_tokens);
            sum.output_tokens = sum.output_tokens.saturating_add(u.output_tokens);
            sum.cache_creation_tokens = sum
                .cache_creation_tokens
                .saturating_add(u.cache_creation_tokens);
            sum.cache_read_tokens = sum.cache_read_tokens.saturating_add(u.cache_read_tokens);
            sum.cost_usd = match (sum.cost_usd, u.cost_usd) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            };
        }
        Ok(PeriodUsage {
            from,
            to,
            counted_tokens: sum.counted_tokens(),
            input_tokens: sum.input_tokens,
            output_tokens: sum.output_tokens,
            cache_creation_tokens: sum.cache_creation_tokens,
            cache_read_tokens: sum.cache_read_tokens,
            cost_usd: sum.cost_usd,
            runs: rows.len() as u64,
        })
    }

    /// Deletes `run_usage` rows strictly older than `cutoff` (`ended_at < cutoff`),
    /// bumping [`Store::usage_generation`] when at least one row was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn prune_run_usage_before(&self, cutoff: DateTime<Utc>) -> Result<u64, StoreError> {
        let deleted = sqlx::query("DELETE FROM run_usage WHERE ended_at < ?")
            .bind(ts(cutoff))
            .execute(self.state.writer())
            .await?
            .rows_affected();
        if deleted > 0 {
            self.usage_generation.fetch_add(1, Ordering::AcqRel);
        }
        Ok(deleted)
    }

    /// Keeps `reading` as its program's window's newest, replacing the one before.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    pub async fn save_plan_window(&self, reading: &PlanWindow) -> Result<(), StoreError> {
        // A replaced window's row is deleted and written anew, so its rowid
        // puts it after every row written before it.
        sqlx::query(
            "INSERT OR REPLACE INTO plan_windows \
             (program, window, status, utilization, resets_at, seen_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(enum_to_str(&reading.program)?)
        .bind(&reading.window)
        .bind(enum_to_str(&reading.status)?)
        .bind(reading.utilization)
        .bind(reading.resets_at.map(ts))
        .bind(ts(reading.seen_at))
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// Each window's newest reading, oldest `seen_at` first (ties: the one written first).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    pub async fn plan_windows(&self) -> Result<Vec<PlanWindow>, StoreError> {
        let rows = sqlx::query("SELECT * FROM plan_windows ORDER BY seen_at, rowid")
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(plan_window_from_row).collect()
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use smithagents_core::limits::{PlanStatus, PlanWindow};

    use super::super::tests::{t, usage};
    use super::*;

    #[tokio::test]
    async fn usage_rows_sum_by_period_and_keep_their_agent_and_intent() {
        let store = Store::open_in_memory().await.unwrap();
        let (a, i) = (AgentId::new(), IntentId::new());
        let first = usage(1, 1, 1, 1, Some(0.25));
        let rows = [
            // Written first, read last: the rows come back in time order.
            RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Turn,
                agent_id: Some(AgentId::new()),
                intent_id: None,
                ended_at: t("2026-11-29T05:00:00Z"),
                usage: usage(100, 100, 100, 100, Some(1.0)),
            },
            RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Turn,
                agent_id: Some(a),
                intent_id: Some(i),
                ended_at: t("2026-11-28T04:59:59Z"),
                usage: first,
            },
            RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Turn,
                agent_id: Some(a),
                intent_id: None,
                ended_at: t("2026-11-28T05:00:00Z"),
                usage: usage(10, 20, 30, 40, Some(0.5)),
            },
            RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Polish,
                agent_id: None,
                intent_id: Some(i),
                ended_at: t("2026-11-28T12:00:00Z"),
                usage: usage(1, 2, 3, 4, None),
            },
        ];
        for row in &rows {
            store.insert_run_usage(row).await.unwrap();
        }

        let day = store
            .usage_between(t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            (
                day.runs,
                day.input_tokens,
                day.output_tokens,
                day.cache_creation_tokens,
                day.cache_read_tokens,
                day.counted_tokens
            ),
            (2, 11, 22, 33, 44, 66)
        );
        assert_eq!(day.cost_usd, Some(0.5));
        assert_eq!(
            (day.from, day.to),
            (t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z"))
        );
        let none = store
            .usage_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            (none.runs, none.counted_tokens, none.cost_usd),
            (0, 0, None)
        );

        let read = store.run_usage_rows().await.unwrap();
        assert_eq!(
            read[0],
            RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Turn,
                agent_id: Some(a),
                intent_id: Some(i),
                ended_at: t("2026-11-28T04:59:59Z"),
                usage: first,
            }
        );
        assert_eq!(
            (read[2].kind, read[2].agent_id, read[2].intent_id),
            (RunKind::Polish, None, Some(i))
        );
        let [last, rest @ ..] = rows;
        assert_eq!(read, [rest.as_slice(), &[last]].concat());
    }

    #[tokio::test]
    async fn usage_rows_that_end_together_keep_the_order_they_were_written() {
        let store = Store::open_in_memory().await.unwrap();
        let at = t("2026-11-28T12:00:00Z");
        let rows = [RunKind::Polish, RunKind::Turn, RunKind::Polish].map(|kind| RunUsageRow {
            program: AgentProgram::ClaudeCode,
            kind,
            agent_id: None,
            intent_id: Some(IntentId::new()),
            ended_at: at,
            usage: usage(1, 0, 0, 0, None),
        });
        for row in &rows {
            store.insert_run_usage(row).await.unwrap();
        }
        assert_eq!(store.run_usage_rows().await.unwrap(), rows);
    }

    #[tokio::test]
    async fn a_count_too_large_is_stored_as_the_largest_and_a_negative_one_is_corrupt() {
        let store = Store::open_in_memory().await.unwrap();
        let at = t("2026-11-28T12:00:00Z");
        let huge = RunUsageRow {
            program: AgentProgram::ClaudeCode,
            kind: RunKind::Turn,
            agent_id: None,
            intent_id: None,
            ended_at: at,
            usage: usage(u64::MAX, 0, 0, 0, None),
        };
        for _ in 0..3 {
            store.insert_run_usage(&huge).await.unwrap();
        }
        let read = store.run_usage_rows().await.unwrap();
        assert_eq!(read[0].usage.input_tokens, i64::MAX as u64);
        // Three rows at the largest count add up past it: the sum stops
        // there instead of failing.
        let sum = store
            .usage_between(at, t("2026-11-29T12:00:00Z"))
            .await
            .unwrap();
        assert_eq!((sum.runs, sum.input_tokens), (3, u64::MAX));

        sqlx::query("UPDATE run_usage SET output_tokens = -1")
            .execute(store.state.writer())
            .await
            .unwrap();
        assert!(matches!(
            store.run_usage_rows().await,
            Err(StoreError::Corrupt(_))
        ));
        assert!(matches!(
            store.usage_between(at, t("2026-11-29T12:00:00Z")).await,
            Err(StoreError::Corrupt(_))
        ));
    }

    #[tokio::test]
    async fn prune_run_usage_before_deletes_old_rows_and_bumps_generation() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(store.usage_generation(), 0);
        let cutoff = t("2026-11-28T00:00:00Z");
        let old = RunUsageRow {
            program: AgentProgram::ClaudeCode,
            kind: RunKind::Turn,
            agent_id: None,
            intent_id: None,
            ended_at: cutoff - TimeDelta::seconds(1),
            usage: usage(10, 0, 0, 0, None),
        };
        let at_cutoff = RunUsageRow {
            program: AgentProgram::ClaudeCode,
            kind: RunKind::Turn,
            agent_id: None,
            intent_id: None,
            ended_at: cutoff,
            usage: usage(20, 0, 0, 0, None),
        };
        store.insert_run_usage(&old).await.unwrap();
        store.insert_run_usage(&at_cutoff).await.unwrap();
        assert_eq!(store.usage_generation(), 2);

        // Pruning at an earlier cutoff deletes nothing and does not bump generation.
        assert_eq!(
            store
                .prune_run_usage_before(cutoff - TimeDelta::days(1))
                .await
                .unwrap(),
            0
        );
        assert_eq!(store.usage_generation(), 2);

        // Pruning at `cutoff` deletes strictly older rows and bumps generation.
        assert_eq!(store.prune_run_usage_before(cutoff).await.unwrap(), 1);
        assert_eq!(store.usage_generation(), 3);
        assert_eq!(store.run_usage_rows().await.unwrap(), vec![at_cutoff]);
    }

    fn reading(
        window: &str,
        status: PlanStatus,
        utilization: Option<f64>,
        resets_at: Option<&str>,
        seen_at: &str,
    ) -> PlanWindow {
        PlanWindow {
            program: AgentProgram::ClaudeCode,
            window: window.into(),
            status,
            utilization,
            resets_at: resets_at.map(t),
            seen_at: t(seen_at),
        }
    }

    #[tokio::test]
    async fn a_plan_window_keeps_its_newest_reading() {
        let store = Store::open_in_memory().await.unwrap();
        let rejected = reading(
            "five_hour",
            PlanStatus::Rejected,
            Some(1.0),
            Some("2026-11-28T17:40:00Z"),
            "2026-11-28T14:20:00Z",
        );
        for r in [
            reading(
                "five_hour",
                PlanStatus::Allowed,
                Some(0.4),
                Some("2026-11-28T17:40:00Z"),
                "2026-11-28T14:00:00Z",
            ),
            reading(
                "seven_day",
                PlanStatus::AllowedWarning,
                None,
                None,
                "2026-11-28T14:10:00Z",
            ),
            rejected.clone(),
        ] {
            store.save_plan_window(&r).await.unwrap();
        }
        let w = store.plan_windows().await.unwrap();
        assert_eq!(
            w.iter()
                .map(|w| (w.window.as_str(), w.status))
                .collect::<Vec<_>>(),
            [
                ("seven_day", PlanStatus::AllowedWarning),
                ("five_hour", PlanStatus::Rejected)
            ]
        );
        assert_eq!((w[0].utilization, w[0].resets_at), (None, None));
        assert_eq!(w[1], rejected);

        // Two readings saved with the same `seen_at`: the one written second
        // comes last, and a window written again moves after the other.
        let same = "2026-11-28T15:00:00Z";
        for window in ["seven_day", "unknown"] {
            let r = reading(window, PlanStatus::Allowed, None, None, same);
            store.save_plan_window(&r).await.unwrap();
        }
        let order = |w: Vec<PlanWindow>| w.into_iter().map(|w| w.window).collect::<Vec<_>>();
        assert_eq!(
            order(store.plan_windows().await.unwrap()),
            ["five_hour", "seven_day", "unknown"]
        );
        let again = reading("seven_day", PlanStatus::Rejected, None, None, same);
        store.save_plan_window(&again).await.unwrap();
        assert_eq!(
            order(store.plan_windows().await.unwrap()),
            ["five_hour", "unknown", "seven_day"]
        );
        assert_eq!(store.plan_windows().await.unwrap()[2], again);
    }

    #[tokio::test]
    async fn a_plan_window_is_kept_per_program() {
        let store = Store::open_in_memory().await.unwrap();
        let claude = reading(
            "five_hour",
            PlanStatus::Allowed,
            None,
            None,
            "2026-11-28T14:00:00Z",
        );
        let agy = PlanWindow {
            program: AgentProgram::Agy,
            status: PlanStatus::Rejected,
            ..claude.clone()
        };
        store.save_plan_window(&claude).await.unwrap();
        store.save_plan_window(&agy).await.unwrap();
        assert_eq!(
            store.plan_windows().await.unwrap(),
            [claude.clone(), agy.clone()]
        );

        let again = PlanWindow {
            status: PlanStatus::AllowedWarning,
            seen_at: t("2026-11-28T14:30:00Z"),
            ..claude
        };
        store.save_plan_window(&again).await.unwrap();
        assert_eq!(store.plan_windows().await.unwrap(), [agy, again]);
    }

    #[tokio::test]
    async fn a_run_usage_row_records_its_program() {
        let store = Store::open_in_memory().await.unwrap();
        let at = t("2026-11-28T12:00:00Z");
        let rows = [AgentProgram::Agy, AgentProgram::ClaudeCode].map(|program| RunUsageRow {
            program,
            kind: RunKind::Turn,
            agent_id: None,
            intent_id: None,
            ended_at: at,
            usage: usage(5, 0, 0, 0, None),
        });
        for row in &rows {
            store.insert_run_usage(row).await.unwrap();
        }
        assert_eq!(store.run_usage_rows().await.unwrap(), rows);
        // The sums add up every program's rows.
        let sum = store
            .usage_between(at, t("2026-11-29T12:00:00Z"))
            .await
            .unwrap();
        assert_eq!((sum.runs, sum.input_tokens), (2, 10));
    }

    #[tokio::test]
    async fn a_plan_window_the_parser_reads_always_reads_back() {
        let store = Store::open_in_memory().await.unwrap();
        // The latest reset time the parser gives, and one in microseconds,
        // which is past the year 9999.
        for resets_at in [253_402_300_799_999_u64, 1_795_887_600_000_000] {
            let line = serde_json::json!({
                "type": "rate_limit_event",
                "rate_limit_info": {"status": "rejected", "resetsAt": resets_at},
            });
            let reading = crate::harness::claude_parser::rate_limit_of(&line).unwrap();
            let window = PlanWindow {
                program: AgentProgram::ClaudeCode,
                window: reading.window,
                status: reading.status,
                utilization: reading.utilization,
                resets_at: reading.resets_at,
                seen_at: t("2026-11-28T15:00:00Z"),
            };
            store.save_plan_window(&window).await.unwrap();
            assert_eq!(
                store.plan_windows().await.unwrap(),
                [window],
                "resetsAt {resets_at}"
            );
        }
    }
}
