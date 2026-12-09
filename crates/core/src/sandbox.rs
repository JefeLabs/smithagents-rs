//! The sandbox in the agent defaults: which tool guards a new agent's work,
//! Strands Box's settings, and the routes that pass a secret into a sandbox.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::MessageId;

/// The most tools Strands Box's settings name.
pub const MAX_BOX_TOOLS: usize = 16;

/// The most hosts one inject route names.
pub const MAX_ROUTE_HOSTS: usize = 8;

/// The start of the 400's sentence for a refused sandbox setting; the whole
/// sentence is `{INVALID_SANDBOX_SETTINGS}: {rule}.`.
pub const INVALID_SANDBOX_SETTINGS: &str = "The sandbox settings are not valid";

/// A tool that guards an agent's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SandboxKind {
    /// Strands Box.
    StrandsBox,
    /// Docker Sandboxes.
    DockerSandboxes,
}

impl SandboxKind {
    /// Every kind, in the order the programs status lists them.
    pub const ALL: [SandboxKind; 2] = [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes];

    /// The kind's word on the wire, and the word an adapter is registered by.
    pub fn word(self) -> &'static str {
        match self {
            SandboxKind::StrandsBox => "strands_box",
            SandboxKind::DockerSandboxes => "docker_sandboxes",
        }
    }

    /// The kind's name in a sentence.
    pub fn label(self) -> &'static str {
        match self {
            SandboxKind::StrandsBox => "Strands Box",
            SandboxKind::DockerSandboxes => "Docker Sandboxes",
        }
    }

    /// Whether the tool's own program runs the agent inside it, so this
    /// computer needs no program of its own for the agent (Docker Sandboxes'
    /// kit brings Claude Code; Strands Box runs this computer's).
    #[must_use]
    pub fn runs_its_own_program(self) -> bool {
        match self {
            SandboxKind::StrandsBox => false,
            SandboxKind::DockerSandboxes => true,
        }
    }

    /// The kind an adapter's word names; `None` for a word that is not a kind.
    pub fn from_adapter(word: &str) -> Option<SandboxKind> {
        SandboxKind::ALL
            .into_iter()
            .find(|kind| kind.word() == word)
    }
}

/// How far a Strands Box agent may reach beyond its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BoxPolicy {
    /// No limit on the network.
    Open,
    /// Only what the agent's tools need.
    #[default]
    Scoped,
    /// No network.
    Locked,
}

fn default_tools() -> Vec<String> {
    vec!["git".to_owned()]
}

/// Strands Box's settings in the agent defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BoxSettings {
    /// The network policy.
    #[serde(default)]
    pub policy: BoxPolicy,
    /// The tools a sandboxed agent may run: 1 to [`MAX_BOX_TOOLS`] names.
    #[serde(default = "default_tools")]
    pub tools: Vec<String>,
}

impl Default for BoxSettings {
    fn default() -> Self {
        Self {
            policy: BoxPolicy::default(),
            tools: default_tools(),
        }
    }
}

/// How a route passes a variable into a sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    /// The sandbox's proxy adds the value to requests to the named hosts.
    Inject,
    /// The variable reaches the sandbox as it is.
    Plain,
}

/// The header an inject route puts the value in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RouteHeader {
    /// `Authorization: Bearer VALUE`.
    Bearer,
    /// `Authorization: token VALUE`.
    Token,
    /// `Authorization: Basic ...`.
    BasicAuth,
    /// A header of this name holding the value.
    Name(String),
}

/// One variable of `[agent_env]` and how it reaches a sandbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SecretRoute {
    /// The variable's name.
    pub variable: String,
    /// Inject or plain.
    pub kind: RouteKind,
    /// An inject route's hosts: 1 to [`MAX_ROUTE_HOSTS`].
    #[serde(default)]
    pub hosts: Vec<String>,
    /// An inject route's header.
    #[serde(default)]
    pub header: Option<RouteHeader>,
}

/// The sandbox a new agent is asked to be made in (`POST /v1/agents`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SandboxChoice {
    /// Strands Box.
    StrandsBox,
    /// Docker Sandboxes.
    DockerSandboxes,
    /// No sandbox, whatever the runtime's default is.
    None,
}

/// The sandbox an agent was made with; fixed for its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentSandbox {
    /// The tool that guards the agent.
    pub provider: SandboxKind,
    /// The Strands Box policy its profile was made with; `None` for Docker Sandboxes.
    #[serde(default)]
    pub policy: Option<BoxPolicy>,
}

/// The sandbox's part of the agent defaults.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SandboxSettings {
    /// The sandbox a new agent gets when none is chosen; `None`: none.
    #[serde(default)]
    pub default: Option<SandboxKind>,
    /// Strands Box's settings.
    #[serde(default)]
    pub strands_box: BoxSettings,
    /// How each variable reaches a sandbox.
    #[serde(default)]
    pub routes: Vec<SecretRoute>,
}

/// Whether a sandbox tool runs on a runtime, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SandboxState {
    /// The tool runs.
    Ready,
    /// Not looked at: nothing wants the tool, or no check has run.
    #[default]
    Unknown,
    /// No file of the tool was found.
    NotInstalled,
    /// The file a flag gives cannot be run.
    FileUnusable,
    /// Older than SmithAgents needs.
    TooOld,
    /// The tool does not run on this machine.
    UnsupportedMachine,
    /// Docker Sandboxes: not signed in to Docker.
    NotSignedIn,
    /// Docker Sandboxes: no network preset chosen.
    NeedsPolicy,
    /// The daemon was started so that it does not look for sandbox tools.
    Guarded,
}

impl SandboxState {
    /// Every state, in the order the design lists them.
    pub const ALL: [SandboxState; 9] = [
        SandboxState::Ready,
        SandboxState::Unknown,
        SandboxState::NotInstalled,
        SandboxState::FileUnusable,
        SandboxState::TooOld,
        SandboxState::UnsupportedMachine,
        SandboxState::NotSignedIn,
        SandboxState::NeedsPolicy,
        SandboxState::Guarded,
    ];

    /// The wire word. Exhaustive: a state added later is given its word here
    /// before it compiles.
    pub fn word(self) -> &'static str {
        match self {
            SandboxState::Ready => "ready",
            SandboxState::Unknown => "unknown",
            SandboxState::NotInstalled => "not_installed",
            SandboxState::FileUnusable => "file_unusable",
            SandboxState::TooOld => "too_old",
            SandboxState::UnsupportedMachine => "unsupported_machine",
            SandboxState::NotSignedIn => "not_signed_in",
            SandboxState::NeedsPolicy => "needs_policy",
            SandboxState::Guarded => "guarded",
        }
    }
}

/// One sandbox tool as the daemon last found it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SandboxStatus {
    /// The tool.
    pub provider: SandboxKind,
    /// Whether it runs here.
    #[serde(default)]
    pub state: SandboxState,
    /// Its version, once a check read it.
    #[serde(default)]
    pub version: Option<String>,
    /// The file used (a flag's or the lookup's), when one was run.
    #[serde(default)]
    pub path: Option<String>,
    /// The state's sentence (`ready` and `unknown`: none).
    #[serde(default)]
    pub sentence: Option<String>,
    /// What the tool said that is worth showing though it runs.
    #[serde(default)]
    pub warnings: Vec<String>,
}

// `Debug` prints `path` and `sentence` as `Some(..)` or `None` (the
// `file_unusable` sentence names the file); the other members as they are.
impl std::fmt::Debug for SandboxStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = |text: &Option<String>| if text.is_some() { "Some(..)" } else { "None" };
        f.debug_struct("SandboxStatus")
            .field("provider", &self.provider)
            .field("state", &self.state)
            .field("version", &self.version)
            .field("path", &format_args!("{}", shown(&self.path)))
            .field("sentence", &format_args!("{}", shown(&self.sentence)))
            .field("warnings", &self.warnings.len())
            .finish()
    }
}

/// The `not_installed` sentence.
pub fn not_installed(kind: SandboxKind) -> &'static str {
    match kind {
        SandboxKind::StrandsBox => "Strands Box is not installed. SmithAgents does not install it: in a terminal, run brew install --cask strands-agents/tap/box (on Linux, see its install page), then press Check.",
        SandboxKind::DockerSandboxes => "Docker Sandboxes is not installed. SmithAgents does not install it: in a terminal, run brew trust docker/tap, then brew install docker/tap/sbx (on Ubuntu, see its install page), then press Check.",
    }
}

/// The `file_unusable` sentence for the file a flag gives.
pub fn file_unusable(kind: SandboxKind, file: &str) -> String {
    let label = kind.label();
    let flag = match kind {
        SandboxKind::StrandsBox => "--box-bin",
        SandboxKind::DockerSandboxes => "--sbx-bin",
    };
    format!(
        "The {label} program {flag} gives ({file}) is not a file that can be run. Start the daemon with another {flag}."
    )
}

/// The `too_old` sentence, from what is known: the tool's version and the
/// least it needs. With both it is the whole sentence; each missing part is
/// left out of it.
pub fn too_old(kind: SandboxKind, version: Option<&str>, minimum: Option<&str>) -> String {
    let label = kind.label();
    let tool = version.map_or_else(|| label.to_owned(), |v| format!("{label} {v}"));
    let needs = minimum.map_or_else(String::new, |m| format!(" ({m} or later)"));
    format!(
        "{tool} is older than SmithAgents needs{needs}. Upgrade it in a terminal, then press Check."
    )
}

/// The `unsupported_machine` sentence; `machine` is said plainly, as in
/// `macOS 14.6 on Apple silicon`.
pub fn unsupported_machine(kind: SandboxKind, machine: &str) -> String {
    let runs = match kind {
        SandboxKind::StrandsBox => "Strands Box runs on Apple silicon Macs with macOS 15 or later, and on Linux.",
        SandboxKind::DockerSandboxes => "Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later, and on Ubuntu 24.04 or later with KVM turned on and this user in the kvm group.",
    };
    format!("{runs} This runtime is {machine}.")
}

/// The `not_signed_in` sentence (Docker Sandboxes).
pub const NOT_SIGNED_IN: &str =
    "Docker Sandboxes needs you signed in to Docker. In a terminal, run sbx login, then press Check.";

/// The `needs_policy` sentence (Docker Sandboxes).
pub const NEEDS_POLICY: &str = "Docker Sandboxes needs a network preset before it runs without a terminal. SmithAgents does not set it, because it applies to all your sandboxes: in a terminal, run sbx policy init balanced (or allow-all, or deny-all), then press Check.";

/// The `guarded` sentence.
pub const GUARDED: &str = "Sandboxes do not run here: this daemon was started with SMITHAGENTS_NO_SANDBOX_LOOKUP=1 and no --box-bin or --sbx-bin (the repository sets that variable for everything cargo runs).";

/// What a sandboxed agent was not given: `Not given to this sandboxed agent:
/// NAME, NAME. Give each a route in Settings to pass it.`; `None` for no name.
pub fn held_back_sentence(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "Not given to this sandboxed agent: {}. Give each a route in Settings to pass it.",
        names.join(", ")
    ))
}

/// Whether the record a tool kept of a turn could be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RecordState {
    /// The record was read and kept.
    Read,
    /// The record could not be read; the summary's `sentence` says so.
    Unreadable,
}

/// What a record holds, counted: for each kind of entry, how many of each
/// outcome, and the names a turn was not given.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordSummary {
    /// Entries by kind, then by outcome (for example `allowed`, `denied`).
    #[serde(default)]
    pub counts: BTreeMap<String, BTreeMap<String, u64>>,
    /// The variables the turn was not given, by name.
    #[serde(default)]
    pub held_back: Vec<String>,
    /// Whether the entries were cut at the most a record keeps.
    #[serde(default)]
    pub truncated: bool,
    /// What the tool said about the record that is worth showing.
    #[serde(default)]
    pub note: Option<String>,
    /// The unreadable record's sentence.
    #[serde(default)]
    pub sentence: Option<String>,
}

// `Debug` prints how many kinds were counted, how many names were held back
// and `truncated`: never a host or a variable's name (which `counts` and
// `held_back` hold), the note or the sentence.
impl std::fmt::Debug for RecordSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordSummary")
            .field("kinds", &self.counts.len())
            .field("held_back", &self.held_back.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// One kept record, without its entries: what a listing answers.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SandboxRecordRow {
    /// The record's number, which only grows.
    pub id: i64,
    /// The message that started the turn.
    pub message_id: MessageId,
    /// The tool that kept it.
    pub provider: SandboxKind,
    /// When the turn started.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub started_at: DateTime<Utc>,
    /// When the turn ended.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub ended_at: DateTime<Utc>,
    /// Whether it could be read.
    pub state: RecordState,
    /// What it holds, counted.
    pub summary: RecordSummary,
}

// `Debug` prints the id, the provider and the state: the summary names hosts
// and variables.
impl std::fmt::Debug for SandboxRecordRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxRecordRow")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("state", &self.state)
            .finish()
    }
}

/// One kept record whole: its row and the entries the tool kept, masked.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SandboxRecord {
    /// The record's number, which only grows.
    pub id: i64,
    /// The message that started the turn.
    pub message_id: MessageId,
    /// The tool that kept it.
    pub provider: SandboxKind,
    /// When the turn started.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub started_at: DateTime<Utc>,
    /// When the turn ended.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub ended_at: DateTime<Utc>,
    /// Whether it could be read.
    pub state: RecordState,
    /// What it holds, counted.
    pub summary: RecordSummary,
    /// The tool's entries, in the tool's order after every denied one.
    pub entries: Vec<serde_json::Value>,
}

// `Debug` prints the id, the state and how many entries there are: never an
// entry, since masked text is still a record's text.
impl std::fmt::Debug for SandboxRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxRecord")
            .field("id", &self.id)
            .field("state", &self.state)
            .field("entries", &self.entries.len())
            .finish()
    }
}

/// The sentence of a record that could not be read: `The record LABEL kept
/// of this turn could not be read.`
pub fn record_unreadable(kind: SandboxKind) -> String {
    format!(
        "The record {} kept of this turn could not be read.",
        kind.label()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_docker_sandboxes_runs_its_own_program() {
        assert!(SandboxKind::DockerSandboxes.runs_its_own_program());
        assert!(!SandboxKind::StrandsBox.runs_its_own_program());
    }

    #[test]
    fn the_sandbox_settings_are_the_designs_json() {
        assert_eq!(
            serde_json::to_value(SandboxSettings::default()).unwrap(),
            json!({"default": null, "strands_box": {"policy": "scoped", "tools": ["git"]}, "routes": []})
        );
        assert_eq!(
            serde_json::from_value::<SandboxSettings>(json!({})).unwrap(),
            SandboxSettings::default()
        );
        let routes = json!([
            {"variable": "GH_TOKEN", "kind": "inject", "hosts": ["api.github.com"], "header": "token"},
            {"variable": "LOG_LEVEL", "kind": "plain"},
            {"variable": "X_KEY", "kind": "inject", "hosts": ["api.example.com"], "header": {"name": "X-Api-Key"}}]);
        let read: Vec<SecretRoute> = serde_json::from_value(routes).unwrap();
        assert_eq!(read[0].header, Some(RouteHeader::Token));
        assert_eq!(read[1].hosts, Vec::<String>::new());
        assert_eq!(read[2].header, Some(RouteHeader::Name("X-Api-Key".into())));
        // A member a later build adds is read past.
        let later: SandboxSettings =
            serde_json::from_value(json!({"default": "strands_box", "kind": "box"})).unwrap();
        assert_eq!(later.default, Some(SandboxKind::StrandsBox));
    }

    #[test]
    fn each_state_s_word_and_sentence() {
        assert_eq!(
            SandboxState::ALL.map(SandboxState::word),
            [
                "ready",
                "unknown",
                "not_installed",
                "file_unusable",
                "too_old",
                "unsupported_machine",
                "not_signed_in",
                "needs_policy",
                "guarded"
            ]
        );
        assert_eq!(not_installed(SandboxKind::StrandsBox), "Strands Box is not installed. SmithAgents does not install it: in a terminal, run brew install --cask strands-agents/tap/box (on Linux, see its install page), then press Check.");
        assert_eq!(not_installed(SandboxKind::DockerSandboxes), "Docker Sandboxes is not installed. SmithAgents does not install it: in a terminal, run brew trust docker/tap, then brew install docker/tap/sbx (on Ubuntu, see its install page), then press Check.");
        assert_eq!(file_unusable(SandboxKind::StrandsBox, "/path/to/box"), "The Strands Box program --box-bin gives (/path/to/box) is not a file that can be run. Start the daemon with another --box-bin.");
        assert_eq!(file_unusable(SandboxKind::DockerSandboxes, "/path/to/sbx"), "The Docker Sandboxes program --sbx-bin gives (/path/to/sbx) is not a file that can be run. Start the daemon with another --sbx-bin.");
        assert_eq!(too_old(SandboxKind::StrandsBox, Some("0.3.1"), Some("0.3.3")), "Strands Box 0.3.1 is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.");
        assert_eq!(too_old(SandboxKind::StrandsBox, Some("0.3.1"), None), "Strands Box 0.3.1 is older than SmithAgents needs. Upgrade it in a terminal, then press Check.");
        assert_eq!(too_old(SandboxKind::DockerSandboxes, None, Some("0.9.0")), "Docker Sandboxes is older than SmithAgents needs (0.9.0 or later). Upgrade it in a terminal, then press Check.");
        assert_eq!(too_old(SandboxKind::DockerSandboxes, None, None), "Docker Sandboxes is older than SmithAgents needs. Upgrade it in a terminal, then press Check.");
        assert_eq!(unsupported_machine(SandboxKind::StrandsBox, "an Intel Mac"), "Strands Box runs on Apple silicon Macs with macOS 15 or later, and on Linux. This runtime is an Intel Mac.");
        assert_eq!(unsupported_machine(SandboxKind::DockerSandboxes, "Debian 12"), "Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later, and on Ubuntu 24.04 or later with KVM turned on and this user in the kvm group. This runtime is Debian 12.");
        assert_eq!(NOT_SIGNED_IN, "Docker Sandboxes needs you signed in to Docker. In a terminal, run sbx login, then press Check.");
        assert_eq!(NEEDS_POLICY, "Docker Sandboxes needs a network preset before it runs without a terminal. SmithAgents does not set it, because it applies to all your sandboxes: in a terminal, run sbx policy init balanced (or allow-all, or deny-all), then press Check.");
        assert_eq!(GUARDED, "Sandboxes do not run here: this daemon was started with SMITHAGENTS_NO_SANDBOX_LOOKUP=1 and no --box-bin or --sbx-bin (the repository sets that variable for everything cargo runs).");
    }

    #[test]
    fn a_status_s_debug_holds_no_path_or_sentence() {
        let status = SandboxStatus {
            provider: SandboxKind::StrandsBox,
            state: SandboxState::FileUnusable,
            version: None,
            path: Some("/path/to/box".into()),
            sentence: Some(file_unusable(SandboxKind::StrandsBox, "/path/to/box")),
            warnings: vec![],
        };
        let text = format!("{status:?}");
        assert!(!text.contains("/path/to"), "{text}");
        assert!(text.contains("Some(..)"), "{text}");
    }

    #[test]
    fn a_status_reads_with_only_its_provider() {
        let status: SandboxStatus = serde_json::from_value(json!({"provider": "strands_box"}))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(status.state, SandboxState::Unknown);
        assert_eq!(status.path, None);
        assert!(status.warnings.is_empty());
    }

    #[test]
    fn the_held_back_sentence() {
        assert_eq!(held_back_sentence(&[]), None);
        assert_eq!(
            held_back_sentence(&["LOG_LEVEL".into(), "NPM_TOKEN".into()]).unwrap(),
            "Not given to this sandboxed agent: LOG_LEVEL, NPM_TOKEN. Give each a route in Settings to pass it."
        );
    }

    #[test]
    fn the_kinds_have_their_words_and_labels() {
        assert_eq!(
            SandboxKind::ALL.map(SandboxKind::word),
            ["strands_box", "docker_sandboxes"]
        );
        assert_eq!(
            SandboxKind::ALL.map(SandboxKind::label),
            ["Strands Box", "Docker Sandboxes"]
        );
        for kind in SandboxKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.word());
            assert_eq!(SandboxKind::from_adapter(kind.word()), Some(kind));
        }
        assert_eq!(SandboxKind::from_adapter("box"), None);
    }

    /// A record whose every text is one a log or a debug print must never
    /// show: a variable's name, a home path and a host, in the entries, the
    /// held-back names, the counts, the note and the sentence.
    fn a_record() -> SandboxRecord {
        let at = chrono::DateTime::<chrono::Utc>::UNIX_EPOCH;
        let summary = RecordSummary {
            counts: BTreeMap::from([(
                "network_requests".to_owned(),
                BTreeMap::from([("api.github.com".to_owned(), 3)]),
            )]),
            held_back: vec!["NPM_TOKEN".to_owned()],
            truncated: true,
            note: Some("reset".to_owned()),
            sentence: Some(record_unreadable(SandboxKind::StrandsBox)),
        };
        SandboxRecord {
            id: 41,
            message_id: MessageId::new(),
            provider: SandboxKind::StrandsBox,
            started_at: at,
            ended_at: at,
            state: RecordState::Read,
            summary,
            entries: vec![
                json!({"command": "git push [GH_TOKEN]"}),
                json!({"file": "~/.ssh"}),
                json!({"host": "api.github.com"}),
            ],
        }
    }

    #[test]
    fn a_stored_record_s_debug_holds_no_text() {
        let record = a_record();
        let row = SandboxRecordRow {
            id: record.id,
            message_id: record.message_id,
            provider: record.provider,
            started_at: record.started_at,
            ended_at: record.ended_at,
            state: record.state,
            summary: record.summary.clone(),
        };
        let shown = [
            format!("{record:?}"),
            format!("{row:?}"),
            format!("{:?}", record.summary),
        ];
        for text in &shown {
            for secret in [
                "GH_TOKEN",
                "~/.ssh",
                "api.github.com",
                "NPM_TOKEN",
                "reset",
                "network_requests",
                "could not be read",
            ] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }
        // What each does hold: the id and state, the entry count; the
        // summary's numbers.
        for want in ["id: 41", "state: Read", "entries: 3"] {
            assert!(shown[0].contains(want), "{want} in {}", shown[0]);
        }
        for want in ["id: 41", "provider: StrandsBox", "state: Read"] {
            assert!(shown[1].contains(want), "{want} in {}", shown[1]);
        }
        for want in ["kinds: 1", "held_back: 1", "truncated: true"] {
            assert!(shown[2].contains(want), "{want} in {}", shown[2]);
        }
    }

    #[test]
    fn the_unreadable_record_s_sentence() {
        assert_eq!(
            record_unreadable(SandboxKind::DockerSandboxes),
            "The record Docker Sandboxes kept of this turn could not be read."
        );
        assert_eq!(
            record_unreadable(SandboxKind::StrandsBox),
            "The record Strands Box kept of this turn could not be read."
        );
    }

    #[test]
    fn a_record_reads_with_only_what_it_must_and_says_its_words() {
        let summary: RecordSummary = serde_json::from_value(json!({})).unwrap();
        assert_eq!(summary, RecordSummary::default());
        assert!(!summary.truncated && summary.note.is_none());
        assert_eq!(
            serde_json::to_value(RecordState::Unreadable).unwrap(),
            "unreadable"
        );
        assert_eq!(serde_json::to_value(RecordState::Read).unwrap(), "read");
        let row = serde_json::to_value(a_record()).unwrap();
        assert_eq!(row["entries"].as_array().map(Vec::len), Some(3));
        assert_eq!(row["provider"], "strands_box");
    }
}
