//! The sandbox a guarded agent runs in: the settings that choose and
//! configure it, and the seam each sandbox tool's code plugs into.

pub mod docker_sandboxes;
#[cfg(any(test, feature = "test-util"))]
pub mod fake;
pub mod lookup;
pub mod machine;
pub mod record;
pub mod routes;
pub mod service;
pub mod settings;
pub mod strands_box;

pub use lookup::NO_SANDBOX_LOOKUP;
pub use service::SandboxService;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use axum::http::StatusCode;
use smithagents_core::agent::{AgentProgram, Isolation};
use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::{AgentSandbox, SandboxKind, SandboxState};

use self::routes::RouteTable;
use crate::secrets::AgentEnv;

/// How long a stop waits between TERM and KILL for a sandbox tool by default (box's).
pub const SANDBOX_STOP_GRACE: Duration = Duration::from_secs(10);

/// The daemon's code for one tool. `Send + Sync`; one per kind, shared by every agent.
#[async_trait]
pub trait SandboxAdapter: Send + Sync {
    /// The programs it can run (`wraps` is read as the manifest's words that these hold).
    fn wraps(&self) -> Vec<AgentProgram>;

    /// Reads the tool's state at `file`: version, sign-in, preset. The machine and the file were read before.
    async fn check(&self, file: &Path) -> ToolAnswer;

    /// When the agent is made, after its folder or worktree: its profile, or its sandbox. Its folder rule first.
    ///
    /// # Errors
    ///
    /// A [`SandboxRefusal`] when the tool refuses the agent's folder or cannot be set up.
    async fn prepare(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal>;

    /// Whether a worktree agent this tool guards gets a branch in a folder of
    /// its own, so the tool can be given that folder and no other agent's
    /// branch.
    fn own_branch_folder(&self) -> bool {
        false
    }

    /// Before a turn: what must hold or be running first.
    ///
    /// # Errors
    ///
    /// A [`SandboxRefusal`] when the turn cannot start; nothing is started then.
    async fn before_turn(&self, run: &SandboxRun) -> Result<(), SandboxRefusal>;

    /// The turn's process around the program's own arguments. `program_file` is the
    /// program's file on this computer, given by the harness and never by the run.
    fn turn_command(
        &self,
        run: &SandboxRun,
        program_file: &Path,
        program_args: Vec<String>,
    ) -> Spawn;

    /// A sorter for the stderr of the turn `run`; it may set `run.run_id`
    /// once.
    fn stderr_sorter(&self, run: &Arc<SandboxRun>) -> Box<dyn StderrSorter>;

    /// How long a stop waits between TERM and KILL.
    fn stop(&self) -> SandboxStop;

    /// After the turn, however it ended: the record, the work's way back, clearing up.
    async fn after_turn(&self, run: &SandboxRun, turn: &SandboxTurnEnd) -> AfterTurn;

    /// Once more, when `after_turn` asked for it ([`AfterTurn::clean_again_after`]):
    /// the clearing up that was refused then. The daemon's service calls it
    /// on its own task, after the wait and once the turn that asked for it has
    /// let the agent go, with the agent held for the clearing up: no turn, no
    /// close and no other clearing up of the agent runs meanwhile, and a
    /// message to the agent is refused until it returns. It is not called when
    /// the agent was closed, when the daemon is stopping, or when the agent
    /// is still held at the retry's deadline: the first try that finds it
    /// held by anything (a turn, another clearing up, a sign-in change, a
    /// delivery or a close), plus [`SandboxAdapter::clean_again_longest_hold`],
    /// plus one wait. A close that is refused leaves the sandbox running and
    /// the agent free again, so the retry is made after it; one that goes
    /// through has closed the agent, and the retry ends quietly.
    /// The adapter bounds its own call. Logs by agent id only. By default
    /// there is nothing to do.
    async fn clean_again(&self, _run: &SandboxRun) {}

    /// The longest this tool's own work holds an agent (a turn refused for a
    /// lock another agent's work holds, another clearing up again, say): the
    /// service keeps trying a clearing up again that long beyond the first
    /// try that finds the agent held, and one wait more, so what holds the
    /// agent is outlasted and the clearing up is made after it. By default
    /// none: the retry is tried once more after one wait.
    fn clean_again_longest_hold(&self) -> Duration {
        Duration::ZERO
    }

    /// Before the agent is closed, unless its work may be discarded: whether
    /// its sandbox holds work this computer lacks. Asked only for an agent
    /// whose work is not on this computer. By default nothing is held.
    async fn undelivered(&self, _agent: &SandboxedAgent) -> Undelivered {
        Undelivered::Nothing
    }

    /// A sentence for the turn's exit status, said when the sorter gave
    /// none. By default there is none.
    fn exit_sentence(&self) -> fn(i32) -> Option<&'static str> {
        |_| None
    }

    /// When the agent is closed; `discard`: its undelivered work may go.
    ///
    /// # Errors
    ///
    /// A [`SandboxRefusal`] when the tool cannot take the agent's sandbox away.
    async fn remove(&self, agent: &SandboxedAgent, discard: bool) -> Result<(), SandboxRefusal>;

    /// At the daemon's start, before anything is prepared: removes what the
    /// tool holds of any agent not in `keep` (the open agents of its kind: a
    /// closed agent and one with no row are both left out) and what earlier
    /// turns left. `file` is the tool's file the daemon's lookup found, the
    /// only one it runs. Logs by agent id only and never fails.
    async fn sweep(&self, file: &Path, keep: &[AgentId]);
}

/// What a check of a tool found: the state, its version, and what it said that is worth showing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolAnswer {
    pub state: SandboxState,
    pub version: Option<String>,
    pub warnings: Vec<String>,
}

/// Sorts one turn's stderr, line by line in order, and gives the failure's
/// sentence.
pub trait StderrSorter: Send {
    /// What `line` is: only `Program` lines are kept in the failure's tail.
    fn line(&mut self, line: &str) -> StderrLine;

    /// The tool's own error, said after `<word> exited with <status>. `;
    /// `None` when it wrote none.
    fn sentence(&self) -> Option<String>;
}

/// What the agent was made with, for `prepare` only (`None` at a turn and at
/// close). `Debug` prints the version, whether there is a program file, and
/// the counts, never a path.
#[derive(Clone, PartialEq, Eq)]
pub struct MadeWith {
    /// The program's file as its check found it; `None` for a tool that
    /// brings its own program (the check was the binding's, and no file of
    /// this computer was looked for).
    pub program_file: Option<PathBuf>,
    /// The program's version as its check read it.
    pub program_version: Option<semver::Version>,
    /// The defaults' Strands Box tools at creation (empty for another tool).
    pub tools: Vec<String>,
    /// The route table's sign-in names at creation.
    pub sign_in: Vec<String>,
}

impl fmt::Debug for MadeWith {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MadeWith")
            .field("program_file", &self.program_file.is_some())
            .field("program_version", &self.program_version)
            .field("tools", &self.tools.len())
            .field("sign_in", &self.sign_in.len())
            .finish_non_exhaustive()
    }
}

/// An agent being made or closed. `Debug`: `id` and `kind` only.
#[derive(Clone)]
pub struct SandboxedAgent {
    pub id: AgentId,
    pub kind: SandboxKind,
    pub sandbox: AgentSandbox,
    pub isolation: Isolation,
    pub program: AgentProgram,
    /// The agent's folder or host worktree (`Agent::worktree_path`).
    pub folder: PathBuf,
    /// The repository's folder (`Repo::path`).
    pub repository: PathBuf,
    pub branch: Option<String>,
    /// The tool's file, from its check.
    pub tool: PathBuf,
    /// The binding's `fixed_env`.
    pub fixed_env: Vec<(String, String)>,
    /// What the agent is made with: given to `prepare` only.
    pub made_with: Option<MadeWith>,
}

impl fmt::Debug for SandboxedAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxedAgent")
            .field("id", &format_args!("{}", self.id))
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A sandboxed turn. `Debug`: `agent` and `kind` only (no path, no name, no value).
#[derive(Clone)]
pub struct SandboxRun {
    pub agent: SandboxedAgent,
    pub adapter: Arc<dyn SandboxAdapter>,
    pub routes: RouteTable,
    /// The resolved environment; `before_turn` and `turn_command` read a value, for the names `routes` lets through.
    pub env: AgentEnv,
    /// The tool's own name for this turn's run, set once by the turn's stderr
    /// sorter when the tool names it; a copy of the run keeps what was set.
    pub run_id: OnceLock<String>,
}

impl fmt::Debug for SandboxRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxRun")
            .field("agent", &format_args!("{}", self.agent.id))
            .field("kind", &self.agent.kind)
            .finish_non_exhaustive()
    }
}

/// A process to start. `Debug`: the file's name, the argument count and the environment's names.
pub struct Spawn {
    pub file: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
}

impl fmt::Debug for Spawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.env.iter().map(|(name, _)| name).collect();
        f.debug_struct("Spawn")
            .field("file", &self.file.file_name().unwrap_or_default())
            .field("args", &self.args.len())
            .field("env", &names)
            .finish_non_exhaustive()
    }
}

/// What a line of a sandboxed turn's stderr is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StderrLine {
    /// The program's own: kept in the tail.
    Program,
    /// The tool's chatter: not kept.
    Dropped,
    /// The tool's own error: its sentence, not kept in the tail.
    ToolError,
}

/// How a stop of a sandboxed turn goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxStop {
    /// How long a stop waits between TERM and KILL.
    pub grace: Duration,
}

/// How the turn ended, for `after_turn`. Named apart from `service::TurnEnd`, which `service/turn.rs` also uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxTurnEnd {
    /// The turn completed.
    pub done: bool,
    /// The turn completed and its stream ran to its own end: its process
    /// exited after the result and was never given up on. When this is
    /// false, a program may still run inside the sandbox.
    pub ended_by_itself: bool,
    /// The daemon's stop had begun when the after-steps began.
    pub stopping: bool,
}

/// What a turn leaves behind. `Debug` is written by hand: it prints the record's, which prints no text.
#[derive(Clone, PartialEq)]
pub struct AfterTurn {
    pub record: ToolRecord,
    /// Set when the tool refused its clearing up or did not answer it in
    /// time (a run still stopping is refused): the service calls
    /// [`SandboxAdapter::clean_again`] once, this long after the turn's end.
    /// A wait of zero is a retry with no second chance: a first try that
    /// finds the agent held is given up at once, since the retry's deadline
    /// is that try plus the tool's longest hold plus this wait.
    pub clean_again_after: Option<Duration>,
    /// A sentence the service appends to the agent's conversation, masked,
    /// as a tool message after the turn's own messages and before its end
    /// state is published.
    pub said: Option<String>,
}

impl fmt::Debug for AfterTurn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AfterTurn")
            .field("record", &self.record)
            .field("clean_again_after", &self.clean_again_after)
            .field("said", &self.said.is_some())
            .finish()
    }
}

/// What a sandbox holds that this computer lacks, asked before its agent is
/// closed. `Held` carries the sentence a person reads; `Debug` prints it, so
/// no value and no path is ever in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undelivered {
    Nothing,
    Held(String),
}

/// The refusal of a close that could not ask its sandbox: said when the tool
/// cannot be resolved, and by a tool whose question failed.
pub const CANNOT_ASK: &str = "This agent's sandbox could not be asked whether it holds work that is not on this computer. Close it and discard that work only if you do not need it.";

/// The tool's record of a turn. `Debug` is written by hand: `Read` with its entry count, or
/// `Unreadable`; never an entry, a count's word or the note (the tool's record is unmasked and may
/// quote a value or a home path).
#[derive(Clone, PartialEq)]
pub enum ToolRecord {
    Read {
        /// In the tool's order.
        entries: Vec<RecordEntry>,
        /// Counts of the whole read, by group (`"result"`, `"action"`, `"hosts"`), each word's count.
        counts: BTreeMap<String, BTreeMap<String, u64>>,
        /// Docker Sandboxes' running totals after the turn.
        totals: Option<serde_json::Value>,
        /// A note the summary carries (Docker Sandboxes' reset).
        note: Option<String>,
    },
    Unreadable,
}

impl fmt::Debug for ToolRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolRecord::Read { entries, .. } => f
                .debug_struct("Read")
                .field("entries", &entries.len())
                .finish_non_exhaustive(),
            ToolRecord::Unreadable => f.write_str("Unreadable"),
        }
    }
}

/// One entry of a tool's record. `Debug`: `denied` and the field count only.
#[derive(Clone, PartialEq)]
pub struct RecordEntry {
    pub denied: bool,
    pub fields: serde_json::Map<String, serde_json::Value>,
}

impl fmt::Debug for RecordEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordEntry")
            .field("denied", &self.denied)
            .field("fields", &self.fields.len())
            .finish()
    }
}

/// The adapters this build has; empty until an adapter is built in.
#[derive(Clone, Default)]
pub struct SandboxAdapters(BTreeMap<SandboxKind, Arc<dyn SandboxAdapter>>);

impl SandboxAdapters {
    /// These adapters and `adapter` for `kind`, which replaces any it had.
    #[must_use]
    pub fn with(mut self, kind: SandboxKind, adapter: Arc<dyn SandboxAdapter>) -> SandboxAdapters {
        self.0.insert(kind, adapter);
        self
    }

    /// The adapter of `kind`, when this build has one.
    pub fn get(&self, kind: SandboxKind) -> Option<Arc<dyn SandboxAdapter>> {
        self.0.get(&kind).map(Arc::clone)
    }

    /// Each adapter's kind and the programs it wraps, in kind order.
    pub fn words(&self) -> Vec<AdapterWords> {
        self.0
            .iter()
            .map(|(kind, adapter)| AdapterWords {
                kind: *kind,
                wraps: adapter.wraps(),
            })
            .collect()
    }
}

impl fmt::Debug for SandboxAdapters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SandboxAdapters")
            .field(&self.0.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// What the plugin manager is told of an adapter: its kind's word and the programs it wraps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterWords {
    pub kind: SandboxKind,
    pub wraps: Vec<AgentProgram>,
}

/// The codes of a sandbox's refusals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxCode {
    Unavailable,
    NotForContainer,
    ProgramUnsupported,
    ProgramUnusable,
    SignInNeedsVariable,
    FolderRefused,
    SetupFailed,
}

impl SandboxCode {
    /// Every code, in the order the design lists them.
    pub const ALL: [SandboxCode; 7] = [
        SandboxCode::Unavailable,
        SandboxCode::NotForContainer,
        SandboxCode::ProgramUnsupported,
        SandboxCode::ProgramUnusable,
        SandboxCode::SignInNeedsVariable,
        SandboxCode::FolderRefused,
        SandboxCode::SetupFailed,
    ];

    /// The code on the wire.
    pub fn code(self) -> &'static str {
        match self {
            SandboxCode::Unavailable => "sandbox_unavailable",
            SandboxCode::NotForContainer => "sandbox_not_for_container",
            SandboxCode::ProgramUnsupported => "sandbox_program_unsupported",
            SandboxCode::ProgramUnusable => "sandbox_program_unusable",
            SandboxCode::SignInNeedsVariable => "sandbox_sign_in_needs_variable",
            SandboxCode::FolderRefused => "sandbox_folder_refused",
            SandboxCode::SetupFailed => "sandbox_setup_failed",
        }
    }

    /// The answer's status: a request that is wrong, a tool that failed, or a state that refuses.
    pub fn status(self) -> StatusCode {
        match self {
            SandboxCode::NotForContainer => StatusCode::BAD_REQUEST,
            SandboxCode::SetupFailed => StatusCode::BAD_GATEWAY,
            _ => StatusCode::CONFLICT,
        }
    }
}

/// A refusal and its sentence. `Debug` prints the code only: a sentence may name a folder.
#[derive(Clone, PartialEq, Eq)]
pub struct SandboxRefusal {
    pub code: SandboxCode,
    pub sentence: String,
}

impl fmt::Debug for SandboxRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxRefusal")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use smithagents_core::agent::{AgentProgram, Isolation};
    use smithagents_core::ids::AgentId;
    use smithagents_core::sandbox::{AgentSandbox, BoxPolicy, SandboxKind, SandboxState};
    use smithagents_plugin_host::Secret;

    use super::routes::RouteTable;
    use super::*;
    use crate::secrets::AgentEnv;

    #[test]
    fn the_codes_and_their_statuses() {
        assert_eq!(
            SandboxCode::ALL.map(SandboxCode::code),
            [
                "sandbox_unavailable",
                "sandbox_not_for_container",
                "sandbox_program_unsupported",
                "sandbox_program_unusable",
                "sandbox_sign_in_needs_variable",
                "sandbox_folder_refused",
                "sandbox_setup_failed"
            ]
        );
        for code in SandboxCode::ALL {
            let want = match code {
                SandboxCode::NotForContainer => 400,
                SandboxCode::SetupFailed => 502,
                _ => 409,
            };
            assert_eq!(code.status().as_u16(), want, "{code:?}");
        }
        let refusal = SandboxRefusal {
            code: SandboxCode::FolderRefused,
            sentence: "/path/to/home is refused".into(),
        };
        let shown = format!("{refusal:?}");
        assert!(!shown.contains("/path/to"), "{shown}");
        assert!(shown.contains("FolderRefused"), "{shown}");
    }

    /// A run over the test adapter whose every member holds a path, a name or a value.
    fn a_run() -> SandboxRun {
        SandboxRun {
            agent: SandboxedAgent {
                id: AgentId::new(),
                kind: SandboxKind::StrandsBox,
                sandbox: AgentSandbox {
                    provider: SandboxKind::StrandsBox,
                    policy: Some(BoxPolicy::Scoped),
                },
                isolation: Isolation::Worktree,
                program: AgentProgram::ClaudeCode,
                folder: "/path/to/alpha".into(),
                repository: "/path/to/repo".into(),
                branch: Some("agent/one".into()),
                tool: "/path/to/box".into(),
                fixed_env: vec![("FIXED_NAME".into(), "f1xed-88".into())],
                made_with: Some(MadeWith {
                    program_file: Some("/path/to/claude".into()),
                    program_version: Some(semver::Version::new(2, 1, 332)),
                    tools: vec!["git".into()],
                    sign_in: vec!["ANTHROPIC_API_KEY".into()],
                }),
            },
            adapter: Arc::new(fake::FakeSandbox::new()),
            routes: RouteTable {
                plain: vec!["GH_TOKEN".into()],
                ..RouteTable::default()
            },
            env: AgentEnv::default().with("GH_TOKEN", Secret::new("5ecret-77")),
            run_id: OnceLock::from("b-0123456789abcdef".to_owned()),
        }
    }

    #[test]
    fn a_run_s_debug_holds_no_path_name_or_value() {
        let run = a_run();
        let id = run.agent.id.to_string();
        let spawn = run.adapter.turn_command(
            &run,
            Path::new("/path/to/claude"),
            vec!["-p".into(), "5ecret-77".into()],
        );
        let texts = [
            format!("{run:?}"),
            format!("{:?}", run.agent),
            format!(
                "{:?}",
                crate::harness::TurnPlace::Sandboxed(Arc::new(run.clone()))
            ),
        ];
        for text in &texts {
            assert!(text.contains(&id) && text.contains("StrandsBox"), "{text}");
            for never in ["/path/to", "GH_TOKEN", "5ecret-77", "FIXED_NAME", "f1xed"] {
                assert!(!text.contains(never), "{never} in {text}");
            }
        }
        // The process to start: the file's name, the argument count, the environment's names.
        let shown = format!("{spawn:?}");
        assert!(shown.contains("box"), "{shown}");
        for never in ["/path/to", "5ecret-77", "f1xed-88", "-p"] {
            assert!(!shown.contains(never), "{never} in {shown}");
        }
        assert!(shown.contains("GH_TOKEN"), "the names are shown: {shown}");
    }

    #[test]
    fn what_an_agent_was_made_with_prints_its_version_and_counts_and_no_path() {
        let made = a_run()
            .agent
            .made_with
            .unwrap_or_else(|| panic!("the run's agent has no made_with"));
        let shown = format!("{made:?}");
        assert!(shown.contains("patch: 332"), "{shown}");
        for never in ["/path/to", "claude", "git", "ANTHROPIC_API_KEY"] {
            assert!(!shown.contains(never), "{never} in {shown}");
        }
    }

    #[test]
    fn a_record_s_debug_holds_no_text() {
        let entry = |denied: bool, text: &str| {
            let mut fields = serde_json::Map::new();
            fields.insert("detail".into(), text.into());
            fields.insert("host".into(), "api.github.com".into());
            RecordEntry { denied, fields }
        };
        let read = ToolRecord::Read {
            entries: vec![entry(true, "5ecret-77"), entry(false, "/path/to/home/.ssh")],
            counts: BTreeMap::from([(
                "hosts".to_owned(),
                BTreeMap::from([("api.github.com".to_owned(), 2)]),
            )]),
            totals: None,
            note: Some("reset".into()),
        };
        let after = AfterTurn {
            record: read.clone(),
            clean_again_after: None,
            said: None,
        };
        let texts = [
            format!("{read:?}"),
            format!("{after:?}"),
            format!("{:?}", entry(true, "5ecret-77")),
        ];
        for text in &texts {
            for never in ["5ecret-77", "/path/to", "api.github.com", "reset"] {
                assert!(!text.contains(never), "{never} in {text}");
            }
        }
        assert!(texts[0].contains('2'), "the entry count: {}", texts[0]);
        assert!(
            texts[2].contains("true") && texts[2].contains('2'),
            "{}",
            texts[2]
        );
        assert_eq!(format!("{:?}", ToolRecord::Unreadable), "Unreadable");
    }

    #[test]
    fn the_adapters_give_their_words() {
        let fake = Arc::new(fake::FakeSandbox::new());
        let adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, fake);
        assert_eq!(
            adapters.words(),
            [AdapterWords {
                kind: SandboxKind::StrandsBox,
                wraps: vec![AgentProgram::ClaudeCode]
            }]
        );
        assert!(adapters.get(SandboxKind::StrandsBox).is_some());
        assert!(adapters.get(SandboxKind::DockerSandboxes).is_none());
        assert!(SandboxAdapters::default().words().is_empty());
        assert_eq!(ToolAnswer::default().state, SandboxState::Unknown);
    }
}
