//! The sandbox in the agent defaults: which tool guards a new agent's work,
//! Strands Box's settings, and the routes that pass a secret into a sandbox.

use serde::{Deserialize, Serialize};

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
