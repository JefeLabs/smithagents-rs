//! The rows of the overview, derived from what the service reads: the
//! secrets overview, each plugin's sign-in facts and the programs in use.
//! Pure functions: no process runs and no store is read here.
//!
//! A row's words are the design's fixed sentences, A1's sentences for a
//! secret, or a plugin's state text through [`clean_message`]; never a
//! secret's value, a variable's value or a command's output.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::plugin::PluginState;
use smithagents_core::program::HoldReason;
use smithagents_core::secrets::{
    SecretOrigin, SecretState, SecretStatus, SecretsOverview, CLAUDE_CODE_SIGN_IN,
};
use smithagents_core::sign_ins::{
    AgentsSignIn, HowToSignIn, HowToSignOut, SignIn, SignInChoice, SignInHold, SignInKind,
    SignInState,
};
use smithagents_plugin_protocol::SignInCommand;

use super::assignment::{parse_under, Assignment, Origin};
use super::claude::{self, Credential};
use super::{DeclaredCheck, RowCheck, RowPlan};
use crate::plugins::{clean_message, PluginSignIn};
use crate::program_hold::{hold_sentence, HoldRecord};
use crate::programs::{can_run, Unusable};

/// What the service knows of one agent program in use.
pub struct AgentsFacts<'a> {
    pub program: AgentProgram,
    /// The program's `[[commands]]` label.
    pub label: &'a str,
    /// The program's command name.
    pub command: &'a str,
    /// Its sign-in variables `[agent_env]` names, sorted.
    pub variables: Vec<String>,
    /// What a person assigned to the program.
    pub assignment: Assignment,
    /// The daemon's own folder for the program, when the choice is
    /// `own_folder`.
    pub folder: Option<PathBuf>,
    /// The program's hold, whoever set it.
    pub hold: Option<HoldView>,
    /// The choice is `secrets` and none of the program's variables is in
    /// `[agent_env]`: what was assigned is gone.
    pub gone: bool,
}

/// What the row reads of the program's hold: its reason and time, whether
/// this service set it, and what it remembers of where it came from.
//
// `Debug` is written by hand: the digest prints as `Some(..)` or `None`.
#[derive(Clone, PartialEq)]
pub struct HoldView {
    pub reason: HoldReason,
    pub since: DateTime<Utc>,
    /// The sign-in service set it (its `under` is kept); a hold E1 set alone
    /// is not.
    pub owned: bool,
    pub origin: Origin,
    pub digest: Option<String>,
}

impl HoldView {
    /// The view of a hold the store keeps.
    pub fn of(record: &HoldRecord) -> HoldView {
        let (origin, digest) = parse_under(record.under.as_deref());
        HoldView {
            reason: record.reason,
            since: record.since,
            owned: record.owned(),
            origin,
            digest: digest.map(str::to_owned),
        }
    }
}

impl fmt::Debug for HoldView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digest: &dyn fmt::Debug = if self.digest.is_some() {
            &format_args!("Some(..)")
        } else {
            &format_args!("None")
        };
        f.debug_struct("HoldView")
            .field("reason", &self.reason)
            .field("since", &self.since)
            .field("owned", &self.owned)
            .field("origin", &self.origin)
            .field("digest", digest)
            .finish()
    }
}

/// The state a hold's reason makes a row at least: a refusal reads
/// `refused`, a program found signed out or whose pointer is gone reads
/// `signed_out`, another credential reads `other_sign_in`; a limit, failing
/// runs and a word this build does not know say nothing of the sign-in.
pub fn hold_state(reason: HoldReason) -> Option<SignInState> {
    match reason {
        HoldReason::Refused | HoldReason::AccountOnHold | HoldReason::Organization => {
            Some(SignInState::Refused)
        }
        HoldReason::SignedOut | HoldReason::Gone => Some(SignInState::SignedOut),
        HoldReason::OtherSignIn => Some(SignInState::OtherSignIn),
        HoldReason::Limit | HoldReason::Failing | HoldReason::Unrecognised => None,
    }
}

/// The sentence of a row whose hold is worse than what its check found: the
/// program's refusal. `None` for the reasons whose design sentence is the
/// hold's own ([`hold_sentence`]).
pub fn refusal_sentence(name: &str, reason: HoldReason) -> Option<String> {
    match reason {
        HoldReason::Refused => Some(format!("{name} refused the agents' sign-in.")),
        HoldReason::AccountOnHold => Some(format!(
            "{name} refused the agents' sign-in: the account is on hold."
        )),
        HoldReason::Organization => Some(format!(
            "{name} refused the agents' sign-in: its organization does not allow it."
        )),
        _ => None,
    }
}

/// The sign-in state a secret's state is shown as: `ok` is `signed_in`;
/// `signed_out`, `not_set` and `empty` are `signed_out` (the fix is to sign
/// in, or to point somewhere that has it); `unavailable` and `failed` are
/// `unknown`; `unchecked` stays `unchecked`.
pub fn sign_in_state(state: SecretState) -> SignInState {
    match state {
        SecretState::Ok => SignInState::SignedIn,
        SecretState::SignedOut | SecretState::NotSet | SecretState::Empty => SignInState::SignedOut,
        SecretState::Unavailable | SecretState::Failed => SignInState::Unknown,
        SecretState::Unchecked => SignInState::Unchecked,
    }
}

/// `NAME refused the sign-in: MESSAGE`: the one place the sentence is
/// written.
fn refused_sentence(name: &str, message: &str) -> String {
    format!("{name} refused the sign-in: {}", clean_message(message))
}

/// `Nothing points at NAME yet.`: the one place the sentence is written.
fn nothing_points_at(name: &str) -> String {
    format!("Nothing points at {name} yet.")
}

/// The sentence of an agents row whose sign-in is the machine's, as
/// Decision 8 writes it: the daemon speaks of itself, and of every daemon
/// on the machine.
pub fn not_assigned(program: AgentProgram) -> String {
    format!(
        "Not assigned: the agents use the {} sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.",
        program.name()
    )
}

/// What the secrets a row is made of say: the state, its sentence and when
/// it was found.
struct Reading {
    state: SignInState,
    message: Option<String>,
    checked_at: Option<DateTime<Utc>>,
}

/// The newest of some times, none counting for a secret nothing has
/// looked at.
fn newest(times: impl Iterator<Item = Option<DateTime<Utc>>>) -> Option<DateTime<Utc>> {
    times.flatten().max()
}

/// The sign-in states' worst, `None` for none.
fn worst(states: impl Iterator<Item = SignInState>) -> Option<SignInState> {
    states.reduce(SignInState::worse)
}

/// The name a person reads: `[sign_in].label`, else the plugin's name.
fn row_name(plugin: &PluginSignIn) -> String {
    plugin
        .decl
        .as_ref()
        .and_then(|decl| decl.label.clone())
        .unwrap_or_else(|| plugin.name.clone())
}

/// The plugin's `[sign_in.command]` when its lines may be shown or run: a
/// built-in plugin's only.
fn shown_command(plugin: &PluginSignIn) -> Option<&SignInCommand> {
    if !plugin.builtin {
        return None;
    }
    plugin.decl.as_ref()?.command.as_ref()
}

/// A command's `[[commands]]` label, else its name.
fn command_label(plugin: &PluginSignIn, command: &str) -> String {
    plugin
        .labels
        .get(command)
        .cloned()
        .unwrap_or_else(|| command.to_owned())
}

/// The command's name and then `args`.
fn command_line(command: &str, args: &[String]) -> Vec<String> {
    std::iter::once(command.to_owned())
        .chain(args.iter().cloned())
        .collect()
}

fn how_to_sign_in(plugin: &PluginSignIn) -> HowToSignIn {
    if let Some(command) = shown_command(plugin) {
        return HowToSignIn::Run {
            label: command_label(plugin, &command.command),
            run: command_line(&command.command, &command.sign_in),
            env: BTreeMap::new(),
            help: None,
        };
    }
    let own = plugin.decl.as_ref().and_then(|decl| decl.help.clone());
    let first_key = plugin.keys.first().and_then(|key| plugin.helps.get(key));
    HowToSignIn::Secrets {
        help: own.or_else(|| first_key.cloned()),
    }
}

fn how_to_sign_out(plugin: &PluginSignIn) -> Option<HowToSignOut> {
    let command = shown_command(plugin)?;
    let args = command.sign_out.as_ref()?;
    Some(HowToSignOut {
        label: command_label(plugin, &command.command),
        run: Some(command_line(&command.command, args)),
        env: BTreeMap::new(),
        by_daemon: false,
        help: None,
    })
}

/// The check a built-in plugin declares, if any: an installed plugin's is
/// read and never run.
fn declared_check(plugin: &PluginSignIn, name: &str) -> Option<DeclaredCheck> {
    let command = shown_command(plugin)?;
    let args = command.check.clone()?;
    Some(DeclaredCheck {
        plugin_id: plugin.plugin_id.clone(),
        name: name.to_owned(),
        command: command.command.clone(),
        label: command_label(plugin, &command.command),
        args,
        signed_out_exit: command.signed_out_exit.clone(),
    })
}

/// A plugin or provider row of `reading`.
fn plugin_or_provider_row(
    plugin: &PluginSignIn,
    kind: SignInKind,
    name: String,
    reading: Reading,
) -> SignIn {
    let word = match kind {
        SignInKind::Provider => "provider",
        _ => "plugin",
    };
    SignIn {
        id: format!("{word}:{}", plugin.plugin_id),
        kind,
        program: None,
        plugin_id: Some(plugin.plugin_id.clone()),
        name,
        state: reading.state,
        checking: false,
        message: reading.message,
        checked_at: reading.checked_at,
        sign_in: Some(how_to_sign_in(plugin)),
        sign_out: how_to_sign_out(plugin),
        agents: None,
    }
}

/// The status of each of the plugin's sign-in keys, in the manifest's
/// order; `None` for a key the overview has no status for, which counts as
/// `unchecked`.
fn key_statuses<'a>(
    plugin: &PluginSignIn,
    overview: &'a SecretsOverview,
) -> Vec<Option<&'a SecretStatus>> {
    let of = overview
        .plugins
        .iter()
        .find(|of| of.plugin_id == plugin.plugin_id);
    plugin
        .keys
        .iter()
        .map(|key| of?.secrets.iter().find(|secret| secret.key == *key))
        .collect()
}

/// The sentence of each secret that is not `ok` and has one: one, as it
/// is; several, `KEY: SENTENCE; KEY: SENTENCE`.
fn secrets_message(statuses: &[&SecretStatus]) -> Option<String> {
    let said: Vec<(&str, &str)> = statuses
        .iter()
        .filter(|secret| secret.state != SecretState::Ok)
        .filter_map(|secret| Some((secret.key.as_str(), secret.message.as_deref()?)))
        .collect();
    match said.as_slice() {
        [] => None,
        [(_, message)] => Some((*message).to_owned()),
        many => Some(
            many.iter()
                .map(|(key, message)| format!("{key}: {message}"))
                .collect::<Vec<_>>()
                .join("; "),
        ),
    }
}

/// A plugin's text when the service refused what it was given:
/// `needs_auth` with nothing missing.
fn refusal(state: &PluginState) -> Option<&str> {
    match state {
        PluginState::NeedsAuth { missing, message } if missing.is_empty() => Some(message),
        _ => None,
    }
}

/// What a plugin row's secrets say: the worst of its keys, or a refusal.
fn plugin_reading(plugin: &PluginSignIn, name: &str, overview: &SecretsOverview) -> Reading {
    let statuses = key_statuses(plugin, overview);
    let checked_at = newest(statuses.iter().map(|s| s.and_then(|s| s.checked_at)));
    if let Some(message) = refusal(&plugin.state) {
        return Reading {
            state: SignInState::Refused,
            message: Some(refused_sentence(name, message)),
            checked_at,
        };
    }
    let states = statuses
        .iter()
        .map(|s| s.map_or(SignInState::Unchecked, |s| sign_in_state(s.state)));
    let present: Vec<&SecretStatus> = statuses.iter().flatten().copied().collect();
    Reading {
        state: worst(states).unwrap_or(SignInState::Unchecked),
        message: secrets_message(&present),
        checked_at,
    }
}

/// The row of an enabled plugin that is not a provider and declares
/// `[sign_in]` or has a secret with hosts; `None` for any other plugin.
pub fn plugin_row(plugin: &PluginSignIn, overview: &SecretsOverview) -> Option<RowPlan> {
    if !plugin.enabled || plugin.provider {
        return None;
    }
    if plugin.decl.is_none() && plugin.keys.is_empty() {
        return None;
    }
    let name = row_name(plugin);
    let reading = plugin_reading(plugin, &name, overview);
    let check = RowCheck::Plugin {
        secrets_of: vec![plugin.plugin_id.clone()],
        declared: declared_check(plugin, &name),
    };
    let row = plugin_or_provider_row(plugin, SignInKind::Plugin, name, reading);
    Some(RowPlan { row, check })
}

/// One secret or variable that points at a provider.
struct Pointer<'a> {
    /// The plugin that declares the secret; `None` for an `[agent_env]`
    /// variable.
    plugin_id: Option<&'a str>,
    state: SecretState,
    message: Option<&'a str>,
    checked_at: Option<DateTime<Utc>>,
}

/// Whether `origin` is a reference to provider `id`.
fn points_at(origin: &SecretOrigin, id: &str) -> bool {
    matches!(origin, SecretOrigin::Provider { provider, .. } if provider == id)
}

/// Every secret, then every agent variable, that points at provider `id`,
/// in the overview's order.
fn pointers_at<'a>(id: &str, overview: &'a SecretsOverview) -> Vec<Pointer<'a>> {
    let secrets = overview.plugins.iter().flat_map(|of| {
        of.secrets
            .iter()
            .filter(|secret| points_at(&secret.origin, id))
            .map(|secret| Pointer {
                plugin_id: Some(of.plugin_id.as_str()),
                state: secret.state,
                message: secret.message.as_deref(),
                checked_at: secret.checked_at,
            })
    });
    let variables = overview
        .agent_env
        .iter()
        .filter(|variable| points_at(&variable.origin, id))
        .map(|variable| Pointer {
            plugin_id: None,
            state: variable.state,
            message: variable.message.as_deref(),
            checked_at: variable.checked_at,
        });
    secrets.chain(variables).collect()
}

/// A provider without a check: the worst state of what points at it, with
/// the sentence of the first pointer in that state.
fn pointer_reading(name: &str, pointers: &[Pointer<'_>]) -> Reading {
    let states = pointers.iter().map(|pointer| sign_in_state(pointer.state));
    let Some(state) = worst(states) else {
        return Reading {
            state: SignInState::Unchecked,
            message: Some(nothing_points_at(name)),
            checked_at: None,
        };
    };
    let message = pointers
        .iter()
        .find(|pointer| sign_in_state(pointer.state) == state)
        .and_then(|pointer| pointer.message)
        .map(str::to_owned);
    Reading {
        state,
        message,
        checked_at: newest(pointers.iter().map(|pointer| pointer.checked_at)),
    }
}

/// The ids of the plugins that have a secret pointing at the provider, each
/// once, in the overview's order.
fn plugins_pointing(pointers: &[Pointer<'_>]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in pointers.iter().filter_map(|pointer| pointer.plugin_id) {
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// The row of an enabled plugin that fills the secrets role; `None` for any
/// other plugin.
pub fn provider_row(plugin: &PluginSignIn, overview: &SecretsOverview) -> Option<RowPlan> {
    if !plugin.enabled || !plugin.provider {
        return None;
    }
    let name = row_name(plugin);
    let declared = declared_check(plugin, &name);
    let pointers = pointers_at(&plugin.plugin_id, overview);
    let unusable = overview
        .providers
        .iter()
        .find(|info| info.plugin_id == plugin.plugin_id && !info.usable);
    let reading = if let Some(info) = unusable {
        Reading {
            state: SignInState::Unknown,
            message: info.message.as_deref().map(clean_message),
            checked_at: None,
        }
    } else if declared.is_some() {
        Reading {
            state: SignInState::Unchecked,
            message: None,
            checked_at: None,
        }
    } else {
        pointer_reading(&name, &pointers)
    };
    let secrets_of = if declared.is_some() {
        Vec::new()
    } else {
        plugins_pointing(&pointers)
    };
    let check = RowCheck::Plugin {
        secrets_of,
        declared,
    };
    let row = plugin_or_provider_row(plugin, SignInKind::Provider, name, reading);
    Some(RowPlan { row, check })
}

/// The variable that is a program's own credential, when it is named: the
/// ones of the programs this daemon cannot run yet.
fn own_credential(program: AgentProgram, variables: &[String]) -> Option<&String> {
    let own = match program {
        AgentProgram::Agy => "GEMINI_API_KEY",
        AgentProgram::Codex => "CODEX_API_KEY",
        AgentProgram::ClaudeCode => return None,
    };
    variables.iter().find(|variable| *variable == own)
}

/// How a person signs in and out of a program's own sign-in: what is
/// assigned when it is a credential (Claude Code: a provider switch is the
/// cloud provider's secrets, else the first token variable, by the list the
/// expected method reads; agy and Codex: their own variable), which is not
/// signed out, else the program's command lines (Decision 20). A folder, a
/// switch or a routing variable is never a token's variable.
fn agents_how(facts: &AgentsFacts<'_>) -> (HowToSignIn, Option<HowToSignOut>) {
    // The daemon's own folder is the sign-in assigned: a person signs in to
    // it, whatever else `[agent_env]` names.
    if facts.assignment.choice != SignInChoice::OwnFolder {
        if let Some(how) = credential_how(facts) {
            return how;
        }
    }
    command_how(facts)
}

/// The sign-in a credential named in `[agent_env]` is, when one is: `None`
/// for none (the program's command lines say how).
fn credential_how(facts: &AgentsFacts<'_>) -> Option<(HowToSignIn, Option<HowToSignOut>)> {
    let credential = if facts.program == AgentProgram::ClaudeCode {
        let names: Vec<&str> = facts.variables.iter().map(String::as_str).collect();
        match claude::credential(&names) {
            // Credentials Claude Code resolves with its own flow (Decision
            // 11): signed in through Secrets, with no help and no sign-out.
            Credential::Provider | Credential::Resolved(_) => {
                return Some((HowToSignIn::Secrets { help: None }, None))
            }
            Credential::Token(name) => Some(name.to_owned()),
            Credential::None => None,
        }
    } else {
        own_credential(facts.program, &facts.variables).cloned()
    };
    credential.map(|variable| (HowToSignIn::Token { variable }, None))
}

/// The variable that names a program's own sign-in folder; agy keeps its
/// login for the whole user and has none.
fn folder_variable(program: AgentProgram) -> Option<&'static str> {
    match program {
        AgentProgram::ClaudeCode => CLAUDE_CODE_SIGN_IN.folder,
        AgentProgram::Codex => Some("CODEX_HOME"),
        AgentProgram::Agy => None,
    }
}

/// The variables a command line of the program runs with: the daemon's own
/// folder, with the choice `own_folder` only. A folder behind an
/// `[agent_env]` pointer is a resolved value and is never sent.
fn own_folder_env(facts: &AgentsFacts<'_>) -> BTreeMap<String, String> {
    let named =
        folder_variable(facts.program).zip(facts.folder.as_deref().and_then(|p| p.to_str()));
    match named {
        Some((variable, path)) if facts.assignment.choice == SignInChoice::OwnFolder => {
            BTreeMap::from([(variable.to_owned(), path.to_owned())])
        }
        _ => BTreeMap::new(),
    }
}

/// The program's own command lines to sign in and out (Decision 20), with
/// the daemon's own folder when that is what is assigned.
fn command_how(facts: &AgentsFacts<'_>) -> (HowToSignIn, Option<HowToSignOut>) {
    let env = own_folder_env(facts);
    let line = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        command_line(facts.command, &args)
    };
    let sign_in = |run: Vec<String>| HowToSignIn::Run {
        label: facts.label.to_owned(),
        run,
        env: env.clone(),
        help: None,
    };
    // Only Claude Code's sign-out runs, and only in the daemon's own folder:
    // anywhere else it signs the whole user out on that machine.
    let by_daemon = facts.program == AgentProgram::ClaudeCode && !env.is_empty();
    let sign_out = |run: Option<Vec<String>>, help: Option<String>| HowToSignOut {
        label: facts.label.to_owned(),
        run,
        env: env.clone(),
        by_daemon,
        help,
    };
    match facts.program {
        AgentProgram::ClaudeCode => (
            sign_in(line(&["auth", "login"])),
            Some(sign_out(Some(line(&["auth", "logout"])), None)),
        ),
        AgentProgram::Agy => (
            sign_in(line(&[])),
            Some(sign_out(
                None,
                Some(format!("Run {}, then type /logout.", facts.command)),
            )),
        ),
        AgentProgram::Codex => {
            let login: &[&str] = if env.is_empty() {
                &["login"]
            } else {
                &["login", "-c", "cli_auth_credentials_store=file"]
            };
            (
                sign_in(line(login)),
                Some(sign_out(Some(line(&["logout"])), None)),
            )
        }
    }
}

/// The state, the sentence and the check of an agents row before anything
/// has looked: Claude Code is checked, a program this daemon cannot run
/// says so and runs nothing, another program that can run is not checked
/// by this build.
fn agents_start(program: AgentProgram) -> (SignInState, Option<String>, RowCheck) {
    if program == AgentProgram::ClaudeCode {
        (SignInState::Unchecked, None, RowCheck::ClaudeCode)
    } else if !can_run(program) {
        let message = Unusable::Unsupported { program }.for_message();
        (SignInState::Unknown, Some(message), RowCheck::None)
    } else {
        (SignInState::Unchecked, None, RowCheck::None)
    }
}

/// The state and sentence an agents row starts with, once what it knows of
/// the program's hold and of a gone assignment is told: the worse of those
/// and `state`, with that one's sentence. A hold that says nothing of the
/// sign-in (a limit, failing runs) changes nothing.
fn start_with_hold(
    facts: &AgentsFacts<'_>,
    state: SignInState,
    message: Option<String>,
) -> (SignInState, Option<String>) {
    let program = facts.program;
    // A program this daemon cannot run keeps saying so: its row is never
    // checked, and a pointer that is gone is not what stops it.
    let runs = can_run(program);
    let from_gone = (facts.gone && runs).then(|| {
        (
            SignInState::SignedOut,
            hold_sentence(program, HoldReason::Gone, true),
        )
    });
    let from_hold = facts.hold.as_ref().and_then(|hold| {
        // Whatever its hold says, a program that cannot run says so (the
        // hold itself stays on the row).
        if !runs {
            return None;
        }
        let state = hold_state(hold.reason)?;
        Some((state, hold_sentence(program, hold.reason, hold.owned)))
    });
    // The gone sentence is told first: it is the more specific of two that
    // read `signed_out`.
    [from_gone, from_hold].into_iter().flatten().fold(
        (state, message),
        |(state, message), (told, sentence)| {
            if told != state && told.worse(state) == told {
                (told, Some(sentence))
            } else {
                (state, message)
            }
        },
    )
}

/// The row of one agent program in use: the machine's sign-in until a
/// check says more, and what is assigned and what holds the program told.
pub fn agents_row(facts: &AgentsFacts<'_>) -> RowPlan {
    let (state, message, check) = agents_start(facts.program);
    let (state, message) = start_with_hold(facts, state, message);
    let (sign_in, sign_out) = agents_how(facts);
    let row = SignIn {
        id: format!("agents:{}", facts.program.adapter()),
        kind: SignInKind::Agents,
        program: Some(facts.program),
        plugin_id: None,
        name: facts.program.name().to_owned(),
        state,
        checking: false,
        message,
        checked_at: None,
        sign_in: Some(sign_in),
        sign_out,
        agents: Some(agents_part(facts)),
    };
    RowPlan { row, check }
}

/// What an agents row says of its agents' sign-in before a check or a turn
/// has added to it: the assignment, the daemon's own folder, the hold.
fn agents_part(facts: &AgentsFacts<'_>) -> AgentsSignIn {
    let own = facts.assignment.choice == SignInChoice::OwnFolder;
    AgentsSignIn {
        choice: facts.assignment.choice,
        variables: facts.variables.clone(),
        folder: facts
            .folder
            .as_deref()
            .filter(|_| own)
            .and_then(|path| path.to_str())
            .map(str::to_owned),
        label: facts.assignment.label.clone(),
        assigned_on: facts.assignment.assigned_on,
        auth_method: None,
        account: None,
        ends_at: None,
        ends_by: None,
        last_turn: None,
        hold: facts.hold.as_ref().map(|hold| SignInHold {
            reason: hold.reason.into(),
            since: hold.since,
        }),
    }
}

/// The place of a row: agents by program, then providers by name, then
/// plugins by name.
fn order_key(row: &SignIn) -> (u8, usize, String, String) {
    let place = |program: Option<AgentProgram>| {
        AgentProgram::ALL
            .iter()
            .position(|p| Some(*p) == program)
            .unwrap_or(AgentProgram::ALL.len())
    };
    match row.kind {
        SignInKind::Agents => (0, place(row.program), String::new(), row.id.clone()),
        SignInKind::Provider => (1, 0, row.name.to_lowercase(), row.id.clone()),
        SignInKind::Plugin => (2, 0, row.name.to_lowercase(), row.id.clone()),
        SignInKind::App => (3, 0, row.name.to_lowercase(), row.id.clone()),
    }
}

/// `rows` in the design's order: agents rows by program (Claude Code, agy,
/// Codex), then providers by name, then plugins by name.
pub fn ordered(mut rows: Vec<RowPlan>) -> Vec<RowPlan> {
    rows.sort_by_cached_key(|plan| order_key(&plan.row));
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::{DateTime, Utc};
    use smithagents_core::plugin::PluginState;
    use smithagents_core::secrets::{
        AgentVariable, FileState, FileStatus, PluginSecrets, ProviderInfo, SecretOrigin,
        SecretStatus,
    };
    use smithagents_core::sign_ins::{HowToSignIn, SignInChoice, SignInHoldReason, SignInKind};
    use smithagents_plugin_protocol::{Manifest, SignInDecl};

    use super::*;
    use crate::sign_ins::{DeclaredCheck, RowCheck};

    /// A small manifest of the shape of the built-in GitHub plugin: a
    /// command, a secret taken from it, and a `[sign_in]` table.
    const GITHUB_LIKE: &str = "id = \"github\"\nname = \"GitHub\"\nversion = \"0.1.0\"\n\
        contract = 1\nhost = \"in-process\"\nhosts = [\"api.github.com\"]\n\n\
        [[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n\n\
        [[secrets]]\nkey = \"token\"\nlabel = \"GitHub sign-in\"\nhelp = \"Run: gh auth login\"\n\
        hosts = [\"api.github.com\"]\n\n\
        [sign_in.command]\ncommand = \"gh\"\nsign_in = [\"auth\", \"login\"]\n\
        sign_out = [\"auth\", \"logout\"]\n";

    /// The fake vault's manifest and its `[sign_in]`: no secrets, a check.
    const VAULT_LIKE: &str = "id = \"fake-vault\"\nname = \"Fake Vault\"\nversion = \"0.1.0\"\n\
        contract = 1\nhost = \"in-process\"\nhosts = [\"vault.example\"]\n\n\
        [[commands]]\nname = \"fake-vault\"\nlabel = \"Fake Vault CLI\"\n\
        env = { FAKE_VAULT_CONFIG = \"config\" }\n\n\
        [[secrets]]\nkey = \"config\"\nlabel = \"Device configuration\"\n\n\
        [sign_in]\nlabel = \"Fake Vault\"\nsecrets = []\n\
        help = \"Sign in with the Fake Vault CLI where the daemon runs.\"\n\n\
        [sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\n\
        sign_out = [\"logout\"]\ncheck = [\"status\"]\nsigned_out_exit = [4]\n";

    /// A provider with no `[sign_in]` of its own.
    const PLAIN_VAULT: &str = "id = \"plain-vault\"\nname = \"Plain Vault\"\nversion = \"0.1.0\"\n\
        contract = 1\nhost = \"in-process\"\n\n\
        [[commands]]\nname = \"plain-vault\"\nlabel = \"Plain Vault CLI\"\n";

    /// A plugin's facts, built the way `PluginSignIn::of` builds them from a
    /// manifest's text.
    fn from_manifest(text: &str, provider: bool) -> PluginSignIn {
        let manifest = Manifest::parse(text).unwrap();
        let decl = manifest.sign_in().cloned();
        let keys = match &decl {
            Some(decl) => decl.secret_keys(manifest.secrets()),
            None => manifest
                .secrets()
                .iter()
                .filter(|s| !s.hosts.is_empty())
                .map(|s| s.key.clone())
                .collect(),
        };
        PluginSignIn {
            plugin_id: manifest.id().to_string(),
            name: manifest.name().to_owned(),
            builtin: true,
            enabled: true,
            provider,
            state: PluginState::Ready,
            decl,
            keys,
            helps: manifest
                .secrets()
                .iter()
                .filter_map(|s| Some((s.key.clone(), s.help.clone()?)))
                .collect(),
            labels: manifest
                .commands()
                .iter()
                .map(|c| (c.name.clone(), c.label.clone()))
                .collect(),
        }
    }

    fn github_like() -> PluginSignIn {
        from_manifest(GITHUB_LIKE, false)
    }

    fn vault_facts() -> PluginSignIn {
        from_manifest(VAULT_LIKE, true)
    }

    fn plain_vault() -> PluginSignIn {
        from_manifest(PLAIN_VAULT, true)
    }

    fn facts(
        id: &str,
        name: &str,
        decl: Option<SignInDecl>,
        keys: &[&str],
        helps: &[(&str, &str)],
    ) -> PluginSignIn {
        PluginSignIn {
            plugin_id: id.into(),
            name: name.into(),
            builtin: true,
            enabled: true,
            provider: false,
            state: PluginState::Ready,
            decl,
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
            helps: helps
                .iter()
                .map(|(k, h)| ((*k).to_owned(), (*h).to_owned()))
                .collect(),
            labels: BTreeMap::new(),
        }
    }

    fn installed(mut plugin: PluginSignIn) -> PluginSignIn {
        plugin.builtin = false;
        plugin
    }

    fn disabled(mut plugin: PluginSignIn) -> PluginSignIn {
        plugin.enabled = false;
        plugin.state = PluginState::Disabled;
        plugin
    }

    fn with_state(mut plugin: PluginSignIn, state: PluginState) -> PluginSignIn {
        plugin.state = state;
        plugin
    }

    fn secret(key: &str, state: SecretState, message: Option<&str>) -> SecretStatus {
        SecretStatus {
            key: key.into(),
            label: key.into(),
            help: None,
            origin: SecretOrigin::None,
            state,
            message: message.map(str::to_owned),
            checked_at: None,
            git_hosts: Vec::new(),
        }
    }

    fn at(text: &str) -> Option<DateTime<Utc>> {
        Some(text.parse().unwrap())
    }

    fn overview(plugins: &[(&str, &[SecretStatus])]) -> SecretsOverview {
        SecretsOverview {
            file: FileStatus {
                state: FileState::Ok,
                message: None,
            },
            providers: vec![],
            plugins: plugins
                .iter()
                .map(|(id, secrets)| PluginSecrets {
                    plugin_id: (*id).into(),
                    name: (*id).into(),
                    secrets: secrets.to_vec(),
                })
                .collect(),
            agent_env: vec![],
            container_git: None,
            unused: vec![],
        }
    }

    fn provider_info(plugin_id: &str, usable: bool, message: Option<&str>) -> ProviderInfo {
        ProviderInfo {
            plugin_id: plugin_id.into(),
            name: plugin_id.into(),
            usable,
            message: message.map(str::to_owned),
            reference_label: "Path".into(),
            reference_example: None,
        }
    }

    fn overview_with_provider(usable: bool, message: Option<&str>) -> SecretsOverview {
        let mut o = overview(&[]);
        o.providers = vec![provider_info("fake-vault", usable, message)];
        o
    }

    /// A secret that points at the provider `fake-vault`.
    fn pointing(key: &str, state: SecretState, message: Option<&str>) -> SecretStatus {
        SecretStatus {
            origin: SecretOrigin::Provider {
                provider: "fake-vault".into(),
                reference: "path/to/it".into(),
            },
            ..secret(key, state, message)
        }
    }

    fn claude_facts() -> AgentsFacts<'static> {
        AgentsFacts {
            program: AgentProgram::ClaudeCode,
            label: "Claude Code",
            command: "claude",
            variables: vec![],
            assignment: Assignment::default(),
            folder: None,
            hold: None,
            gone: false,
        }
    }

    /// The facts of `program` with `choice` assigned and `folder` the daemon's
    /// own folder.
    fn assigned(
        program: AgentProgram,
        choice: SignInChoice,
        folder: Option<&str>,
    ) -> AgentsFacts<'static> {
        let (label, command) = match program {
            AgentProgram::ClaudeCode => ("Claude Code", "claude"),
            AgentProgram::Agy => ("agy", "agy"),
            AgentProgram::Codex => ("Codex", "codex"),
        };
        AgentsFacts {
            program,
            label,
            command,
            variables: vec![],
            assignment: Assignment {
                choice,
                ..Assignment::default()
            },
            folder: folder.map(PathBuf::from),
            hold: None,
            gone: false,
        }
    }

    /// Claude Code with `names` in `[agent_env]` and `choice` assigned.
    fn assigned_with_variables(choice: SignInChoice, names: &[&str]) -> AgentsFacts<'static> {
        AgentsFacts {
            variables: names.iter().map(|name| (*name).to_owned()).collect(),
            ..assigned(AgentProgram::ClaudeCode, choice, None)
        }
    }

    #[test]
    fn an_own_folder_row_shows_the_daemons_folder_in_its_lines_and_a_pointer_to_one_never() {
        let own = agents_row(&assigned(
            AgentProgram::ClaudeCode,
            SignInChoice::OwnFolder,
            Some("/path/to/home/claude-config"),
        ));
        let Some(HowToSignIn::Run { env, run, .. }) = own.row.sign_in else {
            panic!("no run line")
        };
        assert_eq!(
            (run, env.get("CLAUDE_CONFIG_DIR").map(String::as_str)),
            (
                vec!["claude".into(), "auth".into(), "login".into()],
                Some("/path/to/home/claude-config")
            )
        );
        let out = own.row.sign_out.unwrap();
        assert!(out.by_daemon && out.env.contains_key("CLAUDE_CONFIG_DIR"));
        assert_eq!(
            own.row.agents.unwrap().folder.as_deref(),
            Some("/path/to/home/claude-config")
        );
        let behind = agents_row(&assigned_with_variables(
            SignInChoice::Secrets,
            &["CLAUDE_CONFIG_DIR"],
        ));
        let Some(HowToSignIn::Run { env, .. }) = behind.row.sign_in else {
            panic!("no run line")
        };
        assert!(
            env.is_empty(),
            "a folder behind a pointer is a resolved value: never on the wire"
        );
        assert!(behind.row.agents.unwrap().folder.is_none());
        let codex = agents_row(&assigned(
            AgentProgram::Codex,
            SignInChoice::OwnFolder,
            Some("/path/to/home/codex-home"),
        ));
        let Some(HowToSignIn::Run { run, env, .. }) = codex.row.sign_in else {
            panic!("no run line")
        };
        assert_eq!(
            run,
            ["codex", "login", "-c", "cli_auth_credentials_store=file"]
        );
        assert_eq!(
            env.get("CODEX_HOME").map(String::as_str),
            Some("/path/to/home/codex-home")
        );
        assert!(
            !codex.row.sign_out.unwrap().by_daemon,
            "no sign-out of Codex runs until its adapter exists"
        );
    }

    #[test]
    fn a_token_named_beside_an_own_folder_leaves_the_run_command_and_stays_listed() {
        let facts = AgentsFacts {
            variables: vec!["CLAUDE_CODE_OAUTH_TOKEN".into()],
            ..assigned(
                AgentProgram::ClaudeCode,
                SignInChoice::OwnFolder,
                Some("/path/to/home/claude-config"),
            )
        };
        let row = agents_row(&facts).row;
        let Some(HowToSignIn::Run { run, env, .. }) = row.sign_in else {
            panic!("the sign-in line is not the run command: {:?}", row.sign_in)
        };
        assert_eq!(run, ["claude", "auth", "login"]);
        assert_eq!(
            env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
            Some("/path/to/home/claude-config")
        );
        assert_eq!(
            row.agents.map(|agents| agents.variables),
            Some(vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()]),
            "the token stays listed in the row's variables"
        );
    }

    #[test]
    fn a_secrets_choice_with_no_variable_keeps_the_cannot_run_sentence_of_a_program_this_daemon_cannot_run(
    ) {
        for (program, sentence) in [
            (AgentProgram::Codex, "This daemon cannot run Codex yet."),
            (AgentProgram::Agy, "This daemon cannot run agy yet."),
        ] {
            let row = agents_row(&AgentsFacts {
                gone: true,
                ..assigned(program, SignInChoice::Secrets, None)
            })
            .row;
            assert_eq!(
                (row.state, row.message.as_deref()),
                (SignInState::Unknown, Some(sentence))
            );
            // The `gone` hold the sign-in service sets (a polish pass under a
            // default of this program asks its environment before the
            // harness refuses it) says nothing more than the sentence does.
            let held = agents_row(&AgentsFacts {
                gone: true,
                hold: Some(HoldView {
                    reason: HoldReason::Gone,
                    since: "2026-12-06T10:00:00Z".parse().unwrap(),
                    owned: true,
                    origin: Origin::Check,
                    digest: Some("a".repeat(64)),
                }),
                ..assigned(program, SignInChoice::Secrets, None)
            })
            .row;
            assert_eq!(
                (held.state, held.message.as_deref()),
                (SignInState::Unknown, Some(sentence))
            );
            assert!(held.agents.is_some_and(|agents| agents.hold.is_some()));
        }
        // A program that runs still says the pointer is gone.
        let claude = agents_row(&AgentsFacts {
            gone: true,
            ..assigned(AgentProgram::ClaudeCode, SignInChoice::Secrets, None)
        })
        .row;
        assert_eq!(claude.state, SignInState::SignedOut);
    }

    #[test]
    fn the_credential_names_beyond_the_three_tokens_are_signed_in_in_secrets() {
        let how =
            |names: &[&str]| agents_how(&assigned_with_variables(SignInChoice::Secrets, names));
        for set in [
            ["ANTHROPIC_PROFILE"],
            ["ANTHROPIC_FEDERATION_RULE_ID"],
            ["ANTHROPIC_IDENTITY_TOKEN_FILE"],
            ["CLAUDE_CODE_OAUTH_REFRESH_TOKEN"],
        ] {
            assert_eq!(how(&set).0, HowToSignIn::Secrets { help: None });
            assert!(how(&set).1.is_none());
        }
        assert!(matches!(
            how(&["ANTHROPIC_PROFILE", "CLAUDE_CODE_OAUTH_TOKEN"]).0,
            HowToSignIn::Token { variable } if variable == "CLAUDE_CODE_OAUTH_TOKEN"
        ));
        assert!(matches!(
            how(&["AWS_BEARER_TOKEN_BEDROCK"]).0,
            HowToSignIn::Run { .. }
        ));
    }

    #[test]
    fn a_hold_prints_its_reason_and_never_its_digest() {
        let view = HoldView {
            reason: HoldReason::OtherSignIn,
            since: "2026-12-06T10:00:00Z".parse().unwrap(),
            owned: true,
            origin: Origin::Turn,
            digest: Some("0123abcd".into()),
        };
        let printed = format!("{view:?}");
        assert!(printed.contains("OtherSignIn") && !printed.contains("0123abcd"));
        assert!(printed.contains("digest: Some(..)"), "{printed}");
    }

    #[test]
    fn a_hold_and_a_gone_assignment_make_the_row_worse_and_say_why() {
        let held = |reason, owned| AgentsFacts {
            hold: Some(HoldView {
                reason,
                since: "2026-12-06T10:00:00Z".parse().unwrap(),
                owned,
                origin: Origin::Check,
                digest: None,
            }),
            ..claude_facts()
        };
        let row = agents_row(&held(HoldReason::SignedOut, true)).row;
        assert_eq!(row.state, SignInState::SignedOut);
        assert_eq!(
            row.message.as_deref(),
            Some("Claude Code is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now.")
        );
        let hold = row.agents.unwrap().hold.unwrap();
        assert_eq!(hold.reason, SignInHoldReason::SignedOut);
        // A hold E1 set alone keeps E1's sentence for `refused`.
        let alone = agents_row(&held(HoldReason::Refused, false)).row;
        assert_eq!(alone.state, SignInState::Refused);
        assert!(alone
            .message
            .as_deref()
            .is_some_and(|m| m.contains("press Try again in Settings, Agent defaults")));
        // A limit says nothing of the sign-in: the row stays as it was.
        let limit = agents_row(&held(HoldReason::Limit, false)).row;
        assert_eq!(limit.state, SignInState::Unchecked);
        assert_eq!(
            limit.agents.unwrap().hold.unwrap().reason,
            SignInHoldReason::Limit
        );
        let gone = agents_row(&AgentsFacts {
            gone: true,
            ..assigned(AgentProgram::ClaudeCode, SignInChoice::Secrets, None)
        })
        .row;
        assert_eq!(gone.state, SignInState::SignedOut);
        assert!(gone
            .message
            .as_deref()
            .is_some_and(|m| m.starts_with("the sign-in assigned to Claude Code cannot be found")));
        // The assignment's label and day are on the row.
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let labelled = agents_row(&AgentsFacts {
            assignment: Assignment {
                choice: SignInChoice::Secrets,
                label: Some("Max (personal)".into()),
                assigned_on: Some(day),
            },
            ..claude_facts()
        })
        .row
        .agents
        .unwrap();
        assert_eq!(
            (
                labelled.choice,
                labelled.label.as_deref(),
                labelled.assigned_on
            ),
            (SignInChoice::Secrets, Some("Max (personal)"), Some(day))
        );
    }

    #[test]
    fn a_plugin_without_a_sign_in_table_has_a_row_of_its_secrets() {
        let plain = facts(
            "jira",
            "Jira",
            None,
            &["token"],
            &[("token", "Point the token in Secrets.")],
        );
        let o = overview(&[(
            "jira",
            &[secret("token", SecretState::NotSet, Some("nothing is set"))],
        )]);
        let plan = plugin_row(&plain, &o).unwrap();
        assert_eq!(
            (plan.row.id.as_str(), plan.row.kind, plan.row.state),
            ("plugin:jira", SignInKind::Plugin, SignInState::SignedOut)
        );
        assert_eq!(plan.row.message.as_deref(), Some("nothing is set"));
        assert_eq!(
            plan.row.sign_in,
            Some(HowToSignIn::Secrets {
                help: Some("Point the token in Secrets.".into())
            })
        );
        assert_eq!(
            (plan.row.sign_out.clone(), plan.check),
            (
                None,
                RowCheck::Plugin {
                    secrets_of: vec!["jira".into()],
                    declared: None
                }
            )
        );
        assert_eq!(
            (plan.row.name.as_str(), plan.row.plugin_id.as_deref()),
            ("Jira", Some("jira"))
        );
        assert!(!plan.row.checking && plan.row.agents.is_none() && plan.row.program.is_none());
    }

    #[test]
    fn a_plugin_with_no_secret_with_hosts_and_no_sign_in_has_no_row() {
        let bare = facts("bare", "Bare", None, &[], &[]);
        assert_eq!(plugin_row(&bare, &overview(&[])), None);
    }

    #[test]
    fn github_s_row_shows_its_commands_and_checks_through_its_secret() {
        let o = overview(&[("github", &[secret("token", SecretState::Ok, None)])]);
        let plan = plugin_row(&github_like(), &o).unwrap();
        assert_eq!(
            (plan.row.state, plan.row.message.clone()),
            (SignInState::SignedIn, None)
        );
        assert_eq!(plan.row.name, "GitHub");
        assert_eq!(
            plan.row.sign_in,
            Some(HowToSignIn::Run {
                label: "GitHub CLI".into(),
                run: vec!["gh".into(), "auth".into(), "login".into()],
                env: BTreeMap::new(),
                help: None
            })
        );
        let out = plan.row.sign_out.unwrap();
        assert_eq!(
            (out.label.as_str(), out.run, out.by_daemon, out.help),
            (
                "GitHub CLI",
                Some(vec!["gh".into(), "auth".into(), "logout".into()]),
                false,
                None
            )
        );
        assert_eq!(
            plan.check,
            RowCheck::Plugin {
                secrets_of: vec!["github".into()],
                declared: None
            }
        );
    }

    #[test]
    fn the_worst_secret_decides_and_a_refusal_is_worst_of_all() {
        let two = facts("jira", "Jira", None, &["a", "b"], &[]);
        let row = |a: SecretState, b: SecretState| {
            plugin_row(
                &two,
                &overview(&[(
                    "jira",
                    &[
                        secret("a", a, (a != SecretState::Ok).then_some("a is wrong")),
                        secret("b", b, (b != SecretState::Ok).then_some("b is wrong")),
                    ],
                )]),
            )
            .unwrap()
            .row
        };
        let one = row(SecretState::Ok, SecretState::Unavailable);
        assert_eq!(
            (one.state, one.message.as_deref()),
            (SignInState::Unknown, Some("b is wrong"))
        );
        let both = row(SecretState::SignedOut, SecretState::Unavailable);
        assert_eq!(
            (both.state, both.message.as_deref()),
            (SignInState::SignedOut, Some("a: a is wrong; b: b is wrong"))
        );
        let fine = row(SecretState::Ok, SecretState::Ok);
        assert_eq!((fine.state, fine.message), (SignInState::SignedIn, None));

        let all_ok = overview(&[(
            "jira",
            &[
                secret("a", SecretState::Ok, None),
                secret("b", SecretState::Ok, None),
            ],
        )]);
        let refused = with_state(
            two.clone(),
            PluginState::NeedsAuth {
                missing: vec![],
                message: "bad\ncredentials".into(),
            },
        );
        let r = plugin_row(&refused, &all_ok).unwrap().row;
        assert_eq!(
            (r.state, r.message.as_deref()),
            (
                SignInState::Refused,
                Some("Jira refused the sign-in: bad credentials")
            )
        );
        let missing = with_state(
            two,
            PluginState::NeedsAuth {
                missing: vec!["b".into()],
                message: "b is not set".into(),
            },
        );
        let o = overview(&[(
            "jira",
            &[
                secret("a", SecretState::Ok, None),
                secret("b", SecretState::NotSet, Some("b is not set")),
            ],
        )]);
        let m = plugin_row(&missing, &o).unwrap().row;
        assert_eq!(
            (m.state, m.message.as_deref()),
            (SignInState::SignedOut, Some("b is not set")),
            "a missing key: the secrets decide"
        );
    }

    #[test]
    fn a_refusal_s_text_is_cleaned_and_cut() {
        let long = format!("bad\u{7}{}", "x".repeat(5000));
        let refused = with_state(
            facts("jira", "Jira", None, &["a"], &[]),
            PluginState::NeedsAuth {
                missing: vec![],
                message: long,
            },
        );
        let o = overview(&[("jira", &[secret("a", SecretState::Ok, None)])]);
        let message = plugin_row(&refused, &o).unwrap().row.message.unwrap();
        assert!(
            message.starts_with("Jira refused the sign-in: bad x"),
            "{message}"
        );
        assert!(
            message.len() < 1100 && !message.contains('\u{7}'),
            "{}",
            message.len()
        );
    }

    #[test]
    fn a_row_s_time_is_the_newest_of_its_secrets() {
        let two = facts("jira", "Jira", None, &["a", "b"], &[]);
        let o = overview(&[(
            "jira",
            &[
                SecretStatus {
                    checked_at: at("2026-12-05T10:00:00Z"),
                    ..secret("a", SecretState::Ok, None)
                },
                SecretStatus {
                    checked_at: at("2026-12-05T10:05:00Z"),
                    ..secret("b", SecretState::Ok, None)
                },
            ],
        )]);
        assert_eq!(
            plugin_row(&two, &o).unwrap().row.checked_at,
            at("2026-12-05T10:05:00Z")
        );
    }

    #[test]
    fn an_installed_plugin_shows_its_help_only_and_runs_nothing() {
        let o = overview(&[("github", &[secret("token", SecretState::Ok, None)])]);
        let plan = plugin_row(&installed(github_like()), &o).unwrap();
        assert_eq!(
            plan.row.sign_in,
            Some(HowToSignIn::Secrets {
                help: Some("Run: gh auth login".into())
            })
        );
        assert_eq!(plan.row.sign_out, None);
        assert!(matches!(
            plan.check,
            RowCheck::Plugin { declared: None, .. }
        ));
        // an installed provider's declared check is never run either
        let vault = provider_row(
            &installed(vault_facts()),
            &overview_with_provider(true, None),
        )
        .unwrap();
        assert!(matches!(
            vault.check,
            RowCheck::Plugin { declared: None, .. }
        ));
        assert_eq!(
            vault.row.sign_in,
            Some(HowToSignIn::Secrets {
                help: Some("Sign in with the Fake Vault CLI where the daemon runs.".into())
            })
        );
    }

    #[test]
    fn a_provider_row_comes_from_its_check_or_what_points_at_it() {
        let vault = vault_facts();
        let plan = provider_row(&vault, &overview_with_provider(true, None)).unwrap();
        assert_eq!(
            (
                plan.row.id.as_str(),
                plan.row.name.as_str(),
                plan.row.state,
                plan.row.kind
            ),
            (
                "provider:fake-vault",
                "Fake Vault",
                SignInState::Unchecked,
                SignInKind::Provider
            )
        );
        assert_eq!(
            plan.check,
            RowCheck::Plugin {
                secrets_of: vec![],
                declared: Some(DeclaredCheck {
                    plugin_id: "fake-vault".into(),
                    name: "Fake Vault".into(),
                    command: "fake-vault".into(),
                    label: "Fake Vault CLI".into(),
                    args: vec!["status".into()],
                    signed_out_exit: vec![4]
                })
            }
        );
        assert_eq!(
            plan.row.sign_in,
            Some(HowToSignIn::Run {
                label: "Fake Vault CLI".into(),
                run: vec!["fake-vault".into(), "login".into()],
                env: BTreeMap::new(),
                help: None
            })
        );
        assert_eq!(
            plan.row.sign_out.unwrap().run,
            Some(vec!["fake-vault".into(), "logout".into()])
        );
        // unusable: unknown with A1's sentence
        let sentence = "Fake Vault needs Fake Vault CLI (fake-vault): not installed";
        let off = provider_row(&vault, &overview_with_provider(false, Some(sentence))).unwrap();
        assert_eq!(
            (off.row.state, off.row.message.as_deref()),
            (SignInState::Unknown, Some(sentence))
        );
    }

    #[test]
    fn a_provider_without_a_check_is_the_worst_of_what_points_at_it() {
        let plain = plain_vault();
        let mut o = overview(&[]);
        o.providers = vec![provider_info("plain-vault", true, None)];
        // nothing points at it
        let none = provider_row(&plain, &o).unwrap();
        assert_eq!(
            (
                none.row.state,
                none.row.message.as_deref(),
                none.row.name.as_str()
            ),
            (
                SignInState::Unchecked,
                Some("Nothing points at Plain Vault yet."),
                "Plain Vault"
            )
        );
        assert_eq!(
            none.check,
            RowCheck::Plugin {
                secrets_of: vec![],
                declared: None
            }
        );
        assert_eq!(none.row.sign_in, Some(HowToSignIn::Secrets { help: None }));
        // secrets and an agent variable point at it
        let pointer = |key: &str, state, message| SecretStatus {
            origin: SecretOrigin::Provider {
                provider: "plain-vault".into(),
                reference: "path/to/it".into(),
            },
            checked_at: at("2026-12-05T10:00:00Z"),
            ..secret(key, state, message)
        };
        let mut o = overview(&[
            (
                "jira",
                &[
                    pointer("token", SecretState::Ok, None),
                    secret("other", SecretState::Failed, Some("not about the vault")),
                ],
            ),
            (
                "github",
                &[pointer(
                    "token",
                    SecretState::NotSet,
                    Some("the vault has nothing at that path"),
                )],
            ),
        ]);
        o.providers = vec![provider_info("plain-vault", true, None)];
        o.agent_env = vec![AgentVariable {
            name: "ANTHROPIC_API_KEY".into(),
            origin: SecretOrigin::Provider {
                provider: "plain-vault".into(),
                reference: "path/to/key".into(),
            },
            state: SecretState::Failed,
            message: Some("the vault failed".into()),
            checked_at: at("2026-12-05T10:09:00Z"),
            warning: None,
        }];
        let worst = provider_row(&plain, &o).unwrap();
        assert_eq!(
            (
                worst.row.state,
                worst.row.message.as_deref(),
                worst.row.checked_at
            ),
            (
                SignInState::SignedOut,
                Some("the vault has nothing at that path"),
                at("2026-12-05T10:09:00Z")
            )
        );
        assert_eq!(
            worst.check,
            RowCheck::Plugin {
                secrets_of: vec!["jira".into(), "github".into()],
                declared: None
            }
        );
        // only the variable points at it, and it failed: unknown, its sentence
        o.plugins.clear();
        let only = provider_row(&plain, &o).unwrap();
        assert_eq!(
            (only.row.state, only.row.message.as_deref()),
            (SignInState::Unknown, Some("the vault failed"))
        );
        assert_eq!(
            only.check,
            RowCheck::Plugin {
                secrets_of: vec![],
                declared: None
            }
        );
    }

    #[test]
    fn a_secret_that_points_at_a_provider_with_a_check_does_not_change_its_row() {
        let mut o = overview(&[("jira", &[pointing("token", SecretState::NotSet, Some("x"))])]);
        o.providers = vec![provider_info("fake-vault", true, None)];
        let plan = provider_row(&vault_facts(), &o).unwrap();
        assert_eq!(
            (plan.row.state, plan.row.message, plan.row.checked_at),
            (SignInState::Unchecked, None, None)
        );
    }

    #[test]
    fn a_disabled_plugin_has_no_row() {
        let o = overview(&[("github", &[secret("token", SecretState::Ok, None)])]);
        assert_eq!(plugin_row(&disabled(github_like()), &o), None);
        assert_eq!(
            provider_row(
                &disabled(vault_facts()),
                &overview_with_provider(true, None)
            ),
            None
        );
    }

    #[test]
    fn a_plugin_is_a_provider_row_or_a_plugin_row_never_both() {
        let o = overview(&[("github", &[secret("token", SecretState::Ok, None)])]);
        assert_eq!(provider_row(&github_like(), &o), None);
        assert_eq!(
            plugin_row(&vault_facts(), &overview_with_provider(true, None)),
            None
        );
    }

    #[test]
    fn each_program_in_use_has_an_agents_row() {
        let claude = agents_row(&claude_facts());
        assert_eq!(
            (
                claude.row.id.as_str(),
                claude.row.state,
                claude.check.clone()
            ),
            (
                "agents:claude_code",
                SignInState::Unchecked,
                RowCheck::ClaudeCode
            )
        );
        assert_eq!(
            (
                claude.row.kind,
                claude.row.program,
                claude.row.plugin_id.clone(),
                claude.row.name.as_str(),
                claude.row.message.clone()
            ),
            (
                SignInKind::Agents,
                Some(AgentProgram::ClaudeCode),
                None,
                "Claude Code",
                None
            )
        );
        let agents = claude.row.agents.clone().unwrap();
        assert_eq!(agents.choice, SignInChoice::Machine);
        assert_eq!(
            (agents.variables, agents.folder, agents.account, agents.hold),
            (vec![], None, None, None)
        );
        assert_eq!(
            claude.row.sign_in,
            Some(HowToSignIn::Run {
                label: "Claude Code".into(),
                run: vec!["claude".into(), "auth".into(), "login".into()],
                env: BTreeMap::new(),
                help: None
            })
        );
        let out = claude.row.sign_out.unwrap();
        assert_eq!(
            (out.run, out.by_daemon, out.help),
            (
                Some(vec!["claude".into(), "auth".into(), "logout".into()]),
                false,
                None
            )
        );
    }

    #[test]
    fn a_sign_in_variable_in_effect_is_a_token_and_not_signed_out() {
        let token = agents_row(&AgentsFacts {
            variables: vec!["CLAUDE_CODE_OAUTH_TOKEN".into()],
            ..claude_facts()
        });
        assert_eq!(
            (token.row.sign_in, token.row.sign_out),
            (
                Some(HowToSignIn::Token {
                    variable: "CLAUDE_CODE_OAUTH_TOKEN".into()
                }),
                None
            )
        );
        assert_eq!(
            token.row.agents.unwrap().variables,
            ["CLAUDE_CODE_OAUTH_TOKEN"]
        );
    }

    #[test]
    fn a_program_this_daemon_cannot_run_is_unknown_and_runs_nothing() {
        let codex = agents_row(&assigned(AgentProgram::Codex, SignInChoice::Machine, None));
        assert_eq!(
            (
                codex.row.state,
                codex.row.message.as_deref(),
                codex.check.clone()
            ),
            (
                SignInState::Unknown,
                Some("This daemon cannot run Codex yet."),
                RowCheck::None
            )
        );
        assert_eq!(
            codex.row.sign_in,
            Some(HowToSignIn::Run {
                label: "Codex".into(),
                run: vec!["codex".into(), "login".into()],
                env: BTreeMap::new(),
                help: None
            })
        );
        assert_eq!(
            codex.row.sign_out.unwrap().run,
            Some(vec!["codex".into(), "logout".into()])
        );

        let agy = agents_row(&assigned(AgentProgram::Agy, SignInChoice::Machine, None));
        assert_eq!(agy.row.id, "agents:agy");
        assert_eq!(
            agy.row.message.as_deref(),
            Some("This daemon cannot run agy yet.")
        );
        assert_eq!(
            agy.row.sign_in,
            Some(HowToSignIn::Run {
                label: "agy".into(),
                run: vec!["agy".into()],
                env: BTreeMap::new(),
                help: None
            })
        );
        let agy_out = agy.row.sign_out.unwrap();
        assert_eq!(
            (agy_out.run, agy_out.help.as_deref(), agy_out.by_daemon),
            (None, Some("Run agy, then type /logout."), false)
        );
    }

    #[test]
    fn the_not_assigned_sentence_speaks_of_the_daemon() {
        assert_eq!(
            not_assigned(AgentProgram::ClaudeCode),
            "Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares."
        );
    }

    #[test]
    fn the_state_mapping_is_the_design_s() {
        use SecretState::*;
        let mapped =
            [Ok, SignedOut, NotSet, Empty, Unavailable, Failed, Unchecked].map(sign_in_state);
        assert_eq!(
            mapped,
            [
                SignInState::SignedIn,
                SignInState::SignedOut,
                SignInState::SignedOut,
                SignInState::SignedOut,
                SignInState::Unknown,
                SignInState::Unknown,
                SignInState::Unchecked
            ]
        );
    }

    fn plan_of(id: &str, kind: SignInKind, name: &str, program: Option<AgentProgram>) -> RowPlan {
        let mut plan = agents_row(&claude_facts());
        plan.row.id = id.into();
        plan.row.kind = kind;
        plan.row.name = name.into();
        plan.row.program = program;
        plan
    }

    #[test]
    fn the_rows_come_in_the_design_s_order() {
        use AgentProgram::*;
        let agents = |p: AgentProgram| {
            plan_of(
                &format!("agents:{}", p.adapter()),
                SignInKind::Agents,
                p.name(),
                Some(p),
            )
        };
        let provider = |name: &str| {
            let id = format!("provider:{}", name.to_lowercase().replace(' ', "-"));
            plan_of(&id, SignInKind::Provider, name, None)
        };
        let plugin =
            |name: &str| plan_of(&format!("plugin:{name}"), SignInKind::Plugin, name, None);
        let ids: Vec<String> = ordered(vec![
            plugin("zeta"),
            agents(Codex),
            provider("Vault B"),
            agents(ClaudeCode),
            plugin("alpha"),
            provider("Vault A"),
            agents(Agy),
        ])
        .into_iter()
        .map(|p| p.row.id)
        .collect();
        assert_eq!(
            ids,
            [
                "agents:claude_code",
                "agents:agy",
                "agents:codex",
                "provider:vault-a",
                "provider:vault-b",
                "plugin:alpha",
                "plugin:zeta"
            ]
        );
    }

    #[test]
    fn an_app_row_comes_last() {
        let app = plan_of("app:coder", SignInKind::App, "Coder", None);
        let plugin = plan_of("plugin:zeta", SignInKind::Plugin, "zeta", None);
        let ids: Vec<String> = ordered(vec![app, plugin])
            .into_iter()
            .map(|p| p.row.id)
            .collect();
        assert_eq!(ids, ["plugin:zeta", "app:coder"]);
    }

    #[test]
    fn a_key_with_no_status_counts_as_unchecked() {
        let two = facts("jira", "Jira", None, &["a", "b"], &[]);
        let o = overview(&[("jira", &[secret("a", SecretState::Ok, None)])]);
        assert_eq!(
            plugin_row(&two, &o).unwrap().row.state,
            SignInState::Unchecked
        );
        let none = overview(&[]);
        assert_eq!(
            plugin_row(&two, &none).unwrap().row.state,
            SignInState::Unchecked
        );
    }

    /// The row of Claude Code with these variables assigned, its `how` and
    /// whether it has a sign-out line.
    fn claude_how_with(names: &[&str]) -> (HowToSignIn, bool) {
        let row = agents_row(&AgentsFacts {
            variables: names.iter().map(|name| (*name).to_owned()).collect(),
            ..claude_facts()
        });
        let how = row.row.sign_in.unwrap_or_else(|| panic!("no how"));
        (how, row.row.sign_out.is_some())
    }

    #[test]
    fn the_token_variable_does_not_depend_on_the_order() {
        let token = |variable: &str| {
            (
                HowToSignIn::Token {
                    variable: variable.into(),
                },
                false,
            )
        };
        assert_eq!(
            claude_how_with(&[
                "CLAUDE_CODE_OAUTH_TOKEN",
                "ANTHROPIC_API_KEY",
                "CLAUDE_CONFIG_DIR"
            ]),
            token("ANTHROPIC_API_KEY")
        );
        assert_eq!(
            claude_how_with(&["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]),
            token("ANTHROPIC_AUTH_TOKEN")
        );
    }

    #[test]
    fn a_claude_row_and_its_expected_method_agree_for_each_assigned_set() {
        use crate::sign_ins::claude::{expected_method, AuthMethod, Expected};
        let switch = "CLAUDE_CODE_USE_BEDROCK";
        let sets: [(&[&str], &str); 14] = [
            (&["ANTHROPIC_PROFILE"], "secrets"),
            (&["ANTHROPIC_FEDERATION_RULE_ID"], "secrets"),
            (&["ANTHROPIC_IDENTITY_TOKEN_FILE"], "secrets"),
            (&["CLAUDE_CODE_OAUTH_REFRESH_TOKEN"], "secrets"),
            (&[switch, "ANTHROPIC_API_KEY"], "secrets"),
            (&[switch], "secrets"),
            (&["ANTHROPIC_AUTH_TOKEN", switch], "secrets"),
            (&["ANTHROPIC_AUTH_TOKEN"], "ANTHROPIC_AUTH_TOKEN"),
            (&["ANTHROPIC_API_KEY"], "ANTHROPIC_API_KEY"),
            (&["CLAUDE_CODE_OAUTH_TOKEN"], "CLAUDE_CODE_OAUTH_TOKEN"),
            (&["CLAUDE_CONFIG_DIR"], "run"),
            (&["ANTHROPIC_BASE_URL", "CLAUDE_CONFIG_DIR"], "run"),
            (&["ANTHROPIC_BASE_URL"], "run"),
            (&[], "run"),
        ];
        for (names, how) in sets {
            let (shown, signed_out) = claude_how_with(names);
            let expected = expected_method(names.iter().copied(), false);
            let agreed = match (&shown, expected) {
                // A credential Claude Code resolves itself (Decision 11).
                (HowToSignIn::Secrets { help: None }, Expected::Any) => how == "secrets",
                (HowToSignIn::Secrets { help: None }, Expected::Method(AuthMethod::ThirdParty)) => {
                    how == "secrets"
                }
                (HowToSignIn::Token { variable }, Expected::Any) => {
                    variable == how && variable == "ANTHROPIC_AUTH_TOKEN"
                }
                (HowToSignIn::Token { variable }, Expected::Method(AuthMethod::ApiKey)) => {
                    variable == how && variable == "ANTHROPIC_API_KEY"
                }
                (HowToSignIn::Token { variable }, Expected::Method(AuthMethod::OauthToken)) => {
                    variable == how && variable == "CLAUDE_CODE_OAUTH_TOKEN"
                }
                (
                    HowToSignIn::Run { run, .. },
                    Expected::Method(AuthMethod::ClaudeAi) | Expected::Any,
                ) => how == "run" && run == &["claude", "auth", "login"],
                _ => false,
            };
            assert!(
                agreed,
                "{names:?}: row says {shown:?}, expected {expected:?}"
            );
            assert_eq!(signed_out, how == "run", "{names:?}: the sign-out line");
        }
    }

    #[test]
    fn agy_and_codex_name_only_their_own_credential_variable() {
        let row = |program, label, command, names: &[&str]| {
            agents_row(&AgentsFacts {
                program,
                label,
                command,
                variables: names.iter().map(|name| (*name).to_owned()).collect(),
                ..assigned(program, SignInChoice::Machine, None)
            })
            .row
            .sign_in
            .unwrap_or_else(|| panic!("no how"))
        };
        let token = |variable: &str| HowToSignIn::Token {
            variable: variable.into(),
        };
        let agy = AgentProgram::Agy;
        let codex = AgentProgram::Codex;
        assert_eq!(
            row(agy, "agy", "agy", &["AGY_ADC_AUTH", "GEMINI_API_KEY"]),
            token("GEMINI_API_KEY")
        );
        assert!(matches!(
            row(
                agy,
                "agy",
                "agy",
                &["GOOGLE_GEMINI_BASE_URL", "AGY_ADC_AUTH"]
            ),
            HowToSignIn::Run { .. }
        ));
        assert_eq!(
            row(
                codex,
                "Codex",
                "codex",
                &["OPENAI_BASE_URL", "CODEX_API_KEY"]
            ),
            token("CODEX_API_KEY")
        );
        assert!(matches!(
            row(
                codex,
                "Codex",
                "codex",
                &["OPENAI_API_KEY", "OPENAI_BASE_URL"]
            ),
            HowToSignIn::Run { .. }
        ));
    }

    #[test]
    fn an_unusable_provider_with_a_check_is_unknown_and_keeps_its_check() {
        let sentence = "Fake Vault needs Fake Vault CLI (fake-vault): not installed";
        let o = overview_with_provider(false, Some(sentence));
        let plan = provider_row(&vault_facts(), &o).unwrap();
        assert_eq!(
            (plan.row.state, plan.row.message.as_deref()),
            (SignInState::Unknown, Some(sentence))
        );
        assert!(matches!(
            plan.check,
            RowCheck::Plugin {
                declared: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn a_manifest_refuses_a_control_character_in_the_text_a_row_shows() {
        let with_label =
            VAULT_LIKE.replace("label = \"Fake Vault\"", "label = \"Fake\\u0007 Vault\"");
        assert!(with_label.contains("u0007"));
        assert!(Manifest::parse(&with_label).is_err());
        let with_help = VAULT_LIKE.replace("where the daemon runs", "where\\nthe daemon runs");
        assert!(Manifest::parse(&with_help).is_err());
        let secret_help = GITHUB_LIKE.replace("Run: gh auth login", "Run:\\u0007 gh");
        assert!(Manifest::parse(&secret_help).is_err());
    }

    #[test]
    fn a_program_this_daemon_cannot_run_keeps_the_cannot_run_sentence_whatever_its_hold_says() {
        for (program, sentence) in [
            (AgentProgram::Codex, "This daemon cannot run Codex yet."),
            (AgentProgram::Agy, "This daemon cannot run agy yet."),
        ] {
            for reason in [
                HoldReason::SignedOut,
                HoldReason::Refused,
                HoldReason::AccountOnHold,
                HoldReason::Organization,
                HoldReason::OtherSignIn,
                HoldReason::Gone,
                HoldReason::Limit,
                HoldReason::Failing,
            ] {
                let row = agents_row(&AgentsFacts {
                    hold: Some(HoldView {
                        reason,
                        since: "2026-12-06T10:00:00Z".parse().unwrap(),
                        owned: true,
                        origin: Origin::Turn,
                        digest: Some("a".repeat(64)),
                    }),
                    ..assigned(program, SignInChoice::Secrets, None)
                })
                .row;
                assert_eq!(
                    (row.state, row.message.as_deref()),
                    (SignInState::Unknown, Some(sentence)),
                    "{program:?} held for {reason:?}"
                );
                assert!(
                    row.agents.is_some_and(|agents| agents.hold.is_some()),
                    "the hold stays on the row"
                );
            }
        }
    }
}
