//! The sign-ins on the wire: what `GET /v1/sign-ins` answers, and what a
//! client sends to `POST /v1/sign-ins/check` and `PUT /v1/sign-ins/settings`.
//!
//! A sign-in is one thing this daemon can be signed in to: one agent program
//! of its agents (Claude Code, agy or Codex), a plugin's service, or a
//! secrets provider; one row per thing, not per secret. No member carries a
//! value, a reference or a command's output. Of what a program printed, only
//! Claude Code's `authMethod`, `loginExpiresAt` and account fields are sent,
//! and the account fields only in the answer of `GET /v1/sign-ins`.

use std::collections::BTreeMap;
use std::fmt;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::AgentProgram;
use crate::program::HoldReason;

/// The intervals, in minutes, a daemon may check its sign-ins on. No
/// interval (`null`) is "Only when asked".
pub const INTERVAL_CHOICES: [u32; 6] = [5, 15, 30, 60, 240, 1440];

/// The interval a daemon checks its sign-ins on until it is given another.
pub const DEFAULT_INTERVAL_MINS: u32 = 15;

/// The body of `GET /v1/sign-ins`: every sign-in of this daemon, and its
/// settings. Reading it runs nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SignInsOverview {
    /// How often the daemon checks its sign-ins, in minutes (one of
    /// [`INTERVAL_CHOICES`]); `None` for "Only when asked".
    pub interval_mins: Option<u32>,
    /// The agents rows in program order (Claude Code, agy, Codex), then the
    /// providers by name, then the plugins by name.
    pub sign_ins: Vec<SignIn>,
}

/// One sign-in: one thing this daemon can be signed in to. Every member is
/// always sent, `null` when empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SignIn {
    /// `agents:<program>` (`agents:claude_code`, `agents:agy`,
    /// `agents:codex`), `provider:<plugin id>` or `plugin:<plugin id>`.
    pub id: String,
    pub kind: SignInKind,
    /// The agents row's program; `None` for the others.
    pub program: Option<AgentProgram>,
    /// The plugin of a provider or plugin row; `None` for the others.
    pub plugin_id: Option<String>,
    /// What a person reads: "Claude Code", "Fake Vault", "GitHub".
    pub name: String,
    pub state: SignInState,
    /// A check of the row is running. It is a flag beside the state, not a
    /// state: a row being checked keeps its last state, so a count of
    /// signed-out rows does not flicker while a check runs.
    pub checking: bool,
    /// The state's sentence, when it has one.
    pub message: Option<String>,
    /// When the state was found: the newest check of the secrets the row is
    /// made of, the end of its own check, or the end of a turn.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub checked_at: Option<DateTime<Utc>>,
    /// How a person signs in; `None` when nothing can be said.
    pub sign_in: Option<HowToSignIn>,
    /// How a person signs out; `None` when there is nothing to sign out (a
    /// token or key, a plugin without a declared sign-out).
    pub sign_out: Option<HowToSignOut>,
    /// What an agents row says of its agents' sign-in; `None` for the
    /// others.
    pub agents: Option<AgentsSignIn>,
}

/// What a sign-in is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SignInKind {
    /// One agent program in use: the daemon's default program, and every
    /// program an open agent or an unresolved intent uses.
    Agents,
    /// An enabled plugin that fills the secrets role.
    Provider,
    /// An enabled plugin that is not a provider and declares `[sign_in]`, or
    /// declares a secret with hosts (a credential sent to its service).
    Plugin,
    /// A sign-in the app holds (`app:<name>`); a daemon never sends one.
    App,
}

/// Where a sign-in stands, as the last check or use found it. Kept in the
/// daemon's memory only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    /// A sign-in is set for it: the last check found one. It does not say
    /// the service accepts it, and a program the program hold holds can
    /// still read `signed_in`.
    SignedIn,
    /// The last check found it not signed in.
    SignedOut,
    /// The service refused it: a plugin's row (its state `needs_auth` with
    /// nothing missing), or an agents row whose last turn read a refusal or
    /// whose program is held for one.
    Refused,
    /// The agents run with another credential than the one assigned to them
    /// (a check or a turn found it).
    OtherSignIn,
    /// A check could not tell ("Cannot tell").
    Unknown,
    /// Nothing has looked since the daemon started.
    Unchecked,
}

impl SignInState {
    /// The worse of the two, in the order `refused`, `signed_out`,
    /// `other_sign_in`, `unknown`, `unchecked`, `signed_in` (the worst
    /// first): a row made of several states is the worst of them.
    pub fn worse(self, other: SignInState) -> SignInState {
        if self.rank() <= other.rank() {
            self
        } else {
            other
        }
    }

    /// Whether the state counts as signed out: `refused`, `signed_out` and
    /// `other_sign_in` do; `unknown` and `unchecked` do not, because nothing
    /// says the sign-in fails.
    pub fn counts_as_signed_out(self) -> bool {
        matches!(
            self,
            SignInState::Refused | SignInState::SignedOut | SignInState::OtherSignIn
        )
    }

    /// The state's place in the order of [`SignInState::worse`], the worst
    /// first.
    fn rank(self) -> u8 {
        match self {
            SignInState::Refused => 0,
            SignInState::SignedOut => 1,
            SignInState::OtherSignIn => 2,
            SignInState::Unknown => 3,
            SignInState::Unchecked => 4,
            SignInState::SignedIn => 5,
        }
    }
}

/// How a person signs in; `how` on the wire says which.
//
// `Debug` is written by hand: `env` can hold a program's own folder (a path
// on the daemon's machine), so only the variables' names print.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum HowToSignIn {
    /// A command the owner runs where the daemon runs.
    Run {
        /// The command's `[[commands]]` label.
        label: String,
        /// The command's name, then its arguments.
        run: Vec<String>,
        /// The variables it runs with, such as a program's own folder.
        env: BTreeMap<String, String>,
        help: Option<String>,
    },
    /// A program's token or key, set in `[agent_env]`: for Claude Code the
    /// first of `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY` and
    /// `CLAUDE_CODE_OAUTH_TOKEN` that is named, Codex's `CODEX_API_KEY`,
    /// agy's `GEMINI_API_KEY`.
    Token { variable: String },
    /// Point its secrets in Settings, Secrets; `help` is the secret's own.
    /// For Claude Code with a cloud provider's switch assigned, it is the
    /// provider's credentials, and `help` is `null`.
    Secrets { help: Option<String> },
}

impl fmt::Debug for HowToSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HowToSignIn::Run {
                label,
                run,
                env,
                help,
            } => f
                .debug_struct("Run")
                .field("label", label)
                .field("run", run)
                .field("env", &env.keys().collect::<Vec<_>>())
                .field("help", help)
                .finish(),
            HowToSignIn::Token { variable } => {
                f.debug_struct("Token").field("variable", variable).finish()
            }
            HowToSignIn::Secrets { help } => f.debug_struct("Secrets").field("help", help).finish(),
        }
    }
}

/// How a person signs out. The daemon holds no credential, so signing out
/// means signing out the program that holds it.
//
// `Debug` is written by hand, as `HowToSignIn`'s is: `env`'s names only.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HowToSignOut {
    /// The command's `[[commands]]` label.
    pub label: String,
    /// The command's name, then its arguments; `None` when the program has
    /// no command line that signs out (agy: see `help`).
    pub run: Option<Vec<String>>,
    /// The variables it runs with, such as a program's own folder.
    pub env: BTreeMap<String, String>,
    /// The daemon runs it, after the app asks: only for a program's own
    /// folder, which belongs to this daemon alone. Anywhere else a sign-out
    /// signs every program of that user out on that machine, so it is shown
    /// and never run.
    pub by_daemon: bool,
    /// What to do when there is no command line ("Run agy, then type
    /// /logout.").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

impl fmt::Debug for HowToSignOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HowToSignOut")
            .field("label", &self.label)
            .field("run", &self.run)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("by_daemon", &self.by_daemon)
            .field("help", &self.help)
            .finish()
    }
}

/// What an agents row says of its agents' sign-in: the assignment, what the
/// last check read and what the last turn showed.
//
// `Debug` is written by hand: the label and the folder print as `Some(..)` or
// `None`, and the account prints as `..`; none of them is ever logged.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentsSignIn {
    /// Which account the program's agents use.
    pub choice: SignInChoice,
    /// The sign-in variables `[agent_env]` names, sorted.
    pub variables: Vec<String>,
    /// The own folder's absolute path on the daemon's machine; with
    /// `own_folder` only.
    pub folder: Option<String>,
    /// The label the owner gave the assignment ("Max (personal)"). Never
    /// logged.
    pub label: Option<String>,
    /// The day the assignment was made (for a token, the day it was made),
    /// `YYYY-MM-DD`.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date")
    )]
    pub assigned_on: Option<NaiveDate>,
    /// Claude Code's last `authMethod`, as it spells it; `None` when unknown,
    /// and always for agy and Codex.
    pub auth_method: Option<String>,
    /// The account the last check read (Claude Code only).
    pub account: Option<Account>,
    /// When the sign-in ends (Claude Code only).
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub ends_at: Option<DateTime<Utc>>,
    /// What `ends_at` comes from (Claude Code only).
    pub ends_by: Option<EndsBy>,
    /// What the last turn showed of the sign-in, kept in the daemon's memory
    /// only: `null` after a restart, and until a turn of the program ended.
    pub last_turn: Option<LastTurn>,
    /// The program hold of the program, read from it whatever the reason
    /// (`limit` and `failing` included); `null` while the program is not
    /// held.
    pub hold: Option<SignInHold>,
}

impl fmt::Debug for AgentsSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentsSignIn")
            .field("choice", &self.choice)
            .field("variables", &self.variables)
            .field("folder", &Redacted(self.folder.is_some()))
            .field("label", &Redacted(self.label.is_some()))
            .field("assigned_on", &self.assigned_on)
            .field("auth_method", &self.auth_method)
            .field("account", &self.account)
            .field("ends_at", &self.ends_at)
            .field("ends_by", &self.ends_by)
            .field("last_turn", &self.last_turn)
            .field("hold", &self.hold)
            .finish()
    }
}

/// Which account one agent program uses for this daemon's agents: one
/// choice per program per daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SignInChoice {
    /// The program's own sign-in on the machine the daemon runs on.
    Machine,
    /// The program's own sign-in folder of this daemon: Claude Code's
    /// `CLAUDE_CONFIG_DIR`, Codex's `CODEX_HOME`.
    OwnFolder,
    /// The program's sign-in variables in `[agent_env]`.
    Secrets,
}

/// The account Claude Code's check named (Claude Code only: neither Codex's
/// check nor agy's output names one). Each field may be missing, and one
/// that breaks its bound is dropped: `email` at most 254 characters,
/// `organization` at most 128, `subscription` (Claude Code's
/// `subscriptionType`) at most 64, none with a control character.
///
/// Held in the daemon's memory only: never stored, never logged, never in an
/// event or an error; sent only in the answer of `GET /v1/sign-ins`.
//
// Its `Debug` writes `..`, so a type holding it prints `account: Some(..)`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Account {
    pub email: Option<String>,
    pub organization: Option<String>,
    pub subscription: Option<String>,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("..")
    }
}

/// What a sign-in's end comes from (Claude Code only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EndsBy {
    /// A token: the day it was assigned plus 365 days, shown as "about".
    TokenYear,
    /// A login: Claude Code's `loginExpiresAt`.
    Login,
}

/// What the program's last turn showed of its sign-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LastTurn {
    /// When the turn ended.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
    pub found: TurnFound,
}

/// What a turn showed of the sign-in. A reading that is absent is "cannot
/// tell": a turn claims a sign-in was used only on a reading that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TurnFound {
    /// Claude Code completed, not an error, and named the expected
    /// credential source.
    Assigned,
    /// agy or Codex completed, not an error: it was signed in with
    /// something, and does not say with which credential.
    Ran,
    /// Claude Code named another credential source than the expected one.
    Other,
    /// The turn read a refusal of the sign-in.
    Refused,
    /// Claude Code failed for another reason than the sign-in.
    NotSignIn,
    /// The turn said nothing of the sign-in.
    Nothing,
}

/// A program's hold: its sign-in is known to fail, so no turn, intent start
/// or polish pass of that program runs until it is fixed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SignInHold {
    pub reason: SignInHoldReason,
    /// When the hold began.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub since: DateTime<Utc>,
}

/// Why a program is held. The program hold sets `limit`, `refused` and
/// `failing`; the sign-in service sets the others, for an assigned sign-in.
/// It spells every reason of [`HoldReason`] the same way, and converts to and
/// from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SignInHoldReason {
    /// A turn's sign-in was refused.
    Refused,
    /// A turn found the account on hold.
    AccountOnHold,
    /// A turn found that the organization does not allow the sign-in.
    Organization,
    /// A check found the program signed out.
    SignedOut,
    /// A check or a turn found another credential than the assigned one.
    OtherSignIn,
    /// The assigned sign-in's pointer was removed.
    Gone,
    /// The program reached its usage limit.
    Limit,
    /// The program's runs keep failing.
    Failing,
    /// A word this build does not know (a newer daemon's reason): a row's
    /// `hold` is never `null` while the program is held.
    #[serde(other)]
    Unrecognised,
}

impl From<SignInHoldReason> for HoldReason {
    fn from(reason: SignInHoldReason) -> Self {
        match reason {
            SignInHoldReason::Refused => HoldReason::Refused,
            SignInHoldReason::AccountOnHold => HoldReason::AccountOnHold,
            SignInHoldReason::Organization => HoldReason::Organization,
            SignInHoldReason::SignedOut => HoldReason::SignedOut,
            SignInHoldReason::OtherSignIn => HoldReason::OtherSignIn,
            SignInHoldReason::Gone => HoldReason::Gone,
            SignInHoldReason::Limit => HoldReason::Limit,
            SignInHoldReason::Failing => HoldReason::Failing,
            SignInHoldReason::Unrecognised => HoldReason::Unrecognised,
        }
    }
}

impl From<HoldReason> for SignInHoldReason {
    fn from(reason: HoldReason) -> Self {
        match reason {
            HoldReason::Refused => SignInHoldReason::Refused,
            HoldReason::AccountOnHold => SignInHoldReason::AccountOnHold,
            HoldReason::Organization => SignInHoldReason::Organization,
            HoldReason::SignedOut => SignInHoldReason::SignedOut,
            HoldReason::OtherSignIn => SignInHoldReason::OtherSignIn,
            HoldReason::Gone => SignInHoldReason::Gone,
            HoldReason::Limit => SignInHoldReason::Limit,
            HoldReason::Failing => SignInHoldReason::Failing,
            HoldReason::Unrecognised => SignInHoldReason::Unrecognised,
        }
    }
}

/// The body of `PUT /v1/sign-ins/agents/{program}`: which account the
/// program's agents use. Every member is present. `label` `null` is no label
/// (a kept label is cleared). `assigned_on` `null` keeps the stored date when
/// the choice stays the same, and is today when the choice changes; a date
/// sent is kept as sent. `assigned_on` is text, so that a bad date is
/// `invalid_date`, not `bad_request`.
//
// `Debug` is written by hand: the label prints as `Some(..)` or `None`, never
// its text, which is never logged.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SignInAgentsRequest {
    pub choice: SignInChoice,
    #[serde(deserialize_with = "Option::deserialize")]
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::schema_helpers::opt_string")
    )]
    pub label: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::schema_helpers::opt_string")
    )]
    pub assigned_on: Option<String>,
}

impl fmt::Debug for SignInAgentsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInAgentsRequest")
            .field("choice", &self.choice)
            .field("label", &Redacted(self.label.is_some()))
            .field("assigned_on", &self.assigned_on)
            .finish()
    }
}

/// A member `Debug` never prints: `Some(..)` or `None`.
struct Redacted(bool);

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0 { "Some(..)" } else { "None" })
    }
}

/// The body of `POST /v1/sign-ins/check`: `{}` checks every row, `{"id":
/// "<sign-in id>"}` one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SignInCheckRequest {
    #[serde(default)]
    pub id: Option<String>,
}

/// The body of `PUT /v1/sign-ins/settings`: `{"interval_mins": 15}`, or
/// `{"interval_mins": null}` for "Only when asked".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SignInSettingsRequest {
    /// One of [`INTERVAL_CHOICES`], or `None`. The member is required: `{}`
    /// is refused, never read as "only when asked".
    #[serde(deserialize_with = "Option::deserialize")]
    #[cfg_attr(
        feature = "schema",
        schemars(required, schema_with = "crate::schema_helpers::opt_u32")
    )]
    pub interval_mins: Option<u32>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn time(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    /// The agents row this build sends: the machine's sign-in, nothing assigned,
    /// and what Claude Code's check read.
    fn claude_code_row() -> SignIn {
        SignIn {
            id: "agents:claude_code".into(),
            kind: SignInKind::Agents,
            program: Some(AgentProgram::ClaudeCode),
            plugin_id: None,
            name: "Claude Code".into(),
            state: SignInState::SignedIn,
            checking: false,
            message: None,
            checked_at: Some(time("2026-11-29T10:30:00Z")),
            sign_in: Some(HowToSignIn::Run {
                label: "Claude Code".into(),
                run: vec!["claude".into(), "auth".into(), "login".into()],
                env: BTreeMap::new(),
                help: None,
            }),
            sign_out: Some(HowToSignOut {
                label: "Claude Code".into(),
                run: Some(vec!["claude".into(), "auth".into(), "logout".into()]),
                env: BTreeMap::new(),
                by_daemon: false,
                help: None,
            }),
            agents: Some(AgentsSignIn {
                choice: SignInChoice::Machine,
                variables: vec![],
                folder: None,
                label: None,
                assigned_on: None,
                auth_method: Some("claude.ai".into()),
                account: Some(Account {
                    email: Some("owner@example.com".into()),
                    organization: Some("Example Org".into()),
                    subscription: Some("max".into()),
                }),
                ends_at: Some(time("2026-12-20T17:04:11Z")),
                ends_by: Some(EndsBy::Login),
                last_turn: None,
                hold: None,
            }),
        }
    }

    #[test]
    fn a_provider_row_is_the_design_s_json() {
        let row = SignIn {
            id: "provider:fake-vault".into(),
            kind: SignInKind::Provider,
            program: None,
            plugin_id: Some("fake-vault".into()),
            name: "Fake Vault".into(),
            state: SignInState::SignedOut,
            checking: false,
            message: Some("Fake Vault is not signed in".into()),
            checked_at: Some(time("2026-11-29T10:30:00Z")),
            sign_in: Some(HowToSignIn::Run {
                label: "Fake Vault CLI".into(),
                run: vec!["fake-vault".into(), "login".into()],
                env: BTreeMap::new(),
                help: None,
            }),
            sign_out: Some(HowToSignOut {
                label: "Fake Vault CLI".into(),
                run: Some(vec!["fake-vault".into(), "logout".into()]),
                env: BTreeMap::new(),
                by_daemon: false,
                help: None,
            }),
            agents: None,
        };
        let json = json!({
            "id": "provider:fake-vault", "kind": "provider", "program": null,
            "plugin_id": "fake-vault", "name": "Fake Vault", "state": "signed_out",
            "checking": false, "message": "Fake Vault is not signed in",
            "checked_at": "2026-11-29T10:30:00Z",
            "sign_in": {"how": "run", "label": "Fake Vault CLI", "run": ["fake-vault", "login"], "env": {}, "help": null},
            "sign_out": {"label": "Fake Vault CLI", "run": ["fake-vault", "logout"], "env": {}, "by_daemon": false},
            "agents": null
        });
        assert_eq!(serde_json::to_value(&row).unwrap(), json);
        assert_eq!(serde_json::from_value::<SignIn>(json).unwrap(), row);
    }

    #[test]
    fn an_agents_row_names_every_member() {
        // the agents row this build sends: machine, nothing assigned, Claude Code's readings
        let json = serde_json::to_value(claude_code_row()).unwrap();
        assert_eq!(
            json["agents"],
            json!({
                "choice": "machine", "variables": [], "folder": null, "label": null,
                "assigned_on": null, "auth_method": "claude.ai",
                "account": {"email": "owner@example.com", "organization": "Example Org", "subscription": "max"},
                "ends_at": "2026-12-20T17:04:11Z", "ends_by": "login",
                "last_turn": null, "hold": null
            })
        );
        assert_eq!(
            json["sign_in"],
            json!({"how": "run", "label": "Claude Code",
            "run": ["claude", "auth", "login"], "env": {}, "help": null})
        );
        assert_eq!(
            serde_json::to_value(HowToSignIn::Token {
                variable: "CLAUDE_CODE_OAUTH_TOKEN".into()
            })
            .unwrap(),
            json!({"how": "token", "variable": "CLAUDE_CODE_OAUTH_TOKEN"})
        );
        assert_eq!(
            serde_json::to_value(HowToSignIn::Secrets {
                help: Some("Run: gh auth login".into())
            })
            .unwrap(),
            json!({"how": "secrets", "help": "Run: gh auth login"})
        );
        // the members a later build fills read back: an own folder, a label, a date, a turn and a hold
        let later: AgentsSignIn = serde_json::from_value(json!({
        "choice": "own_folder", "variables": [], "folder": "/path/to/home/claude-config",
        "label": "Max (personal)", "assigned_on": "2026-11-29", "auth_method": null, "account": null,
        "ends_at": null, "ends_by": null,
        "last_turn": {"at": "2026-11-29T10:42:07Z", "found": "refused"},
        "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}}))
        .unwrap();
        assert_eq!(later.hold.unwrap().reason, SignInHoldReason::Refused);
        assert_eq!(later.last_turn.unwrap().found, TurnFound::Refused);
        assert_eq!(later.assigned_on, NaiveDate::from_ymd_opt(2026, 11, 29));
    }

    #[test]
    fn the_account_never_shows_in_debug() {
        let row = claude_code_row();
        let overview = SignInsOverview {
            interval_mins: Some(15),
            sign_ins: vec![row.clone()],
        };
        let text = format!("{row:?} {overview:?} {:?}", row.agents);
        assert!(text.contains("account: Some(..)"), "{text}");
        for value in ["owner@example.com", "Example Org", "\"max\""] {
            assert!(!text.contains(value), "{value} is in {text}");
        }
    }

    #[test]
    fn the_worst_state_comes_first() {
        use SignInState::*;
        let order = [
            Refused,
            SignedOut,
            OtherSignIn,
            Unknown,
            Unchecked,
            SignedIn,
        ];
        for (i, worse) in order.iter().enumerate() {
            for better in &order[i..] {
                assert_eq!(worse.worse(*better), *worse);
                assert_eq!(better.worse(*worse), *worse);
            }
        }
        assert_eq!(
            order.map(SignInState::counts_as_signed_out),
            [true, true, true, false, false, false]
        );
    }

    #[test]
    fn the_request_bodies_refuse_what_they_do_not_know() {
        assert_eq!(
            serde_json::from_value::<SignInCheckRequest>(json!({}))
                .unwrap()
                .id,
            None
        );
        assert!(serde_json::from_value::<SignInCheckRequest>(
            json!({"id": "agents:codex", "x": 1})
        )
        .is_err());
        assert_eq!(
            serde_json::from_value::<SignInSettingsRequest>(json!({"interval_mins": null}))
                .unwrap()
                .interval_mins,
            None
        );
        assert!(serde_json::from_value::<SignInSettingsRequest>(
            json!({"interval_mins": 15, "y": 0})
        )
        .is_err());
    }

    #[test]
    fn the_settings_body_needs_its_interval_member() {
        assert!(serde_json::from_value::<SignInSettingsRequest>(json!({})).is_err());
        assert_eq!(
            serde_json::from_value::<SignInSettingsRequest>(json!({"interval_mins": null}))
                .unwrap()
                .interval_mins,
            None
        );
        assert_eq!(
            serde_json::from_value::<SignInSettingsRequest>(json!({"interval_mins": 15}))
                .unwrap()
                .interval_mins,
            Some(15)
        );
    }

    #[test]
    fn the_assign_body_names_every_member_and_refuses_the_rest() {
        let ok: SignInAgentsRequest = serde_json::from_value(
            json!({"choice": "own_folder", "label": "Max (personal)", "assigned_on": null}),
        )
        .unwrap();
        assert_eq!(
            (ok.choice, ok.label.as_deref(), ok.assigned_on.as_deref()),
            (SignInChoice::OwnFolder, Some("Max (personal)"), None)
        );
        for bad in [
            json!({"choice": "own_folder", "label": null}),
            json!({"label": null, "assigned_on": null}),
            json!({"choice": "own_folder", "label": null, "assigned_on": null, "extra": 1}),
            json!({"choice": "folder", "label": null, "assigned_on": null}),
        ] {
            assert!(serde_json::from_value::<SignInAgentsRequest>(bad).is_err());
        }
        assert!(!format!("{ok:?}").contains("Max (personal)"));
    }

    #[test]
    fn an_agents_row_prints_no_label_or_folder() {
        let base = claude_code_row().agents.unwrap();
        let row = AgentsSignIn {
            label: Some("Max (personal)".into()),
            folder: Some("/path/to/home/claude-config".into()),
            ..base
        };
        let shown = format!("{row:?}");
        assert!(
            !shown.contains("Max") && !shown.contains("/path/to"),
            "{shown}"
        );
        // A whole row whose `how` carries the folder in its `env`: the
        // variables' names print, never their values.
        let env: BTreeMap<String, String> = [(
            "CLAUDE_CONFIG_DIR".to_owned(),
            "/path/to/home/claude-config".to_owned(),
        )]
        .into();
        let mut whole = claude_code_row();
        whole.sign_in = Some(HowToSignIn::Run {
            label: "Claude Code".into(),
            run: vec!["claude".into(), "auth".into(), "login".into()],
            env: env.clone(),
            help: None,
        });
        whole.sign_out = Some(HowToSignOut {
            label: "Claude Code".into(),
            run: Some(vec!["claude".into(), "auth".into(), "logout".into()]),
            env,
            by_daemon: true,
            help: None,
        });
        let shown = format!("{whole:?} {:#?}", whole.sign_in);
        assert!(!shown.contains("/path/to"), "{shown}");
        assert!(shown.contains("CLAUDE_CONFIG_DIR"), "the names print");
    }

    #[test]
    fn the_interval_choices_are_the_plans() {
        assert_eq!(
            (INTERVAL_CHOICES, DEFAULT_INTERVAL_MINS),
            ([5, 15, 30, 60, 240, 1440], 15)
        );
    }
}
