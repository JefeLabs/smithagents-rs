//! Agent, repository and chat domain types, plus naming helpers.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, IntentId, MessageId, RepoId};
pub use crate::palette::next_color;
use crate::palette::AgentColor;
use crate::sandbox::{AgentSandbox, SandboxChoice, SandboxKind};

pub const PLANETS: [&str; 8] = [
    "Mercury", "Venus", "Earth", "Mars", "Jupiter", "Saturn", "Uranus", "Neptune",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Idle,
    Working,
    Quiet,
    Done,
    Blocked,
    Waiting,
    Stopped,
    Dead,
}

/// The source control a repository is under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SourceControl {
    Git { default_branch: String },
}

/// How `POST /v1/repos` adds a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AddSourceControl {
    /// The folder as it is, with no source control: no git runs for it.
    #[default]
    None,
    /// The existing git repository the folder is in, recorded at its root.
    Git,
    /// A new git repository, made in a folder that is missing or empty.
    NewGit,
    /// A clone of the repository at `clone_from`, made in a folder that is missing or
    /// empty and recorded as an existing git repository.
    Clone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Repo {
    pub id: RepoId,
    pub path: PathBuf,
    /// `None`: a plain folder.
    pub source_control: Option<SourceControl>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
}

impl Repo {
    /// The branch agents start from; `None` for a plain folder.
    pub fn default_branch(&self) -> Option<&str> {
        match &self.source_control {
            Some(SourceControl::Git { default_branch }) => Some(default_branch),
            None => None,
        }
    }

    /// Whether this repository is a plain folder, with no source control.
    pub fn is_plain(&self) -> bool {
        self.source_control.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    pub color: AgentColor,
    pub repo_id: RepoId,
    /// The folder the agent works in: its worktree, or for an agent on a
    /// plain repository the repository's own folder. For an agent in a
    /// container, `<home>/containers/<id>/`: an empty folder on this
    /// machine, with no worktree; its work is in the container's volume.
    pub worktree_path: PathBuf,
    /// `None`: the agent works in place, on a plain repository.
    pub branch: Option<String>,
    pub harness_session_id: Option<String>,
    pub state: AgentState,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub closed_at: Option<DateTime<Utc>>,
    /// The intent this agent was started for, if any.
    #[serde(default)]
    pub intent_id: Option<IntentId>,
    /// The agent program that runs this agent, for its whole life. A record
    /// without it (made before programs were data) is a Claude Code agent.
    #[serde(default)]
    pub program: AgentProgram,
    /// How the agent is kept apart, for its whole life; a record without it
    /// is a worktree agent's.
    #[serde(default)]
    pub isolation: Isolation,
    /// Its last delivery; `null` until it delivers, and for every agent that
    /// is not a container one.
    #[serde(default)]
    pub delivery: Option<Delivery>,
    /// The sandbox it runs in; `None`: none. Never changes.
    #[serde(default)]
    pub sandbox: Option<AgentSandbox>,
}

/// The answer of an agent's last delivery (`POST /v1/agents/{id}/deliver`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Delivery {
    pub commit: String,
    pub branch: String,
    /// No user information.
    pub remote: String,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
}

/// The answer of `POST /v1/agents/{id}/deliver`: the agent with its delivery, and what a pull
/// request needs. `compare_url`: the compare page the plugin holding the remote's host
/// declares, filled in for this branch; `None` without one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // no Eq: `Agent` is PartialEq only
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeliverAnswer {
    pub agent: Agent,
    pub branch: String,
    pub base: String,
    pub commit: String,
    pub remote: String,
    #[serde(default)]
    pub compare_url: Option<String>,
    #[serde(default)]
    pub uncommitted: bool,
}

/// The time the daemon gives the clone of a container agent's repository. The app waits
/// a minute more for a create in a container.
pub const CONTAINER_CLONE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

impl Agent {
    /// Whether the agent works in its repository's own folder, on no branch.
    pub fn works_in_place(&self) -> bool {
        self.branch.is_none()
    }

    /// Whether its work is in a folder of this computer: false for a
    /// `container` agent and for a Docker Sandboxes `worktree` agent, true
    /// for every other, every folder agent included.
    pub fn works_on_host(&self) -> bool {
        match self.isolation {
            Isolation::Container => false,
            Isolation::Worktree => !self
                .sandbox
                .is_some_and(|sandbox| sandbox.provider == SandboxKind::DockerSandboxes),
            Isolation::Folder => true,
        }
    }
}

/// An agent program: what an agent runs as.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AgentProgram {
    #[default]
    ClaudeCode,
    Agy,
    Codex,
}

impl AgentProgram {
    /// Every program, in the order they are listed.
    pub const ALL: [AgentProgram; 3] = [
        AgentProgram::ClaudeCode,
        AgentProgram::Agy,
        AgentProgram::Codex,
    ];

    /// "Claude Code", "agy", "Codex": every text a person reads; equal to its plugin's `name`.
    pub fn name(self) -> &'static str {
        match self {
            AgentProgram::ClaudeCode => "Claude Code",
            AgentProgram::Agy => "agy",
            AgentProgram::Codex => "Codex",
        }
    }

    /// "claude_code", "agy", "codex": the adapter a binding names, and the wire word.
    pub fn adapter(self) -> &'static str {
        match self {
            AgentProgram::ClaudeCode => "claude_code",
            AgentProgram::Agy => "agy",
            AgentProgram::Codex => "codex",
        }
    }

    /// The program whose adapter is `adapter`, matched exactly.
    pub fn from_adapter(adapter: &str) -> Option<AgentProgram> {
        Self::ALL.into_iter().find(|p| p.adapter() == adapter)
    }
}

/// How much effort a program is asked to spend on a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    /// "low", "medium", "high", "xhigh", "max": what `--effort` is given.
    pub fn word(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// What a turn of the person's may do: answer, write a plan, or work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TurnMode {
    /// Answers without changing files.
    Ask,
    /// Writes a plan without changing files.
    Plan,
    /// Works in the agent's folder.
    #[default]
    Agent,
}

impl TurnMode {
    /// Every mode, in the order the composer lists them.
    pub const ALL: [TurnMode; 3] = [TurnMode::Ask, TurnMode::Plan, TurnMode::Agent];

    /// "ask", "plan", "agent": the word on the wire, and the one a log may hold.
    pub fn word(self) -> &'static str {
        match self {
            TurnMode::Ask => "ask",
            TurnMode::Plan => "plan",
            TurnMode::Agent => "agent",
        }
    }

    /// The mode whose word is `word`, matched exactly; `None` for a word this
    /// build does not know.
    pub fn from_word(word: &str) -> Option<TurnMode> {
        Self::ALL.into_iter().find(|m| m.word() == word)
    }
}

/// Where an agent's work is kept apart from the others' and from the
/// repository's own checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Isolation {
    /// The repository's own folder, for a repository without source control.
    Folder,
    /// A git worktree of the repository.
    #[default]
    Worktree,
    /// A clone of the repository in a volume of its own, worked on in a
    /// container.
    Container,
}

impl Isolation {
    /// Every isolation, in the order the daemon lists them.
    pub const ALL: [Isolation; 3] = [Isolation::Folder, Isolation::Worktree, Isolation::Container];

    /// "folder", "worktree", "container": the word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            Isolation::Folder => "folder",
            Isolation::Worktree => "worktree",
            Isolation::Container => "container",
        }
    }
}

/// What a default isolation of `folder` is refused with.
pub const INVALID_ISOLATION: &str = "A folder is for a repository without source control.";

/// `AgentRole::is_model_name`: 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-`.
pub fn is_model_name(text: &str) -> bool {
    smithagents_plugin_protocol::AgentRole::is_model_name(text)
}

/// What a model that is not a model name ([`is_model_name`]) is refused with.
pub const INVALID_MODEL: &str =
    "A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.";

/// What a mode the agent's program does not offer is refused with
/// (400 `mode_unsupported`).
pub const MODE_UNSUPPORTED: &str = "Claude Code is the only program with Ask and Plan.";

/// What Ask or Plan for an agent in a Strands Box is refused with
/// (409 `mode_unavailable`).
pub const MODE_UNAVAILABLE: &str =
    "Ask and Plan are not available for an agent in a Strands Box yet.";

/// The daemon's line in the chat after an Ask or Plan turn that signed in
/// another way than the agent's Agent turns: an assistant message of the
/// daemon's own, never a reply.
pub const KEY_SOURCE_NOTICE: &str = "This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.";

/// The most bytes of a `repository` (a record's identity of its repository)
/// the daemon's match route reads.
pub const MAX_REPOSITORY_BYTES: usize = 4096;
/// The most bytes of a branch name the daemon reads from a record: the match
/// route's `branch`, and the local branch an agent is started from.
pub const MAX_BRANCH_BYTES: usize = 1024;

/// The most bytes of `clone_from` the daemon reads.
pub const MAX_CLONE_SOURCE_BYTES: usize = 2048;

/// What `GET /v1/repos/match` answers: which source repository a record's
/// repository is, and whether it has the record's branch here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoMatch {
    /// The source repository whose `origin` names the identity (Decision 4).
    pub repo_id: Option<RepoId>,
    /// It has `refs/heads/<branch>`, a valid branch name.
    pub branch_exists: bool,
}

/// Body of `POST /v1/repos`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AddRepoRequest {
    pub path: PathBuf,
    /// Absent or `null`: `none`, a plain folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_control: Option<AddSourceControl>,
    /// The https address to clone from: required by `clone`, refused with any other choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_from: Option<String>,
}

/// What `PATCH /v1/repos/{id}` switches a repository to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SwitchSourceControl {
    None,
    Git,
}

/// Body of `PATCH /v1/repos/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetSourceControlRequest {
    pub source_control: SwitchSourceControl,
}

/// Body of `POST /v1/agents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreateAgentRequest {
    pub repo_id: RepoId,
    /// The local branch the agent's new branch is cut from; absent or
    /// `null`: the repository's default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The agent program the agent runs as; absent or `null`: the runtime's
    /// default program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<AgentProgram>,
    /// `folder`, `worktree` or `container`; absent or `null`: a plain
    /// repository's agent works in its folder, one from a `base` in a
    /// worktree, any other the runtime's default isolation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<Isolation>,
    /// `strands_box`, `docker_sandboxes` or `none`; absent or `null`: the
    /// runtime's default sandbox, which a container agent does not take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<SandboxChoice>,
}

/// Body of `POST /v1/agents/{id}/messages` and `POST /v1/agents/{id}/chat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SendMessageRequest {
    pub text: String,
    /// The turn's mode; absent or `null`: `agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<TurnMode>,
}

/// Body of `POST /v1/agents/{id}/close`; an empty body is `{}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CloseAgentRequest {
    /// Close a container agent whose work was not delivered, removing that work.
    #[serde(default)]
    pub discard_undelivered: bool,
}

/// Query parameters for `GET /v1/repos/match`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoMatchQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// Query parameters for `GET /v1/agents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListAgentsQuery {
    #[serde(default)]
    pub include_closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Default limit for `GET /v1/agents/{id}/messages`.
pub const DEFAULT_MESSAGE_PAGE_LIMIT: u32 = 200;

fn default_message_page_limit() -> u32 {
    DEFAULT_MESSAGE_PAGE_LIMIT
}

/// Query parameters for `GET /v1/agents/{id}/messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListMessagesQuery {
    #[serde(default)]
    pub after: u64,
    #[serde(default = "default_message_page_limit")]
    pub limit: u32,
}

impl Default for ListMessagesQuery {
    fn default() -> Self {
        Self {
            after: 0,
            limit: DEFAULT_MESSAGE_PAGE_LIMIT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChatMessage {
    pub id: MessageId,
    pub agent_id: AgentId,
    pub seq: u64,
    pub role: Role,
    pub text: String,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    /// The mode the person sent the message in; on the person's messages
    /// only. `None` on a message stored before modes, which ran as `agent`.
    #[serde(default)]
    pub mode: Option<TurnMode>,
}

/// First name in `pool` not in `open`. When all are taken, appends ` 2`,
/// ` 3`, ... at the first suffix level that has a free name.
pub fn next_agent_name(pool: &[&str], open: &HashSet<String>) -> String {
    for level in 1u32.. {
        for base in pool {
            let name = if level == 1 {
                (*base).to_string()
            } else {
                format!("{base} {level}")
            };
            if !open.contains(&name) {
                return name;
            }
        }
    }
    unreachable!("an empty pool is a caller bug")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::palette;
    use crate::sandbox::BoxPolicy;
    use serde_json::{json, Value};
    use std::collections::HashSet;

    fn open(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn isolation_has_three_words_and_worktree_is_the_default() {
        assert_eq!(Isolation::default(), Isolation::Worktree);
        assert_eq!(
            Isolation::ALL.map(Isolation::word),
            ["folder", "worktree", "container"]
        );
        for isolation in Isolation::ALL {
            assert_eq!(serde_json::to_value(isolation).unwrap(), isolation.word());
            assert_eq!(
                serde_json::from_value::<Isolation>(isolation.word().into()).unwrap(),
                isolation
            );
        }
        assert!(serde_json::from_value::<Isolation>("sandbox".into()).is_err());
        assert_eq!(
            INVALID_ISOLATION,
            "A folder is for a repository without source control."
        );
    }

    #[test]
    fn next_agent_name_takes_first_unused() {
        assert_eq!(
            next_agent_name(&PLANETS, &open(&["Mercury", "Venus"])),
            "Earth"
        );
    }

    #[test]
    fn next_agent_name_fills_gaps() {
        assert_eq!(next_agent_name(&PLANETS, &open(&["Venus"])), "Mercury");
    }

    #[test]
    fn next_agent_name_exhausted_appends_suffix() {
        assert_eq!(next_agent_name(&PLANETS, &open(&PLANETS)), "Mercury 2");
        let mut names = open(&PLANETS);
        names.insert("Mercury 2".into());
        assert_eq!(next_agent_name(&PLANETS, &names), "Venus 2");
    }

    #[test]
    fn agent_serde_round_trip() {
        let agent = Agent {
            id: AgentId::new(),
            name: "Earth".into(),
            color: palette()[0],
            repo_id: RepoId::new(),
            worktree_path: "/tmp/wt".into(),
            branch: Some("agent/earth".into()),
            harness_session_id: Some("s1".into()),
            state: AgentState::Working,
            created_at: chrono::Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: Isolation::Worktree,
            delivery: None,
            sandbox: None,
        };
        let json = serde_json::to_string(&agent).unwrap();
        assert!(json.contains("\"working\""));
        let back: Agent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, agent);
    }

    fn repo(source_control: Option<SourceControl>) -> Repo {
        Repo {
            id: RepoId::new(),
            path: "/r".into(),
            source_control,
            created_at: chrono::Utc::now(),
        }
    }

    fn agent(branch: Option<&str>) -> Agent {
        Agent {
            id: AgentId::new(),
            name: "Earth".into(),
            color: palette()[0],
            repo_id: RepoId::new(),
            worktree_path: "/r".into(),
            branch: branch.map(Into::into),
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: chrono::Utc::now(),
            closed_at: None,
            intent_id: None,
            program: AgentProgram::ClaudeCode,
            isolation: if branch.is_some() {
                Isolation::Worktree
            } else {
                Isolation::Folder
            },
            delivery: None,
            sandbox: None,
        }
    }

    #[test]
    fn works_on_host_for_every_isolation_and_sandbox() {
        let ds = Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        });
        let sb = Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        });
        for (isolation, sandbox, on_host) in [
            (Isolation::Folder, None, true),
            (Isolation::Worktree, None, true),
            (Isolation::Container, None, false),
            (Isolation::Folder, sb, true),
            (Isolation::Worktree, sb, true),
            (Isolation::Folder, ds, true),
            (Isolation::Worktree, ds, false),
        ] {
            let agent = Agent {
                isolation,
                sandbox,
                ..agent(Some("agent/earth"))
            };
            assert_eq!(agent.works_on_host(), on_host, "{isolation:?} {sandbox:?}");
        }
    }

    #[test]
    fn an_agent_s_sandbox_is_the_designs_json_and_null_by_default() {
        let agent = Agent {
            sandbox: Some(AgentSandbox {
                provider: SandboxKind::StrandsBox,
                policy: Some(BoxPolicy::Scoped),
            }),
            ..agent(Some("agent/earth"))
        };
        assert_eq!(
            serde_json::to_value(&agent).unwrap()["sandbox"],
            json!({"provider": "strands_box", "policy": "scoped"})
        );
        let ds = AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        };
        assert_eq!(
            serde_json::to_value(ds).unwrap(),
            json!({"provider": "docker_sandboxes", "policy": null})
        );
        let mut older = serde_json::to_value(agent.clone()).unwrap();
        older.as_object_mut().unwrap().remove("sandbox");
        assert_eq!(
            serde_json::from_value::<Agent>(older).unwrap().sandbox,
            None
        );
        // A member a later build adds is read past, and a policy may be left out.
        let later: AgentSandbox =
            serde_json::from_value(json!({"provider": "docker_sandboxes", "x": 1})).unwrap();
        assert_eq!(later, ds);
    }

    #[test]
    fn an_agent_from_before_isolation_reads_worktree_and_no_delivery() {
        let sent = serde_json::to_value(agent(Some("agent/earth"))).unwrap();
        assert_eq!(
            (sent["isolation"].clone(), sent["delivery"].clone()),
            (json!("worktree"), json!(null))
        );
        let mut old = sent.clone();
        let members = old.as_object_mut().unwrap();
        members.remove("isolation");
        members.remove("delivery");
        let back: Agent = serde_json::from_value(old).unwrap();
        assert_eq!((back.isolation, back.delivery), (Isolation::Worktree, None));
    }

    #[test]
    fn a_new_agent_request_without_an_isolation_reads_none_and_writes_none() {
        let repo_id = RepoId::new();
        let sent = json!({"repo_id": repo_id});
        let request: CreateAgentRequest = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(request.isolation, None);
        assert_eq!(serde_json::to_value(&request).unwrap(), sent);
        let asked: CreateAgentRequest =
            serde_json::from_value(json!({"repo_id": repo_id, "isolation": "container"})).unwrap();
        assert_eq!(asked.isolation, Some(Isolation::Container));
        assert_eq!(
            serde_json::to_value(&asked).unwrap()["isolation"],
            json!("container")
        );
        let null: CreateAgentRequest =
            serde_json::from_value(json!({"repo_id": repo_id, "isolation": null})).unwrap();
        assert_eq!(null.isolation, None);
        assert!(serde_json::from_value::<CreateAgentRequest>(
            json!({"repo_id": repo_id, "isolation": "sideways"})
        )
        .is_err());
    }

    #[test]
    fn a_delivery_is_the_designs_json() {
        let delivery = Delivery {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            branch: "agent/mercury-1a2b3c4d".into(),
            remote: "https://github.com/octo/alpha".into(),
            at: "2026-12-03T10:00:00Z".parse().unwrap(),
        };
        let wire = json!({"commit": "0123456789abcdef0123456789abcdef01234567", "branch": "agent/mercury-1a2b3c4d",
                          "remote": "https://github.com/octo/alpha", "at": "2026-12-03T10:00:00Z"});
        assert_eq!(serde_json::to_value(&delivery).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Delivery>(wire).unwrap(), delivery);
    }

    #[test]
    fn a_deliver_answer_reads_without_its_optional_members() {
        let answer = DeliverAnswer {
            agent: agent(Some("agent/earth")),
            branch: "agent/earth".into(),
            base: "main".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            remote: "https://github.com/octo/alpha".into(),
            compare_url: Some(
                "https://github.com/octo/alpha/compare/main...agent/earth?expand=1".into(),
            ),
            uncommitted: true,
        };
        let wire = serde_json::to_value(&answer).unwrap();
        assert_eq!(wire["compare_url"], json!(answer.compare_url));
        assert_eq!(wire["uncommitted"], json!(true));
        assert_eq!(
            serde_json::from_value::<DeliverAnswer>(wire.clone()).unwrap(),
            answer
        );
        let mut bare = wire;
        let members = bare.as_object_mut().unwrap();
        members.remove("compare_url");
        members.remove("uncommitted");
        let back: DeliverAnswer = serde_json::from_value(bare).unwrap();
        assert_eq!((back.compare_url, back.uncommitted), (None, false));
    }

    #[test]
    fn a_repository_says_its_source_control_on_the_wire() {
        let plain = repo(None);
        let git = repo(Some(SourceControl::Git {
            default_branch: "main".into(),
        }));
        assert_eq!(
            serde_json::to_value(&plain).unwrap()["source_control"],
            Value::Null
        );
        assert_eq!(
            serde_json::to_value(&git).unwrap()["source_control"],
            json!({"git": {"default_branch": "main"}})
        );
        assert_eq!((plain.default_branch(), plain.is_plain()), (None, true));
        assert_eq!(
            (git.default_branch(), git.is_plain()),
            (Some("main"), false)
        );
        for r in [plain, git] {
            let back: Repo = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
            assert_eq!(back, r);
        }
    }

    #[test]
    fn the_add_choices_are_spelled_on_the_wire() {
        let spelled: Vec<Value> = [
            AddSourceControl::None,
            AddSourceControl::Git,
            AddSourceControl::NewGit,
            AddSourceControl::Clone,
        ]
        .iter()
        .map(|c| serde_json::to_value(c).unwrap())
        .collect();
        assert_eq!(
            spelled,
            [
                json!("none"),
                json!("git"),
                json!("new_git"),
                json!("clone")
            ]
        );
        assert_eq!(AddSourceControl::default(), AddSourceControl::None);
    }

    #[test]
    fn a_clone_request_carries_its_address_and_others_leave_it_out() {
        let clone: AddRepoRequest = serde_json::from_value(json!({
            "path": "/path/to/alpha", "source_control": "clone",
            "clone_from": "https://git.example.com/octo/alpha.git" }))
        .unwrap();
        assert_eq!(
            clone.clone_from.as_deref(),
            Some("https://git.example.com/octo/alpha.git")
        );
        let plain = AddRepoRequest {
            path: "/path/to/alpha".into(),
            source_control: Some(AddSourceControl::Git),
            clone_from: None,
        };
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({ "path": "/path/to/alpha", "source_control": "git" })
        );
    }

    #[test]
    fn an_agent_that_works_in_place_has_no_branch() {
        let json = serde_json::to_value(agent(None)).unwrap();
        assert_eq!(json["branch"], Value::Null);
        assert_eq!(serde_json::from_value::<Agent>(json).unwrap().branch, None);
        assert!(agent(None).works_in_place() && !agent(Some("agent/x")).works_in_place());
    }

    #[test]
    fn a_match_names_its_repository_and_says_whether_the_branch_is_there() {
        let id = RepoId::new();
        let found = RepoMatch {
            repo_id: Some(id),
            branch_exists: true,
        };
        let none = RepoMatch {
            repo_id: None,
            branch_exists: false,
        };
        assert_eq!(
            serde_json::to_value(&found).unwrap(),
            json!({"repo_id": id, "branch_exists": true})
        );
        assert_eq!(
            serde_json::to_value(&none).unwrap(),
            json!({"repo_id": null, "branch_exists": false})
        );
        for m in [found, none] {
            let back: RepoMatch =
                serde_json::from_value(serde_json::to_value(&m).unwrap()).unwrap();
            assert_eq!(back, m);
        }
    }

    #[test]
    fn a_program_has_one_name_one_adapter_and_one_wire_word() {
        let rows = [
            (AgentProgram::ClaudeCode, "Claude Code", "claude_code"),
            (AgentProgram::Agy, "agy", "agy"),
            (AgentProgram::Codex, "Codex", "codex"),
        ];
        assert_eq!(AgentProgram::ALL, rows.map(|r| r.0));
        for (program, name, word) in rows {
            assert_eq!((program.name(), program.adapter()), (name, word));
            assert_eq!(serde_json::to_value(program).unwrap(), json!(word));
            assert_eq!(AgentProgram::from_adapter(word), Some(program));
        }
        for unknown in ["", "Claude_code", "claude-code", "copilot"] {
            assert_eq!(AgentProgram::from_adapter(unknown), None, "{unknown}");
        }
        assert_eq!(AgentProgram::default(), AgentProgram::ClaudeCode);
        let words: Vec<&str> = [
            Effort::Low,
            Effort::Medium,
            Effort::High,
            Effort::Xhigh,
            Effort::Max,
        ]
        .map(Effort::word)
        .to_vec();
        assert_eq!(words, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(serde_json::to_value(Effort::Xhigh).unwrap(), json!("xhigh"));
    }

    #[test]
    fn a_model_is_the_agent_role_s_model_name() {
        for ok in [
            "opus",
            "gemini-3.8-flash-medium",
            "claude-sonnet-5-5[1m]",
            "a/b:c@d.e_f",
        ] {
            assert!(is_model_name(ok), "{ok}");
        }
        for bad in ["", "-x", "with space", "modèle", &"m".repeat(101)] {
            assert!(!is_model_name(bad), "{bad}");
        }
    }

    #[test]
    fn an_agent_stored_without_a_program_is_a_claude_code_agent() {
        let mut json = serde_json::to_value(agent(Some("feature"))).unwrap();
        assert_eq!(json["program"], "claude_code");
        json.as_object_mut().unwrap().remove("program");
        let read: Agent = serde_json::from_value(json).unwrap();
        assert_eq!(read.program, AgentProgram::ClaudeCode);
    }

    #[test]
    fn agent_without_intent_id_still_deserializes() {
        let json = r#"{"id":"6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10","name":"Mercury","color":{"l":0.5,"c":0.25,"h":180.0},"repo_id":"2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35","worktree_path":"/tmp/wt","branch":"b","harness_session_id":null,"state":"idle","created_at":"2026-11-24T09:00:00Z","closed_at":null}"#;
        let agent: Agent = serde_json::from_str(json).unwrap();
        assert_eq!(agent.intent_id, None);
    }

    #[test]
    fn an_empty_close_body_is_the_default_and_a_discard_is_read() {
        let empty: CloseAgentRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, CloseAgentRequest::default());
        assert!(!empty.discard_undelivered);
        let told: CloseAgentRequest =
            serde_json::from_str(r#"{"discard_undelivered":true}"#).unwrap();
        assert!(told.discard_undelivered);
        assert!(
            serde_json::from_str::<CloseAgentRequest>(r#"{"discard_undelivered":"yes"}"#).is_err()
        );
    }

    #[test]
    fn a_turn_mode_is_its_word_on_the_wire() {
        assert_eq!(
            TurnMode::ALL,
            [TurnMode::Ask, TurnMode::Plan, TurnMode::Agent]
        );
        for (mode, word) in TurnMode::ALL.into_iter().zip(["ask", "plan", "agent"]) {
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(word));
            assert_eq!(
                serde_json::from_value::<TurnMode>(json!(word)).unwrap(),
                mode
            );
            assert_eq!(mode.word(), word);
            assert_eq!(TurnMode::from_word(word), Some(mode));
        }
        assert_eq!(TurnMode::default(), TurnMode::Agent);
        for unknown in ["review", "", "Ask", "agent "] {
            assert_eq!(TurnMode::from_word(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn a_message_body_without_a_mode_is_agent_s() {
        let plain: SendMessageRequest = serde_json::from_str(r#"{"text":"hi"}"#).unwrap();
        assert_eq!(plain.mode, None);
        let none = SendMessageRequest {
            text: "hi".into(),
            mode: None,
        };
        assert_eq!(serde_json::to_string(&none).unwrap(), r#"{"text":"hi"}"#);
        let ask = SendMessageRequest {
            text: "hi".into(),
            mode: Some(TurnMode::Ask),
        };
        assert_eq!(
            serde_json::to_string(&ask).unwrap(),
            r#"{"text":"hi","mode":"ask"}"#
        );
        let plan: SendMessageRequest =
            serde_json::from_str(r#"{"text":"hi","mode":"plan"}"#).unwrap();
        assert_eq!(plan.mode, Some(TurnMode::Plan));
        assert!(
            serde_json::from_str::<SendMessageRequest>(r#"{"text":"hi","mode":"review"}"#).is_err()
        );
    }

    #[test]
    fn a_message_and_a_program_status_read_without_the_new_fields() {
        let message: ChatMessage = serde_json::from_str(
            r#"{"id":"0b4f6c2e-7a19-4d83-9e5a-1c6d8f2b3a47","agent_id":"5e2a9d71-3c48-4f06-8b1e-9a7c4d2f6e15","seq":3,"role":"user","text":"hi","created_at":"2026-11-24T09:30:00Z"}"#,
        )
        .unwrap();
        assert_eq!(
            (message.seq, message.role, message.mode),
            (3, Role::User, None)
        );
        assert_eq!(message.text, "hi");

        let status = serde_json::from_str::<crate::program::ProgramStatus>(
            r#"{"program":"agy","plugin_id":"agy","name":"agy","command":"agy","state":"ok",
                "path":"/path/to/agy","version":"1.5.18","minimum":"1.5.18","installable":true,
                "install_url":null,"message":null,"checked_at":null,"hold":null}"#,
        );
        assert_eq!(
            status
                .map(|s| (s.program, s.modes))
                .map_err(|e| e.to_string()),
            Ok((AgentProgram::Agy, Vec::new()))
        );
    }
}
