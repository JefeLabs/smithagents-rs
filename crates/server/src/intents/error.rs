use super::*;

#[derive(Debug, thiserror::Error)]
pub enum IntentError {
    #[error("intent not found")]
    NotFound,
    #[error("repo not found")]
    RepoNotFound,
    #[error("agent not found")]
    AgentNotFound,
    /// Wrong state, or (`phase` set) a draft in the wrong phase.
    #[error("intent is {}, expected {expected}", state_text(.actual, .phase))]
    InvalidState {
        expected: &'static str,
        actual: IntentState,
        phase: Option<Phase>,
    },
    #[error("intent is being polished")]
    Polishing,
    /// The question was answered or skipped before (HTTP 409).
    #[error("question already answered")]
    AlreadyAnswered,
    #[error("{0}")]
    Invalid(String),
    /// A model of the agent defaults is not a model name (HTTP 400).
    #[error("{INVALID_MODEL}")]
    InvalidModel,
    /// The default isolation of the agent defaults is `folder` (HTTP 400).
    #[error("{INVALID_ISOLATION}")]
    InvalidIsolation,
    /// The container settings of the agent defaults are not valid (HTTP 400).
    #[error("{INVALID_ISOLATION_SETTINGS}")]
    InvalidIsolationSettings,
    /// The sandbox settings of the agent defaults break a rule (HTTP 400);
    /// the sentence names the rule, never what was typed. It is logged as
    /// that sentence: the rule is a constant that holds nothing typed.
    #[error("{INVALID_SANDBOX_SETTINGS}: {0}.")]
    InvalidSandboxSettings(&'static str),
    #[error("dependency would create a cycle")]
    DependencyCycle,
    #[error("dependency is in a different repository")]
    DependencyCrossRepo,
    /// The intent has a feedback origin: the files it was made from are on
    /// a branch of its repository, so it cannot move to another one (HTTP
    /// 409).
    #[error("This intent's evidence is in its repository, so the repository cannot be changed.")]
    EvidenceInRepo,
    /// The intent has a fixed dependency, which must stay in its repository
    /// (HTTP 409).
    #[error(
        "This intent depends on another intent in its repository, so the repository cannot be changed."
    )]
    FixedDependency,
    /// The agent's worktree could not be made from the intent's base branch
    /// (HTTP 409); what git said is not kept.
    #[error("The intent's base branch could not be checked out.")]
    BaseBranchFailed,
    /// The intent names a branch to start from, or files on one, and its
    /// repository has no source control (HTTP 409).
    #[error("This intent needs a repository with source control.")]
    NeedsSourceControl,
    /// The intent's program cannot run on this runtime (HTTP 409); the
    /// message is the program's sentence for a start. Nothing is made.
    #[error("{0}")]
    ProgramUnavailable(String),
    /// The intent's program is held on this runtime (HTTP 409); the message
    /// is the hold's sentence. Nothing is made.
    #[error("{0}")]
    ProgramHeld(String),
    #[error(transparent)]
    Service(ServiceError),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A detached intent operation panicked or was cancelled.
    #[error("internal error")]
    Panicked,
}

impl From<ServiceError> for IntentError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::RepoNotFound => IntentError::RepoNotFound,
            ServiceError::AgentNotFound => IntentError::AgentNotFound,
            ServiceError::Store(s) => IntentError::Store(s),
            other => IntentError::Service(other),
        }
    }
}

impl IntentError {
    /// Stable machine code for the API.
    pub fn code(&self) -> &'static str {
        match self {
            IntentError::NotFound => "intent_not_found",
            IntentError::RepoNotFound => "repo_not_found",
            IntentError::AgentNotFound => "agent_not_found",
            IntentError::InvalidState { .. } => "invalid_state",
            IntentError::Polishing => "polishing",
            IntentError::AlreadyAnswered => "already_answered",
            IntentError::Invalid(_) => "invalid",
            IntentError::InvalidModel => "invalid_model",
            IntentError::InvalidIsolation => "invalid_isolation",
            IntentError::InvalidIsolationSettings => "invalid_isolation_settings",
            IntentError::InvalidSandboxSettings(_) => "invalid_sandbox_settings",
            IntentError::DependencyCycle => "dependency_cycle",
            IntentError::DependencyCrossRepo => "dependency_cross_repo",
            IntentError::EvidenceInRepo => "evidence_in_repo",
            IntentError::FixedDependency => "fixed_dependency",
            IntentError::BaseBranchFailed => "base_branch_failed",
            IntentError::NeedsSourceControl => "needs_source_control",
            IntentError::ProgramUnavailable(_) => "program_unavailable",
            IntentError::ProgramHeld(_) => "program_held",
            IntentError::Service(_) => "service_error",
            IntentError::Store(_) => "store_error",
            IntentError::Panicked => "internal",
        }
    }

    /// The error as the daemon's log gives it: its message, but for a
    /// wrapped agent-service error what [`ServiceError::logged`] gives (the
    /// class only of an agent environment that did not resolve, whose
    /// sentence names variables of `secrets.toml`).
    pub(crate) fn logged(&self) -> Cow<'_, str> {
        match self {
            IntentError::Service(inner) => inner.logged(),
            // Its sentence can name a file a flag gave: the class only.
            IntentError::ProgramUnavailable(_) => Cow::Borrowed(PROGRAM_UNAVAILABLE_CLASS),
            // Its sentence holds the program's name and the hold's kind
            // only; the log says the class, as for every refusal.
            IntentError::ProgramHeld(_) => Cow::Borrowed(PROGRAM_HELD_CLASS),
            IntentError::Panicked => Cow::Borrowed("service task failed"),
            // Every other variant by name, so that a new one is logged only
            // once someone decides how.
            IntentError::NotFound
            | IntentError::RepoNotFound
            | IntentError::AgentNotFound
            | IntentError::InvalidState { .. }
            | IntentError::Polishing
            | IntentError::AlreadyAnswered
            | IntentError::Invalid(_)
            | IntentError::InvalidModel
            | IntentError::InvalidIsolation
            | IntentError::InvalidIsolationSettings
            | IntentError::InvalidSandboxSettings(_)
            | IntentError::DependencyCycle
            | IntentError::DependencyCrossRepo
            | IntentError::EvidenceInRepo
            | IntentError::FixedDependency
            | IntentError::BaseBranchFailed
            | IntentError::NeedsSourceControl
            | IntentError::Store(_) => Cow::Owned(self.to_string()),
        }
    }

    /// The HTTP status and the code this error is answered with, wherever it
    /// is answered: a wrapped agent-service error keeps that error's own.
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        let status = match self {
            IntentError::Service(inner) => return inner.status_and_code(),
            IntentError::NotFound | IntentError::RepoNotFound | IntentError::AgentNotFound => {
                S::NOT_FOUND
            }
            IntentError::InvalidState { .. }
            | IntentError::Polishing
            | IntentError::AlreadyAnswered
            | IntentError::DependencyCycle
            | IntentError::DependencyCrossRepo
            | IntentError::EvidenceInRepo
            | IntentError::FixedDependency
            | IntentError::BaseBranchFailed
            | IntentError::NeedsSourceControl
            | IntentError::ProgramUnavailable(_)
            | IntentError::ProgramHeld(_) => S::CONFLICT,
            IntentError::Invalid(_)
            | IntentError::InvalidModel
            | IntentError::InvalidIsolation
            | IntentError::InvalidIsolationSettings
            | IntentError::InvalidSandboxSettings(_) => S::BAD_REQUEST,
            IntentError::Store(_) | IntentError::Panicked => S::INTERNAL_SERVER_ERROR,
        };
        (status, self.code())
    }
}
