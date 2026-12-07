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
