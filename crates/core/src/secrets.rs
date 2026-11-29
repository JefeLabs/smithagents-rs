//! The secrets service on the wire: what `GET /v1/secrets` answers, what the
//! app sends to set a pointer or ask for a check, and the states a secret can
//! be in.
//!
//! A secret is always a pointer (a variable's name, a command, or a reference
//! a provider resolves). No type here holds a value, and a command's
//! arguments are only counted.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Where a secret stands, as the last check or use found it. Kept in memory
/// only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PointerInput {
    Env { name: String },
    Provider { provider: String, reference: String },
}

/// Whether the daemon can use `secrets.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
pub struct FileStatus {
    pub state: FileState,
    pub message: Option<String>,
}

/// A plugin that provides secrets for others, and whether it can answer now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    pub checked_at: Option<DateTime<Utc>>,
}

/// A plugin and the secrets it declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginSecrets {
    pub plugin_id: String,
    pub name: String,
    pub secrets: Vec<SecretStatus>,
}

/// An entry of `secrets.toml` that no plugin declares (a typo, most likely).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnusedEntry {
    pub table: String,
    pub key: String,
}

/// The body of `GET /v1/secrets`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretsOverview {
    pub file: FileStatus,
    pub providers: Vec<ProviderInfo>,
    pub plugins: Vec<PluginSecrets>,
    pub unused: Vec<UnusedEntry>,
}

/// The body of `POST /v1/secrets/check`: one plugin's secrets, or all of them
/// when `plugin_id` is absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const OVERVIEW_JSON: &str = r#"{"file":{"state":"ok","message":null},"providers":[{"plugin_id":"fake-vault","name":"Fake Vault","usable":true,"message":null,"reference_label":"Path","reference_example":"team/github-token"}],"plugins":[{"plugin_id":"github","name":"GitHub","secrets":[{"key":"token","label":"GitHub sign-in","help":"Run: gh auth login","origin":{"kind":"plugin_command","command":"gh","label":"GitHub CLI"},"state":"ok","message":null,"checked_at":"2026-11-28T10:15:00Z"}]}],"unused":[{"table":"gihub","key":"token"}]}"#;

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
                }],
            }],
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
        assert!(serde_json::from_str::<CheckRequest>(r#"{"agent_env":true}"#).is_err());
        assert_eq!(
            serde_json::from_str::<CheckRequest>("{}")
                .unwrap()
                .plugin_id,
            None
        );
        // A check of everything is sent as `{}`: the route refuses
        // `{"plugin_id": null}`.
        let check = |plugin_id: Option<&str>| {
            serde_json::to_string(&CheckRequest {
                plugin_id: plugin_id.map(Into::into),
            })
            .unwrap()
        };
        assert_eq!(check(None), "{}");
        assert_eq!(check(Some("github")), r#"{"plugin_id":"github"}"#);
    }
}
