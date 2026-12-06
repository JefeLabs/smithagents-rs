//! What a container agent is refused with: the codes, and the sentences a
//! person reads. A sentence may name a variable, an image or a file, so a
//! refusal is logged and printed by its code only.

use std::fmt;

use axum::http::StatusCode;
use smithagents_core::agent::AgentProgram;

use crate::engine::call::LINE_MAX;

/// The stable code of a container refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerCode {
    Unavailable,
    ImageMissing,
    FromBranch,
    ProgramUnsupported,
    SignInNeedsToken,
    EnvCollision,
    WorkMissing,
    CloneFailed,
    NeedsRemote,
    RemoteNotHttps,
    UndeliveredWork,
    NeedsContainer,
    NothingToDeliver,
    DeliveryCredentialMissing,
    DeliveryFailed,
}

impl ContainerCode {
    /// Every code, in the order the design lists them.
    pub const ALL: [ContainerCode; 15] = [
        ContainerCode::Unavailable,
        ContainerCode::ImageMissing,
        ContainerCode::FromBranch,
        ContainerCode::ProgramUnsupported,
        ContainerCode::SignInNeedsToken,
        ContainerCode::EnvCollision,
        ContainerCode::WorkMissing,
        ContainerCode::CloneFailed,
        ContainerCode::NeedsRemote,
        ContainerCode::RemoteNotHttps,
        ContainerCode::UndeliveredWork,
        ContainerCode::NeedsContainer,
        ContainerCode::NothingToDeliver,
        ContainerCode::DeliveryCredentialMissing,
        ContainerCode::DeliveryFailed,
    ];

    /// The word the wire carries in an error body.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "container_unavailable",
            Self::ImageMissing => "container_image_missing",
            Self::FromBranch => "container_from_branch",
            Self::ProgramUnsupported => "container_program_unsupported",
            Self::SignInNeedsToken => "container_sign_in_needs_token",
            Self::EnvCollision => "container_env_collision",
            Self::WorkMissing => "container_work_missing",
            Self::CloneFailed => "container_clone_failed",
            Self::NeedsRemote => "needs_remote",
            Self::RemoteNotHttps => "remote_not_https",
            Self::UndeliveredWork => "undelivered_work",
            Self::NeedsContainer => "needs_container",
            Self::NothingToDeliver => "nothing_to_deliver",
            Self::DeliveryCredentialMissing => "delivery_credential_missing",
            Self::DeliveryFailed => "delivery_failed",
        }
    }

    /// 502 for a clone or a push that failed, else 409.
    pub fn status(self) -> StatusCode {
        match self {
            Self::CloneFailed | Self::DeliveryFailed => StatusCode::BAD_GATEWAY,
            Self::Unavailable
            | Self::ImageMissing
            | Self::FromBranch
            | Self::ProgramUnsupported
            | Self::SignInNeedsToken
            | Self::EnvCollision
            | Self::WorkMissing
            | Self::NeedsRemote
            | Self::RemoteNotHttps
            | Self::UndeliveredWork
            | Self::NeedsContainer
            | Self::NothingToDeliver
            | Self::DeliveryCredentialMissing => StatusCode::CONFLICT,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only: a sentence may
/// name a variable, an image or a file.
#[derive(Clone, PartialEq, Eq)]
pub struct ContainerRefusal {
    pub code: ContainerCode,
    pub sentence: String,
}

impl ContainerRefusal {
    pub fn new(code: ContainerCode, sentence: impl Into<String>) -> ContainerRefusal {
        ContainerRefusal {
            code,
            sentence: sentence.into(),
        }
    }
}

impl fmt::Debug for ContainerRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ContainerRefusal")
            .field(&self.code.code())
            .finish()
    }
}

pub const FROM_BRANCH: &str =
    "A container starts from the remote's default branch, not from a branch of this computer.";
pub const NEEDS_REMOTE: &str = "A container delivers its work as a pull request, so the repository needs a remote. This one has none.";
pub const REMOTE_NOT_HTTPS: &str = "A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree.";
pub const SIGN_IN_NEEDS_TOKEN: &str = "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a container cannot use. Give it a token: add CLAUDE_CODE_OAUTH_TOKEN to [agent_env] in secrets.toml (claude setup-token prints one).";
pub const WORK_MISSING: &str = "The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent.";
pub const UNDELIVERED_WORK: &str = "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work.";
pub const NEEDS_CONTAINER: &str = "Only an agent in a container delivers by a push.";
pub const NOTHING_TO_DELIVER: &str = "This agent has no commits to deliver.";
pub const DELIVERY_CREDENTIAL_MISSING: &str = "Delivering needs a token for the repository's host. Add [container_git] with a token to secrets.toml.";

/// The line a clone or a push gives when it does not finish in its time.
pub const NOT_IN_TIME: &str = "it did not finish in time";

/// The sentence for a program that does not run in a container.
pub fn program_unsupported(program: AgentProgram) -> String {
    format!(
        "{} does not run in a container yet. Choose Claude Code, or a worktree.",
        program.name()
    )
}

/// The sentence for a variable the container engine's command needs.
pub fn env_collision(name: &str) -> String {
    format!(
        "The variable {name} is one the container engine's command needs here, so an agent in a container cannot be given it. Use another name."
    )
}

/// `lead`, `line` (one trailing `.` dropped: git's lines often end in one,
/// then cut to [`LINE_MAX`] characters) and a closing `.`.
fn with_line(lead: &str, line: &str) -> String {
    let line = line.strip_suffix('.').unwrap_or(line);
    let line: String = line.chars().take(LINE_MAX).collect();
    format!("{lead}{line}.")
}

/// "The clone of the repository failed: LINE." `line` is already masked.
pub fn clone_failed(line: &str) -> String {
    with_line("The clone of the repository failed: ", line)
}

/// "The push to origin failed: LINE." `line` is already masked.
pub fn delivery_failed(line: &str) -> String {
    with_line("The push to origin failed: ", line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::ServiceError;

    #[test]
    fn each_code_has_its_wire_word_status_and_a_quiet_debug() {
        let words: Vec<&str> = ContainerCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            words,
            [
                "container_unavailable",
                "container_image_missing",
                "container_from_branch",
                "container_program_unsupported",
                "container_sign_in_needs_token",
                "container_env_collision",
                "container_work_missing",
                "container_clone_failed",
                "needs_remote",
                "remote_not_https",
                "undelivered_work",
                "needs_container",
                "nothing_to_deliver",
                "delivery_credential_missing",
                "delivery_failed"
            ]
        );
        for c in ContainerCode::ALL {
            let bad_gateway = matches!(
                c,
                ContainerCode::CloneFailed | ContainerCode::DeliveryFailed
            );
            assert_eq!(
                c.status(),
                if bad_gateway {
                    StatusCode::BAD_GATEWAY
                } else {
                    StatusCode::CONFLICT
                }
            );
        }
        let e = ServiceError::Container(ContainerRefusal::new(
            ContainerCode::EnvCollision,
            env_collision("SA_SECRET_NAME"),
        ));
        assert_eq!(
            e.status_and_code(),
            (StatusCode::CONFLICT, "container_env_collision")
        );
        assert_eq!(
            e.to_string(),
            "The variable SA_SECRET_NAME is one the container engine's command needs here, so an agent in a container cannot be given it. Use another name."
        );
        assert_eq!(e.logged(), "refused: container_env_collision");
        assert!(!format!("{e:?}").contains("SA_SECRET_NAME"));
        assert_eq!(
            program_unsupported(AgentProgram::Agy),
            "agy does not run in a container yet. Choose Claude Code, or a worktree."
        );
        assert_eq!(
            clone_failed(&"x".repeat(300)).len(),
            "The clone of the repository failed: .".len() + 200
        );
        assert_eq!(
            delivery_failed("fatal: Authentication failed"),
            "The push to origin failed: fatal: Authentication failed."
        );
        assert_eq!(
            clone_failed("fatal: Could not read from remote repository."),
            "The clone of the repository failed: fatal: Could not read from remote repository."
        );
    }

    #[test]
    fn the_fixed_sentences_are_the_design_s() {
        assert_eq!(
            FROM_BRANCH,
            "A container starts from the remote's default branch, not from a branch of this computer."
        );
        assert_eq!(
            NEEDS_REMOTE,
            "A container delivers its work as a pull request, so the repository needs a remote. This one has none."
        );
        assert_eq!(
            REMOTE_NOT_HTTPS,
            "A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree."
        );
        assert_eq!(
            SIGN_IN_NEEDS_TOKEN,
            "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a container cannot use. Give it a token: add CLAUDE_CODE_OAUTH_TOKEN to [agent_env] in secrets.toml (claude setup-token prints one)."
        );
        assert_eq!(
            WORK_MISSING,
            "The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent."
        );
        assert_eq!(
            UNDELIVERED_WORK,
            "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work."
        );
        assert_eq!(
            NEEDS_CONTAINER,
            "Only an agent in a container delivers by a push."
        );
        assert_eq!(NOTHING_TO_DELIVER, "This agent has no commits to deliver.");
        assert_eq!(
            DELIVERY_CREDENTIAL_MISSING,
            "Delivering needs a token for the repository's host. Add [container_git] with a token to secrets.toml."
        );
        assert_eq!(NOT_IN_TIME, "it did not finish in time");
    }

    #[test]
    fn a_refusal_debug_prints_the_code_only() {
        let r = ContainerRefusal::new(
            ContainerCode::ImageMissing,
            "The image secret-image is gone",
        );
        let shown = format!("{r:?}");
        assert!(shown.contains("container_image_missing") && !shown.contains("secret-image"));
    }
}
