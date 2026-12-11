//! Agent service: repos, agent lifecycle and turn orchestration.
//!
//! Each agent has at most one operation in flight that excludes others (a turn
//! or a close), tracked in a reservation map behind a `std::sync::Mutex` that is
//! never held across an `await`. A turn runs in its own task; its reservation is
//! released by a drop guard, so neither a panic nor an early return can leave
//! the agent unable to take another message. A turn of an agent that works in
//! place in a plain folder claims that folder in the same map, and the same
//! guard frees it: one such turn runs in a folder at a time.
//!
//! A message is kept only once the agent environment resolves: the source
//! passed in [`AgentServiceConfig`] is asked again at each message. The
//! turn's process is given those variables, and each value is masked
//! ([`Masker`]) in everything the turn prints before it is kept, published or
//! logged.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::http::StatusCode;
use chrono::Utc;
use futures::stream::BoxStream;
use futures::{FutureExt, StreamExt};
use smithagents_core::agent::{
    next_agent_name, next_color, AddSourceControl, Agent, AgentProgram, AgentState, ChatMessage,
    Isolation, Repo, Role, INVALID_ISOLATION, PLANETS,
};
use smithagents_core::event::EventKind;
use smithagents_core::ids::{AgentId, IntentId, MessageId, RepoId};
use smithagents_core::limits::{RateLimitReading, TurnUsage};
use smithagents_core::palette::AgentColor;
use smithagents_core::sandbox::SandboxKind;

use crate::events::{DeltaHub, EventBus};
use crate::git::{self, GitError};
use crate::harness::programs::ModelNotes;
use crate::harness::{Harness, HarnessEvent, TurnRequest};
use crate::limits::LimitsMonitor;
use crate::paths::Paths;
use crate::program_hold::{RunEnd, RunWatch};
use crate::programs::{ProgramService, Use};
use crate::repo_coord::RepoCoordinator;
use crate::secrets::{
    masked_events, AgentEnv, AgentEnvSource, EnvRefusal, Masker, AGENT_ENV_CLASS,
};
use crate::sign_ins::turn::TurnSignal;
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;
use key_source::KeySources;

/// Prefix of the assistant message recorded when a turn fails.
pub(super) const FAILURE_PREFIX: &str = "Agent process failed: ";
pub(super) const STREAM_ENDED: &str = "stream ended before the turn completed";
/// After `TurnCompleted`, how long to let the harness process exit on its own
/// (so it can finish writing its session) before dropping, and so killing, it.
pub(super) const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Optional settings for `create_agent_with`.
#[derive(Debug, Default, Clone)]
pub struct CreateAgentOptions {
    pub branch: Option<String>,
    pub intent_id: Option<IntentId>,
    pub system_prompt_append: Option<String>,
    /// The local branch to start from (read as `refs/heads/<base>`, never
    /// fetched); `None`: the repository's default branch. The caller checks
    /// the name first.
    pub base: Option<String>,
    /// The agent program the agent runs as, for its whole life; the default
    /// is Claude Code.
    pub program: AgentProgram,
    /// `Worktree` (the default) or `Container`; a plain repository's agent is
    /// a folder one whatever this says.
    pub isolation: Isolation,
    /// For a container agent: the environment the caller already resolved,
    /// which the container check uses instead of resolving it a second time
    /// (a secret provider's command runs once for one start). `None`: the
    /// check resolves it.
    pub env: Option<crate::secrets::AgentEnv>,
    /// The sandbox the agent is made in; `None`: none. Decided by the caller
    /// (`new_agent_sandbox`, `intent_sandbox`).
    pub sandbox: Option<SandboxKind>,
}

/// What an agent is reserved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Turn,
    Closing,
    /// The agent's program is having its sign-in folder changed
    /// ([`AgentService::quiet_program`]): a message to it or a close of it
    /// is refused as for a turn in flight, but it is no turn, so nothing
    /// that counts turns counts it.
    SignInChange,
    /// A container agent's push: no turn, no close and no second push meanwhile.
    Delivering,
    /// A sandbox tool's clearing up again after a turn
    /// ([`AgentService::clean_again_later`]): a message to the agent or a
    /// close of it is refused as for a turn in flight, but it is no turn, so
    /// nothing that counts turns counts it.
    Cleaning,
}

pub(super) struct Inner {
    pub(super) store: Store,
    pub(super) bus: EventBus,
    pub(super) deltas: DeltaHub,
    pub(super) harness: Arc<dyn Harness>,
    pub(super) paths: Paths,
    pub(super) quiet_after: Duration,
    pub(super) tasks: TaskScope,
    pub(super) repo_coord: RepoCoordinator,
    pub(super) reserved: Mutex<Reserved>,
    pub(super) limits: Option<LimitsMonitor>,
    pub(super) programs: Option<ProgramService>,
    pub(super) agent_env: Option<Arc<dyn AgentEnvSource>>,
    /// A message refused for its environment was logged at `warn`, and no
    /// environment has resolved since: the next refusal is a `debug` line.
    /// One for the service, not one for each agent.
    pub(super) refusal_warned: AtomicBool,
    /// The same for a message refused for its program: its own flag, so
    /// neither refusal hides the other's first warning. Reset when a program
    /// was usable for a message.
    pub(super) program_refusal_warned: AtomicBool,
    /// The programs whose refusal for a hold was logged at `warn`, and of
    /// which no message has been admitted since: the next refusal for one of
    /// them is a `debug` line. One program's warning never quiets another's.
    /// Never held across an `.await`.
    pub(super) held_warned: std::sync::Mutex<HashSet<AgentProgram>>,
    /// The model warnings this service gave, so another daemon's in the same
    /// process never silences its own.
    pub(super) model_notes: ModelNotes,
    /// One gate for each program's starts: an intent's start and a polish
    /// pass hold its shared side while they resolve and use the program's
    /// environment, and [`AgentService::quiet_program`] takes the exclusive
    /// side.
    pub(super) start_gates: StartGates,
    /// The container agents being made: their id, name and colour, which the
    /// next choice counts as taken while the clone runs outside the creation
    /// lock. Never held across an `.await`.
    pub(super) making: std::sync::Mutex<Vec<(AgentId, String, AgentColor)>>,
    /// How long a completed turn's process is given to exit by itself, in
    /// milliseconds: [`EXIT_GRACE`] unless a test shortened it.
    pub(super) exit_grace_ms: AtomicU64,
    /// By agent, the key source its last Agent turn read, for the
    /// key-source notice ([`key_source`]). Never held across an `.await`.
    pub(super) key_sources: Mutex<KeySources>,
}

/// The start gates, one for each program, made once with the service: no
/// lock guards them, and a program added to [`AgentProgram`] fails to
/// compile in [`StartGates::of`] until it has one.
#[derive(Default)]
pub(super) struct StartGates {
    claude_code: Arc<tokio::sync::RwLock<()>>,
    agy: Arc<tokio::sync::RwLock<()>>,
    codex: Arc<tokio::sync::RwLock<()>>,
}

impl StartGates {
    pub(super) fn of(&self, program: AgentProgram) -> Arc<tokio::sync::RwLock<()>> {
        let gate = match program {
            AgentProgram::ClaudeCode => &self.claude_code,
            AgentProgram::Agy => &self.agy,
            AgentProgram::Codex => &self.codex,
        };
        Arc::clone(gate)
    }
}

impl Inner {
    pub(super) fn reserved(&self) -> MutexGuard<'_, Reserved> {
        // Map and set operations cannot leave it inconsistent, so a poisoned lock is still usable.
        self.reserved.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How long a completed turn's process is given to exit by itself.
    pub(super) fn exit_grace(&self) -> Duration {
        Duration::from_millis(self.exit_grace_ms.load(Ordering::Relaxed))
    }

    /// The agents' kept key sources. A map's insert or removal cannot leave
    /// it inconsistent, so a poisoned lock is still usable.
    pub(super) fn key_sources(&self) -> MutexGuard<'_, KeySources> {
        self.key_sources.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Configuration for [`AgentService::new`].
#[derive(Clone)]
pub struct AgentServiceConfig {
    pub store: Store,
    pub bus: EventBus,
    pub deltas: DeltaHub,
    pub harness: Arc<dyn Harness>,
    pub paths: Paths,
    pub quiet_after: Duration,
    pub tasks: TaskScope,
    pub repo_coord: RepoCoordinator,
    pub limits: Option<LimitsMonitor>,
    pub programs: Option<ProgramService>,
    pub agent_env: Option<Arc<dyn AgentEnvSource>>,
}

/// What is claimed now: agents, and the plain folders their turns work in.
#[derive(Default)]
pub(super) struct Reserved {
    /// What each agent is reserved for.
    pub(super) agents: HashMap<AgentId, Slot>,
    /// The plain repositories with a turn of one of their in-place agents in
    /// flight: one agent works in a folder at a time.
    pub(super) folders: HashSet<RepoId>,
}

impl Reserved {
    pub(super) fn release(&mut self, id: AgentId, folder: Option<RepoId>) {
        self.agents.remove(&id);
        if let Some(repo) = folder {
            self.folders.remove(&repo);
        }
    }
}

/// Exclusive claim on one agent, and for a turn of an agent that works in
/// place on its folder too; both are released when it is dropped.
pub(super) struct Reservation {
    pub(super) inner: Arc<Inner>,
    pub(super) id: AgentId,
    /// The plain repository whose folder this claim holds.
    pub(super) folder: Option<RepoId>,
    pub(super) armed: bool,
}

impl Reservation {
    /// Claims the folder of plain repository `repo` as well; `FolderBusy`
    /// while another agent's turn holds it.
    pub(super) fn claim_folder(&mut self, repo: RepoId) -> Result<(), ServiceError> {
        // A second claim would overwrite the first, which then never frees.
        debug_assert!(self.folder.is_none(), "a reservation holds one folder");
        if !self.inner.reserved().folders.insert(repo) {
            return Err(ServiceError::FolderBusy);
        }
        self.folder = Some(repo);
        Ok(())
    }

    /// Releases the reservation and publishes `kind` under the same lock, so a
    /// new reservation of this agent or its folder (and everything it
    /// publishes) comes after `kind`.
    pub(super) fn release_with(mut self, kind: EventKind) {
        self.armed = false;
        let mut reserved = self.inner.reserved();
        reserved.release(self.id, self.folder);
        self.inner.bus.publish(kind);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.armed {
            self.inner.reserved().release(self.id, self.folder);
        }
    }
}

/// A start's hold on its program's gate (the shared side), until it drops.
pub(crate) type StartGate = tokio::sync::OwnedRwLockReadGuard<()>;

/// A program's quiet window ([`AgentService::quiet_program`]): its start
/// gate closed and its open host agents reserved. Everything is given back
/// when it is dropped, whichever way the caller leaves, and the agents are
/// reserved before the gate is given back.
pub struct QuietProgram {
    agents: Vec<AgentId>,
    // Dropped in this order: the agents, then the gate.
    _reservations: Vec<Reservation>,
    _gate: tokio::sync::OwnedRwLockWriteGuard<()>,
}

impl QuietProgram {
    /// The agents the window reserved: the ones whose sessions a change of
    /// the program's sign-in folder forgets, in the store's one transaction
    /// with the record (`Store::set_setting_forgetting_sessions`).
    pub fn agents(&self) -> &[AgentId] {
        &self.agents
    }
}

/// How a turn ended.
pub(super) enum TurnEnd {
    Done,
    Dead,
}

impl TurnEnd {
    /// The agent's state after a turn that ended so.
    pub(super) fn state(&self) -> AgentState {
        match self {
            TurnEnd::Done => AgentState::Done,
            TurnEnd::Dead => AgentState::Dead,
        }
    }
}

/// Records what a turn reports for the limits through the monitor, when one
/// is connected: the run's usage, and every reading of the plan. A record
/// that cannot be saved is logged and the turn goes on.
pub(super) struct TurnRecorder {
    pub(super) monitor: Option<LimitsMonitor>,
    /// The program the agent runs, whose run it records.
    pub(super) program: AgentProgram,
    pub(super) agent_id: AgentId,
    /// The intent the agent was started for, read at the turn's start.
    pub(super) intent_id: Option<IntentId>,
    /// The run reported its usage already: it is recorded once.
    pub(super) usage_reported: bool,
}

impl TurnRecorder {
    pub(super) async fn usage(&mut self, usage: &TurnUsage) {
        if std::mem::replace(&mut self.usage_reported, true) {
            tracing::debug!(agent_id = %self.agent_id, "a run's second usage report is not recorded");
            return;
        }
        let Some(monitor) = &self.monitor else {
            return;
        };
        if let Err(e) = monitor
            .record_turn(self.program, self.agent_id, self.intent_id, usage)
            .await
        {
            tracing::warn!(agent_id = %self.agent_id, "could not record the usage of a turn: {e}");
        }
    }

    pub(super) async fn plan(&self, reading: &RateLimitReading) {
        let Some(monitor) = &self.monitor else {
            return;
        };
        if let Err(e) = monitor.record_plan(self.program, reading).await {
            tracing::warn!(agent_id = %self.agent_id, "could not record the plan's reading: {e}");
        }
    }
}

/// Assistant text of the running turn that is not saved yet.
///
/// Text is saved as its own message whenever a tool call follows it, so the
/// transcript keeps the order in which things happened. Separate text blocks
/// within one saved message are joined by a blank line.
#[derive(Default)]
pub(super) struct Reply {
    pub(super) pending: String,
    /// A text block started after the pending text.
    pub(super) new_block: bool,
    /// Some assistant text of this turn has been taken for saving.
    pub(super) taken_any: bool,
}

impl Reply {
    pub(super) fn start_block(&mut self) {
        self.new_block = !self.pending.is_empty();
    }

    /// Appends `text` and returns what was appended: the blank line that
    /// starts a new block comes first, so the streamed text reads as the
    /// saved one does.
    pub(super) fn push(&mut self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let appended = if std::mem::take(&mut self.new_block) {
            format!("\n\n{text}")
        } else {
            text.to_owned()
        };
        self.pending.push_str(&appended);
        appended
    }

    /// The pending text, if there is any worth saving; empties the buffer.
    pub(super) fn take(&mut self) -> Option<String> {
        self.new_block = false;
        let text = std::mem::take(&mut self.pending);
        if text.trim().is_empty() {
            return None;
        }
        self.taken_any = true;
        Some(text)
    }
}

#[derive(Clone)]
pub struct AgentService {
    inner: Arc<Inner>,
}

impl AgentService {
    pub fn new(config: AgentServiceConfig) -> Self {
        AgentService {
            inner: Arc::new(Inner {
                store: config.store,
                bus: config.bus,
                deltas: config.deltas,
                harness: config.harness,
                paths: config.paths,
                quiet_after: config.quiet_after,
                tasks: config.tasks,
                repo_coord: config.repo_coord,
                reserved: Mutex::default(),
                limits: config.limits,
                programs: config.programs,
                agent_env: config.agent_env,
                refusal_warned: AtomicBool::new(false),
                program_refusal_warned: AtomicBool::new(false),
                held_warned: std::sync::Mutex::default(),
                model_notes: ModelNotes::default(),
                start_gates: StartGates::default(),
                making: std::sync::Mutex::default(),
                exit_grace_ms: AtomicU64::new(
                    u64::try_from(EXIT_GRACE.as_millis()).unwrap_or(u64::MAX),
                ),
                key_sources: Mutex::default(),
            }),
        }
    }

    /// Gives a completed turn's process `grace` to exit by itself instead of
    /// [`EXIT_GRACE`], so a test whose program outlives its answer does not
    /// wait the full time. Whole milliseconds.
    #[cfg(feature = "test-util")]
    pub fn with_exit_grace(&self, grace: Duration) {
        let millis = u64::try_from(grace.as_millis()).unwrap_or(u64::MAX);
        self.inner.exit_grace_ms.store(millis, Ordering::Relaxed);
    }

    /// The limits monitor, if one was connected at startup.
    pub fn limits(&self) -> Option<LimitsMonitor> {
        self.inner.limits.clone()
    }

    /// The programs' status, if one was connected at startup.
    pub fn programs(&self) -> Option<ProgramService> {
        self.inner.programs.clone()
    }

    /// Tells the program status how agent `id`'s run of `program` ended, when
    /// one is connected. Never fails the turn: a failed write is logged by
    /// `record_run` itself.
    pub(super) async fn record_run_end(&self, program: AgentProgram, end: RunEnd, id: AgentId) {
        if let Some(programs) = self.programs() {
            programs.record_run(program, end, Some(id)).await;
        }
    }

    /// Tells the agents' environment source how a turn or a polish pass of
    /// `program` went, when one is connected (a no-op without one). The
    /// source never fails it: [`AgentEnvSource::note_turn`] stores, sets
    /// holds and returns. A source that panics does not skip what ends the
    /// turn (its state, its release): the panic is caught here and said in a
    /// fixed sentence.
    pub(crate) async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) {
        let Some(source) = self.inner.agent_env.as_ref() else {
            return;
        };
        let told = AssertUnwindSafe(source.note_turn(program, signal))
            .catch_unwind()
            .await;
        if told.is_err() {
            tracing::warn!(
                program = program.name(),
                "the agents' source could not read a turn"
            );
        }
    }

    /// Per-agent turn delta hub.
    pub fn deltas(&self) -> &DeltaHub {
        &self.inner.deltas
    }

    /// Shared background task scope.
    pub fn tasks(&self) -> &TaskScope {
        &self.inner.tasks
    }

    /// Shared repository mutation coordinator.
    pub fn repo_coord(&self) -> &RepoCoordinator {
        &self.inner.repo_coord
    }

    /// Cancels tracked turns and waits up to `grace` for them to wind down.
    pub async fn shutdown(&self, grace: Duration) -> bool {
        self.inner.tasks.shutdown(grace).await
    }

    /// The agent environment now, `AgentEnvUnresolved` with its sentence, or
    /// `ProgramHeld` with the hold's when the source holds the program (a
    /// sign-in that is gone).
    ///
    /// The source is asked each time: nothing of an environment is kept from
    /// one call to the next. Without a source, no variables.
    ///
    /// Resolved for `program`'s agents: a variable the sign-in rules give to
    /// ANOTHER program is not resolved at all (its command or reference
    /// never runs, and its failure refuses nothing here).
    pub(crate) async fn agent_env(&self, program: AgentProgram) -> Result<AgentEnv, ServiceError> {
        let Some(source) = self.inner.agent_env.as_ref() else {
            return Ok(AgentEnv::default());
        };
        let rules = self.programs().map(|programs| programs.rules());
        let skip = move |name: &str| {
            rules
                .as_ref()
                .and_then(|rules| rules.program_of(name))
                .is_some_and(|owner| owner != program)
        };
        match source.agent_env_checked(program, &skip).await {
            Ok(env) => {
                self.inner.refusal_warned.store(false, Ordering::Relaxed);
                Ok(env)
            }
            Err(EnvRefusal::Unresolved(sentence)) => {
                Err(ServiceError::AgentEnvUnresolved(sentence))
            }
            // A hold, as any other: what asked waits (a message is refused
            // and not kept, an intent stays queued).
            Err(EnvRefusal::Held(sentence)) => Err(ServiceError::ProgramHeld(sentence)),
        }
    }
}

mod agents;
mod containers;
mod error;
mod key_source;
mod repos;
mod sandboxes;
mod turn;

#[cfg(all(test, feature = "test-util"))]
mod tests;

pub use crate::sandbox::{SandboxCode, SandboxRefusal};
pub use containers::{
    clone_failed, delivery_failed, delivery_needs_token, env_collision, program_unsupported,
    ContainerCode, ContainerRefusal, BUILD_NEEDS_CONTAINERS, DELIVERY_HOST_NOT_PLAIN, FROM_BRANCH,
    IMAGE_BUILDING, NEEDS_CONTAINER, NEEDS_REMOTE, NOTHING_TO_DELIVER, NOT_IN_TIME,
    REMOTE_NOT_HTTPS, SIGN_IN_NEEDS_TOKEN, UNDELIVERED_WORK, WORK_MISSING,
};
pub use error::ServiceError;
pub(crate) use error::{refusal_sentence, PROGRAM_HELD_CLASS, PROGRAM_UNAVAILABLE_CLASS};
use repos::discard_unsaved;
pub use sandboxes::{
    program_unsupported as sandbox_program_unsupported, sign_in_not_carried,
    AFTER_TURN_WHEN_STOPPING, NOT_FOR_CONTAINER, SIGN_IN_NEEDS_VARIABLE,
};
