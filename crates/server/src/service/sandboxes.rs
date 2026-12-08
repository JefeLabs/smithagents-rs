//! The sandbox of a new agent: what the request asked for, what the runtime's
//! default gives, and the refusals that need no tool to be looked at.

use std::path::Path;

use smithagents_core::agent::{Agent, AgentProgram, Isolation};
use smithagents_core::ids::RepoId;
use smithagents_core::sandbox::{AgentSandbox, SandboxChoice, SandboxKind};

use super::{discard_unsaved, AgentService, CreateAgentOptions, ServiceError};
use crate::sandbox::routes::route_table;
use crate::sandbox::service::{does_not_guard, not_provided, ReadySandbox};
use crate::sandbox::{SandboxCode, SandboxRefusal, SandboxedAgent};
use crate::secrets::AgentEnv;

/// The sentence of `sandbox_not_for_container`.
pub const NOT_FOR_CONTAINER: &str =
    "A container already keeps the agent apart; a sandbox guards a folder or a worktree.";

/// The sentence of `sandbox_sign_in_needs_variable`.
pub const SIGN_IN_NEEDS_VARIABLE: &str = "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a sandbox cannot use. Add ANTHROPIC_API_KEY to [agent_env] in secrets.toml (or, for Strands Box, CLAUDE_CODE_OAUTH_TOKEN, which claude setup-token prints).";

/// `PROVIDER does not run PROGRAM here yet. Choose Claude Code, or no
/// sandbox.`
pub fn program_unsupported(kind: SandboxKind, program: AgentProgram) -> String {
    format!(
        "{} does not run {} here yet. Choose Claude Code, or no sandbox.",
        kind.label(),
        program.name()
    )
}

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

/// What a sandboxed agent is answered when no sandbox service is connected:
/// the tool is not available, so nothing is made.
fn not_available(kind: SandboxKind) -> ServiceError {
    refused(SandboxCode::Unavailable, not_provided(kind))
}

fn refused(code: SandboxCode, sentence: String) -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal { code, sentence })
}

/// What creation made of the checks: the tool and the agent's record.
pub(crate) struct NewSandbox {
    pub ready: ReadySandbox,
    pub sandbox: AgentSandbox,
}

impl AgentService {
    /// The creation checks of `opts.sandbox`, run before anything is made:
    /// `None` when the agent is made in none, else what
    /// [`Self::check_new_sandbox`] says of the repository's isolation.
    pub(super) async fn check_sandbox_of(
        &self,
        repo_id: RepoId,
        opts: &CreateAgentOptions,
    ) -> Result<Option<NewSandbox>, ServiceError> {
        let Some(kind) = opts.sandbox else {
            return Ok(None);
        };
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let isolation = if repo.is_plain() {
            Isolation::Folder
        } else {
            Isolation::Worktree
        };
        let checked = self
            .check_new_sandbox(kind, isolation, opts.program, opts.env.as_ref())
            .await?;
        Ok(Some(checked))
    }

    /// The creation checks, in a fixed order, before anything is made: the
    /// tool is provided, enabled and ready, it guards `isolation`, it wraps
    /// `program`, and the program's sign-in is a variable (`env`, else the
    /// agent environment `program` is given). The agent's `policy` is the
    /// stored defaults' Strands Box policy, for a Strands Box agent only.
    /// With no program service, or one with no sandbox service, connected,
    /// the tool is not provided: a check is never skipped.
    pub(super) async fn check_new_sandbox(
        &self,
        kind: SandboxKind,
        isolation: Isolation,
        program: AgentProgram,
        env: Option<&AgentEnv>,
    ) -> Result<NewSandbox, ServiceError> {
        let Some(programs) = self.programs() else {
            return Err(not_available(kind));
        };
        let Some(sandboxes) = programs.sandboxes() else {
            return Err(not_available(kind));
        };
        let ready = sandboxes.ready(kind).await.map_err(ServiceError::Sandbox)?;
        if !ready.provider.guards.contains(&isolation) {
            let sentence = does_not_guard(kind, isolation);
            return Err(refused(SandboxCode::Unavailable, sentence));
        }
        if !ready.provider.wraps.contains(&program) {
            let sentence = program_unsupported(kind, program);
            return Err(refused(SandboxCode::ProgramUnsupported, sentence));
        }
        let settings = self.inner.store.agent_defaults().await?.isolation.sandbox;
        let resolved;
        let env = match env {
            Some(env) => env,
            None => {
                resolved = self.agent_env(program).await?;
                &resolved
            }
        };
        let rules = programs.rules();
        let table = route_table(kind, program, env.names(), &rules, &settings.routes);
        if table.sign_in.is_empty() {
            return Err(refused(
                SandboxCode::SignInNeedsVariable,
                SIGN_IN_NEEDS_VARIABLE.to_owned(),
            ));
        }
        let policy = (kind == SandboxKind::StrandsBox).then_some(settings.strands_box.policy);
        Ok(NewSandbox {
            ready,
            sandbox: AgentSandbox {
                provider: kind,
                policy,
            },
        })
    }

    /// The tool's `prepare` for `agent`, whose folder or worktree is made and
    /// whose row is not yet saved. A refusal takes back what was made in the
    /// repository at `repository` (`base`: the worktree's base) and is the
    /// answer as the adapter gave it.
    pub(super) async fn prepare_sandbox(
        &self,
        new: &NewSandbox,
        agent: &Agent,
        repository: &Path,
        base: Option<&str>,
    ) -> Result<(), ServiceError> {
        let run = SandboxedAgent {
            id: agent.id,
            kind: new.sandbox.provider,
            sandbox: new.sandbox,
            isolation: agent.isolation,
            program: agent.program,
            folder: agent.worktree_path.clone(),
            repository: repository.to_path_buf(),
            branch: agent.branch.clone(),
            tool: new.ready.file.clone(),
            fixed_env: new.ready.provider.fixed_env(),
        };
        if let Err(refusal) = new.ready.adapter.prepare(&run).await {
            if let Some(base) = base {
                discard_unsaved(repository, agent, base).await;
            }
            return Err(ServiceError::Sandbox(refusal));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;

    #[test]
    fn the_program_unsupported_sentence() {
        assert_eq!(
            program_unsupported(SandboxKind::StrandsBox, AgentProgram::Agy),
            "Strands Box does not run agy here yet. Choose Claude Code, or no sandbox."
        );
    }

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
