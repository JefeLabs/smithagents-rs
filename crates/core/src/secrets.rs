//! The secrets service on the wire: what `GET /v1/secrets` answers, what the
//! app sends to set a pointer or ask for a check, and the states a secret can
//! be in.
//!
//! A secret is always a pointer (a variable's name, a command, or a reference
//! a provider resolves). No type here holds a value, and a command's
//! arguments are only counted.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::AgentProgram;

/// Where a secret stands, as the last check or use found it. Kept in memory
/// only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SecretState {
    /// Nothing has asked for it yet.
    Unchecked,
    /// It resolved to a value.
    Ok,
    /// Nothing points anywhere for it.
    NotSet,
    /// It points somewhere, and the place holds nothing.
    Empty,
    /// The program it needs is installed, and not signed in.
    SignedOut,
    /// The program or the provider it needs cannot be used.
    Unavailable,
    /// Resolving it went wrong.
    Failed,
}

impl SecretState {
    /// The state's name on the wire.
    pub fn name(self) -> &'static str {
        match self {
            SecretState::Unchecked => "unchecked",
            SecretState::Ok => "ok",
            SecretState::NotSet => "not_set",
            SecretState::Empty => "empty",
            SecretState::SignedOut => "signed_out",
            SecretState::Unavailable => "unavailable",
            SecretState::Failed => "failed",
        }
    }
}

/// What a secret's value is taken from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SecretOrigin {
    /// Nothing is configured.
    None,
    /// An entry of `secrets.toml` naming a variable of the daemon.
    Env { name: String },
    /// An entry of `secrets.toml` with a command; its arguments are counted,
    /// never sent.
    Command { program: String, args: usize },
    /// An entry of `secrets.toml` naming a provider plugin and a reference.
    Provider { provider: String, reference: String },
    /// The daemon's variable `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`.
    DaemonVariable { name: String },
    /// The command a built-in plugin declares for the secret.
    PluginCommand { command: String, label: String },
}

/// A pointer the app may set: a variable's name or a provider's reference,
/// never a command (a command is written in `secrets.toml` by hand).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PointerInput {
    Env { name: String },
    Provider { provider: String, reference: String },
}

/// Whether the daemon can use `secrets.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    /// Read, and usable.
    Ok,
    /// There is no file: no entries.
    Missing,
    /// It cannot be used; every resolution fails with its sentence.
    Unusable,
}

/// The state of `secrets.toml`, with the sentence when it cannot be used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FileStatus {
    pub state: FileState,
    pub message: Option<String>,
}

/// A plugin that provides secrets for others, and whether it can answer now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProviderInfo {
    pub plugin_id: String,
    pub name: String,
    pub usable: bool,
    pub message: Option<String>,
    /// What the provider calls a reference ("Path").
    pub reference_label: String,
    pub reference_example: Option<String>,
}

/// One secret a plugin declares: where it points and how the last check or
/// use found it. Never its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SecretStatus {
    pub key: String,
    pub label: String,
    pub help: Option<String>,
    pub origin: SecretOrigin,
    pub state: SecretState,
    pub message: Option<String>,
    /// When the resolution that found `state` ended. A command's answer is
    /// remembered (a value for five minutes, a failure for 30 seconds), so
    /// for an answer taken from memory this is when it was asked for again,
    /// not when the command ran. `None` while `unchecked`.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
    /// The hosts its plugin holds whose `[provides.host]` `git` names it: git
    /// is given, while that plugin is on and can run, this secret for them.
    /// Empty for none. An older client ignores it.
    #[serde(default)]
    pub git_hosts: Vec<String>,
}

/// A plugin and the secrets it declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PluginSecrets {
    pub plugin_id: String,
    pub name: String,
    pub secrets: Vec<SecretStatus>,
}

/// A variable of `[agent_env]`: where it points and how it was last found.
/// Never its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentVariable {
    /// The variable's name, the entry's key.
    pub name: String,
    pub origin: SecretOrigin,
    pub state: SecretState,
    pub message: Option<String>,
    /// When the resolution that found `state` ended, as
    /// [`SecretStatus::checked_at`]; `None` while `unchecked`.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
    /// What the owner should know about the entry, as one fixed sentence
    /// that names nothing; `None` when there is nothing. Today it is set for
    /// an `env` pointer whose variable every agent inherits. Always on the
    /// wire, `null` when there is none.
    pub warning: Option<String>,
}

/// An entry of `secrets.toml` that no plugin declares (a typo, most likely).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UnusedEntry {
    pub table: String,
    pub key: String,
}

/// The body of `GET /v1/secrets`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SecretsOverview {
    pub file: FileStatus,
    pub providers: Vec<ProviderInfo>,
    pub plugins: Vec<PluginSecrets>,
    /// The variables every agent's process is given (`[agent_env]`), sorted
    /// by name.
    pub agent_env: Vec<AgentVariable>,
    /// `[container_git]`'s token, as `[agent_env]`'s variables are shown (its
    /// name `token`); absent when the file has none, so every overview of a
    /// file without the table reads as today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_git: Option<AgentVariable>,
    pub unused: Vec<UnusedEntry>,
}

/// The body of `POST /v1/secrets/check`: one plugin's secrets
/// (`plugin_id`), the agent's environment (`agent_env`), or everything when
/// neither is asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    /// The variables of `[agent_env]`; `false` is the same as absent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_env: bool,
}

/// The sign-in rule of one agent program: the variables that pick its
/// account or where its requests go, and the variable that names its own
/// folder.
///
/// A rule is data, one constant per agent program, handed to the code that
/// builds an agent's process; that code knows no program, so another
/// program's rule is another constant, not new code. Only Claude Code's
/// ([`CLAUDE_CODE_SIGN_IN`]) is built yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignInRule {
    pub variables: &'static [&'static str],
    pub folder: Option<&'static str>,
}

/// The variables that decide which account Claude Code signs in with, or
/// where its requests go: the one place to change Claude Code's list.
///
/// Taken from Claude Code's documentation pages on authentication,
/// environment variables, Amazon Bedrock, Google Vertex AI and Microsoft
/// Foundry, as fetched on 2026-11-29. Three groups:
///
/// 1. the provider switches, which send requests to a cloud provider's
///    credentials instead;
/// 2. the credentials, which Claude Code ranks above its stored login;
/// 3. where requests go: an inherited gateway address or header would
///    otherwise receive the assigned credential.
///
/// Left inherited on purpose: the provider-specific addresses, regions and
/// skip-auth switches (`ANTHROPIC_BEDROCK_BASE_URL`, `CLOUD_ML_REGION`,
/// `CLAUDE_CODE_SKIP_BEDROCK_AUTH` and their kin), which do nothing without a
/// provider switch; and `GOOGLE_APPLICATION_CREDENTIALS` and the general
/// `AWS_*` variables, which an agent's own tools use.
pub const CLAUDE_CODE_SIGN_IN_VARIABLES: [&str; 19] = [
    // Provider switches.
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    // Credentials.
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
    "AWS_BEARER_TOKEN_BEDROCK",
    "ANTHROPIC_AWS_API_KEY",
    "ANTHROPIC_FOUNDRY_API_KEY",
    "ANTHROPIC_FOUNDRY_AUTH_TOKEN",
    "ANTHROPIC_IDENTITY_TOKEN_FILE",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_FEDERATION_RULE_ID",
    // Where requests go: an inherited gateway would receive the assigned
    // credential.
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
];

/// Claude Code's sign-in rule: [`CLAUDE_CODE_SIGN_IN_VARIABLES`], and its
/// folder variable, which picks its stored login (and holds its settings,
/// history and plugins).
pub const CLAUDE_CODE_SIGN_IN: SignInRule = SignInRule {
    variables: &CLAUDE_CODE_SIGN_IN_VARIABLES,
    folder: Some("CLAUDE_CONFIG_DIR"),
};

/// Whether naming `name` in `[agent_env]` assigns the program of `rule` a
/// sign-in: `name` is one of `rule.variables`, or `rule.folder`. Compared
/// byte for byte, as variable names are.
pub fn assigns_sign_in(rule: &SignInRule, name: &str) -> bool {
    rule.variables.contains(&name) || rule.folder == Some(name)
}

/// One agent program's sign-in rule, as its agent provider's manifest declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramSignIn {
    pub program: AgentProgram,
    pub variables: Vec<String>,
    pub folder: Option<String>,
}

impl ProgramSignIn {
    /// `program`'s rule from a constant [`SignInRule`].
    pub fn from_rule(program: AgentProgram, rule: &SignInRule) -> ProgramSignIn {
        ProgramSignIn {
            program,
            variables: rule.variables.iter().map(|v| (*v).to_owned()).collect(),
            folder: rule.folder.map(str::to_owned),
        }
    }

    /// Whether naming `name` in `[agent_env]` assigns this program a sign-in:
    /// one of its variables, or its folder. Compared byte for byte.
    pub fn assigns(&self, name: &str) -> bool {
        self.variables.iter().any(|v| v == name) || self.folder.as_deref() == Some(name)
    }
}

/// One rule per program a loaded agent provider provides; no name in two.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignInRules {
    rules: Vec<ProgramSignIn>,
}

impl SignInRules {
    /// `Err` with the first name that is in two rules, or the adapter word of
    /// a program that has two rules.
    pub fn new(rules: Vec<ProgramSignIn>) -> Result<SignInRules, String> {
        for (at, rule) in rules.iter().enumerate() {
            for earlier in &rules[..at] {
                if earlier.program == rule.program {
                    return Err(rule.program.adapter().to_owned());
                }
                let names = rule.variables.iter().chain(rule.folder.as_ref());
                if let Some(shared) = names.into_iter().find(|name| earlier.assigns(name)) {
                    return Err(shared.clone());
                }
            }
        }
        Ok(SignInRules { rules })
    }

    /// `program`'s rule, if a provider of it declared one.
    pub fn rule(&self, program: AgentProgram) -> Option<&ProgramSignIn> {
        self.rules.iter().find(|r| r.program == program)
    }

    /// The program whose sign-in or folder variable `name` is.
    pub fn program_of(&self, name: &str) -> Option<AgentProgram> {
        self.rules
            .iter()
            .find(|r| r.assigns(name))
            .map(|r| r.program)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const OVERVIEW_JSON: &str = r#"{"file":{"state":"ok","message":null},"providers":[{"plugin_id":"fake-vault","name":"Fake Vault","usable":true,"message":null,"reference_label":"Path","reference_example":"team/github-token"}],"plugins":[{"plugin_id":"github","name":"GitHub","secrets":[{"key":"token","label":"GitHub sign-in","help":"Run: gh auth login","origin":{"kind":"plugin_command","command":"gh","label":"GitHub CLI"},"state":"ok","message":null,"checked_at":"2026-11-28T10:15:00Z","git_hosts":[]}]}],"agent_env":[{"name":"GH_TOKEN","origin":{"kind":"provider","provider":"fake-vault","reference":"team/github-token"},"state":"signed_out","message":"Fake Vault is not signed in","checked_at":"2026-11-28T10:15:00Z","warning":null}],"unused":[{"table":"gihub","key":"token"}]}"#;

    fn env(name: &str) -> SecretOrigin {
        SecretOrigin::Env { name: name.into() }
    }

    fn command(program: &str, args: usize) -> SecretOrigin {
        SecretOrigin::Command {
            program: program.into(),
            args,
        }
    }

    fn provider(provider: &str, reference: &str) -> SecretOrigin {
        SecretOrigin::Provider {
            provider: provider.into(),
            reference: reference.into(),
        }
    }

    fn daemon_variable(name: &str) -> SecretOrigin {
        SecretOrigin::DaemonVariable { name: name.into() }
    }

    fn plugin_command(command: &str, label: &str) -> SecretOrigin {
        SecretOrigin::PluginCommand {
            command: command.into(),
            label: label.into(),
        }
    }

    fn overview() -> SecretsOverview {
        SecretsOverview {
            file: FileStatus {
                state: FileState::Ok,
                message: None,
            },
            providers: vec![ProviderInfo {
                plugin_id: "fake-vault".into(),
                name: "Fake Vault".into(),
                usable: true,
                message: None,
                reference_label: "Path".into(),
                reference_example: Some("team/github-token".into()),
            }],
            plugins: vec![PluginSecrets {
                plugin_id: "github".into(),
                name: "GitHub".into(),
                secrets: vec![SecretStatus {
                    key: "token".into(),
                    label: "GitHub sign-in".into(),
                    help: Some("Run: gh auth login".into()),
                    origin: plugin_command("gh", "GitHub CLI"),
                    state: SecretState::Ok,
                    message: None,
                    checked_at: Some("2026-11-28T10:15:00Z".parse().unwrap()),
                    git_hosts: Vec::new(),
                }],
            }],
            agent_env: vec![AgentVariable {
                name: "GH_TOKEN".into(),
                origin: provider("fake-vault", "team/github-token"),
                state: SecretState::SignedOut,
                message: Some("Fake Vault is not signed in".into()),
                checked_at: Some("2026-11-28T10:15:00Z".parse().unwrap()),
                warning: None,
            }],
            container_git: None,
            unused: vec![UnusedEntry {
                table: "gihub".into(),
                key: "token".into(),
            }],
        }
    }

    #[test]
    fn the_overview_has_its_pinned_json_and_round_trips() {
        assert_eq!(serde_json::to_string(&overview()).unwrap(), OVERVIEW_JSON);
        assert_eq!(
            serde_json::from_str::<SecretsOverview>(OVERVIEW_JSON).unwrap(),
            overview()
        );
    }

    // `agent_env` is a required member, a change a peer relies on, and the
    // reason for protocol 6: an older daemon's overview, which has none, is
    // not read as one with no variables.
    #[test]
    fn an_overview_without_the_agent_environment_is_refused() {
        let mut older: serde_json::Value = serde_json::from_str(OVERVIEW_JSON).unwrap();
        older
            .as_object_mut()
            .unwrap()
            .remove("agent_env")
            .expect("the pinned overview has agent_env");
        let err = serde_json::from_value::<SecretsOverview>(older).unwrap_err();
        assert!(
            err.to_string().contains("missing field `agent_env`"),
            "{err}"
        );
    }

    // `container_git` is absent while the file has no `[container_git].token`,
    // so an overview of such a file reads as it always did; present, it is
    // shown as a variable is.
    #[test]
    fn the_push_credential_is_on_the_wire_only_when_there_is_one() {
        let json = serde_json::to_value(overview()).unwrap();
        assert!(!json.as_object().unwrap().contains_key("container_git"));
        let mut with = overview();
        with.container_git = Some(AgentVariable {
            name: "token".into(),
            origin: env("SA_PUSH_TOKEN"),
            state: SecretState::Unchecked,
            message: None,
            checked_at: None,
            warning: None,
        });
        let json = serde_json::to_value(&with).unwrap();
        assert_eq!(json["container_git"]["name"], "token");
        assert_eq!(
            serde_json::from_value::<SecretsOverview>(json).unwrap(),
            with
        );
    }

    // The check's warning has its place on the wire under protocol 6:
    // always there, `null` when there is none, a sentence when there is.
    #[test]
    fn a_variable_s_warning_is_always_on_the_wire() {
        let mut warned = overview().agent_env.remove(0);
        warned.origin = env("WORK_NPM_TOKEN");
        warned.warning = Some("A fixed sentence.".into());
        let json = serde_json::to_value(&warned).unwrap();
        assert_eq!(json["warning"], "A fixed sentence.");
        assert_eq!(
            serde_json::from_value::<AgentVariable>(json).unwrap(),
            warned
        );
        warned.warning = None;
        let json = serde_json::to_value(&warned).unwrap();
        assert!(json.as_object().unwrap().contains_key("warning"), "{json}");
        assert_eq!(json["warning"], serde_json::Value::Null);
    }

    #[test]
    fn every_origin_and_state_is_spelled_as_the_design_says() {
        for (origin, json) in [
            (SecretOrigin::None, r#"{"kind":"none"}"#),
            (
                env("WORK_NPM_TOKEN"),
                r#"{"kind":"env","name":"WORK_NPM_TOKEN"}"#,
            ),
            (
                command("/opt/homebrew/bin/gh", 2),
                r#"{"kind":"command","program":"/opt/homebrew/bin/gh","args":2}"#,
            ),
            (
                provider("fake-vault", "team/jira-token"),
                r#"{"kind":"provider","provider":"fake-vault","reference":"team/jira-token"}"#,
            ),
            (
                daemon_variable("SMITHAGENTS_SECRET_GITHUB__TOKEN"),
                r#"{"kind":"daemon_variable","name":"SMITHAGENTS_SECRET_GITHUB__TOKEN"}"#,
            ),
            (
                plugin_command("gh", "GitHub CLI"),
                r#"{"kind":"plugin_command","command":"gh","label":"GitHub CLI"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&origin).unwrap(), json);
        }
        let states = [
            SecretState::Unchecked,
            SecretState::Ok,
            SecretState::NotSet,
            SecretState::Empty,
            SecretState::SignedOut,
            SecretState::Unavailable,
            SecretState::Failed,
        ];
        let names = [
            "unchecked",
            "ok",
            "not_set",
            "empty",
            "signed_out",
            "unavailable",
            "failed",
        ];
        for (state, name) in states.into_iter().zip(names) {
            assert_eq!(serde_json::to_value(state).unwrap(), json!(name));
            assert_eq!(state.name(), name);
        }
    }

    #[test]
    fn the_app_sets_a_variable_or_a_provider_and_never_a_command() {
        let read = |t: &str| serde_json::from_str::<PointerInput>(t);
        assert_eq!(
            read(r#"{"kind":"env","name":"X"}"#).unwrap(),
            PointerInput::Env { name: "X".into() }
        );
        assert!(matches!(
            read(r#"{"kind":"provider","provider":"fake-vault","reference":"a/b"}"#),
            Ok(PointerInput::Provider { .. })
        ));
        assert!(read(r#"{"kind":"command","program":"sh","args":0}"#).is_err());
        assert!(read(r#"{"kind":"env","name":"X","value":"v"}"#).is_err());
        assert_eq!(
            serde_json::from_str::<CheckRequest>("{}").unwrap(),
            CheckRequest {
                plugin_id: None,
                agent_env: false
            }
        );
        for other in [
            r#"{"agent_env":"yes"}"#,
            r#"{"agent_env":1}"#,
            r#"{"plugin_id":"github","token":"x"}"#,
        ] {
            assert!(
                serde_json::from_str::<CheckRequest>(other).is_err(),
                "{other}"
            );
        }
        // A check of everything is sent as `{}`: the route refuses
        // `{"plugin_id": null}`.
        let check = |plugin_id: Option<&str>| {
            serde_json::to_string(&CheckRequest {
                plugin_id: plugin_id.map(Into::into),
                agent_env: false,
            })
            .unwrap()
        };
        assert_eq!(check(None), "{}");
        assert_eq!(check(Some("github")), r#"{"plugin_id":"github"}"#);
    }

    #[test]
    fn the_check_body_names_the_agent_environment_and_the_sign_in_variables_are_known() {
        assert!(
            serde_json::from_str::<CheckRequest>(r#"{"agent_env":true}"#)
                .unwrap()
                .agent_env
        );
        assert!(
            !serde_json::from_str::<CheckRequest>(r#"{"agent_env":false}"#)
                .unwrap()
                .agent_env
        );
        assert_eq!(
            serde_json::to_string(&CheckRequest {
                plugin_id: None,
                agent_env: false
            })
            .unwrap(),
            "{}"
        );
        assert_eq!(
            serde_json::to_string(&CheckRequest {
                plugin_id: None,
                agent_env: true
            })
            .unwrap(),
            r#"{"agent_env":true}"#
        );
        assert_eq!(CLAUDE_CODE_SIGN_IN_VARIABLES.len(), 19);
        let distinct: std::collections::BTreeSet<&str> =
            CLAUDE_CODE_SIGN_IN_VARIABLES.into_iter().collect();
        assert_eq!(distinct.len(), 19, "each name once");
        assert!(!distinct.contains("CLAUDE_CONFIG_DIR"), "the folder apart");
        assert_eq!(
            CLAUDE_CODE_SIGN_IN.variables,
            &CLAUDE_CODE_SIGN_IN_VARIABLES[..]
        );
        assert_eq!(CLAUDE_CODE_SIGN_IN.folder, Some("CLAUDE_CONFIG_DIR"));
        for name in [
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_CUSTOM_HEADERS",
            "CLAUDE_CONFIG_DIR",
        ] {
            assert!(assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name), "{name}");
        }
        // Every name of the list assigns a sign-in, compared byte for byte.
        for name in CLAUDE_CODE_SIGN_IN_VARIABLES {
            assert!(assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name), "{name}");
            assert!(
                !assigns_sign_in(&CLAUDE_CODE_SIGN_IN, &name.to_ascii_lowercase()),
                "{name}"
            );
        }
        // Left inherited on purpose.
        for name in [
            "GH_TOKEN",
            "NPM_TOKEN",
            "AWS_REGION",
            "AWS_ACCESS_KEY_ID",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "ANTHROPIC_BEDROCK_BASE_URL",
            "CLOUD_ML_REGION",
            "CLAUDE_CODE_SKIP_BEDROCK_AUTH",
            "",
        ] {
            assert!(!assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name), "{name}");
        }
        // A rule is data: another program's is another constant.
        let other = SignInRule {
            variables: &["OTHER_API_KEY"],
            folder: None,
        };
        assert!(assigns_sign_in(&other, "OTHER_API_KEY"));
        assert!(!assigns_sign_in(&other, "CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(!assigns_sign_in(&other, "CLAUDE_CONFIG_DIR"));
    }

    #[test]
    fn the_rules_of_the_programs_share_no_name() {
        let claude = ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN);
        assert_eq!(
            claude.variables,
            CLAUDE_CODE_SIGN_IN_VARIABLES.map(String::from).to_vec()
        );
        assert!(claude.assigns("CLAUDE_CONFIG_DIR") && claude.assigns("ANTHROPIC_API_KEY"));
        assert!(!claude.assigns("anthropic_api_key") && !claude.assigns("CODEX_API_KEY"));
        let codex = ProgramSignIn {
            program: AgentProgram::Codex,
            variables: vec!["CODEX_API_KEY".into()],
            folder: Some("CODEX_HOME".into()),
        };
        let rules = SignInRules::new(vec![claude.clone(), codex.clone()]).unwrap();
        assert_eq!(rules.program_of("CODEX_HOME"), Some(AgentProgram::Codex));
        assert_eq!(
            rules.program_of("CLAUDE_CODE_OAUTH_TOKEN"),
            Some(AgentProgram::ClaudeCode)
        );
        assert_eq!(
            (rules.program_of("GH_TOKEN"), rules.rule(AgentProgram::Agy)),
            (None, None)
        );
        let taken = ProgramSignIn {
            program: AgentProgram::Agy,
            variables: vec!["CODEX_HOME".into()],
            folder: None,
        };
        assert_eq!(
            SignInRules::new(vec![codex.clone(), taken]),
            Err("CODEX_HOME".to_owned())
        );
        assert!(
            SignInRules::new(vec![codex.clone(), codex]).is_err(),
            "one rule per program"
        );
    }
}
