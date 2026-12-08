//! The sandbox of a new agent: what the request asked for, what the runtime's
//! default gives, and the refusals that need no tool to be looked at.

use smithagents_core::agent::Isolation;
use smithagents_core::sandbox::{SandboxChoice, SandboxKind};

use super::ServiceError;
use crate::sandbox::service::not_provided;
use crate::sandbox::{SandboxCode, SandboxRefusal};

/// The sentence of `sandbox_not_for_container`.
pub const NOT_FOR_CONTAINER: &str =
    "A container already keeps the agent apart; a sandbox guards a folder or a worktree.";

/// The sandbox of a new agent: a named one for a container agent is
/// `sandbox_not_for_container`; `none` is none; absent is `default` for a
/// folder or worktree agent and none for a container agent.
pub(crate) fn new_agent_sandbox(
    asked: Option<SandboxChoice>,
    isolation: Isolation,
    default: Option<SandboxKind>,
) -> Result<Option<SandboxKind>, ServiceError> {
    let named = match asked {
        Some(SandboxChoice::None) => return Ok(None),
        Some(SandboxChoice::StrandsBox) => Some(SandboxKind::StrandsBox),
        Some(SandboxChoice::DockerSandboxes) => Some(SandboxKind::DockerSandboxes),
        None => None,
    };
    if isolation == Isolation::Container {
        return match named {
            Some(_) => Err(not_for_container()),
            None => Ok(None),
        };
    }
    Ok(named.or(default))
}

/// A container agent is never made in a sandbox.
pub(super) fn not_for_container() -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal {
        code: SandboxCode::NotForContainer,
        sentence: NOT_FOR_CONTAINER.to_owned(),
    })
}

/// What a sandboxed agent is answered until its sandbox can be checked: the
/// tool is not available, so nothing is made.
pub(super) fn not_available(kind: SandboxKind) -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal {
        code: SandboxCode::Unavailable,
        sentence: not_provided(kind),
    })
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;

    #[test]
    fn a_new_agent_s_sandbox() {
        use {Isolation::*, SandboxChoice as C, SandboxKind::*};
        assert_eq!(
            new_agent_sandbox(None, Worktree, Some(StrandsBox)).unwrap(),
            Some(StrandsBox)
        );
        assert_eq!(
            new_agent_sandbox(None, Folder, Some(DockerSandboxes)).unwrap(),
            Some(DockerSandboxes)
        );
        assert_eq!(
            new_agent_sandbox(None, Container, Some(StrandsBox)).unwrap(),
            None
        );
        assert_eq!(
            new_agent_sandbox(Some(C::None), Worktree, Some(StrandsBox)).unwrap(),
            None
        );
        assert_eq!(
            new_agent_sandbox(Some(C::DockerSandboxes), Worktree, None).unwrap(),
            Some(DockerSandboxes)
        );
        let refused = new_agent_sandbox(Some(C::StrandsBox), Container, None).unwrap_err();
        assert_eq!(
            refused.status_and_code(),
            (StatusCode::BAD_REQUEST, "sandbox_not_for_container")
        );
        assert_eq!(refused.to_string(), NOT_FOR_CONTAINER);
        assert_eq!(
            new_agent_sandbox(Some(C::None), Container, None).unwrap(),
            None
        );
    }
}
