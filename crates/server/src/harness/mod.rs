//! Agent harness abstraction: runs one conversational turn and streams events.

pub mod claude;
pub mod claude_parser;
#[cfg(feature = "test-util")]
pub mod fake;
pub(crate) mod run;
pub mod structured;

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use smithagents_core::agent::{AgentProgram, Effort};
use smithagents_core::limits::{RateLimitReading, TurnUsage};

use crate::secrets::AgentEnv;

/// Everything needed to run a single turn. Its `Debug` shows the names of
/// `env`, never a value.
#[derive(Debug, Clone)]
pub struct TurnRequest {
    /// The agent program that runs the turn.
    pub program: AgentProgram,
    pub prompt: String,
    pub cwd: PathBuf,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    /// The program's effort level; none leaves it at the program's own.
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    /// The variables the agent's process is given, over what it inherits
    /// from the daemon (`child_env::agent_process_env` says what that is).
    pub env: AgentEnv,
}

/// Normalized event emitted while a turn runs.
#[derive(Debug, Clone, PartialEq)]
pub enum HarnessEvent {
    SessionStarted {
        session_id: String,
    },
    /// A new block of assistant text begins. Text of separate blocks belongs
    /// in separate paragraphs; the deltas themselves carry no separator.
    TextBlockStarted,
    AssistantText {
        text: String,
    },
    ToolUse {
        name: String,
        summary: String,
    },
    TurnCompleted {
        session_id: String,
        is_error: bool,
        result_text: Option<String>,
    },
    Failed {
        message: String,
    },
    /// The tokens and cost the run reported, from its `result` line; it
    /// comes just before that line's `TurnCompleted`, or alone when the line
    /// has no session id and so completes no turn.
    Usage(TurnUsage),
    /// What the CLI said about one of the plan's windows.
    RateLimit(RateLimitReading),
}

#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    /// The harness program could not be started, in a folder that is there:
    /// it is not installed, or cannot be run.
    #[error("failed to spawn harness process: {0}")]
    Spawn(#[source] std::io::Error),
    /// Nothing is at the path the run was to work in, or it is not a folder:
    /// a repository that was moved or deleted, a worktree that was removed.
    #[error("no working folder at {}", .0.display())]
    MissingCwd(PathBuf),
    #[error("harness run timed out")]
    Timeout,
    #[error("harness run failed: {0}")]
    Failed(String),
    #[error("invalid harness output: {0}")]
    InvalidOutput(String),
    /// The program refused `option`, an option of its command line, as
    /// unknown, and its version is older than `needs`: it must be updated,
    /// and retrying cannot help. `option` is the daemon's own name for it;
    /// nothing the program printed is kept.
    #[error("{program} is older than this daemon needs ({needs} or later): it refused {option}")]
    ProgramTooOld {
        program: &'static str,
        needs: &'static str,
        option: &'static str,
    },
    /// The program refused `option` as unknown, and its version is not
    /// older than the daemon needs, or could not be read: this version of
    /// it lacks the option (a newer program can drop one), and retrying
    /// cannot help. As for [`HarnessError::ProgramTooOld`], `option` is the
    /// daemon's own name for it.
    #[error("this version of {program} lacks an option this daemon needs: {option}")]
    ProgramLacksOption {
        program: &'static str,
        option: &'static str,
    },
    /// The daemon runs no agent program: it was started under the program
    /// guard (SMITHAGENTS_NO_PROGRAM_LOOKUP exactly `1`) with no
    /// `--claude-bin`, so its harness is [`NoProgramHarness`]. Nothing was
    /// started, and its sentence says how to run agents.
    #[error(
        "Agents do not run here: this daemon was started with \
         SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that \
         variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 \
         to run agents."
    )]
    NoAgentProgram,
}

/// A single non-streaming run whose answer must match a JSON schema. Its
/// `Debug` shows the names of `env`, never a value.
///
/// A structured run reads only inside `cwd`: the program's tools refuse a
/// path outside that folder at once, without asking, whatever the prompt or
/// a file it read says; it has no tool but the adapter's read-only ones and
/// no folder but `cwd`. Every harness meets this, whatever its program; a
/// program that cannot be held to it is given no structured run.
///
/// What real runs showed, and what nobody has tried. Real runs of Claude
/// Code 2.1.332 under [`claude`]'s structured command line showed: a read
/// outside the working folder is refused at once (a file outside it, a
/// search of a folder outside it, and a plain file of the program's own
/// configuration folder); the run ends by itself with its structured
/// answer; the program's stored login works; and only the program's
/// built-in plugins, skills and agents load, and no MCP server. Not tried:
/// a symbolic link inside the working folder that points outside it; the
/// files the program's documentation lists as its own (its skills,
/// plugins, rules, agents and commands, and the configuration folder's
/// `CLAUDE.md`); and a sign-in the daemon assigns (`env` holding one).
#[derive(Debug, Clone)]
pub struct StructuredRequest {
    /// The agent program that runs it.
    pub program: AgentProgram,
    pub prompt: String,
    pub cwd: PathBuf,
    pub schema: serde_json::Value,
    pub model: Option<String>,
    /// As [`TurnRequest::effort`].
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    pub timeout: Duration,
    /// As [`TurnRequest::env`].
    pub env: AgentEnv,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructuredResult {
    pub value: serde_json::Value,
    /// The tokens and cost the run reported, when it reported any.
    pub usage: Option<TurnUsage>,
}

#[async_trait]
pub trait Harness: Send + Sync {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError>;

    /// One structured run, within [`StructuredRequest`]'s limit.
    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError>;
}

/// The harness of a daemon that runs no agent program: one started under
/// the program guard (SMITHAGENTS_NO_PROGRAM_LOOKUP exactly `1`) with no
/// `--claude-bin`. It starts nothing, whatever the file system holds: every
/// turn and every structured run (a polish pass) fails with
/// [`HarnessError::NoAgentProgram`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoProgramHarness;

#[async_trait]
impl Harness for NoProgramHarness {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        Err(HarnessError::NoAgentProgram)
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::NoAgentProgram)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_harness_of_no_program_fails_every_run_with_its_sentence() {
        let turn = TurnRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "hello".into(),
            cwd: PathBuf::from("/path/to/nowhere"),
            resume_session_id: None,
            model: None,
            effort: None,
            system_prompt_append: None,
            env: AgentEnv::default(),
        };
        let structured = StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "hello".into(),
            cwd: PathBuf::from("/path/to/nowhere"),
            schema: serde_json::json!({}),
            model: None,
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        };
        assert!(matches!(
            NoProgramHarness.run_turn(turn).await,
            Err(HarnessError::NoAgentProgram)
        ));
        assert!(matches!(
            NoProgramHarness.run_structured(structured).await,
            Err(HarnessError::NoAgentProgram)
        ));
        assert_eq!(
            HarnessError::NoAgentProgram.to_string(),
            "Agents do not run here: this daemon was started with \
             SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that \
             variable for everything cargo runs). Start it with \
             SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run agents."
        );
    }
}
