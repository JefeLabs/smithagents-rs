//! An agent program's state, and the one function every run asks for its
//! file.
//!
//! A program's state is derived from its agent provider's plugin and the one
//! held answer of a check of that plugin's commands
//! ([`PluginManager::checked_commands`]); [`ProgramService::runnable`] gives
//! a run the file the check found, or the reason it does not run. The
//! sentences a person reads are written here, once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::Utc;
use smithagents_core::agent::{AgentProgram, TurnMode};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::program::{
    GitState, GitStatus, HoldReason, ProgramHold, ProgramState, ProgramStatus, ProgramsStatus,
};
use smithagents_core::secrets::SignInRules;
use smithagents_plugin_host::{CommandState, OverrideTo};
use smithagents_plugin_protocol::CommandDecl;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::engine::check::{BUILT_IMAGE, NOT_RUNNING};
use crate::engine::ContainerEngine;
use crate::events::{EventBus, WeakEventBus};
use crate::limits::{SystemClock, WallClock};
use crate::plugins::{AgentProvider, CommandsChecked, PluginManager, NO_PROGRAM_LOOKUP};
use crate::program_hold::{hold_sentence, Change, HoldRecord, HoldState, RunEnd};
use crate::sandbox::SandboxService;
use crate::service::{ContainerCode, ContainerRefusal, BUILD_NEEDS_CONTAINERS, IMAGE_BUILDING};
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;

/// An answer of a check is used for a program that is usable only while it is
/// younger than this: one exactly this old is not used, and the program is
/// checked again.
pub const USABLE_FOR: Duration = Duration::from_secs(60);

/// A program is refused only on an answer younger than this: one exactly this
/// old is not enough to refuse on, and the program is checked again first, so
/// a program installed by hand runs at the next message.
pub const REFUSES_FOR: Duration = Duration::from_secs(10);

/// `--claude-bin`, `--agy-bin`, `--codex-bin`: the flag that gives
/// `program`'s file.
pub fn flag_of(program: AgentProgram) -> &'static str {
    match program {
        AgentProgram::ClaudeCode => "--claude-bin",
        AgentProgram::Agy => "--agy-bin",
        AgentProgram::Codex => "--codex-bin",
    }
}

/// Whether this build has an adapter that runs `program`: Claude Code alone.
pub fn can_run(program: AgentProgram) -> bool {
    matches!(program, AgentProgram::ClaudeCode)
}

/// `PROGRAM did not say its version; SmithAgents runs it anyway.`: the one
/// place the sentence is written. The warning logs it; a program's status
/// gives it as its `message`.
pub fn unknown_version_sentence(program: AgentProgram) -> String {
    format!(
        "{} did not say its version; SmithAgents runs it anyway.",
        program.name()
    )
}

/// The names of fixed variables, for a `Debug` that never prints a value.
pub(crate) fn names_of(fixed: &[(String, String)]) -> Vec<&str> {
    fixed.iter().map(|(name, _)| name.as_str()).collect()
}

/// What a run of a program runs. `Debug` prints no path and no value.
#[derive(Clone)]
pub struct ProgramRun {
    pub program: AgentProgram,
    /// The file the check found: a flag's, or the lookup's.
    pub file: PathBuf,
    /// The version its check read; `None` for `unknown_version`.
    pub version: Option<semver::Version>,
    pub fixed_env: Vec<(String, String)>,
    pub default_model: Option<String>,
    pub rules: Arc<SignInRules>,
}

impl std::fmt::Debug for ProgramRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramRun")
            .field("program", &self.program)
            .field("version", &self.version)
            .field("fixed_env", &names_of(&self.fixed_env))
            .field("default_model", &self.default_model)
            .finish_non_exhaustive()
    }
}

/// What a container needs of a program: no file of this computer. `Debug`
/// prints the names of the fixed variables, never a value.
#[derive(Clone)]
pub struct ProgramBinding {
    pub program: AgentProgram,
    pub fixed_env: Vec<(String, String)>,
    pub default_model: Option<String>,
    pub rules: Arc<SignInRules>,
}

impl std::fmt::Debug for ProgramBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramBinding")
            .field("program", &self.program)
            .field("fixed_env", &names_of(&self.fixed_env))
            .field("default_model", &self.default_model)
            .finish_non_exhaustive()
    }
}

/// Why a program does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    TurnedOff {
        program: AgentProgram,
        plugin_id: String,
    },
    Unsupported {
        program: AgentProgram,
    },
    Missing {
        program: AgentProgram,
        why: MissingWhy,
    },
    TooOld {
        program: AgentProgram,
        found: semver::Version,
        minimum: semver::Version,
    },
}

/// How a program is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingWhy {
    /// Looked up by `command` and not found.
    NotFound {
        command: String,
        installable: bool,
        install_url: Option<String>,
    },
    /// A flag gave a file that does not run.
    FlagFile { flag: String, path: PathBuf },
    /// Never looked up: the program guard, and no flag.
    Guarded { flag: &'static str },
}

impl Unusable {
    pub fn program(&self) -> AgentProgram {
        match self {
            Unusable::TurnedOff { program, .. }
            | Unusable::Unsupported { program }
            | Unusable::Missing { program, .. }
            | Unusable::TooOld { program, .. } => *program,
        }
    }

    /// The sentence for a turn, a message.
    pub fn for_message(&self) -> String {
        let name = self.program().name();
        match self {
            Unusable::TurnedOff { plugin_id, .. } => format!(
                "{name} is turned off on this runtime (its plugin, {plugin_id}, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again."
            ),
            Unusable::Unsupported { .. } => format!("This daemon cannot run {name} yet."),
            Unusable::Missing { why, .. } => match why {
                MissingWhy::NotFound {
                    command,
                    installable: true,
                    ..
                } => format!(
                    "{name} is not installed on this runtime: no {command} where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there."
                ),
                MissingWhy::NotFound {
                    command,
                    install_url,
                    ..
                } => {
                    let by_hand = match install_url {
                        Some(url) => format!("Install it there by hand ({url})"),
                        None => "Install it there by hand".to_owned(),
                    };
                    format!(
                        "{name} is not installed on this runtime: no {command} where the daemon looks for it. {by_hand}, then Check again in Settings, Agent defaults."
                    )
                }
                MissingWhy::FlagFile { flag, path } => format!(
                    "{name} is not installed on this runtime: nothing can run at {}, which the daemon was given with {flag}. Install it there, then Check again in Settings, Agent defaults.",
                    path.display()
                ),
                MissingWhy::Guarded { flag } => format!(
                    "{name} does not run here: this daemon was started with {NO_PROGRAM_LOOKUP}=1 and no {flag} (the repository sets that variable for everything cargo runs). Start it with {NO_PROGRAM_LOOKUP}=0 to run {name}."
                ),
            },
            Unusable::TooOld { found, minimum, .. } => format!(
                "{name} {found} is older than {minimum}, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults."
            ),
        }
    }

    /// The sentence after `could not start the agent: `.
    pub fn for_start(&self) -> String {
        match self {
            Unusable::TurnedOff { program, plugin_id } => format!(
                "{} is turned off on this runtime (its plugin, {plugin_id}, is disabled). The intent starts once the plugin is turned on.",
                program.name()
            ),
            _ => self.for_message(),
        }
    }

    /// The sentence after `polish pass N could not start: `.
    pub fn for_polish(&self) -> String {
        match self {
            Unusable::TurnedOff { program, plugin_id } => format!(
                "{} is turned off on this runtime (its plugin, {plugin_id}, is disabled).",
                program.name()
            ),
            _ => self.for_message(),
        }
    }

    /// [`Self::for_message`]'s sentence for every state but `TurnedOff`,
    /// which has its own.
    pub fn for_new_agent(&self) -> String {
        match self {
            Unusable::TurnedOff { program, .. } => format!(
                "{} is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.",
                program.name()
            ),
            _ => self.for_message(),
        }
    }
}

/// What a held answer says of a program.
enum Derived {
    /// It runs: [`ProgramRun::version`] is `None` for `unknown_version`.
    Run(ProgramRun),
    Refused(Unusable),
    /// It is looked up and may run, and the answer has nothing for its
    /// command: a check must say.
    Unchecked,
}

/// Each agent program's state and file, from the honoured agent providers.
#[derive(Clone)]
pub struct ProgramService {
    plugins: PluginManager,
    providers: Arc<Vec<(AgentProgram, AgentProvider)>>,
    rules: Arc<SignInRules>,
    /// The programs whose unknown-version warning was logged.
    warned: Arc<Mutex<HashSet<AgentProgram>>>,
    /// What the last check of git found: `unchecked` until one ends.
    git: Arc<Mutex<GitStatus>>,
    /// The bus (weak, to avoid an Arc/broadcast cycle) and the status last
    /// published, `checked_at` set aside; none before [`ProgramService::start`].
    published: Arc<Mutex<Option<(WeakEventBus, ProgramsStatus)>>>,
    /// Each program's hold and probe claim.
    holds: Arc<Holds>,
    /// Where holds are kept; none until [`ProgramService::with_holds`].
    store: Option<Store>,
    /// The time holds are read at.
    clock: Arc<dyn WallClock>,
    /// The container engine; none until [`ProgramService::with_engine`], and
    /// then the status shows `unknown`.
    engine: Option<ContainerEngine>,
    /// The sandbox tools; none until [`ProgramService::with_sandboxes`], and
    /// then the status lists none.
    sandboxes: Option<SandboxService>,
}

/// A probe claim's place in the program's slot: its own number, the agent
/// its start made, and whether the start went through.
#[derive(Debug, Clone, Copy)]
struct ClaimSlot {
    number: u64,
    agent: Option<AgentId>,
    committed: bool,
}

/// Every program's hold and probe claim, under one lock.
#[derive(Default)]
struct HoldBook {
    states: HashMap<AgentProgram, HoldState>,
    claims: HashMap<AgentProgram, ClaimSlot>,
}

impl HoldBook {
    /// A hold set or lifted from outside drops a start still in flight, but
    /// never a committed claim: that belongs to the run that probes and ends
    /// only with it, so no second probe can start meanwhile.
    fn drop_uncommitted_claim(&mut self, program: AgentProgram) {
        if self
            .claims
            .get(&program)
            .is_some_and(|slot| !slot.committed)
        {
            self.claims.remove(&program);
        }
    }

    /// A run of `program` ended as `end`: any ending that counts decides
    /// the probe and frees its claim; one that counts nothing frees it only
    /// for the run the claim is bound to.
    fn release_claim(&mut self, program: AgentProgram, end: RunEnd, agent: Option<AgentId>) {
        let Some(slot) = self.claims.get(&program) else {
            return;
        };
        let own = agent.is_some() && slot.agent == agent;
        if end != RunEnd::NotCounted || own {
            self.claims.remove(&program);
        }
    }
}

/// The holds' state, shared by the service's clones.
#[derive(Default)]
struct Holds {
    /// Serves the reads (`admit`, the status): never held across an await.
    book: Mutex<HoldBook>,
    /// Taken before any change of a hold and held across its store write, so
    /// two changes of one program never write their rows out of order.
    write: tokio::sync::Mutex<()>,
    /// Wakes the timer when a hold changes.
    wake: Notify,
    claim_numbers: AtomicU64,
    waiting: AtomicUsize,
}

impl Holds {
    fn book(&self) -> MutexGuard<'_, HoldBook> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a use of a program asks of its hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// A person's message to an agent.
    Message,
    /// A polish pass.
    Polish,
    /// The queue starting an intent.
    Start,
}

/// A use the hold lets through.
#[derive(Debug)]
pub enum Admit {
    Free,
    /// The one start a probing program lets through.
    Probe(ProbeClaim),
}

/// A use the hold does not let through.
#[derive(Debug, PartialEq, Eq)]
pub enum NotAdmitted {
    /// Held (not probing): the hold's sentence.
    Held {
        reason: HoldReason,
        sentence: String,
    },
    /// Probing, and a probe's start is in flight already (`Use::Start` only).
    ProbeBusy,
}

/// What the queue may start now. `blocked`: held, or probing with a start
/// claimed; `probing`: probing with none claimed (one intent may start);
/// `timed`: those of `blocked` held until a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldPrograms {
    pub blocked: HashSet<AgentProgram>,
    pub probing: HashSet<AgentProgram>,
    pub timed: HashSet<AgentProgram>,
}

/// A probe's claim: dropped, it is released; [`Self::bind`] ties it to the
/// agent the start made; [`Self::commit`] keeps it until that agent's run
/// ends (or any run's counted ending decides the probe).
pub struct ProbeClaim {
    holds: Arc<Holds>,
    program: AgentProgram,
    number: u64,
    kept: bool,
}

impl std::fmt::Debug for ProbeClaim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeClaim")
            .field("program", &self.program.name())
            .field("kept", &self.kept)
            .finish()
    }
}

impl ProbeClaim {
    /// Acts on the program's slot only while it still holds this claim's
    /// number: a run that ended first has cleared it.
    fn with_slot(&self, act: impl FnOnce(&mut ClaimSlot)) {
        if let Some(slot) = self
            .holds
            .book()
            .claims
            .get_mut(&self.program)
            .filter(|slot| slot.number == self.number)
        {
            act(slot);
        }
    }

    /// The agent the start made.
    pub fn bind(&mut self, agent: AgentId) {
        self.with_slot(|slot| slot.agent = Some(agent));
    }

    /// The start went through: the claim stays until the agent's run ends.
    pub fn commit(mut self) {
        self.with_slot(|slot| slot.committed = true);
        self.kept = true;
    }
}

impl Drop for ProbeClaim {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        let mut book = self.holds.book();
        if book
            .claims
            .get(&self.program)
            .is_some_and(|slot| slot.number == self.number)
        {
            book.claims.remove(&self.program);
        }
    }
}

/// Owns the background tasks spawned by [`ProgramService::start`].
pub struct ProgramServiceHandle {
    cancel: CancellationToken,
    follower: Option<JoinHandle<()>>,
    startup_check: Option<JoinHandle<()>>,
    timer: Option<JoinHandle<()>>,
}

impl ProgramServiceHandle {
    /// Cancels the background tasks and waits for them to exit cleanly.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        for task in [
            self.follower.take(),
            self.startup_check.take(),
            self.timer.take(),
        ]
        .into_iter()
        .flatten()
        {
            if let Err(e) = task.await {
                if e.is_panic() {
                    tracing::error!("program service background task panicked");
                }
            }
        }
    }
}

impl Drop for ProgramServiceHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.follower.take() {
            task.abort();
        }
        if let Some(task) = self.startup_check.take() {
            task.abort();
        }
        if let Some(task) = self.timer.take() {
            task.abort();
        }
    }
}

/// `status` with every `checked_at` set aside: what a change is judged on.
fn without_times(mut status: ProgramsStatus) -> ProgramsStatus {
    for program in &mut status.programs {
        program.checked_at = None;
    }
    status.git.checked_at = None;
    status
}

/// git's status before any check.
fn git_unchecked() -> GitStatus {
    GitStatus {
        state: GitState::Unchecked,
        path: None,
        version: None,
        message: None,
        checked_at: None,
    }
}

/// The longest the hold timer sleeps before it looks at the calendar again.
const MAX_TIMER_SLEEP: Duration = Duration::from_secs(60);

/// `git is not installed on this runtime: ...`: git's missing sentence.
const GIT_MISSING: &str = "git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.";

impl ProgramService {
    /// Its providers and rules from `plugins.agent_providers()`, once.
    pub fn new(plugins: PluginManager) -> ProgramService {
        let providers: Vec<(AgentProgram, AgentProvider)> = plugins
            .agent_providers()
            .into_iter()
            .filter_map(|provider| Some((provider.program()?, provider)))
            .collect();
        let rules = SignInRules::new(
            providers
                .iter()
                .filter_map(|(_, provider)| provider.sign_in())
                .collect(),
        )
        .expect("the manager honours no adapter or sign-in variable twice (agents::honour)");
        ProgramService {
            plugins,
            providers: Arc::new(providers),
            rules: Arc::new(rules),
            warned: Arc::default(),
            git: Arc::new(Mutex::new(git_unchecked())),
            published: Arc::default(),
            holds: Arc::default(),
            store: None,
            clock: Arc::new(SystemClock),
            engine: None,
            sandboxes: None,
        }
    }

    /// This service, its status carrying `engine`'s and its check checking
    /// it. Called right after `new`, before `start` and before any clone.
    pub fn with_engine(mut self, engine: ContainerEngine) -> ProgramService {
        self.engine = Some(engine);
        self
    }

    /// This service, its status listing `sandboxes`' tools and its check
    /// checking the wanted ones. Called right after `new`, before `start` and
    /// before any clone.
    #[must_use]
    pub fn with_sandboxes(mut self, sandboxes: SandboxService) -> ProgramService {
        self.sandboxes = Some(sandboxes);
        self
    }

    /// The sandbox service [`ProgramService::with_sandboxes`] attached, if any.
    pub fn sandboxes(&self) -> Option<&SandboxService> {
        self.sandboxes.as_ref()
    }

    /// The daemon's start: from now on publishes `programs_updated` on `bus`
    /// when the status changes, follows its providers' `plugin_updated`, and
    /// checks once, in the background, each program this build can run. git
    /// is not checked here. Never waits.
    pub fn start(&self, bus: EventBus, cancel: CancellationToken) -> ProgramServiceHandle {
        // The baseline is derived before any check begins, so a daemon that
        // checks nothing changes nothing and publishes nothing.
        let mut live = bus
            .subscribe(None)
            .ok()
            .map(|subscription| subscription.live);
        *self
            .published
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((bus.downgrade(), without_times(self.current_status())));
        let follower = self.clone();
        let follower_cancel = cancel.child_token();
        let follower_task = tokio::spawn(async move {
            let Some(live) = live.as_mut() else { return };
            loop {
                tokio::select! {
                    () = follower_cancel.cancelled() => return,
                    msg = live.recv() => match msg {
                        Ok(Event {
                            kind: EventKind::PluginUpdated(plugin),
                            ..
                        }) => {
                            if follower
                                .providers
                                .iter()
                                .any(|(_, provider)| provider.plugin_id == plugin.id)
                            {
                                follower.publish_if_changed();
                            }
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => follower.publish_if_changed(),
                        Err(RecvError::Closed) => return,
                    }
                }
            }
        });
        let checker = self.clone();
        let check_cancel = cancel.child_token();
        let startup_task = tokio::spawn(async move {
            tokio::select! {
                () = check_cancel.cancelled() => {}
                () = async {
                    checker.check_programs(true, false).await;
                    checker.publish_if_changed();
                } => {}
            }
        });
        let timer = self.clone();
        let timer_cancel = cancel.child_token();
        let timer_task = tokio::spawn(async move { timer.run_timer(timer_cancel).await });
        ProgramServiceHandle {
            cancel,
            follower: Some(follower_task),
            startup_check: Some(startup_task),
            timer: Some(timer_task),
        }
    }

    /// Derives the status from the held answers and publishes
    /// `programs_updated` when it differs from the one last published, every
    /// `checked_at` set aside; in the caller's task, before it returns.
    /// Nothing before [`Self::start`].
    fn publish_if_changed(&self) {
        let mut published = self
            .published
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some((weak_bus, last)) = published.as_mut() else {
            return;
        };
        let Some(bus) = weak_bus.upgrade() else {
            return;
        };
        let now = without_times(self.current_status());
        if now != *last {
            *last = now;
            bus.publish(EventKind::ProgramsUpdated {});
        }
    }

    /// A run found no file at `file`, which `program`'s answer named: when
    /// the held answer still names that file, it is forgotten; then its
    /// commands are checked again (a new check after the forget; one that
    /// runs is joined only when nothing was held), and a change is published.
    /// A held answer that is newer and names another file, or none, was made
    /// by a check since: nothing more is asked of it.
    pub async fn found_nothing(&self, program: AgentProgram, file: &Path) {
        let Some(provider) = self.provider(program) else {
            return;
        };
        let id = provider.plugin_id.as_str();
        let name = provider.command().name.clone();
        if let Ok(Some(held)) = self.plugins.held_commands(id) {
            let names_the_file = held.states.iter().any(|(n, state)| {
                *n == name
                    && matches!(
                        state,
                        CommandState::Ready { path, .. } | CommandState::UnknownVersion { path }
                            if path == file
                    )
            });
            if !names_the_file {
                self.publish_if_changed();
                return;
            }
            let _ = self.plugins.forget_commands(id);
        }
        let _ = self.plugins.checked_commands(id, Duration::ZERO).await;
        self.publish_if_changed();
    }

    /// The sign-in rules of the honoured agent providers.
    pub fn rules(&self) -> Arc<SignInRules> {
        self.rules.clone()
    }

    /// The modes `program`'s turns can run in, from its agent provider's
    /// manifest, whatever the program's state; Agent alone when no provider
    /// of it is loaded.
    pub fn modes_of(&self, program: AgentProgram) -> Vec<TurnMode> {
        self.provider(program)
            .map_or_else(|| vec![TurnMode::Agent], AgentProvider::modes)
    }

    fn provider(&self, program: AgentProgram) -> Option<&AgentProvider> {
        self.providers
            .iter()
            .find(|(p, _)| *p == program)
            .map(|(_, provider)| provider)
    }

    /// The provider of `program` when its plugin's commands may be used: the
    /// first refusals of `derive` and of `binding`, in one place.
    fn usable_provider(&self, program: AgentProgram) -> Result<&AgentProvider, Unusable> {
        let Some(provider) = self.provider(program) else {
            return Err(Unusable::Unsupported { program });
        };
        let plugin_id = provider.plugin_id.as_str();
        let view = self.plugins.view();
        if !view.commands_usable(plugin_id) {
            return Err(if view.disabled(plugin_id) {
                Unusable::TurnedOff {
                    program,
                    plugin_id: plugin_id.to_owned(),
                }
            } else {
                Unusable::Unsupported { program }
            });
        }
        Ok(provider)
    }

    /// The state of `program` from `held`, the answer of a check of its
    /// plugin's commands (`None`: no check has ended). Runs nothing, checks
    /// nothing, logs nothing: the one place a held answer becomes a state.
    fn derive(&self, program: AgentProgram, held: Option<&CommandsChecked>) -> Derived {
        let provider = match self.usable_provider(program) {
            Ok(provider) => provider,
            Err(unusable) => return Derived::Refused(unusable),
        };
        if !can_run(program) {
            return Derived::Refused(Unusable::Unsupported { program });
        }
        let decl = provider.command();
        let finder = self.plugins.finder();
        let over = finder.overridden(&decl.name);
        if over.is_none() && !finder.looks_up(&decl.name) {
            return Derived::Refused(Unusable::Missing {
                program,
                why: MissingWhy::Guarded {
                    flag: flag_of(program),
                },
            });
        }
        let Some(state) = held.and_then(|held| {
            held.states
                .iter()
                .find(|(name, _)| *name == decl.name)
                .map(|(_, state)| state)
        }) else {
            return Derived::Unchecked;
        };
        let run = |file: &PathBuf, version| ProgramRun {
            program,
            file: file.clone(),
            version,
            fixed_env: provider.fixed_env(),
            default_model: provider.default_model().map(str::to_owned),
            rules: self.rules.clone(),
        };
        match state {
            CommandState::Ready { path, version } => Derived::Run(run(path, version.clone())),
            CommandState::UnknownVersion { path } => Derived::Run(run(path, None)),
            CommandState::TooOld { found } => match &decl.min_version {
                Some(minimum) => Derived::Refused(Unusable::TooOld {
                    program,
                    found: found.clone(),
                    minimum: minimum.clone(),
                }),
                // A too-old answer holds only when a minimum is set; with
                // none, nothing is known: a check must say.
                None => Derived::Unchecked,
            },
            CommandState::Missing { .. } => Derived::Refused(Unusable::Missing {
                program,
                why: match over.map(|o| (&o.flag, &o.to)) {
                    Some((flag, OverrideTo::Path(path))) => MissingWhy::FlagFile {
                        flag: flag.clone(),
                        path: path.clone(),
                    },
                    Some((_, OverrideTo::Name(name))) => MissingWhy::NotFound {
                        command: name.clone(),
                        installable: false,
                        install_url: decl.install_url.clone(),
                    },
                    None => MissingWhy::NotFound {
                        command: decl.name.clone(),
                        installable: decl
                            .install
                            .get("mise")
                            .is_some_and(|spec| CommandDecl::is_valid_spec(spec)),
                        install_url: decl.install_url.clone(),
                    },
                },
            }),
        }
    }

    /// What a container needs of `program`. Runs and checks nothing.
    ///
    /// # Errors
    /// `Unsupported` when no provider of `program` is loaded; `TurnedOff`
    /// when its plugin is disabled, else `Unsupported` when its commands may
    /// not be used (as `runnable` refuses). Never `Missing` or `TooOld`, and
    /// it does not ask whether an adapter exists: the container check does.
    pub fn binding(&self, program: AgentProgram) -> Result<ProgramBinding, Unusable> {
        let provider = self.usable_provider(program)?;
        Ok(ProgramBinding {
            program,
            fixed_env: provider.fixed_env(),
            default_model: provider.default_model().map(str::to_owned),
            rules: self.rules.clone(),
        })
    }

    /// The container engine [`ProgramService::with_engine`] attached, if any.
    pub fn engine(&self) -> Option<&ContainerEngine> {
        self.engine.as_ref()
    }

    /// The one function: what a run of `program` runs, or why it does not
    /// run.
    pub async fn runnable(&self, program: AgentProgram) -> Result<ProgramRun, Unusable> {
        // A program refused before any check never starts one.
        let derived = match self.derive(program, None) {
            Derived::Unchecked => {
                let derived = self.derive_checked(program).await;
                // A program installed by hand and found here is a change
                // every client is told of.
                self.publish_if_changed();
                derived
            }
            other => other,
        };
        match derived {
            Derived::Run(run) => {
                if run.version.is_none() {
                    self.warn_unknown_version(program);
                }
                Ok(run)
            }
            Derived::Refused(unusable) => Err(unusable),
            // Nothing is known of its command: this daemon cannot run it.
            Derived::Unchecked => Err(Unusable::Unsupported { program }),
        }
    }

    /// [`Self::derive`] of the answer of a check; of what a refusal rests on,
    /// only an answer younger than [`REFUSES_FOR`]. The second read's `Err`
    /// is untested: it is reachable only in a synchronous gap between two
    /// reads.
    async fn derive_checked(&self, program: AgentProgram) -> Derived {
        let Some(provider) = self.provider(program) else {
            return self.derive(program, None);
        };
        let id = provider.plugin_id.as_str();
        let derived = match self.plugins.checked_commands(id, USABLE_FOR).await {
            Ok(held) => self.derive(program, Some(&held)),
            Err(_) => return self.derive(program, None),
        };
        if !matches!(
            derived,
            Derived::Refused(Unusable::TooOld { .. } | Unusable::Missing { .. })
        ) {
            return derived;
        }
        // A refusal is kept only on a fresh answer, so a program installed
        // by hand runs at the next message.
        match self.plugins.checked_commands(id, REFUSES_FOR).await {
            Ok(held) => self.derive(program, Some(&held)),
            Err(_) => self.derive(program, None),
        }
    }

    /// Every program, in [`AgentProgram::ALL`]'s order, and git, from the
    /// held answers: runs nothing; reads from the store whether the container
    /// engine is wanted.
    pub async fn status(&self) -> ProgramsStatus {
        if let Some(engine) = &self.engine {
            // Reads the store for whether the engine is wanted; runs nothing.
            engine.settle().await;
        }
        let status = self.current_status();
        self.publish_if_changed();
        status
    }

    /// Starts the build of SmithAgents' agent image as a task of `tasks` and
    /// answers at once with the status, the image `building`; the build's
    /// end is published as any change of the status is. `cwd` is the folder
    /// the engine runs in. The image built is always [`BUILT_IMAGE`], whatever
    /// image the isolation record names.
    ///
    /// # Errors
    ///
    /// `container_unavailable` when nothing wants the engine (it is run
    /// nowhere) or when it is not ready (with that state's sentence), and
    /// `image_building` while a build runs.
    pub async fn build_image(
        &self,
        tasks: &TaskScope,
        cwd: PathBuf,
    ) -> Result<ProgramsStatus, ContainerRefusal> {
        let Some(engine) = self.engine.clone() else {
            return Err(self.build_refused());
        };
        if !engine.settle().await {
            return Err(self.build_refused());
        }
        let Some(ticket) = engine.try_begin_build() else {
            return Err(ContainerRefusal::new(
                ContainerCode::ImageBuilding,
                IMAGE_BUILDING,
            ));
        };
        let ready = match engine
            .ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)
            .await
        {
            Ok(ready) => ready,
            Err(refused) => {
                drop(ticket);
                // The fresh check may have changed what is published.
                self.status().await;
                return Err(ContainerRefusal::new(
                    ContainerCode::Unavailable,
                    refused.sentence.unwrap_or_else(|| NOT_RUNNING.to_owned()),
                ));
            }
        };
        // The ticket is held: the status says `building`, and it is published
        // before the build runs.
        let answer = self.status().await;
        let (this, token) = (self.clone(), tasks.child_token());
        tasks.spawn(async move {
            engine.build_image(ticket, &ready, &cwd, token).await;
            this.status().await;
        });
        Ok(answer)
    }

    /// The refusal of a build nothing wants the engine for.
    fn build_refused(&self) -> ContainerRefusal {
        ContainerRefusal::new(ContainerCode::Unavailable, BUILD_NEEDS_CONTAINERS)
    }

    /// The status from the held answers: what [`Self::status`] and
    /// [`Self::publish_if_changed`] both derive.
    fn current_status(&self) -> ProgramsStatus {
        ProgramsStatus {
            programs: AgentProgram::ALL
                .into_iter()
                .map(|program| self.program_status(program))
                .collect(),
            git: self.git_status(),
            container_engine: self
                .engine
                .as_ref()
                .map(ContainerEngine::status)
                .unwrap_or_default(),
            sandboxes: self
                .sandboxes
                .as_ref()
                .map(SandboxService::status)
                .unwrap_or_default(),
        }
    }

    /// Checks every program whose plugin may run and that is looked up (each
    /// joining a check of its plugin that runs), and git, at once; then
    /// [`Self::status`].
    pub async fn check(&self) -> ProgramsStatus {
        let engine = async {
            if let Some(engine) = &self.engine {
                engine.check().await;
            }
        };
        let sandboxes = async {
            if let Some(sandboxes) = &self.sandboxes {
                sandboxes.check().await;
            }
        };
        futures::future::join3(self.check_programs(false, true), engine, sandboxes).await;
        let status = self.current_status();
        self.publish_if_changed();
        status
    }

    /// The one check behind [`Self::check`]: each program whose plugin may
    /// run and that is looked up, only those [`can_run`] when
    /// `only_runnable`; git too when `with_git`. All at once, in the
    /// caller's task (never spawned), so a caller's task-local git, the
    /// tests' hook, reaches git's check.
    async fn check_programs(&self, only_runnable: bool, with_git: bool) {
        let view = self.plugins.view();
        let finder = self.plugins.finder();
        let checks = self
            .providers
            .iter()
            .filter(|(program, provider)| {
                (!only_runnable || can_run(*program))
                    && view.commands_usable(&provider.plugin_id)
                    && {
                        let name = &provider.command().name;
                        finder.overridden(name).is_some() || finder.looks_up(name)
                    }
            })
            .map(|(_, provider)| async move {
                // A plugin turned off since the filter ends in an error: it
                // has nothing to check.
                let _ = self
                    .plugins
                    .checked_commands(&provider.plugin_id, Duration::ZERO)
                    .await;
            });
        let git = async {
            if with_git {
                self.check_git().await;
            }
        };
        futures::future::join(futures::future::join_all(checks), git).await;
    }

    /// Runs git as the daemon runs it, through the plugin host's check, and
    /// keeps what it found.
    async fn check_git(&self) {
        let found = match crate::git::program_file() {
            None => None,
            Some(file) => smithagents_plugin_host::version_of_file(&file)
                .await
                .map(|version| (file, version)),
        };
        let status = match found {
            None => GitStatus {
                state: GitState::Missing,
                path: None,
                version: None,
                message: Some(GIT_MISSING.to_owned()),
                checked_at: Some(Utc::now()),
            },
            Some((file, version)) => GitStatus {
                state: GitState::Ok,
                path: Some(file.display().to_string()),
                version: version.map(|v| v.to_string()),
                message: None,
                checked_at: Some(Utc::now()),
            },
        };
        *self
            .git
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = status;
    }

    fn git_status(&self) -> GitStatus {
        self.git
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// One program's status from its held answer, through [`Self::derive`]:
    /// the one derivation a run asks too.
    fn program_status(&self, program: AgentProgram) -> ProgramStatus {
        let provider = self.provider(program);
        let held = provider.and_then(|p| self.plugins.held_commands(&p.plugin_id).ok().flatten());
        let decl = provider.map(AgentProvider::command);
        let state_of_command = |held: &CommandsChecked| {
            let name = decl.as_ref().map(|d| d.name.as_str())?;
            held.states
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, state)| state.clone())
        };
        let mut status = ProgramStatus {
            program,
            plugin_id: provider.map(|p| p.plugin_id.clone()),
            name: program.name().to_owned(),
            command: decl.as_ref().map(|d| d.name.clone()),
            state: ProgramState::Unchecked,
            path: None,
            version: None,
            minimum: decl
                .as_ref()
                .and_then(|d| d.min_version.as_ref())
                .map(|v| v.to_string()),
            installable: false,
            install_url: decl.as_ref().and_then(|d| d.install_url.clone()),
            message: None,
            checked_at: held.as_ref().map(|h| h.checked_at),
            hold: None,
            modes: self.modes_of(program),
        };
        if let Some(decl) = &decl {
            let finder = self.plugins.finder();
            status.installable = decl
                .install
                .get("mise")
                .is_some_and(|spec| CommandDecl::is_valid_spec(spec))
                && finder.overridden(&decl.name).is_none()
                && finder.looks_up(&decl.name);
        }
        match self.derive(program, held.as_ref()) {
            Derived::Run(run) => {
                status.path = Some(run.file.display().to_string());
                status.state = match run.version {
                    Some(version) => {
                        status.version = Some(version.to_string());
                        ProgramState::Ok
                    }
                    None => {
                        status.message = Some(unknown_version_sentence(program));
                        ProgramState::UnknownVersion
                    }
                };
            }
            Derived::Unchecked => {}
            Derived::Refused(unusable) => {
                status.message = Some(unusable.for_message());
                match &unusable {
                    Unusable::TurnedOff { .. } => status.state = ProgramState::TurnedOff,
                    Unusable::Unsupported { .. } => {
                        status.state = ProgramState::Unsupported;
                        // Under the guard nothing of it was looked up: no
                        // check time, as for a program that is guarded.
                        if let Some(decl) = &decl {
                            let finder = self.plugins.finder();
                            if finder.overridden(&decl.name).is_none()
                                && !finder.looks_up(&decl.name)
                            {
                                status.checked_at = None;
                            }
                        }
                        // Not run by this build, still shown as found.
                        match held.as_ref().and_then(state_of_command) {
                            Some(CommandState::Ready { path, version }) => {
                                status.path = Some(path.display().to_string());
                                status.version = version.map(|v| v.to_string());
                            }
                            Some(CommandState::UnknownVersion { path }) => {
                                status.path = Some(path.display().to_string());
                            }
                            _ => {}
                        }
                    }
                    Unusable::Missing { why, .. } => {
                        status.state = ProgramState::Missing;
                        if matches!(why, MissingWhy::Guarded { .. }) {
                            status.checked_at = None;
                        }
                    }
                    Unusable::TooOld { found, .. } => {
                        status.state = ProgramState::TooOld;
                        status.version = Some(found.to_string());
                    }
                }
            }
        }
        with_hold(&mut status, self.state_of(program).as_ref());
        status
    }

    /// Logs the unknown-version sentence at `warn` the first time in this
    /// daemon's run for `program`: its name and its plugin, no path.
    fn warn_unknown_version(&self, program: AgentProgram) {
        let first = self
            .warned
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(program);
        if first {
            let plugin = self
                .provider(program)
                .map(|provider| provider.plugin_id.as_str())
                .unwrap_or_default();
            tracing::warn!(program = program.name(), plugin = %plugin, "{}", unknown_version_sentence(program));
        }
    }
}

/// Fills `status.hold` from `hold` and, while the hold stands on a sign-in's
/// reason and nothing worse is wrong with the program, reads it `signed_out`
/// with the hold's sentence as its message.
fn with_hold(status: &mut ProgramStatus, hold: Option<&HoldState>) {
    let Some(record) = hold.and_then(HoldState::hold) else {
        return;
    };
    status.hold = Some(ProgramHold {
        reason: record.reason,
        since: record.since,
        until: record.until,
        probing: record.probing,
    });
    let runs = matches!(
        status.state,
        ProgramState::Ok | ProgramState::UnknownVersion
    );
    if !record.probing && record.reason.is_sign_in() && runs {
        status.state = ProgramState::SignedOut;
        status.message = Some(hold_sentence(status.program, record.reason, record.owned()));
    }
}

/// A program's hold: set by a run's end, kept in the store, asked about by
/// whatever starts a run.
impl ProgramService {
    /// Keeps holds in `store` and reads time from `clock`; loads the stored
    /// rows (a timed hold whose end has passed loads probing). Without it
    /// holds live in memory only. Called right after `new`, before `start`
    /// and before any clone.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the stored holds cannot be read.
    pub async fn with_holds(
        mut self,
        store: Store,
        clock: Arc<dyn WallClock>,
    ) -> Result<ProgramService, StoreError> {
        let now = clock.now();
        let states = store
            .program_holds()
            .await?
            .into_iter()
            .map(|(program, record)| (program, HoldState::load(Some(record), now)))
            .collect();
        *self.holds.book() = HoldBook {
            states,
            claims: HashMap::new(),
        };
        self.store = Some(store);
        self.clock = clock;
        Ok(self)
    }

    /// `program`'s hold and its count, as they are now.
    fn state_of(&self, program: AgentProgram) -> Option<HoldState> {
        self.holds.book().states.get(&program).cloned()
    }

    /// Puts `state` in place and wakes the timer.
    fn put(&self, program: AgentProgram, state: HoldState) {
        self.holds.book().states.insert(program, state);
        self.holds.wake.notify_one();
    }

    /// Keeps `state`'s hold as `program`'s row; no hold removes the row. A
    /// hold whose reason this build does not know is never written: the row
    /// keeps the newer daemon's word and times (a lift still removes it, and
    /// a known reason replaces it).
    async fn save(&self, program: AgentProgram, state: &HoldState) -> Result<(), StoreError> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        match state.hold() {
            Some(record) if record.reason == HoldReason::Unrecognised => Ok(()),
            Some(record) => store.save_program_hold(program, record).await,
            None => store.delete_program_hold(program).await,
        }
    }

    /// [`Self::save`] for a change already in place: a failed write is
    /// logged and the hold stands in memory.
    async fn save_or_warn(&self, program: AgentProgram, state: &HoldState) {
        if let Err(e) = self.save(program, state).await {
            tracing::warn!(program = program.name(), error = %e, "a program's hold could not be kept");
        }
    }

    /// From outside (the sign-in service): replaces any hold of `program`
    /// with this one, at the first back-off and not probing. `under` is kept
    /// with the row and never put on the wire. Nothing changes, and nothing
    /// is published, when the program already has exactly this hold.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written; the hold is
    /// not changed then.
    pub async fn set_hold(
        &self,
        program: AgentProgram,
        reason: HoldReason,
        until: Option<chrono::DateTime<Utc>>,
        under: Option<String>,
    ) -> Result<(), StoreError> {
        let _write = self.holds.write.lock().await;
        self.set_locked(program, reason, until, under).await?;
        Ok(())
    }

    /// `program`'s hold as the store keeps it, `under` included.
    pub fn hold_record(&self, program: AgentProgram) -> Option<HoldRecord> {
        self.state_of(program)?.hold().cloned()
    }

    /// [`Self::set_hold`] only when `matches` says yes to the record in
    /// place (`None` when there is no hold), decided under the same write
    /// lock, so a hold another setter put in between is never replaced from
    /// a stale read. False when it does not match or nothing changed.
    /// `matches` runs under `holds.write`, which is not re-entrant: it must
    /// not call the `ProgramService`.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be written; nothing is
    /// set then.
    pub async fn set_hold_if(
        &self,
        program: AgentProgram,
        matches: impl FnOnce(Option<&HoldRecord>) -> bool,
        reason: HoldReason,
        until: Option<chrono::DateTime<Utc>>,
        under: Option<String>,
    ) -> Result<bool, StoreError> {
        let _write = self.holds.write.lock().await;
        let state = self.state_of(program);
        if !matches(state.as_ref().and_then(HoldState::hold)) {
            return Ok(false);
        }
        self.set_locked(program, reason, until, under).await
    }

    /// Sets the hold with the write lock taken; whether it changed.
    async fn set_locked(
        &self,
        program: AgentProgram,
        reason: HoldReason,
        until: Option<chrono::DateTime<Utc>>,
        under: Option<String>,
    ) -> Result<bool, StoreError> {
        let mut state = self.state_of(program).unwrap_or_default();
        if !state.set(reason, until, under, self.clock.now()) {
            return Ok(false);
        }
        self.save(program, &state).await?;
        self.put(program, state);
        self.holds.book().drop_uncommitted_claim(program);
        tracing::warn!(
            program = program.name(),
            reason = reason.word(),
            "a program is held"
        );
        self.publish_if_changed();
        Ok(true)
    }

    /// Ends `program`'s hold; nothing is published when there is none.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be removed; the hold
    /// stands then.
    pub async fn lift_hold(&self, program: AgentProgram) -> Result<(), StoreError> {
        let _write = self.holds.write.lock().await;
        self.lift_locked(program).await?;
        Ok(())
    }

    /// Ends `program`'s hold only when `matches` says yes to the record in
    /// place, decided under the write lock. False when there is no hold or it
    /// does not match. Publishes `programs_updated` once when it lifts; a
    /// committed probe claim stays (decision 144). `matches` runs under
    /// `holds.write`, which is not re-entrant: it must not call the
    /// `ProgramService`.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the row cannot be removed; the hold
    /// stands then.
    pub async fn lift_hold_if(
        &self,
        program: AgentProgram,
        matches: impl FnOnce(&HoldRecord) -> bool,
    ) -> Result<bool, StoreError> {
        let _write = self.holds.write.lock().await;
        let held = self.state_of(program);
        if !held.as_ref().and_then(HoldState::hold).is_some_and(matches) {
            return Ok(false);
        }
        self.lift_locked(program).await
    }

    /// Lifts the hold with the write lock taken; whether there was one.
    async fn lift_locked(&self, program: AgentProgram) -> Result<bool, StoreError> {
        let Some(mut state) = self.state_of(program) else {
            return Ok(false);
        };
        if !state.lift() {
            return Ok(false);
        }
        self.save(program, &state).await?;
        self.put(program, state);
        self.holds.book().drop_uncommitted_claim(program);
        tracing::info!(program = program.name(), "a program is no longer held");
        self.publish_if_changed();
        Ok(true)
    }

    /// The status after ending `program`'s hold and starting its probe; the
    /// same status when it is not held or its reason is not lifted by Try
    /// again.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the probing row cannot be written; the
    /// hold stands then.
    pub async fn try_again(&self, program: AgentProgram) -> Result<ProgramsStatus, StoreError> {
        let _write = self.holds.write.lock().await;
        if let Some(mut state) = self.state_of(program) {
            if state.try_again(self.clock.now()) {
                self.save(program, &state).await?;
                self.put(program, state);
            }
        }
        Ok(self.status().await)
    }

    /// How a run of `program` ended; `end` is read by `HoldState::run_ended`
    /// at the clock's now. `agent` is the run's agent (`None` for a polish
    /// pass): a `NotCounted` ending releases a committed probe claim only
    /// when the claim is bound to that agent. Never fails a run.
    pub async fn record_run(&self, program: AgentProgram, end: RunEnd, agent: Option<AgentId>) {
        let _write = self.holds.write.lock().await;
        let now = self.clock.now();
        let (change, state) = {
            let mut book = self.holds.book();
            let state = book.states.entry(program).or_default();
            let change = state.run_ended(end, now);
            let state = state.clone();
            book.release_claim(program, end, agent);
            (change, state)
        };
        match (change, state.hold()) {
            (Change::Held, Some(hold)) => tracing::warn!(
                program = program.name(),
                reason = hold.reason.word(),
                "a program is held"
            ),
            (Change::Lifted, _) => {
                tracing::info!(program = program.name(), "a program is no longer held");
            }
            _ => return,
        }
        self.save_or_warn(program, &state).await;
        self.holds.wake.notify_one();
        self.publish_if_changed();
    }

    /// The programs the queue may not start an intent of, and the one it may
    /// start one of.
    pub fn held_programs(&self) -> HeldPrograms {
        let book = self.holds.book();
        let mut held = HeldPrograms::default();
        for (program, state) in &book.states {
            let Some(hold) = state.hold() else { continue };
            if hold.probing && !book.claims.contains_key(program) {
                held.probing.insert(*program);
                continue;
            }
            held.blocked.insert(*program);
            if !hold.probing && hold.until.is_some() {
                held.timed.insert(*program);
            }
        }
        held
    }

    /// Whether `program` may be used as `use_` now. Held (not probing): no,
    /// with the hold's sentence. Probing: a message and a polish pass pass
    /// (each is a probe too); a start passes once, claiming the probe.
    ///
    /// # Errors
    ///
    /// Returns [`NotAdmitted`] while the program is held, or while its probe's
    /// start is in flight.
    pub fn admit(&self, program: AgentProgram, use_: Use) -> Result<Admit, NotAdmitted> {
        let mut book = self.holds.book();
        let Some(hold) = book.states.get(&program).and_then(HoldState::hold) else {
            return Ok(Admit::Free);
        };
        if !hold.probing {
            return Err(NotAdmitted::Held {
                reason: hold.reason,
                sentence: hold_sentence(program, hold.reason, hold.owned()),
            });
        }
        if use_ != Use::Start {
            return Ok(Admit::Free);
        }
        if book.claims.contains_key(&program) {
            return Err(NotAdmitted::ProbeBusy);
        }
        let number = self.holds.claim_numbers.fetch_add(1, Ordering::Relaxed);
        book.claims.insert(
            program,
            ClaimSlot {
                number,
                agent: None,
                committed: false,
            },
        );
        Ok(Admit::Probe(ProbeClaim {
            holds: self.holds.clone(),
            program,
            number,
            kept: false,
        }))
    }

    /// Turns every hold whose end has passed into a probing one (the timer
    /// calls it).
    pub async fn expire_due(&self) {
        let _write = self.holds.write.lock().await;
        let now = self.clock.now();
        let due: Vec<(AgentProgram, HoldState)> = self
            .holds
            .book()
            .states
            .iter_mut()
            .filter_map(|(program, state)| state.expire(now).then(|| (*program, state.clone())))
            .collect();
        if due.is_empty() {
            return;
        }
        for (program, state) in &due {
            self.save_or_warn(*program, state).await;
        }
        self.holds.wake.notify_one();
        self.publish_if_changed();
    }

    /// Queued intents a timed hold keeps waiting, as the scheduler last
    /// reported.
    pub fn waiting(&self) -> usize {
        self.holds.waiting.load(Ordering::Acquire)
    }

    /// The scheduler's report of the queued intents a timed hold keeps
    /// waiting.
    pub fn set_waiting(&self, intents: usize) {
        self.holds.waiting.store(intents, Ordering::Release);
    }

    /// The earliest end of a hold that is not probing.
    fn next_wake(&self) -> Option<chrono::DateTime<Utc>> {
        self.holds
            .book()
            .states
            .values()
            .filter_map(HoldState::next_wake)
            .min()
    }

    /// The timer: sleeps toward the earliest end of a hold, then calls
    /// [`Self::expire_due`]; a change of a hold wakes it to look again. It
    /// never sleeps more than [`MAX_TIMER_SLEEP`] at a time: the sleep runs on
    /// a monotonic clock that stops while the computer sleeps, so a longer
    /// one would keep a hold past its time. Ends with `cancel`.
    async fn run_timer(self, cancel: CancellationToken) {
        loop {
            let changed = self.holds.wake.notified();
            match self.next_wake() {
                None => tokio::select! {
                    () = cancel.cancelled() => return,
                    () = changed => {}
                },
                Some(at) => {
                    let wait = (at - self.clock.now()).to_std().unwrap_or(Duration::ZERO);
                    let wait = wait.min(MAX_TIMER_SLEEP);
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = changed => {}
                        () = tokio::time::sleep(wait) => self.expire_due().await,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::plugins::{embedded_plugins, ManagerConfig};
    use crate::store::Store;
    use smithagents_plugin_host::{CommandFinder, StaticSecrets};

    /// A plugin turned off between the check's two reads ends the first read
    /// in an error: `derive_checked` reads it as no answer at all, which a
    /// turned-off plugin is refused on. (The second read's own `Err` is
    /// reached only when the plugin is turned off in the synchronous gap
    /// between the two calls, which nothing can time from outside.)
    #[tokio::test]
    async fn a_plugin_turned_off_before_the_first_read_gives_its_refusal() {
        let bin = tempfile::TempDir::new().unwrap();
        let manager = PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let programs = ProgramService::new(manager.clone());
        let id = programs
            .provider(AgentProgram::ClaudeCode)
            .unwrap()
            .plugin_id
            .clone();
        manager.set_enabled(&id, false).await.unwrap();
        assert!(manager.checked_commands(&id, USABLE_FOR).await.is_err());
        assert!(matches!(
            programs.derive_checked(AgentProgram::ClaudeCode).await,
            Derived::Refused(Unusable::TurnedOff { .. })
        ));
    }

    #[tokio::test]
    async fn program_service_shutdown_stops_tasks_and_drops_event_bus() {
        let bin = tempfile::TempDir::new().unwrap();
        let bus = EventBus::new(16);
        let manager = PluginManager::start(
            Store::open_in_memory().await.unwrap(),
            bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![bin.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap();
        let programs = ProgramService::new(manager);
        let cancel = CancellationToken::new();
        let handle = programs.start(bus.clone(), cancel);

        handle.shutdown().await;
        assert!(
            bus.subscribe(None).unwrap().live.try_recv().is_err(),
            "bus stays healthy after program service handle shutdown"
        );
    }

    #[test]
    fn a_program_s_debug_prints_the_names_of_its_variables_and_never_a_value() {
        let fixed = vec![("SA_FIXED_NAME".to_owned(), "fixed-value-7c1e".to_owned())];
        let binding = ProgramBinding {
            program: AgentProgram::ClaudeCode,
            fixed_env: fixed.clone(),
            default_model: Some("a-model".to_owned()),
            rules: Arc::new(SignInRules::default()),
        };
        let run = ProgramRun {
            program: AgentProgram::ClaudeCode,
            file: PathBuf::from("/path/to/claude"),
            version: None,
            fixed_env: fixed,
            default_model: Some("a-model".to_owned()),
            rules: Arc::new(SignInRules::default()),
        };
        for text in [format!("{binding:?}"), format!("{run:?}")] {
            assert!(
                text.contains("SA_FIXED_NAME") && text.contains("a-model"),
                "{text}"
            );
            assert!(!text.contains("fixed-value-7c1e"), "{text}");
        }
        assert!(!format!("{run:?}").contains("/path/to/claude"));
    }
}
