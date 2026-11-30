//! Agent harness abstraction: runs one conversational turn and streams events.

pub mod claude;
pub mod claude_parser;
#[cfg(feature = "test-util")]
pub mod fake;
pub mod structured;

use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use smithagents_core::limits::{RateLimitReading, TurnUsage};

use crate::secrets::AgentEnv;

/// Everything needed to run a single turn. Its `Debug` shows the names of
/// `env`, never a value.
#[derive(Debug, Clone)]
pub struct TurnRequest {
    pub prompt: String,
    pub cwd: PathBuf,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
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
    /// The program refused an option of the command line as unknown: it is
    /// older than the daemon needs, and retrying cannot help. `line` is the
    /// refusal as the program wrote it, for the log only.
    #[error("{program} is older than this daemon needs ({needs} or later): {line}")]
    ProgramTooOld {
        program: &'static str,
        needs: &'static str,
        line: String,
    },
}

/// A single non-streaming run whose answer must match a JSON schema. Its
/// `Debug` shows the names of `env`, never a value.
///
/// A structured run reads only inside `cwd`: the program's tools refuse a
/// path outside that folder at once, without asking, whatever the prompt or
/// a file it read says; it has no tool but `allowed_tools` and no folder but
/// `cwd`. Every harness meets this, whatever its program; a program that
/// cannot be held to it is given no structured run.
#[derive(Debug, Clone)]
pub struct StructuredRequest {
    pub prompt: String,
    pub cwd: PathBuf,
    pub schema: serde_json::Value,
    pub model: Option<String>,
    pub system_prompt_append: Option<String>,
    pub allowed_tools: Vec<String>,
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
