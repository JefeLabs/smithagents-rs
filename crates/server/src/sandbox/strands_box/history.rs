//! A boxed turn's record: box's history of the run, read whole, and the
//! run's box cleaned right after.
//!
//! A record never holds stderr, and nothing here logs a path, a value or box's
//! words: a box that could not be cleaned is logged by the agent's id alone.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use smithagents_core::ids::AgentId;

use super::env::{BoxConfig, BoxEnv};
use super::profile::{is_profile_name, profile_name};
use super::runner::{call_box, BoxCall, BoxCallError, BOX_CALL_FOR};
use super::turn::is_box_id;
use crate::sandbox::record::{RECORD_MAX_BYTES, RECORD_READ_FOR};
use crate::sandbox::{AfterTurn, RecordEntry, SandboxRun, ToolRecord, SANDBOX_STOP_GRACE};

/// The most of box's stdout a clean keeps: it says one line.
const CLEAN_OUT_MAX: usize = 64 * 1024;

/// Documented by box, not seen in a run: the result of a denied action.
pub const DENIED_RESULT: &str = "deny";

/// The members of an entry that are counted, each by its word.
const COUNTED: [&str; 2] = ["result", "action"];

/// `runs history <box ID> --format json`.
#[must_use]
pub fn history_args(box_id: &str) -> Vec<String> {
    ["runs", "history", box_id, "--format", "json"]
        .map(str::to_owned)
        .into()
}

/// `profile clean <profile> --box-id <box ID> --no-ask`.
#[must_use]
pub fn clean_args(profile: &str, box_id: &str) -> Vec<String> {
    ["profile", "clean", profile, "--box-id", box_id, "--no-ask"]
        .map(str::to_owned)
        .into()
}

/// Box's history as a record: every object of the array an entry (`denied`
/// when its `result` is `deny`), counted by `result` and by `action` (a word
/// not known is counted under itself); anything but a JSON array of objects
/// is `Unreadable`.
#[must_use]
pub fn record_of(json: &[u8]) -> ToolRecord {
    let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(json) else {
        return ToolRecord::Unreadable;
    };
    let mut entries = Vec::with_capacity(items.len());
    let mut counts: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    for item in items {
        let Value::Object(fields) = item else {
            return ToolRecord::Unreadable;
        };
        for group in COUNTED {
            if let Some(word) = fields.get(group).and_then(Value::as_str) {
                *counts
                    .entry(group.to_owned())
                    .or_default()
                    .entry(word.to_owned())
                    .or_default() += 1;
            }
        }
        let denied = fields.get("result").and_then(Value::as_str) == Some(DENIED_RESULT);
        entries.push(RecordEntry { denied, fields });
    }
    ToolRecord::Read {
        entries,
        counts,
        totals: None,
        note: None,
    }
}

/// How a clean of a box ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanEnd {
    /// Box removed the run.
    Cleaned,
    /// Box was asked, and refused the clean, exited non-zero, said too much
    /// or did not answer in time (`BOX_CALL_FOR`): a box that still runs is
    /// refused, so a later call may succeed.
    Refused,
    /// Box was never reached: the box ID or the profile name is not one the
    /// daemon makes, or the file could not be started. Logged at once, and
    /// never asked again.
    NotAsked,
}

/// What the retry of a clean waits for: box's stop grace, then box's end after
/// its KILL (1 to 2 s when recorded) with a margin.
pub const CLEAN_AGAIN_AFTER: Duration = Duration::from_secs(SANDBOX_STOP_GRACE.as_secs() + 5);

/// Cleans `box_id` of `profile` (`BOX_CALL_FOR`). A box ID that is not one, or
/// a profile name the daemon does not make, is never given to box; that alone
/// is logged here, with `agent` only (`a Strands Box run was not cleaned; left
/// to the sweep`), and so is a file that could not be started. A refusal is
/// not logged, since waiting may undo it: the caller says what follows.
pub async fn clean_box(
    file: &Path,
    env: &BoxEnv,
    config: &BoxConfig,
    agent: AgentId,
    profile: &str,
    box_id: &str,
) -> CleanEnd {
    let not_asked = || {
        tracing::warn!(
            agent_id = %agent,
            "a Strands Box run was not cleaned; left to the sweep"
        );
        CleanEnd::NotAsked
    };
    if !is_box_id(box_id) || !is_profile_name(profile) {
        return not_asked();
    }
    let call = BoxCall {
        args: clean_args(profile, box_id),
        cwd: config.box_home(),
        env: env.with([]),
        timeout: BOX_CALL_FOR,
        max_out: CLEAN_OUT_MAX,
    };
    match call_box(file, call).await {
        Ok(out) if out.code == Some(0) => CleanEnd::Cleaned,
        Err(BoxCallError::Spawn(_)) => not_asked(),
        _ => CleanEnd::Refused,
    }
}

/// The one more clean of a run that was refused at the turn's end (the
/// service calls it after [`CLEAN_AGAIN_AFTER`]): when box refuses again, fails
/// or does not answer, `a Strands Box run was not cleaned; left to the sweep`
/// is logged with the agent's id only, and the next start's sweep cleans it.
pub async fn clean_box_again(file: &Path, env: &BoxEnv, config: &BoxConfig, run: &SandboxRun) {
    let Some(box_id) = run.run_id.get() else {
        return;
    };
    let profile = profile_name(run.agent.id);
    // A box ID or a profile name that is not one logs by itself.
    if clean_box(file, env, config, run.agent.id, &profile, box_id).await == CleanEnd::Refused {
        tracing::warn!(
            agent_id = %run.agent.id,
            "a Strands Box run was not cleaned; left to the sweep"
        );
    }
}

/// After a boxed turn: with no box ID, `Unreadable`, nothing run and one line
/// logged with the agent's id only; else the history (`RECORD_READ_FOR`,
/// `RECORD_MAX_BYTES`; a failure, a non-zero exit or too much is
/// `Unreadable`), then the clean, whatever the history was. A clean that box
/// refused (or did not answer) is asked again once, [`CLEAN_AGAIN_AFTER`]
/// later ([`AfterTurn::clean_again_after`]): the turn may have been given up
/// on while box was still being stopped. Nothing is logged for it yet.
pub async fn after_box_turn(
    file: &Path,
    env: &BoxEnv,
    config: &BoxConfig,
    run: &SandboxRun,
) -> AfterTurn {
    let Some(box_id) = run.run_id.get().filter(|id| is_box_id(id)) else {
        tracing::info!(
            agent_id = %run.agent.id,
            "a Strands Box run named no box; it is left to the start sweep"
        );
        return AfterTurn {
            record: ToolRecord::Unreadable,
            clean_again_after: None,
            said: None,
        };
    };
    let call = BoxCall {
        args: history_args(box_id),
        cwd: config.box_home(),
        env: env.with([]),
        timeout: RECORD_READ_FOR,
        max_out: RECORD_MAX_BYTES,
    };
    let record = match call_box(file, call).await {
        Ok(out) if out.code == Some(0) => record_of(&out.stdout),
        _ => ToolRecord::Unreadable,
    };
    let profile = profile_name(run.agent.id);
    let cleaned = clean_box(file, env, config, run.agent.id, &profile, box_id).await;
    AfterTurn {
        record,
        clean_again_after: (cleaned == CleanEnd::Refused).then_some(CLEAN_AGAIN_AFTER),
        said: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded shape, with a placeholder path.
    const FIXTURE: &str = r#"[
{"time":"2026-12-06T03:22:23.243055000Z","result":"installed","enforced":null,"action":"policy","resource":"policy.dw","rule":null,"reason":null},
{"time":"2026-12-06T03:22:24.959714000Z","result":"permit","enforced":null,"action":"net:connect","resource":"api.anthropic.com:443","rule":"route_anthropic_connect","reason":null},
{"time":"2026-12-06T03:22:25.000000000Z","result":"deny","enforced":true,"action":"fs:write","resource":"/path/to/person/.ssh/config","rule":null,"reason":"not granted"}
]"#;

    #[test]
    fn the_history_is_every_entry_and_its_counts() {
        let ToolRecord::Read {
            entries, counts, ..
        } = record_of(FIXTURE.as_bytes())
        else {
            panic!("unreadable")
        };
        assert_eq!(entries.len(), 3);
        assert_eq!(entries.iter().filter(|e| e.denied).count(), 1);
        assert_eq!(counts["result"]["permit"], 1);
        assert_eq!(counts["result"]["deny"], 1);
        assert_eq!(counts["action"]["fs:write"], 1);
        assert_eq!(record_of(b"{\"not\":\"an array\"}"), ToolRecord::Unreadable);
        assert_eq!(record_of(b"[1, 2]"), ToolRecord::Unreadable);
        assert_eq!(
            history_args("b-0000000000000001"),
            ["runs", "history", "b-0000000000000001", "--format", "json"]
        );
        assert_eq!(
            clean_args("sa-0123456789ab", "b-0000000000000001"),
            [
                "profile",
                "clean",
                "sa-0123456789ab",
                "--box-id",
                "b-0000000000000001",
                "--no-ask"
            ]
        );
    }
}
