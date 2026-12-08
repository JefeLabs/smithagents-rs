//! The daemon's code for Strands Box (`box`): the environment every call of
//! it is given, the runner that bounds a call and ends its process group,
//! the check of its version, an agent's profile, the narrow git grant of a
//! worktree agent, the profile's parts made again before each turn, the
//! turn's arguments and record, the start sweep, and [`StrandsBox`], the
//! adapter that puts them together.
//!
//! A value never reaches `box`'s arguments or its log: a call is given its
//! environment by [`crate::child_env::set_sandbox_env`] and nothing of the
//! daemon's own beyond a short allowlist.

pub mod check;
pub mod env;
pub mod grant;
pub mod history;
pub mod profile;
pub mod rewrite;
pub mod runner;
pub mod sweep;
pub mod turn;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::AgentId;
use smithagents_plugin_host::CommandFinder;

use self::check::check_box;
use self::env::{BoxConfig, BoxEnv};
use self::grant::{grant_of, grant_tables, make_ref_folders, GitGrant};
use self::history::after_box_turn;
use self::profile::{could_not_set_up, create_profile, delete_profile, profile_name};
use self::rewrite::{edit_profile, prepare_turn, profile_file};
use self::sweep::sweep_box;
use self::turn::{run_args, BoxSorter};
use super::lookup::{sandbox_dirs, NO_SANDBOX_LOOKUP};
use super::{
    AfterTurn, SandboxAdapter, SandboxRefusal, SandboxRun, SandboxStop, SandboxTurnEnd,
    SandboxedAgent, Spawn, StderrSorter, ToolAnswer, SANDBOX_STOP_GRACE,
};

/// Strands Box's adapter. One per daemon; its state is on disk in the
/// daemon's home.
pub struct StrandsBox {
    config: BoxConfig,
    env: BoxEnv,
}

impl StrandsBox {
    /// The adapter over `config`; box's environment is read once, here.
    #[must_use]
    pub fn new(config: BoxConfig) -> StrandsBox {
        let env = BoxEnv::new(&config, Path::exists);
        StrandsBox { config, env }
    }

    /// The `box` the start sweep runs, found through the daemon's own
    /// environment as the sandbox service's lookup folders are (its `PATH`,
    /// then the usual install folders); none when that environment holds the
    /// lookup guard, which keeps a daemon from finding a tool by itself.
    fn box_file(&self) -> Option<PathBuf> {
        let value = |name: &str| {
            self.config
                .env
                .iter()
                .rev()
                .find(|(set, _)| set == name)
                .map(|(_, value)| value.clone())
        };
        if value(NO_SANDBOX_LOOKUP).is_some_and(|guard| guard == "1") {
            return None;
        }
        let path = value("PATH");
        let dirs = sandbox_dirs(path.as_deref(), self.config.user_home.as_deref());
        CommandFinder::new(dirs).quiet().find("box")
    }

    /// The git grant of a worktree agent, written into its profile and its
    /// ref folders made; nothing for a folder agent.
    async fn write_grant(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal> {
        let Some(grant) = grant_of(agent).await? else {
            return Ok(());
        };
        let file = profile_file(&self.config.box_home(), agent.id);
        let tables = grant.clone();
        tokio::task::spawn_blocking(move || edit_profile(&file, |doc| grant_tables(doc, &tables)))
            .await
            .map_err(|_| could_not_set_up("its profile could not be written"))??;
        make_folders(grant).await
    }

    /// What box is given for a turn: the agent's fixed variables, then the
    /// value of each sign-in, inject and plain name the environment holds
    /// (less box's own names, which the environment sets last).
    fn turn_env(&self, run: &SandboxRun) -> Vec<(OsString, OsString)> {
        let fixed = run
            .agent
            .fixed_env
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let routed = run
            .routes
            .sign_in
            .iter()
            .map(String::as_str)
            .chain(
                run.routes
                    .inject
                    .iter()
                    .map(|route| route.variable.as_str()),
            )
            .chain(run.routes.plain.iter().map(String::as_str))
            .filter_map(|name| {
                run.env
                    .get(name)
                    .map(|value| (OsString::from(name), OsString::from(value.expose())))
            });
        self.env.with(fixed.chain(routed))
    }
}

/// Makes the ref and log folders of `grant` on a blocking thread.
async fn make_folders(grant: GitGrant) -> Result<(), SandboxRefusal> {
    let unreadable = || could_not_set_up("its repository could not be read");
    tokio::task::spawn_blocking(move || make_ref_folders(&grant))
        .await
        .map_err(|_| unreadable())?
        .map_err(|_| unreadable())
}

#[async_trait]
impl SandboxAdapter for StrandsBox {
    fn wraps(&self) -> Vec<AgentProgram> {
        vec![AgentProgram::ClaudeCode]
    }

    async fn check(&self, file: &Path) -> ToolAnswer {
        check_box(file, &self.env, &self.config).await
    }

    /// The profile, then a worktree's git grant; a step that fails after the
    /// profile was made deletes it before the refusal is answered.
    async fn prepare(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal> {
        create_profile(&agent.tool, &self.env, &self.config, agent).await?;
        let Err(refusal) = self.write_grant(agent).await else {
            return Ok(());
        };
        let name = profile_name(agent.id);
        if delete_profile(&agent.tool, &self.env, &self.config, &name)
            .await
            .is_err()
        {
            tracing::warn!(
                agent_id = %agent.id,
                "a Strands Box profile was not deleted; left to the sweep"
            );
        }
        Err(refusal)
    }

    fn own_branch_folder(&self) -> bool {
        true
    }

    async fn before_turn(&self, run: &SandboxRun) -> Result<(), SandboxRefusal> {
        prepare_turn(&self.config.box_home(), run).await
    }

    /// `box run`: the program's own file is the profile's, never this one.
    fn turn_command(
        &self,
        run: &SandboxRun,
        _program_file: &Path,
        program_args: Vec<String>,
    ) -> Spawn {
        Spawn {
            file: run.agent.tool.clone(),
            args: run_args(run.agent.id, program_args),
            env: self.turn_env(run),
            cwd: run.agent.folder.clone(),
        }
    }

    fn stderr_sorter(&self, run: &Arc<SandboxRun>) -> Box<dyn StderrSorter> {
        Box::new(BoxSorter::new(
            Arc::clone(run),
            self.config.user_home.clone(),
        ))
    }

    fn stop(&self) -> SandboxStop {
        SandboxStop {
            grace: SANDBOX_STOP_GRACE,
        }
    }

    async fn after_turn(&self, run: &SandboxRun, _turn: &SandboxTurnEnd) -> AfterTurn {
        after_box_turn(&run.agent.tool, &self.env, &self.config, run).await
    }

    /// Box removes a profile with its boxes, so `discard` changes nothing.
    async fn remove(&self, agent: &SandboxedAgent, _discard: bool) -> Result<(), SandboxRefusal> {
        let name = profile_name(agent.id);
        delete_profile(&agent.tool, &self.env, &self.config, &name).await
    }

    async fn sweep(&self, keep: &[AgentId]) {
        if let Some(file) = self.box_file() {
            sweep_box(&file, &self.env, &self.config, keep).await;
        }
    }
}
