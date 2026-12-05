//! What the daemon says of each agent program and of git: the body of
//! `GET /v1/programs` and `POST /v1/programs/check`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::AgentProgram;

/// Whether a program runs on a runtime, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProgramState {
    TurnedOff,
    Unsupported,
    Missing,
    TooOld,
    SignedOut,
    UnknownVersion,
    Unchecked,
    Ok,
}

/// One agent program's status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramStatus {
    pub program: AgentProgram,
    /// The agent provider that provides it; `None` with no provider.
    pub plugin_id: Option<String>,
    pub name: String,
    pub command: Option<String>,
    pub state: ProgramState,
    /// On the daemon's machine; shown, never logged.
    pub path: Option<String>,
    pub version: Option<String>,
    pub minimum: Option<String>,
    pub installable: bool,
    pub install_url: Option<String>,
    /// The state's sentence (`ok` and `unchecked`: none).
    pub message: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
}

/// Whether git runs on a runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GitState {
    Ok,
    Missing,
    Unchecked,
}

/// git's status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GitStatus {
    pub state: GitState,
    pub path: Option<String>,
    pub version: Option<String>,
    pub message: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
}

/// The body of `GET /v1/programs` and `POST /v1/programs/check`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramsStatus {
    pub programs: Vec<ProgramStatus>,
    pub git: GitStatus,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The design's example, without `hold`.
    const EXAMPLE: &str = r#"{"programs": [
      {"program": "claude_code", "plugin_id": "claude-code", "name": "Claude Code", "command": "claude",
       "state": "ok", "path": "/path/to/claude", "version": "2.1.332", "minimum": "2.1.331",
       "installable": true, "install_url": "https://example.invalid/setup",
       "message": null, "checked_at": "2026-11-29T10:00:00Z"},
      {"program": "agy", "plugin_id": "agy", "name": "agy", "command": "agy",
       "state": "unsupported", "path": "/path/to/agy", "version": "1.5.18", "minimum": "1.5.18",
       "installable": true, "install_url": null,
       "message": "This daemon cannot run agy yet.", "checked_at": "2026-11-29T10:00:00Z"},
      {"program": "codex", "plugin_id": null, "name": "Codex", "command": null,
       "state": "unsupported", "path": null, "version": null, "minimum": null,
       "installable": false, "install_url": null,
       "message": "This daemon cannot run Codex yet.", "checked_at": null}],
     "git": {"state": "ok", "path": "/path/to/git", "version": "2.47.1", "message": null,
             "checked_at": "2026-11-29T10:00:00Z"}}"#;

    #[test]
    fn the_designs_json_reads_and_writes_back_equal() {
        let status: ProgramsStatus = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(status.programs.len(), 3);
        assert_eq!(status.programs[0].program, AgentProgram::ClaudeCode);
        assert_eq!(status.programs[0].state, ProgramState::Ok);
        assert_eq!(status.programs[2].plugin_id, None);
        assert_eq!(status.git.state, GitState::Ok);
        let again: ProgramsStatus =
            serde_json::from_str(&serde_json::to_string(&status).unwrap()).unwrap();
        assert_eq!(again, status);
        let wire: serde_json::Value = serde_json::to_value(&status).unwrap();
        assert_eq!(
            wire,
            serde_json::from_str::<serde_json::Value>(EXAMPLE).unwrap()
        );
    }

    #[test]
    fn every_state_has_its_word() {
        let words = [
            (ProgramState::TurnedOff, "turned_off"),
            (ProgramState::Unsupported, "unsupported"),
            (ProgramState::Missing, "missing"),
            (ProgramState::TooOld, "too_old"),
            (ProgramState::SignedOut, "signed_out"),
            (ProgramState::UnknownVersion, "unknown_version"),
            (ProgramState::Unchecked, "unchecked"),
            (ProgramState::Ok, "ok"),
        ];
        for (state, word) in words {
            assert_eq!(serde_json::to_value(state).unwrap(), word);
            assert_eq!(
                serde_json::from_value::<ProgramState>(word.into()).unwrap(),
                state
            );
        }
        for (state, word) in [
            (GitState::Ok, "ok"),
            (GitState::Missing, "missing"),
            (GitState::Unchecked, "unchecked"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), word);
        }
    }
}
