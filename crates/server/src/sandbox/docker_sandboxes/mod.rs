//! Docker Sandboxes (`sbx`): one sandbox per agent, a clone of the repository
//! or the agent's folder, started for each turn and stopped after it. Every
//! call begins `--no-input` and is given only sbx's own environment; a value
//! reaches sbx on stdin only; nothing sbx prints is logged.
//!
//! The pieces are the modules; [`DockerSandboxes`] puts them together as the
//! daemon's adapter for the tool.

pub mod back;
pub mod check;
pub mod close;
pub mod create;
pub mod env;
pub mod name;
pub mod record;
pub mod runner;
pub mod state;
pub mod turn;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::AgentId;
use tokio::time::Instant;

use self::back::{
    after_steps, forget_secrets, locked_call, locked_call_until, remove_each, remove_secrets,
    LockedUntil,
};
use self::check::check_sbx;
use self::close::is_the_agents;
use self::create::{make_sandbox, remove_sandbox, stop_args};
use self::env::SbxConfig;
use self::name::sandbox_name;
use self::state::AgentFile;
use self::turn::{
    exec_args, exit_sentence, give_key, refused, set_custom, start_saying_if_run, work_folder,
    SbxSorter, KEY_VARIABLE, START_FAILED,
};
use super::{
    AfterTurn, SandboxAdapter, SandboxRefusal, SandboxRun, SandboxStop, SandboxTurnEnd,
    SandboxedAgent, Spawn, StderrSorter, ToolAnswer, SANDBOX_STOP_GRACE,
};
use crate::repo_lock::RepoLocks;

/// Said when a turn's start cannot read the agent's file.
const FILE_UNREAD: &str = "its file could not be read";
/// Said when a turn's start cannot write the agent's file.
const FILE_NOT_WRITTEN: &str = "its file could not be written";
/// Said when the agent's file names another sandbox than this daemon's.
const NAMES_ANOTHER: &str = "its file names another sandbox";

/// What a turn's secrets are: a variable's name and the placeholder sbx made.
type Placeholders = Vec<(String, String)>;

/// Docker Sandboxes' adapter. One per daemon; its state is on disk in the
/// daemon's home, apart from the placeholders of the turns that run now.
pub struct DockerSandboxes {
    config: SbxConfig,
    /// The daemon's per-repository locks (`RepoCoordinator::git_locks`).
    locks: RepoLocks,
    /// The placeholders each running turn was given, by agent. Never held
    /// across an await.
    turns: std::sync::Mutex<HashMap<AgentId, Placeholders>>,
}

impl DockerSandboxes {
    /// The adapter over `config`, taking `locks` for the calls that write a
    /// repository's `.git/config`.
    #[must_use]
    pub fn new(config: SbxConfig, locks: RepoLocks) -> DockerSandboxes {
        DockerSandboxes {
            config,
            locks,
            turns: std::sync::Mutex::default(),
        }
    }

    /// The placeholders the turn of `agent` was given, when it was begun.
    fn turn_placeholders(&self, agent: AgentId) -> Option<Placeholders> {
        let turns = self
            .turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        turns.get(&agent).cloned()
    }

    /// The agent's file, written; whether it was.
    async fn save(&self, id: AgentId, state: &AgentFile) -> bool {
        state::write(&self.config.paths, id, state).await.is_ok()
    }

    /// After a refused start of a turn: when the file says a secret may be
    /// held, `secret rm` of the key and of the placeholders it holds (sbx may
    /// have stored the key before it refused), the file forgetting them once
    /// every removal is confirmed; then `sbx stop`, under the repository's
    /// lock (a stop rewrites its `.git/config`). A removal not confirmed
    /// leaves the file saying a secret may be held, and a stop not made
    /// leaves the sandbox running, until the agent's next turn, its close or
    /// the next start's sweep.
    async fn stop_after_refusal(&self, file: &Path, state: &mut AgentFile, id: AgentId) {
        if state.secrets_held {
            self.remove_held_after_refusal(file, state, id).await;
        }
        let stop = stop_args(&state.name);
        let stopped = locked_call(file, &self.config, &self.locks, state, stop).await;
        if !matches!(stopped, LockedUntil::Answered(true)) {
            tracing::warn!(agent_id = %id, "an agent's sandbox was not stopped after a refused turn; left to its next turn, its close or the sweep");
        }
    }

    /// The removal of what the file holds, after a refused start; the file
    /// forgets it once every removal is confirmed.
    async fn remove_held_after_refusal(&self, file: &Path, state: &mut AgentFile, id: AgentId) {
        let removed =
            remove_secrets(file, &self.config, &state.name, &state.placeholders, None).await;
        if !removed {
            tracing::warn!(agent_id = %id, "an agent's secrets were not removed after a refused turn; left to its next turn, its close or the sweep");
            return;
        }
        forget_secrets(state);
        if !self.save(id, state).await {
            tracing::warn!(agent_id = %id, "an agent's sandbox file could not be written after a refused turn; left to its next turn, its close or the sweep");
        }
    }

    /// Gives the running sandbox the turn's secrets: the agent's key (the
    /// value of `ANTHROPIC_API_KEY`, the only sign-in name sbx is ever given)
    /// and each inject route's value, each on stdin. The file says a secret
    /// may be held before the first is given, and holds the placeholders
    /// after. A custom secret sbx refuses gives the turn nothing for that
    /// variable, logged by agent id and the variable's name; the turn runs.
    ///
    /// # Errors
    /// A refusal when the key is refused or the file cannot be written; the
    /// caller has sbx stop using what the file holds and stops the sandbox.
    async fn give_secrets(
        &self,
        run: &SandboxRun,
        state: &mut AgentFile,
    ) -> Result<Placeholders, SandboxRefusal> {
        let (file, id) = (run.agent.tool.as_path(), run.agent.id);
        let wants_key = run.routes.sign_in.iter().any(|name| name == KEY_VARIABLE);
        let customs: Vec<_> = run
            .routes
            .inject
            .iter()
            .filter_map(|route| Some((route, run.env.get(&route.variable)?.expose())))
            .collect();
        let not_written = || refused(START_FAILED, FILE_NOT_WRITTEN);
        // What an earlier turn left held is taken away first, though this
        // turn is given nothing. An entry sbx did not confirm removed stays
        // in the file's list, and the new placeholders are added to what is
        // left, so a later removal asks for it again.
        let mut left: Placeholders = Vec::new();
        let mut all_removed = true;
        if state.secrets_held {
            let removed =
                remove_each(file, &self.config, &state.name, &state.placeholders, None).await;
            all_removed = removed.every();
            left = state
                .placeholders
                .iter()
                .zip(&removed.placeholders)
                .filter(|(_, confirmed)| !**confirmed)
                .map(|(entry, _)| entry.clone())
                .collect();
        }
        if !wants_key && customs.is_empty() {
            if state.secrets_held {
                if all_removed {
                    forget_secrets(state);
                } else {
                    state.placeholders = left;
                }
                if !self.save(id, state).await {
                    return Err(not_written());
                }
            }
            return Ok(Vec::new());
        }
        state.placeholders.clone_from(&left);
        state.secrets_held = true;
        if !self.save(id, state).await {
            return Err(not_written());
        }
        if wants_key {
            let key = run.env.get(KEY_VARIABLE).map_or("", |value| value.expose());
            give_key(file, &self.config, &state.name, key).await?;
        }
        let mut placeholders = Vec::new();
        for (route, value) in customs {
            match set_custom(file, &self.config, &state.name, id, route, value).await {
                Some(placeholder) => placeholders.push((route.variable.clone(), placeholder)),
                None => tracing::warn!(
                    agent_id = %id,
                    variable = %route.variable,
                    "a custom secret was refused: the turn runs without it"
                ),
            }
        }
        left.extend(placeholders.iter().cloned());
        state.placeholders = left;
        // A refusal here is answered with the removal of everything `state`
        // holds, the new placeholders among it ([`Self::stop_after_refusal`]).
        if !self.save(id, state).await {
            return Err(not_written());
        }
        Ok(placeholders)
    }
}

impl fmt::Debug for DockerSandboxes {
    // Nothing of the configuration (it holds the daemon's environment) or of
    // the turns (their placeholders).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DockerSandboxes").finish_non_exhaustive()
    }
}

#[async_trait]
impl SandboxAdapter for DockerSandboxes {
    fn wraps(&self) -> Vec<AgentProgram> {
        vec![AgentProgram::ClaudeCode]
    }

    async fn check(&self, file: &Path) -> ToolAnswer {
        check_sbx(file, &self.config).await
    }

    /// The agent's file and its sandbox, left stopped.
    async fn prepare(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal> {
        make_sandbox(&agent.tool, &self.config, &self.locks, agent).await
    }

    fn own_branch_folder(&self) -> bool {
        false
    }

    /// Starts the agent's sandbox and gives it the turn's secrets; a refusal
    /// stops it again and refuses the turn.
    async fn before_turn(&self, run: &SandboxRun) -> Result<(), SandboxRefusal> {
        let (file, id) = (run.agent.tool.as_path(), run.agent.id);
        let Some(mut state) = state::read(&self.config.paths, id).await else {
            return Err(refused(START_FAILED, FILE_UNREAD));
        };
        if !is_the_agents(&self.config, id, &state) {
            return Err(refused(START_FAILED, NAMES_ANOTHER));
        }
        if let Err((refusal, was_run)) =
            start_saying_if_run(file, &self.config, &self.locks, &state).await
        {
            // A start sbx refused or cut may have begun the sandbox (and a
            // secret held from an earlier turn may be there): it is cleared
            // up and stopped. One whose lock was not had ran nothing.
            if was_run {
                self.stop_after_refusal(file, &mut state, id).await;
            }
            return Err(refusal);
        }
        match self.give_secrets(run, &mut state).await {
            Ok(placeholders) => {
                self.turns
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(id, placeholders);
                Ok(())
            }
            Err(refusal) => {
                self.stop_after_refusal(file, &mut state, id).await;
                Err(refusal)
            }
        }
    }

    /// `sbx exec` of `claude` in the work folder, given the stand-in key,
    /// the turn's placeholders and its plain routes' values; the program's
    /// own file is the sandbox's, never this computer's.
    fn turn_command(
        &self,
        run: &SandboxRun,
        _program_file: &Path,
        program_args: Vec<String>,
    ) -> Spawn {
        let id = run.agent.id;
        let placeholders = self.turn_placeholders(id).unwrap_or_default();
        let plain: Vec<(String, OsString)> = run
            .routes
            .plain
            .iter()
            .filter_map(|name| {
                let value = run.env.get(name)?;
                Some((name.clone(), OsString::from(value.expose())))
            })
            .collect();
        let names: Vec<String> = plain.iter().map(|(name, _)| name.clone()).collect();
        let sandbox = sandbox_name(&self.config.paths.home, id);
        Spawn {
            file: run.agent.tool.clone(),
            args: exec_args(
                &sandbox,
                work_folder(&run.agent),
                &placeholders,
                &names,
                program_args,
            ),
            env: self.config.env.call_env(&plain),
            cwd: run.agent.folder.clone(),
        }
    }

    fn stderr_sorter(&self, _run: &Arc<SandboxRun>) -> Box<dyn StderrSorter> {
        Box::new(SbxSorter::new(
            self.config.env.user_home().map(Path::to_path_buf),
        ))
    }

    /// The longest run of holds this tool makes of an agent that a retry can
    /// meet: another clearing up again (`clean_again_for`, its whole bound, in
    /// which it waited out the repository's lock), and then a turn sent as it
    /// ended, refused after its whole `repo_wait` for the same lock. Longer
    /// runs (a message sent again, a third stop refused) are left to the
    /// agent's next turn, its close or the start sweep. With the production
    /// figures (a wait of 15 s, `repo_wait` 60 s and `clean_again_for` 45 s) that is 105 s: a retry is made
    /// at the latest about 135 s after the turn that asked for it ended, and a
    /// message to the agent can be refused as a clearing up until about 180 s.
    fn clean_again_longest_hold(&self) -> std::time::Duration {
        self.config.repo_wait + self.config.clean_again_for
    }

    fn stop(&self) -> SandboxStop {
        SandboxStop {
            grace: SANDBOX_STOP_GRACE,
        }
    }

    fn exit_sentence(&self) -> fn(i32) -> Option<&'static str> {
        exit_sentence
    }

    /// The way back, the record, the request that sbx remove the key and
    /// the placeholders, and the last stop. A
    /// turn whose clearing up was refused is cleaned again once, after the
    /// stop's grace and five seconds more, unless the daemon is stopping.
    async fn after_turn(&self, run: &SandboxRun, turn: &SandboxTurnEnd) -> AfterTurn {
        let id = run.agent.id;
        let kept = self
            .turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&id);
        let placeholders = match kept {
            Some(placeholders) => placeholders,
            None => state::read(&self.config.paths, id)
                .await
                .map(|file| file.placeholders)
                .unwrap_or_default(),
        };
        let steps = after_steps(
            &run.agent.tool,
            &self.config,
            &self.locks,
            &self.config.paths,
            id,
            &placeholders,
            turn,
        )
        .await;
        AfterTurn {
            record: steps.record,
            said: steps.said,
            clean_again_after: (!steps.cleaned && !turn.stopping)
                .then_some(self.config.clean_again_after),
        }
    }

    /// What the turn's clearing up could not do. When the file says a secret
    /// may be held: `secret rm` of the key and of the placeholders, from the
    /// file (the turn's own are not kept), on the sandbox as it is, stopped or
    /// running (sbx stops using a secret removed from a stopped sandbox too),
    /// so nothing is started for it. Then, whatever the file says, the stop
    /// of the sandbox, under the repository's lock: this is the retry of a
    /// turn's stop that failed, so the sandbox may still run. A step refused
    /// is logged by agent id and left to the sweep. One deadline bounds it
    /// all, `SbxConfig::clean_again_for` (45 s in production): the removals,
    /// the wait for the repository's lock and the stop each have what is left
    /// of it, and a step with nothing left is not made. The service holds the
    /// agent for this call, so no turn begins meanwhile.
    async fn clean_again(&self, run: &SandboxRun) {
        let until = Instant::now() + self.config.clean_again_for;
        let (file, id) = (run.agent.tool.as_path(), run.agent.id);
        let Some(mut state) = state::read(&self.config.paths, id).await else {
            return;
        };
        if !is_the_agents(&self.config, id, &state) {
            return;
        }
        if state.secrets_held {
            let removed = remove_secrets(
                file,
                &self.config,
                &state.name,
                &state.placeholders,
                Some(until),
            )
            .await;
            if removed {
                forget_secrets(&mut state);
                if !self.save(id, &state).await {
                    tracing::warn!(agent_id = %id, "an agent's sandbox file could not be written; left to the sweep");
                }
            } else {
                tracing::warn!(agent_id = %id, "an agent's secrets were not removed; left to the sweep");
            }
        }
        let stopped = locked_call_until(
            file,
            &self.config,
            &self.locks,
            &state,
            stop_args(&state.name),
            until,
        )
        .await;
        if stopped != LockedUntil::Answered(true) {
            tracing::warn!(agent_id = %id, "an agent's sandbox was not stopped; left to the sweep");
        }
    }

    /// The sandbox, its fetched refs and its file. Whatever it held that this
    /// computer lacks was asked about before (`undelivered`), unless the
    /// close discards it, so `discard` changes nothing here.
    async fn remove(&self, agent: &SandboxedAgent, _discard: bool) -> Result<(), SandboxRefusal> {
        remove_sandbox(&agent.tool, &self.config, &self.locks, agent.id).await
    }

    /// Starts the sandbox, brings the branch here and asks inside; always
    /// stops it again. One deadline bounds it all, `SbxConfig::undelivered_for`
    /// (20 s in production), each step given what is left of it and a step
    /// with nothing left not made. The stop of a sandbox the question
    /// started is never skipped: nothing is shutting down, so it is an
    /// ordinary sbx call and has what is left or `SBX_CALL_FOR` (30 s),
    /// whichever is more, so a close waits 50 s at the most in production
    /// (`UNDELIVERED_FOR` plus `SBX_CALL_FOR`).
    async fn undelivered(&self, agent: &SandboxedAgent) -> super::Undelivered {
        close::undelivered(
            &agent.tool,
            &self.config,
            &self.locks,
            &self.config.paths,
            agent.id,
        )
        .await
    }

    async fn sweep(&self, file: &Path, keep: &[AgentId]) {
        close::sweep(file, &self.config, &self.locks, &self.config.paths, keep).await;
    }
}
