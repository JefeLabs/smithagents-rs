//! A test adapter that stands in for every sandbox tool: it runs no tool and
//! writes no sentence of a real one. A test sets what it answers and reads
//! what it was asked.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::SandboxState;
use tokio::sync::Notify;

use super::{
    AfterTurn, SandboxAdapter, SandboxRefusal, SandboxRun, SandboxStop, SandboxTurnEnd,
    SandboxedAgent, Spawn, StderrLine, StderrSorter, ToolAnswer, ToolRecord, Undelivered,
};

/// What the test adapter was asked, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeCall {
    Check,
    Prepare(AgentId),
    BeforeTurn(AgentId),
    TurnCommand {
        agent: AgentId,
        args: Vec<String>,
    },
    AfterTurn {
        agent: AgentId,
        done: bool,
        ended_by_itself: bool,
        stopping: bool,
    },
    CleanAgain {
        agent: AgentId,
    },
    Undelivered(AgentId),
    Remove {
        agent: AgentId,
        discard: bool,
    },
    Sweep {
        file: PathBuf,
        keep: Vec<AgentId>,
    },
}

/// A stderr line that begins so is the tool's chatter, and is dropped.
const CHATTER: &str = "fake-sandbox: ";
/// A stderr line that begins so is the tool's error.
const ERROR: &str = "fake-sandbox error: ";

/// A stderr line that begins so names the tool's run: the rest is its name.
const RUN: &str = "fake-sandbox: run ";

/// The test adapter's sorter for one turn: chatter is dropped (a line that
/// names the run sets [`SandboxRun::run_id`]), the first error line is the
/// sentence as it is, and the rest is the program's.
struct FakeSorter {
    run: Arc<SandboxRun>,
    error: Option<String>,
}

impl StderrSorter for FakeSorter {
    fn line(&mut self, line: &str) -> StderrLine {
        if let Some(id) = line.strip_prefix(RUN) {
            // Set once: a second line naming a run changes nothing.
            let _ = self.run.run_id.set(id.to_owned());
        }
        if line.starts_with(CHATTER) {
            StderrLine::Dropped
        } else if line.starts_with(ERROR) {
            self.error.get_or_insert_with(|| line.to_owned());
            StderrLine::ToolError
        } else {
            StderrLine::Program
        }
    }

    fn sentence(&self) -> Option<String> {
        self.error.clone()
    }
}

struct State {
    answer: ToolAnswer,
    prepare: Option<SandboxRefusal>,
    before_turn: Option<SandboxRefusal>,
    remove: Option<SandboxRefusal>,
    record: ToolRecord,
    wraps: Vec<AgentProgram>,
    giving: Vec<(String, String)>,
    grace: Duration,
    /// How long a check takes before it answers.
    check_takes: Duration,
    /// How long `after_turn` takes before it answers.
    after_turn_takes: Duration,
    /// `after_turn` panics with this text.
    after_turn_panics: Option<String>,
    /// What `after_turn` asks for in [`AfterTurn::clean_again_after`].
    clean_again_after: Option<Duration>,
    /// How long `clean_again` takes after it records its call.
    clean_again_takes: Duration,
    /// What `clean_again_longest_hold` answers.
    clean_again_holds: Duration,
    /// What `after_turn` says in [`AfterTurn::said`].
    said: Option<String>,
    /// What `undelivered` holds, when it holds anything.
    undelivered: Option<String>,
    /// Whether `exit_sentence` explains status 127.
    explains_127: bool,
    calls: Vec<FakeCall>,
    prepared: Vec<SandboxedAgent>,
    /// Whether a worktree agent gets a branch in a folder of its own.
    branch_folder: bool,
    /// The next `prepare` waits for this after it records the call (every
    /// `prepare` records its call); taken by that one, so later ones are not
    /// held.
    prepare_gate: Option<Arc<Notify>>,
    /// The next `undelivered` waits for this after it records its call, as
    /// `prepare_gate` does for `prepare`.
    undelivered_gate: Option<Arc<Notify>>,
    /// For each `before_turn` and `remove`: its name and whether the agent it
    /// was given carried what it was made with.
    made_with_given: Vec<(&'static str, bool)>,
    /// For each `after_turn` and `clean_again`: its name and whether the run
    /// it was given held environment values.
    env_held: Vec<(&'static str, bool)>,
}

/// The test adapter; its state is shared, so a test keeps a handle to what it gave the service.
pub struct FakeSandbox {
    state: Arc<Mutex<State>>,
}

impl Default for FakeSandbox {
    fn default() -> FakeSandbox {
        FakeSandbox::new()
    }
}

impl FakeSandbox {
    /// Wraps Claude Code; answers `ready` (version "1.0.0"); prepares, starts and removes without refusing;
    /// a record of no entries; grace 1 s; drops stderr lines that begin "fake-sandbox: " (one that begins
    /// "fake-sandbox: run " also names the turn's run), and gives the first line that begins "fake-sandbox
    /// error: " as the failure's sentence.
    pub fn new() -> FakeSandbox {
        FakeSandbox {
            state: Arc::new(Mutex::new(State {
                answer: ToolAnswer {
                    state: SandboxState::Ready,
                    version: Some("1.0.0".to_owned()),
                    warnings: Vec::new(),
                },
                prepare: None,
                before_turn: None,
                remove: None,
                record: ToolRecord::Read {
                    entries: Vec::new(),
                    counts: BTreeMap::new(),
                    totals: None,
                    note: None,
                },
                wraps: vec![AgentProgram::ClaudeCode],
                giving: Vec::new(),
                grace: Duration::from_secs(1),
                check_takes: Duration::ZERO,
                after_turn_takes: Duration::ZERO,
                after_turn_panics: None,
                clean_again_after: None,
                clean_again_takes: Duration::ZERO,
                clean_again_holds: Duration::ZERO,
                said: None,
                undelivered: None,
                explains_127: false,
                calls: Vec::new(),
                prepared: Vec::new(),
                branch_folder: false,
                prepare_gate: None,
                undelivered_gate: None,
                made_with_given: Vec::new(),
                env_held: Vec::new(),
            })),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What a check answers.
    pub fn answering(&self, answer: ToolAnswer) {
        self.state().answer = answer;
    }

    /// `prepare` refuses with `refusal`.
    pub fn refusing_prepare(&self, refusal: SandboxRefusal) {
        self.state().prepare = Some(refusal);
    }

    /// `before_turn` refuses with `refusal`.
    pub fn refusing_before_turn(&self, refusal: SandboxRefusal) {
        self.state().before_turn = Some(refusal);
    }

    /// `remove` refuses with `refusal`.
    pub fn refusing_remove(&self, refusal: SandboxRefusal) {
        self.state().remove = Some(refusal);
    }

    /// The record `after_turn` gives.
    pub fn recording(&self, record: ToolRecord) {
        self.state().record = record;
    }

    /// The programs it wraps.
    pub fn wrapping(&self, wraps: Vec<AgentProgram>) {
        self.state().wraps = wraps;
    }

    /// Extra variables its `turn_command` gives (a test's `FAKE_CLAUDE_*`).
    pub fn giving(&self, env: Vec<(String, String)>) {
        self.state().giving = env;
    }

    /// The grace its `stop` gives.
    pub fn with_grace(&self, grace: Duration) {
        self.state().grace = grace;
    }

    /// A check takes this long to answer, so two asked at once overlap.
    pub fn with_check_taking(&self, takes: Duration) {
        self.state().check_takes = takes;
    }

    /// `after_turn` takes this long to answer, so what follows it can be
    /// seen to wait.
    pub fn with_after_turn_taking(&self, takes: Duration) {
        self.state().after_turn_takes = takes;
    }

    /// `after_turn` panics with `text`, as an adapter with a bug would.
    pub fn panicking_after_turn(&self, text: &str) {
        self.state().after_turn_panics = Some(text.to_owned());
    }

    /// `after_turn` asks the service to call `clean_again` once, `after`
    /// after the turn's end.
    pub fn asking_to_clean_again(&self, after: Duration) {
        self.state().clean_again_after = Some(after);
    }

    /// The longest the fake holds an agent
    /// ([`SandboxAdapter::clean_again_longest_hold`]): a retry that finds the
    /// agent held keeps trying that long beyond one more wait.
    pub fn with_clean_again_longest_hold(&self, holds: Duration) {
        self.state().clean_again_holds = holds;
    }

    /// `clean_again` takes this long after it records its call, so what
    /// happens while it runs can be seen.
    pub fn with_clean_again_taking(&self, takes: Duration) {
        self.state().clean_again_takes = takes;
    }

    /// Each `after_turn` says `sentence` ([`AfterTurn::said`]).
    pub fn saying(&self, sentence: &str) {
        self.state().said = Some(sentence.to_owned());
    }

    /// `undelivered` answers `Held(sentence)`.
    pub fn holding_undelivered(&self, sentence: &str) {
        self.state().undelivered = Some(sentence.to_owned());
    }

    /// Its `exit_sentence` gives `the fake's exit sentence` for status 127.
    pub fn explaining_127(&self) {
        self.state().explains_127 = true;
    }

    /// A worktree agent it guards gets a branch in a folder of its own.
    pub fn with_branch_folder(&self) {
        self.state().branch_folder = true;
    }

    /// Holds the next `prepare` only: every `prepare` records its call, and
    /// the next one then waits until `gate` is notified before it answers;
    /// later ones are not held. No lock of the adapter is held while it waits.
    pub fn holding_prepare(&self, gate: Arc<Notify>) {
        self.state().prepare_gate = Some(gate);
    }

    /// Holds the next `undelivered` only: it records its call and then waits
    /// until `gate` is notified before it answers; later ones are not held.
    /// No lock of the adapter is held while it waits.
    pub fn holding_undelivered_question(&self, gate: Arc<Notify>) {
        self.state().undelivered_gate = Some(gate);
    }

    /// Everything it was asked, in order.
    pub fn calls(&self) -> Vec<FakeCall> {
        self.state().calls.clone()
    }

    /// For each `before_turn` and `remove` it was asked, in order: its name
    /// and whether the agent it was given carried what it was made with.
    pub fn made_with_given(&self) -> Vec<(&'static str, bool)> {
        self.state().made_with_given.clone()
    }

    /// For each `after_turn` and `clean_again` it was asked, in order: its
    /// name and whether the run it was given held environment values.
    pub fn env_held(&self) -> Vec<(&'static str, bool)> {
        self.state().env_held.clone()
    }

    /// The agents `prepare` was given, in order, as it was given them.
    pub fn prepared(&self) -> Vec<SandboxedAgent> {
        self.state().prepared.clone()
    }
}

#[async_trait]
impl SandboxAdapter for FakeSandbox {
    fn wraps(&self) -> Vec<AgentProgram> {
        self.state().wraps.clone()
    }

    async fn check(&self, _file: &Path) -> ToolAnswer {
        let takes = {
            let mut state = self.state();
            state.calls.push(FakeCall::Check);
            state.check_takes
        };
        if !takes.is_zero() {
            tokio::time::sleep(takes).await;
        }
        self.state().answer.clone()
    }

    fn own_branch_folder(&self) -> bool {
        self.state().branch_folder
    }

    async fn prepare(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal> {
        let (gate, refusal) = {
            let mut state = self.state();
            state.calls.push(FakeCall::Prepare(agent.id));
            state.prepared.push(agent.clone());
            (state.prepare_gate.take(), state.prepare.clone())
        };
        if let Some(gate) = gate {
            gate.notified().await;
        }
        refusal.map_or(Ok(()), Err)
    }

    async fn before_turn(&self, run: &SandboxRun) -> Result<(), SandboxRefusal> {
        let mut state = self.state();
        state.calls.push(FakeCall::BeforeTurn(run.agent.id));
        let carried = run.agent.made_with.is_some();
        state.made_with_given.push(("before_turn", carried));
        state.before_turn.clone().map_or(Ok(()), Err)
    }

    /// The tool's file with the program's arguments, in the agent's folder; its environment is `PATH`,
    /// each variable the routes pass as a sign-in or as it is, the binding's fixed ones, then what the
    /// test gave. Never a value held back or injected.
    fn turn_command(
        &self,
        run: &SandboxRun,
        _program_file: &Path,
        program_args: Vec<String>,
    ) -> Spawn {
        let mut state = self.state();
        state.calls.push(FakeCall::TurnCommand {
            agent: run.agent.id,
            args: program_args.clone(),
        });
        let mut env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
        for name in run.routes.sign_in.iter().chain(&run.routes.plain) {
            if let Some(value) = run.env.get(name) {
                env.push((OsString::from(name), OsString::from(value.expose())));
            }
        }
        let fixed = run.agent.fixed_env.iter();
        for (name, value) in fixed.chain(&state.giving) {
            env.push((OsString::from(name), OsString::from(value)));
        }
        Spawn {
            file: run.agent.tool.clone(),
            args: program_args,
            env,
            cwd: run.agent.folder.clone(),
        }
    }

    fn stderr_sorter(&self, run: &Arc<SandboxRun>) -> Box<dyn StderrSorter> {
        Box::new(FakeSorter {
            run: Arc::clone(run),
            error: None,
        })
    }

    fn stop(&self) -> SandboxStop {
        SandboxStop {
            grace: self.state().grace,
        }
    }

    fn clean_again_longest_hold(&self) -> Duration {
        self.state().clean_again_holds
    }

    async fn after_turn(&self, run: &SandboxRun, turn: &SandboxTurnEnd) -> AfterTurn {
        let (takes, panics) = {
            let mut state = self.state();
            state.calls.push(FakeCall::AfterTurn {
                agent: run.agent.id,
                done: turn.done,
                ended_by_itself: turn.ended_by_itself,
                stopping: turn.stopping,
            });
            state.env_held.push(("after_turn", !run.env.is_empty()));
            (state.after_turn_takes, state.after_turn_panics.clone())
        };
        if !takes.is_zero() {
            tokio::time::sleep(takes).await;
        }
        if let Some(text) = panics {
            panic!("{text}");
        }
        let state = self.state();
        AfterTurn {
            record: state.record.clone(),
            clean_again_after: state.clean_again_after,
            said: state.said.clone(),
        }
    }

    async fn undelivered(&self, agent: &SandboxedAgent) -> Undelivered {
        let (gate, answer) = {
            let mut state = self.state();
            state.calls.push(FakeCall::Undelivered(agent.id));
            (state.undelivered_gate.take(), state.undelivered.clone())
        };
        if let Some(gate) = gate {
            gate.notified().await;
        }
        answer.map_or(Undelivered::Nothing, Undelivered::Held)
    }

    fn exit_sentence(&self) -> fn(i32) -> Option<&'static str> {
        fn says_for_127(status: i32) -> Option<&'static str> {
            (status == 127).then_some("the fake's exit sentence")
        }
        fn says_nothing(_status: i32) -> Option<&'static str> {
            None
        }
        if self.state().explains_127 {
            says_for_127
        } else {
            says_nothing
        }
    }

    async fn clean_again(&self, run: &SandboxRun) {
        let takes = {
            let mut state = self.state();
            state.calls.push(FakeCall::CleanAgain {
                agent: run.agent.id,
            });
            state.env_held.push(("clean_again", !run.env.is_empty()));
            state.clean_again_takes
        };
        if !takes.is_zero() {
            tokio::time::sleep(takes).await;
        }
    }

    async fn remove(&self, agent: &SandboxedAgent, discard: bool) -> Result<(), SandboxRefusal> {
        let mut state = self.state();
        state.calls.push(FakeCall::Remove {
            agent: agent.id,
            discard,
        });
        let carried = agent.made_with.is_some();
        state.made_with_given.push(("remove", carried));
        state.remove.clone().map_or(Ok(()), Err)
    }

    async fn sweep(&self, file: &Path, keep: &[AgentId]) {
        self.state().calls.push(FakeCall::Sweep {
            file: file.to_path_buf(),
            keep: keep.to_vec(),
        });
    }
}
