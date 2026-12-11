//! Agent harness abstraction: runs one conversational turn and streams events.

pub mod claude;
pub mod claude_parser;
#[cfg(feature = "test-util")]
pub mod fake;
pub mod programs;
pub(crate) mod run;
pub mod structured;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use smithagents_core::agent::{AgentProgram, Effort, TurnMode};
use smithagents_core::limits::{RateLimitReading, TurnUsage};

use crate::engine::container::{InFlight, Labels, Limits};
use crate::sandbox::SandboxRun;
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
    /// Where the program runs.
    pub place: TurnPlace,
    /// What the turn may do: answer, write a plan, or work. Only a program
    /// with a line for the mode runs it; any other is refused before it
    /// starts.
    pub mode: TurnMode,
}

/// Where a turn's program runs.
#[derive(Debug, Clone, Default)]
pub enum TurnPlace {
    /// On this computer, in `TurnRequest::cwd`.
    #[default]
    Host,
    /// In a container of the container engine.
    Container(ContainerRun),
    /// Around a sandbox tool's process, which its adapter builds. Never a
    /// container, and never the host's own process. The run's `env` and the
    /// adapter's spawn `cwd` are the only sources of the turn's environment
    /// and folder: the request's `env` and `cwd` are not read for it.
    Sandboxed(Arc<SandboxRun>),
}

impl TurnPlace {
    /// Whether the turn signs in with what a container or a sandbox carries,
    /// not as this computer's program does: its sign-in readings are
    /// another's, so they never hold this computer's program and never
    /// count for the key-source notice.
    #[must_use]
    pub fn signs_in_inside(&self) -> bool {
        matches!(self, TurnPlace::Container(_) | TurnPlace::Sandboxed(_))
    }
}

/// A turn in a container. `Debug` prints the agent and the limits only: no
/// path, no image.
#[derive(Clone)]
pub struct ContainerRun {
    /// The engine's file: the engine check's `ReadyEngine.file`.
    pub file: PathBuf,
    pub image: String,
    pub labels: Labels,
    pub limits: Limits,
    /// This daemon's containers in flight; the guard puts the turn's there.
    pub in_flight: InFlight,
}

impl fmt::Debug for ContainerRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerRun")
            .field("agent", &self.labels.agent)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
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
    /// The program refused the run's sign-in: the category only, never the
    /// program's own sentence, so the event has no text to log or mask.
    Refusal(Refusal),
    /// What the run's own lines say of the sign-in it ran under: no text,
    /// so nothing to log or mask.
    SignIn(SignInReading),
    /// The program refused one of the turn's own options as unknown: the
    /// program hold does not count it, unless the run began before it (text
    /// or a tool use first), which then reads as any run's. Just before the
    /// run's `Failed`, whose message is then the daemon's sentence. Internal:
    /// it is never stored or published.
    OptionRefused,
}

/// One thing a run's lines say of the sign-in it ran under. Fixed words, a
/// presence and a time: never text the program wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInReading {
    /// Where the program says its key came from (the init line's
    /// `apiKeySource`).
    KeySource(KeySource),
    /// The run's `result` line has an `api_error_status` member, null or not.
    ResultCarriesStatus,
    /// When the program says its login ends (a `result` line's
    /// `credential_expires_at`).
    CredentialExpiresAt(chrono::DateTime<chrono::Utc>),
}

/// Where Claude Code says the key of a run came from: its four spellings of
/// `apiKeySource`; any other spelling is no reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    /// `ANTHROPIC_API_KEY`.
    AnthropicApiKey,
    /// `apiKeyHelper`.
    ApiKeyHelper,
    /// `/login managed key`.
    LoginManagedKey,
    /// `none`.
    None,
}

/// What kind of sign-in refusal a program's output showed. A run's output can
/// show one in two lines (the turn's message and its result); each reads as
/// the same category or as another, and a later reading tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The program's own `authentication_failed`: a key or token it refused.
    AuthenticationFailed,
    /// The account is on hold (`account_on_hold`).
    AccountOnHold,
    /// The account's organization does not allow it (`oauth_org_not_allowed`).
    OrganizationNotAllowed,
    /// A result with HTTP status 401 and no category of its own.
    Unauthorized,
    /// The program has no sign-in at all (`api_error` of `no_credential`).
    NotSignedIn,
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
    /// The program refused its sign-in: a result that is an error with HTTP
    /// status 401, or with no sign-in at all. The text is the program's own,
    /// kept as [`HarnessError::Failed`] keeps it.
    #[error("harness run failed: {0}")]
    Refused(String),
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
    /// The program cannot run here now: which one, and the sentence that says
    /// why ([`crate::programs::Unusable`]'s). Its `Display` is the sentence,
    /// for a turn's message and a pass's; a log takes the program's name and
    /// the class only, since the sentence of a flag's file that is gone names
    /// that file.
    #[error("{sentence}")]
    ProgramUnavailable {
        program: AgentProgram,
        sentence: String,
    },
    /// The turn's mode is not one its program can run here, so nothing was
    /// started: the sentence that says why (`MODE_UNSUPPORTED` or
    /// `MODE_UNAVAILABLE`), a fixed text.
    #[error("{sentence}")]
    ModeRefused { sentence: &'static str },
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
