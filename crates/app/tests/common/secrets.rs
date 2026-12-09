//! The daemon's secrets overview for the tests of the Settings pane's Secrets
//! section, built by hand as the daemon builds it: the origins a pointer
//! has, a variable of the agent's environment, a refusal of a secrets
//! command, and three overviews (the design's, one with the daemon's
//! warning, and one while `secrets.toml` cannot be used). Every value is
//! made up; the provider is `fake-vault` ("Fake Vault").
//!
//! [`FakeSecrets`] stands in for the link's secrets commands: it records
//! each call and answers it when the test says so.

use std::cell::RefCell;
use std::collections::VecDeque;

use chrono::{DateTime, Utc};
use futures::channel::oneshot;
use futures::FutureExt as _;
use smithagents_app::link::{LinkError, SecretAnswer, SecretCommands};
use smithagents_client::ClientError;
use smithagents_core::secrets::{
    AgentVariable, FileState, FileStatus, PluginSecrets, PointerInput, ProviderInfo, SecretOrigin,
    SecretState, SecretStatus, SecretsOverview, UnusedEntry,
};

/// One secrets command, as the section sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum SecretCall {
    Refresh,
    Check,
    SetPlugin {
        plugin_id: String,
        key: String,
        pointer: PointerInput,
    },
    RemovePlugin {
        plugin_id: String,
        key: String,
    },
    SetVariable {
        name: String,
        pointer: PointerInput,
    },
    RemoveVariable {
        name: String,
    },
}

/// The daemon's answer to a secrets command: the overview (a refresh, a
/// check), a plugin's secret (its set or remove), a variable (its set),
/// a variable removed, or a failure (any command).
pub enum SecretReply {
    Overview(SecretsOverview),
    Status(SecretStatus),
    Variable(AgentVariable),
    Removed,
    Failed(LinkError),
}

impl SecretReply {
    /// What the reply is, for a panic's message (never its content).
    fn kind(&self) -> &'static str {
        match self {
            SecretReply::Overview(_) => "an overview",
            SecretReply::Status(_) => "a secret's status",
            SecretReply::Variable(_) => "a variable",
            SecretReply::Removed => "a removal",
            SecretReply::Failed(_) => "a failure",
        }
    }

    /// Whether this is an answer `call` can be given.
    fn answers(&self, call: &SecretCall) -> bool {
        matches!(
            (call, self),
            (_, SecretReply::Failed(_))
                | (
                    SecretCall::Refresh | SecretCall::Check,
                    SecretReply::Overview(_)
                )
                | (
                    SecretCall::SetPlugin { .. } | SecretCall::RemovePlugin { .. },
                    SecretReply::Status(_)
                )
                | (SecretCall::SetVariable { .. }, SecretReply::Variable(_))
                | (SecretCall::RemoveVariable { .. }, SecretReply::Removed)
        )
    }

    fn overview(self) -> Result<SecretsOverview, LinkError> {
        match self {
            SecretReply::Overview(overview) => Ok(overview),
            SecretReply::Failed(e) => Err(e),
            other => unreachable!("an overview was answered with {}", other.kind()),
        }
    }

    fn status(self) -> Result<SecretStatus, LinkError> {
        match self {
            SecretReply::Status(status) => Ok(status),
            SecretReply::Failed(e) => Err(e),
            other => unreachable!("a secret's status was answered with {}", other.kind()),
        }
    }

    fn variable(self) -> Result<AgentVariable, LinkError> {
        match self {
            SecretReply::Variable(variable) => Ok(variable),
            SecretReply::Failed(e) => Err(e),
            other => unreachable!("a variable was answered with {}", other.kind()),
        }
    }

    fn removed(self) -> Result<(), LinkError> {
        match self {
            SecretReply::Removed => Ok(()),
            SecretReply::Failed(e) => Err(e),
            other => unreachable!("a removal was answered with {}", other.kind()),
        }
    }
}

/// Secrets commands that record each call in `calls`, then answer it with
/// the next reply [`FakeSecrets::queue`]d, or else wait until the test
/// [`FakeSecrets::answer`]s it (or forever). As a fake, it leaves the
/// overview's `Action::SecretsLoaded` to the test.
#[derive(Default)]
pub struct FakeSecrets {
    pub calls: RefCell<Vec<SecretCall>>,
    replies: RefCell<VecDeque<SecretReply>>,
    pending: RefCell<VecDeque<(SecretCall, oneshot::Sender<SecretReply>)>>,
}

impl FakeSecrets {
    /// The answer of the next call (calls made before take no queued
    /// answer). A reply of another call's kind panics, naming the call.
    pub fn queue(&self, reply: SecretReply) {
        self.replies.borrow_mut().push_back(reply);
    }

    /// Answers the oldest call still waiting (a reply of another call's kind
    /// panics, naming the call). A call the section gave up on takes its
    /// answer too, and nothing hears it.
    pub fn answer(&self, reply: SecretReply) {
        let (call, sender) = self
            .pending
            .borrow_mut()
            .pop_front()
            .expect("a secrets command waits for an answer");
        assert!(
            reply.answers(&call),
            "{call:?} cannot be answered with {}",
            reply.kind()
        );
        let _ = sender.send(reply);
    }

    /// Records `call`, then answers it with the queued reply or waits for
    /// [`FakeSecrets::answer`]; `take` reads the reply as `call`'s answer.
    fn reply<T: 'static>(
        &self,
        call: SecretCall,
        take: fn(SecretReply) -> Result<T, LinkError>,
    ) -> SecretAnswer<T> {
        self.calls.borrow_mut().push(call.clone());
        if let Some(reply) = self.replies.borrow_mut().pop_front() {
            assert!(
                reply.answers(&call),
                "{call:?} cannot be answered with {}",
                reply.kind()
            );
            let answer = take(reply);
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push_back((call, tx));
        async move {
            match rx.await {
                Ok(reply) => take(reply),
                Err(_) => Err(LinkError::Stopped),
            }
        }
        .boxed_local()
    }
}

impl SecretCommands for FakeSecrets {
    fn refresh_secrets(&self) -> SecretAnswer<SecretsOverview> {
        self.reply(SecretCall::Refresh, SecretReply::overview)
    }

    fn check_secrets(&self) -> SecretAnswer<SecretsOverview> {
        self.reply(SecretCall::Check, SecretReply::overview)
    }

    fn set_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
        pointer: PointerInput,
    ) -> SecretAnswer<SecretStatus> {
        let call = SecretCall::SetPlugin {
            plugin_id: plugin_id.to_owned(),
            key: key.to_owned(),
            pointer,
        };
        self.reply(call, SecretReply::status)
    }

    fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> SecretAnswer<SecretStatus> {
        let call = SecretCall::RemovePlugin {
            plugin_id: plugin_id.to_owned(),
            key: key.to_owned(),
        };
        self.reply(call, SecretReply::status)
    }

    fn set_agent_variable(&self, name: &str, pointer: PointerInput) -> SecretAnswer<AgentVariable> {
        let call = SecretCall::SetVariable {
            name: name.to_owned(),
            pointer,
        };
        self.reply(call, SecretReply::variable)
    }

    fn remove_agent_variable(&self, name: &str) -> SecretAnswer<()> {
        let call = SecretCall::RemoveVariable {
            name: name.to_owned(),
        };
        self.reply(call, SecretReply::removed)
    }
}

/// The daemon's warning of an `env` pointer whose variable every agent
/// inherits, as the daemon will give it once its sentences speak of
/// daemons rather than Workspaces (no test compares it with the daemon's).
pub const DAEMON_WARNING: &str = "Agents of every daemon started from the same environment can \
                                  read the variable this points at. Point at a variable named \
                                  SMITHAGENTS_SECRET_…, a command or a provider.";

/// The daemon's sentence for a `secrets.toml` it cannot use.
pub const FILE_SENTENCE: &str = "secrets.toml cannot be used: it is writable by group or others";

/// Fake Vault's sentence for a pointer at it while it is not signed in.
const NOT_SIGNED_IN: &str = "Fake Vault is not signed in";

/// When every state of these overviews that is not `unchecked` was found.
const CHECKED_AT: &str = "2026-11-29T09:00:00Z";

fn checked_at() -> DateTime<Utc> {
    CHECKED_AT.parse().unwrap()
}

/// An entry of `secrets.toml` naming the daemon's variable `name`.
pub fn env(name: &str) -> SecretOrigin {
    SecretOrigin::Env { name: name.into() }
}

/// An entry of `secrets.toml` with a command, its arguments counted.
pub fn command(program: &str, args: usize) -> SecretOrigin {
    SecretOrigin::Command {
        program: program.into(),
        args,
    }
}

/// An entry of `secrets.toml` naming a provider and a reference.
pub fn prov(provider: &str, reference: &str) -> SecretOrigin {
    SecretOrigin::Provider {
        provider: provider.into(),
        reference: reference.into(),
    }
}

/// The daemon's variable `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`.
pub fn daemon_variable(name: &str) -> SecretOrigin {
    SecretOrigin::DaemonVariable { name: name.into() }
}

/// The command a built-in plugin declares for its secret.
pub fn plugin_command(command: &str, label: &str) -> SecretOrigin {
    SecretOrigin::PluginCommand {
        command: command.into(),
        label: label.into(),
    }
}

/// A variable of the agent's environment as the overview lists it before
/// anything resolved it: unchecked, with no sentence and no warning.
pub fn variable(name: &str, origin: SecretOrigin) -> AgentVariable {
    AgentVariable {
        name: name.into(),
        origin,
        state: SecretState::Unchecked,
        message: None,
        checked_at: None,
        warning: None,
    }
}

/// A refusal of the daemon, as the client reads its answer.
pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status,
        code: code.into(),
        message: message.into(),
    })
}

/// `variable` as a resolution found it: `state`, with its sentence.
fn found(mut variable: AgentVariable, state: SecretState, message: Option<&str>) -> AgentVariable {
    variable.state = state;
    variable.message = message.map(Into::into);
    variable.checked_at = Some(checked_at());
    variable
}

/// A secret a plugin declares, with no help, found `state` (when it is
/// `unchecked`, by nothing yet).
fn secret(
    key: &str,
    label: &str,
    origin: SecretOrigin,
    state: SecretState,
    message: Option<&str>,
) -> SecretStatus {
    SecretStatus {
        key: key.into(),
        label: label.into(),
        help: None,
        origin,
        state,
        message: message.map(Into::into),
        checked_at: (state != SecretState::Unchecked).then(checked_at),
        git_hosts: Vec::new(),
    }
}

fn plugin(plugin_id: &str, name: &str, secrets: Vec<SecretStatus>) -> PluginSecrets {
    PluginSecrets {
        plugin_id: plugin_id.into(),
        name: name.into(),
        secrets,
    }
}

/// Fake Vault, usable, whose references are paths.
fn fake_vault() -> ProviderInfo {
    ProviderInfo {
        plugin_id: "fake-vault".into(),
        name: "Fake Vault".into(),
        usable: true,
        message: None,
        reference_label: "Path".into(),
        reference_example: Some("team/github-token".into()),
    }
}

/// The design's overview: the file usable; Fake Vault, usable; its own
/// `config` from its daemon variable, GitHub's `token` from `gh`, and Jira's
/// `token` from Fake Vault, which is not signed in; the agent's environment's
/// `GH_TOKEN` from Fake Vault and `NPM_TOKEN` from a variable no agent
/// inherits, neither warned of; and one entry nothing uses, `gihub.token`.
pub fn design_overview() -> SecretsOverview {
    SecretsOverview {
        file: FileStatus {
            state: FileState::Ok,
            message: None,
        },
        providers: vec![fake_vault()],
        plugins: vec![
            plugin(
                "fake-vault",
                "Fake Vault",
                vec![secret(
                    "config",
                    "Device configuration",
                    daemon_variable("SMITHAGENTS_SECRET_FAKE_VAULT__CONFIG"),
                    SecretState::Ok,
                    None,
                )],
            ),
            plugin(
                "github",
                "GitHub",
                vec![secret(
                    "token",
                    "GitHub sign-in",
                    plugin_command("gh", "GitHub CLI"),
                    SecretState::Ok,
                    None,
                )],
            ),
            plugin(
                "jira",
                "Jira",
                vec![secret(
                    "token",
                    "Jira sign-in",
                    prov("fake-vault", "team/jira-token"),
                    SecretState::SignedOut,
                    Some(NOT_SIGNED_IN),
                )],
            ),
        ],
        agent_env: vec![
            found(
                variable("GH_TOKEN", prov("fake-vault", "team/github-token")),
                SecretState::SignedOut,
                Some(NOT_SIGNED_IN),
            ),
            found(
                variable("NPM_TOKEN", env("SMITHAGENTS_SECRET_WORK_NPM")),
                SecretState::Ok,
                None,
            ),
        ],
        container_git: None,
        unused: vec![UnusedEntry {
            table: "gihub".into(),
            key: "token".into(),
        }],
    }
}

/// The design's overview with `[container_git]`'s token, a command pointer, in `state`.
pub fn overview_with_container_git(state: SecretState) -> SecretsOverview {
    SecretsOverview {
        container_git: Some(AgentVariable {
            state,
            ..variable("token", command("gh", 2))
        }),
        ..design_overview()
    }
}

/// [`design_overview`] with a gateway's address among the variables,
/// sorted by name: `GATEWAY_URL` from `A1_GATEWAY_URL`, a variable every
/// agent inherits, so the daemon warns of it.
pub fn warned_overview() -> SecretsOverview {
    let mut overview = design_overview();
    let mut gateway = found(
        variable("GATEWAY_URL", env("A1_GATEWAY_URL")),
        SecretState::Ok,
        None,
    );
    gateway.warning = Some(DAEMON_WARNING.into());
    overview.agent_env.push(gateway);
    overview.agent_env.sort_by(|a, b| a.name.cmp(&b.name));
    overview
}

/// The overview while `secrets.toml` cannot be used: the file's sentence;
/// the same providers; the plugins as if the file had no entries (Fake
/// Vault's `config` from its daemon variable and GitHub's `token` from `gh`,
/// each failed with the file's sentence; Jira's `token` from nothing,
/// unchecked); no variable and no entry nothing uses.
pub fn unusable_overview() -> SecretsOverview {
    SecretsOverview {
        file: FileStatus {
            state: FileState::Unusable,
            message: Some(FILE_SENTENCE.into()),
        },
        providers: vec![fake_vault()],
        plugins: vec![
            plugin(
                "fake-vault",
                "Fake Vault",
                vec![secret(
                    "config",
                    "Device configuration",
                    daemon_variable("SMITHAGENTS_SECRET_FAKE_VAULT__CONFIG"),
                    SecretState::Failed,
                    Some(FILE_SENTENCE),
                )],
            ),
            plugin(
                "github",
                "GitHub",
                vec![secret(
                    "token",
                    "GitHub sign-in",
                    plugin_command("gh", "GitHub CLI"),
                    SecretState::Failed,
                    Some(FILE_SENTENCE),
                )],
            ),
            plugin(
                "jira",
                "Jira",
                vec![secret(
                    "token",
                    "Jira sign-in",
                    SecretOrigin::None,
                    SecretState::Unchecked,
                    None,
                )],
            ),
        ],
        agent_env: Vec::new(),
        container_git: None,
        unused: Vec::new(),
    }
}
