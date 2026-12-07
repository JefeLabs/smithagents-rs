//! Claude Code's sign-in check: `claude auth status --json`, run as the
//! agents run it, its answer read for `loggedIn`, `authMethod`,
//! `loginExpiresAt` and the account, and every way it can end given a state
//! and a sentence.
//!
//! The check reads a state and never changes one: nothing but `auth status`
//! is run by it. (`auth logout` shares the way it is run, and is run only by
//! the route a person calls.) What `auth status` prints holds the account and
//! host paths, so it is kept in memory only: a [`StatusRun`] prints its
//! length, a [`StatusReading`] keeps only the readings a row shows, and
//! nothing here writes a log line.
//!
//! `auth status` does not ask the server: an invented key or token reads
//! `loggedIn: true`. So `signed_in` here means a sign-in is set for the
//! program, not that the service accepts it.

use std::ffi::OsString;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Utc};
use serde_json::Value;
use smithagents_core::agent::AgentProgram;
use smithagents_core::program::HoldReason;
use smithagents_core::secrets::SignInRules;
use smithagents_core::sign_ins::{Account, EndsBy, SignInState};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use super::rows::not_assigned;
use super::{Checked, Readings};
use crate::child_env::{set_agent_env, set_agent_env_from, GroupKiller};
use crate::harness::run;
use crate::program_hold::hold_sentence;
use crate::programs::{MissingWhy, Unusable};
use crate::secrets::{AgentEnv, EnvFailure};

/// The longest a check of Claude Code takes.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// The most of Claude Code's answer that is read.
pub const MAX_STATUS_BYTES: usize = 64 * 1024;

const EMAIL_MAX: usize = 254;
const ORGANIZATION_MAX: usize = 128;
const SUBSCRIPTION_MAX: usize = 64;
/// The longest `configDirectory` that is read (it is compared, then dropped).
const FOLDER_MAX: usize = 4096;
/// How long an assigned token lasts, from the day it was assigned.
const TOKEN_YEAR: Days = Days::new(365);

const PROVIDER_SWITCHES: [&str; 6] = [
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
];

/// The credentials Claude Code resolves with its own flow (a profile, a
/// federation rule, an identity token's file, a refresh token): they rank
/// above its stored login, and no one method is expected of them.
const RESOLVED_VARIABLES: [&str; 4] = [
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_FEDERATION_RULE_ID",
    "ANTHROPIC_IDENTITY_TOKEN_FILE",
    "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
];

const UNREADABLE: &str = "Claude Code's sign-in status could not be read.";

/// The sentence of a program's file that was not there when it was run: the
/// one place it is written, for a check and a sign-out.
pub fn not_found_sentence(program: AgentProgram) -> String {
    format!(
        "{} was not found on the machine the daemon runs on.",
        program.name()
    )
}
/// The row's sentence when Claude Code printed another folder than the
/// daemon's own (and the options hold on it).
const OTHER_FOLDER: &str =
    "Claude Code, run as the agents, uses another configuration folder than this daemon's own.";
/// The row's sentence when the folder Claude Code printed cannot be matched.
const FOLDER_NOT_MATCHED: &str = "This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read.";
/// The row's sentence when the daemon's own folder could not be made.
pub const FOLDER_NOT_MADE: &str = "This daemon's sign-in folder could not be made.";

/// How Claude Code says it signs in: the six spellings of `authMethod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    Nothing,
    ClaudeAi,
    OauthToken,
    ApiKey,
    ApiKeyHelper,
    ThirdParty,
}

impl AuthMethod {
    /// The method a spelling of `authMethod` names; `None` for any other.
    pub fn parse(spelling: &str) -> Option<AuthMethod> {
        match spelling {
            "none" => Some(AuthMethod::Nothing),
            "claude.ai" => Some(AuthMethod::ClaudeAi),
            "oauth_token" => Some(AuthMethod::OauthToken),
            "api_key" => Some(AuthMethod::ApiKey),
            "api_key_helper" => Some(AuthMethod::ApiKeyHelper),
            "third_party" => Some(AuthMethod::ThirdParty),
            _ => None,
        }
    }

    /// The spelling Claude Code uses.
    pub fn spelling(self) -> &'static str {
        match self {
            AuthMethod::Nothing => "none",
            AuthMethod::ClaudeAi => "claude.ai",
            AuthMethod::OauthToken => "oauth_token",
            AuthMethod::ApiKey => "api_key",
            AuthMethod::ApiKeyHelper => "api_key_helper",
            AuthMethod::ThirdParty => "third_party",
        }
    }

    /// The design's METHOD, as a sentence names it.
    pub fn words(self) -> &'static str {
        match self {
            AuthMethod::Nothing => "nothing",
            AuthMethod::ClaudeAi => "a Claude login",
            AuthMethod::OauthToken => "a token (CLAUDE_CODE_OAUTH_TOKEN)",
            AuthMethod::ApiKey => "an API key (ANTHROPIC_API_KEY)",
            AuthMethod::ApiKeyHelper => "an API key from apiKeyHelper",
            AuthMethod::ThirdParty => "a cloud provider",
        }
    }
}

/// The method the agents' sign-in variables make Claude Code use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expected {
    /// No one method is expected.
    Any,
    Method(AuthMethod),
}

/// The credentials a token variable carries, in the order Claude Code uses
/// them.
const TOKEN_VARIABLES: [&str; 3] = [
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// The credential the variables in effect give Claude Code: the ONE list
/// [`expected_method`] and a sign-in row's `how` both read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential<'a> {
    /// A provider switch (it outranks every token): the cloud provider's
    /// own credentials.
    Provider,
    /// The first token variable named, in Claude Code's order.
    Token(&'a str),
    /// The first of the variables Claude Code resolves with its own flow
    /// ([`RESOLVED_VARIABLES`]), named when no provider switch and no token
    /// is: no one method is expected of it.
    Resolved(&'a str),
    /// No credential: nothing, the folder alone, or a routing variable.
    None,
}

/// The credential the variables in effect give Claude Code, the first that
/// applies: a provider switch; `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`,
/// `CLAUDE_CODE_OAUTH_TOKEN`; a variable Claude Code resolves itself
/// (`ANTHROPIC_PROFILE`, `ANTHROPIC_FEDERATION_RULE_ID`,
/// `ANTHROPIC_IDENTITY_TOKEN_FILE`, `CLAUDE_CODE_OAUTH_REFRESH_TOKEN`); else
/// none. `AWS_BEARER_TOKEN_BEDROCK`, `ANTHROPIC_AWS_API_KEY` and the Foundry
/// names do nothing without a provider switch, so they are none.
pub fn credential<'a>(names: &[&'a str]) -> Credential<'a> {
    if names.iter().any(|name| PROVIDER_SWITCHES.contains(name)) {
        return Credential::Provider;
    }
    let first_of = |list: &[&str]| {
        list.iter()
            .find_map(|wanted| names.iter().find(|name| *name == wanted).copied())
    };
    if let Some(name) = first_of(&TOKEN_VARIABLES) {
        return Credential::Token(name);
    }
    first_of(&RESOLVED_VARIABLES).map_or(Credential::None, Credential::Resolved)
}

/// What the variables in effect (Claude Code's names the agents are given)
/// make Claude Code sign in with, by [`credential`]: with `own_folder` (the
/// daemon's own folder is assigned), a Claude login whatever else is in
/// effect, so a token added by hand reads as another sign-in; otherwise
/// nothing in effect, `Any`; a provider switch, a cloud provider;
/// `ANTHROPIC_AUTH_TOKEN`, `Any`; an API key; a token; a credential Claude
/// Code resolves itself, `Any`; else the config folder alone, a Claude login;
/// anything else, `Any`.
pub fn expected_method<'a>(
    in_effect: impl IntoIterator<Item = &'a str>,
    own_folder: bool,
) -> Expected {
    if own_folder {
        return Expected::Method(AuthMethod::ClaudeAi);
    }
    let names: Vec<&str> = in_effect.into_iter().collect();
    match credential(&names) {
        Credential::Provider => Expected::Method(AuthMethod::ThirdParty),
        Credential::Token("ANTHROPIC_API_KEY") => Expected::Method(AuthMethod::ApiKey),
        Credential::Token("CLAUDE_CODE_OAUTH_TOKEN") => Expected::Method(AuthMethod::OauthToken),
        Credential::Token(_) | Credential::Resolved(_) => Expected::Any,
        Credential::None if names == ["CLAUDE_CONFIG_DIR"] => {
            Expected::Method(AuthMethod::ClaudeAi)
        }
        Credential::None => Expected::Any,
    }
}

/// What is read of Claude Code's answer: four fields, the account and the
/// folder it printed. Nothing else of the answer is kept, and the folder
/// (a path) is compared and dropped. Its `Debug` prints the account and the
/// folder as `Some(..)`.
#[derive(Clone, PartialEq, Default)]
pub struct StatusReading {
    /// `loggedIn`, when it is a boolean.
    pub logged_in: Option<bool>,
    pub auth_method: Option<AuthMethod>,
    pub ends_at: Option<DateTime<Utc>>,
    pub account: Option<Account>,
    /// `configDirectory`: the folder Claude Code read its login from.
    pub config_directory: Option<PathBuf>,
    /// `configDirectory` was printed but could not be read (not text, empty,
    /// a control character, too long): a failed read, never "not printed".
    pub folder_unreadable: bool,
}

/// Written by hand: the folder is a path of the machine, so it prints as
/// `Some(..)`.
impl fmt::Debug for StatusReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let folder: &dyn fmt::Debug = if self.config_directory.is_some() {
            &format_args!("Some(..)")
        } else {
            &format_args!("None")
        };
        f.debug_struct("StatusReading")
            .field("logged_in", &self.logged_in)
            .field("auth_method", &self.auth_method)
            .field("ends_at", &self.ends_at)
            .field("account", &self.account)
            .field("config_directory", folder)
            .finish()
    }
}

/// A text member of `object` that is within `max` characters and holds no
/// control character; anything else is not there.
fn bounded(object: &Value, key: &str, max: usize) -> Option<String> {
    let text = object.get(key)?.as_str()?;
    let fits =
        !text.is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control);
    fits.then(|| text.to_owned())
}

/// `loginExpiresAt`: an RFC 3339 text or an integer of milliseconds since
/// the epoch; anything else is not a time.
fn login_expires_at(object: &Value) -> Option<DateTime<Utc>> {
    match object.get("loginExpiresAt")? {
        Value::String(text) => DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|time| time.with_timezone(&Utc)),
        Value::Number(millis) => millis.as_i64().and_then(DateTime::from_timestamp_millis),
        _ => None,
    }
}

/// The account of the answer: each of its three members that is within its
/// bound. `None` when none is.
fn account_of(object: &Value) -> Option<Account> {
    let account = Account {
        email: bounded(object, "email", EMAIL_MAX),
        // Claude Code prints the organization as `orgName` (R3).
        organization: bounded(object, "orgName", ORGANIZATION_MAX),
        subscription: bounded(object, "subscriptionType", SUBSCRIPTION_MAX),
    };
    let none =
        account.email.is_none() && account.organization.is_none() && account.subscription.is_none();
    (!none).then_some(account)
}

/// Claude Code's answer read for `loggedIn`, `authMethod`, `loginExpiresAt`,
/// the account and `configDirectory`. `None` when it is not one JSON object.
/// Every other member is ignored, so nothing else of it is kept.
pub fn parse_status(out: &[u8]) -> Option<StatusReading> {
    let value: Value = serde_json::from_slice(out).ok()?;
    if !value.is_object() {
        return None;
    }
    let config_directory = bounded(&value, "configDirectory", FOLDER_MAX).map(PathBuf::from);
    let printed = value.get("configDirectory").is_some_and(|v| !v.is_null());
    Some(StatusReading {
        folder_unreadable: printed && config_directory.is_none(),
        config_directory,
        logged_in: value.get("loggedIn").and_then(Value::as_bool),
        auth_method: value
            .get("authMethod")
            .and_then(Value::as_str)
            .and_then(AuthMethod::parse),
        ends_at: login_expires_at(&value),
        account: account_of(&value),
    })
}

/// How a run of `claude auth status --json` (or of `claude auth logout`,
/// which shares its body) ended.
pub enum StatusRun {
    /// It ended with this exit code and printed `out`.
    Exited { code: i32, out: Vec<u8> },
    /// It ended without an exit code (a signal).
    NoStatus,
    /// It printed more than [`MAX_STATUS_BYTES`].
    TooMuch,
    /// The file was not there.
    NotFound,
    /// It did not end within the timeout.
    TimedOut,
    /// It could not be started or its answer not read.
    NotStarted,
}

/// Written by hand: `out` (Claude Code's answer, which can hold the account
/// or a token) prints as its length only: `Exited { code: 0, out: 42 bytes }`.
impl fmt::Debug for StatusRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StatusRun::Exited { code, out } => f
                .debug_struct("Exited")
                .field("code", code)
                .field("out", &format_args!("{} bytes", out.len()))
                .finish(),
            StatusRun::NoStatus => f.write_str("NoStatus"),
            StatusRun::TooMuch => f.write_str("TooMuch"),
            StatusRun::NotFound => f.write_str("NotFound"),
            StatusRun::TimedOut => f.write_str("TimedOut"),
            StatusRun::NotStarted => f.write_str("NotStarted"),
        }
    }
}

/// The arguments of the check.
const STATUS_ARGS: [&str; 3] = ["auth", "status", "--json"];

/// The arguments of a sign-out.
pub const LOGOUT_ARGS: [&str; 2] = ["auth", "logout"];

/// The longest a sign-out takes.
pub const LOGOUT_TIMEOUT: Duration = Duration::from_secs(10);

/// `file` with `args`, to run in `home`. Its environment is the caller's to
/// give.
fn auth_command(file: &Path, args: &[&str], home: &Path) -> Command {
    let args = args.iter().map(|arg| (*arg).to_owned()).collect();
    run::command(file, args, home)
}

/// `file` with `args` (`auth status --json`, `auth logout`) as the agents of
/// Claude Code run it: the daemon's environment (`set_agent_env`) with
/// `given` and the binding's `fixed` variables, within `timeout`. The one
/// body of the check and of a sign-out: a caller that is not reading an
/// answer drops `out` without looking at it.
pub async fn run_auth_command(
    file: &Path,
    args: &[&str],
    given: &AgentEnv,
    rules: &SignInRules,
    fixed: &[(String, String)],
    home: &Path,
    timeout: Duration,
) -> StatusRun {
    let mut cmd = auth_command(file, args, home);
    set_agent_env(&mut cmd, given, AgentProgram::ClaudeCode, rules, fixed);
    run_status(cmd, timeout).await
}

/// The check over the daemon's own environment (`set_agent_env`, as for a
/// turn of Claude Code), within [`CHECK_TIMEOUT`].
pub async fn run_auth_status(
    file: &Path,
    given: &AgentEnv,
    rules: &SignInRules,
    fixed: &[(String, String)],
    home: &Path,
) -> StatusRun {
    run_auth_command(file, &STATUS_ARGS, given, rules, fixed, home, CHECK_TIMEOUT).await
}

/// The check over `snapshot` as the daemon's environment
/// (`set_agent_env_from`), within `timeout`: tests give a fixed snapshot and
/// a short timeout.
pub async fn run_auth_status_from(
    file: &Path,
    snapshot: Vec<(OsString, OsString)>,
    given: &AgentEnv,
    rules: &SignInRules,
    fixed: &[(String, String)],
    home: &Path,
    timeout: Duration,
) -> StatusRun {
    let mut cmd = auth_command(file, &STATUS_ARGS, home);
    set_agent_env_from(
        &mut cmd,
        snapshot,
        given,
        AgentProgram::ClaudeCode,
        rules,
        fixed,
    );
    run_status(cmd, timeout).await
}

/// Starts `cmd` with no standard input and its standard error dropped, reads
/// its standard output to the end (or past [`MAX_STATUS_BYTES`]) and waits
/// for its exit, all within `timeout`. The process group is killed when this
/// returns without the leader having been waited for. `cmd`, which holds the
/// values of its environment, is dropped before this waits and never
/// formatted.
async fn run_status(mut cmd: Command, timeout: Duration) -> StatusRun {
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    let spawned = cmd.spawn();
    drop(cmd);
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) if e.kind() == ErrorKind::NotFound => return StatusRun::NotFound,
        Err(_) => return StatusRun::NotStarted,
    };
    // Declared after the child, so it is dropped first.
    let mut group = GroupKiller::of(child.id());
    let Some(stdout) = child.stdout.take() else {
        return StatusRun::NotStarted;
    };
    let ended = tokio::time::timeout(timeout, answer_of(&mut child, stdout)).await;
    match ended {
        Err(_) => StatusRun::TimedOut,
        Ok(Ok(run @ StatusRun::Exited { .. })) | Ok(Ok(run @ StatusRun::NoStatus)) => {
            group.disarm();
            run
        }
        Ok(Ok(run)) => run,
        Ok(Err(_)) => StatusRun::NotStarted,
    }
}

/// Reads `stdout` to its end or one byte past the bound, then waits for the
/// exit.
async fn answer_of(
    child: &mut tokio::process::Child,
    stdout: tokio::process::ChildStdout,
) -> std::io::Result<StatusRun> {
    let mut out = Vec::new();
    let bound = u64::try_from(MAX_STATUS_BYTES + 1).unwrap_or(u64::MAX);
    stdout.take(bound).read_to_end(&mut out).await?;
    if out.len() > MAX_STATUS_BYTES {
        return Ok(StatusRun::TooMuch);
    }
    let status = child.wait().await?;
    Ok(match status.code() {
        Some(code) => StatusRun::Exited { code, out },
        None => StatusRun::NoStatus,
    })
}

/// Claude Code's names the agents are given, sorted: the variables of its
/// rule (and its folder) that `given` names.
pub fn in_effect(given: &AgentEnv, rules: &SignInRules) -> Vec<String> {
    let Some(rule) = rules.rule(AgentProgram::ClaudeCode) else {
        return Vec::new();
    };
    given
        .names()
        .filter(|name| rule.assigns(name))
        .map(str::to_owned)
        .collect()
}

fn checked(
    state: SignInState,
    message: Option<String>,
    at: DateTime<Utc>,
    readings: Option<Readings>,
) -> Checked {
    Checked {
        state,
        message,
        at,
        readings,
    }
}

fn unknown(message: &str, at: DateTime<Utc>) -> Checked {
    checked(SignInState::Unknown, Some(message.to_owned()), at, None)
}

/// An exit 1: signed out, and a sentence that says which kind: the daemon's
/// own folder has no login yet, the machine has none, or the variables
/// assigned in Secrets do not sign in.
fn signed_out(in_effect: &[String], own_folder: bool, at: DateTime<Utc>) -> Checked {
    let name = AgentProgram::ClaudeCode.name();
    let message = if own_folder {
        format!("This daemon's own {name} folder has no login yet.")
    } else if in_effect.is_empty() {
        format!("{name} is not signed in on the machine the daemon runs on.")
    } else {
        format!("{name} does not sign in with the variables assigned in Secrets.")
    };
    checked(SignInState::SignedOut, Some(message), at, None)
}

/// The end of a token assigned on `day`: a year after it (the day's start).
fn token_year_end(day: NaiveDate) -> Option<DateTime<Utc>> {
    let end = day.checked_add_days(TOKEN_YEAR)?;
    Some(end.and_time(NaiveTime::MIN).and_utc())
}

/// What the folder Claude Code printed says against the daemon's own: the
/// ending of the check when it says another folder was read (or cannot be
/// matched), `None` when it is the daemon's own or when nothing was printed.
/// Both sides are canonical, so a link or a trailing slash is the same
/// folder; nothing inside either is touched. A folder that resolves to
/// another folder holds when `hold_on_other_folder` and reads `unknown`
/// otherwise; a path that does not resolve is a failed read, never another
/// folder, so it reads `unknown` either way. The path is dropped here.
fn folder_outcome(
    own: &Path,
    printed: Option<&Path>,
    hold_on_other_folder: bool,
    at: DateTime<Utc>,
) -> Option<Checked> {
    let printed = printed?;
    match std::fs::canonicalize(printed) {
        Ok(folder) if folder == own => None,
        Ok(_) if hold_on_other_folder => Some(checked(
            SignInState::OtherSignIn,
            Some(OTHER_FOLDER.to_owned()),
            at,
            None,
        )),
        Ok(_) | Err(_) => Some(unknown(FOLDER_NOT_MATCHED, at)),
    }
}

/// An exit 0 whose answer was read: the state against what is expected.
/// `assigned_on` is the day the assigned token was set, from which its end
/// is made when the login says none.
fn read_outcome(
    in_effect: &[String],
    own_folder: Option<&Path>,
    reading: StatusReading,
    at: DateTime<Utc>,
    assigned_on: Option<NaiveDate>,
    hold_on_other_folder: bool,
) -> Checked {
    if let Some(own) = own_folder {
        // A folder printed but unreadable is a failed read, like one that
        // does not resolve.
        if reading.folder_unreadable {
            return unknown(FOLDER_NOT_MATCHED, at);
        }
        let printed = reading.config_directory.as_deref();
        if let Some(ended) = folder_outcome(own, printed, hold_on_other_folder, at) {
            return ended;
        }
    }
    let expected = expected_method(in_effect.iter().map(String::as_str), own_folder.is_some());
    let (state, message) = match (expected, reading.auth_method) {
        (Expected::Any, _) => (
            SignInState::SignedIn,
            in_effect
                .is_empty()
                .then(|| not_assigned(AgentProgram::ClaudeCode)),
        ),
        (Expected::Method(want), Some(got)) if want == got => (SignInState::SignedIn, None),
        (Expected::Method(_), Some(got)) => (
            SignInState::OtherSignIn,
            Some(format!(
                "{}, run as the agents, signs in with {}, not with the sign-in assigned to them.",
                AgentProgram::ClaudeCode.name(),
                got.words()
            )),
        ),
        (Expected::Method(_), None) => (SignInState::Unknown, Some(UNREADABLE.to_owned())),
    };
    // A login ends when Claude Code says; a token that is the one assigned,
    // a year after the day it was assigned.
    let token_year = (state == SignInState::SignedIn
        && reading.auth_method == Some(AuthMethod::OauthToken)
        && in_effect
            .iter()
            .any(|name| name == "CLAUDE_CODE_OAUTH_TOKEN"))
    .then_some(assigned_on)
    .flatten()
    .and_then(token_year_end);
    let (ends_at, ends_by) = match (reading.ends_at, token_year) {
        (Some(at), _) => (Some(at), Some(EndsBy::Login)),
        (None, Some(at)) => (Some(at), Some(EndsBy::TokenYear)),
        (None, None) => (None, None),
    };
    let readings = Readings {
        auth_method: reading.auth_method.map(|m| m.spelling().to_owned()),
        account: reading.account,
        ends_at,
        ends_by,
    };
    checked(state, message, at, Some(readings))
}

/// The state and the sentence of a run's ending, given the names in effect.
/// `own_folder` is the daemon's own folder (canonical) when it is what is
/// assigned: the answer is then read against it. `assigned_on` is the day the
/// assigned sign-in was set; `hold_on_other_folder` is the service's option
/// ([`SignInOptions`](super::SignInOptions)).
pub fn outcome(
    in_effect: &[String],
    own_folder: Option<&Path>,
    run: StatusRun,
    at: DateTime<Utc>,
    assigned_on: Option<NaiveDate>,
    hold_on_other_folder: bool,
) -> Checked {
    // No sign-in is no sign-in: an answer that says `none`, or `loggedIn:
    // false`, is signed out at any exit status.
    if let StatusRun::Exited { out, .. } = &run {
        let says_none = parse_status(out).is_some_and(|r| {
            r.auth_method == Some(AuthMethod::Nothing) || r.logged_in == Some(false)
        });
        if says_none {
            return signed_out(in_effect, own_folder.is_some(), at);
        }
    }
    match run {
        StatusRun::Exited { code: 0, out } => match parse_status(&out) {
            Some(reading) => read_outcome(
                in_effect,
                own_folder,
                reading,
                at,
                assigned_on,
                hold_on_other_folder,
            ),
            None => unknown(UNREADABLE, at),
        },
        StatusRun::Exited { code: 1, .. } => signed_out(in_effect, own_folder.is_some(), at),
        StatusRun::Exited { code, .. } => unknown(
            &format!(
                "{}'s sign-in status failed (exit status {code}).",
                AgentProgram::ClaudeCode.name()
            ),
            at,
        ),
        StatusRun::NoStatus | StatusRun::TooMuch | StatusRun::NotStarted => unknown(UNREADABLE, at),
        StatusRun::NotFound => unknown(&not_found_sentence(AgentProgram::ClaudeCode), at),
        StatusRun::TimedOut => unknown(
            &format!(
                "{} did not answer within {} s.",
                AgentProgram::ClaudeCode.name(),
                CHECK_TIMEOUT.as_secs()
            ),
            at,
        ),
    }
}

/// The ending of a check whose environment could not be put together: a
/// sign-in variable that does not resolve is `signed_out`, naming it; any
/// other failure is `unknown`, and Claude Code is not asked.
pub fn env_outcome(rules: &SignInRules, failure: &EnvFailure, at: DateTime<Utc>) -> Checked {
    let own = rules.rule(AgentProgram::ClaudeCode);
    let assigned: Vec<String> = match failure {
        EnvFailure::Variables(failed) => failed
            .iter()
            .filter(|(name, _)| own.is_some_and(|rule| rule.assigns(name)))
            .map(|(name, sentence)| format!("{name} ({sentence})"))
            .collect(),
        EnvFailure::File(_) => Vec::new(),
    };
    if assigned.is_empty() {
        return unknown(
            "The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.",
            at,
        );
    }
    checked(
        SignInState::SignedOut,
        Some(format!(
            "The assigned sign-in cannot be read: {}.",
            assigned.join("; ")
        )),
        at,
        None,
    )
}

/// The ending of a check whose own folder could not be made: Claude Code is
/// not asked, and the sentence names no path.
pub fn folder_not_made_outcome(at: DateTime<Utc>) -> Checked {
    unknown(FOLDER_NOT_MADE, at)
}

/// The ending of a check of an assignment whose pointer was removed from
/// Secrets: Claude Code is not asked, and the row says so.
pub fn gone_outcome(at: DateTime<Utc>) -> Checked {
    let message = hold_sentence(AgentProgram::ClaudeCode, HoldReason::Gone, true);
    checked(SignInState::SignedOut, Some(message), at, None)
}

/// The ending of a check of a program that does not run (Decision 12).
pub fn unusable_outcome(unusable: &Unusable, at: DateTime<Utc>) -> Checked {
    let message = match unusable {
        Unusable::Missing {
            why: MissingWhy::NotFound { .. } | MissingWhy::FlagFile { .. },
            ..
        } => not_found_sentence(AgentProgram::ClaudeCode),
        Unusable::TurnedOff { plugin_id, program } => format!(
            "{} is turned off on this runtime (its plugin, {plugin_id}, is disabled), so this agent cannot run until it is turned on again.",
            program.name()
        ),
        other => other.for_message(),
    };
    checked(SignInState::Unknown, Some(message), at, None)
}

#[cfg(test)]
mod tests {
    use smithagents_core::secrets::{ProgramSignIn, SignInRule, CLAUDE_CODE_SIGN_IN};

    use super::*;

    fn time(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn at() -> DateTime<Utc> {
        time("2026-12-06T10:00:00Z")
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn claude_rules() -> SignInRules {
        SignInRules::new(vec![ProgramSignIn::from_rule(
            AgentProgram::ClaudeCode,
            &CLAUDE_CODE_SIGN_IN,
        )])
        .unwrap()
    }

    #[test]
    fn what_is_in_effect_decides_the_expected_method() {
        use AuthMethod::*;
        assert_eq!(expected_method([], false), Expected::Any);
        assert_eq!(
            expected_method(["CLAUDE_CONFIG_DIR"], false),
            Expected::Method(ClaudeAi)
        );
        assert_eq!(
            expected_method(["CLAUDE_CODE_OAUTH_TOKEN"], false),
            Expected::Method(OauthToken)
        );
        assert_eq!(
            expected_method(["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"], false),
            Expected::Method(ApiKey)
        );
        assert_eq!(
            expected_method(["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"], false),
            Expected::Any
        );
        assert_eq!(
            expected_method(["ANTHROPIC_API_KEY", "CLAUDE_CODE_USE_BEDROCK"], false),
            Expected::Method(ThirdParty)
        );
        assert_eq!(
            expected_method(["ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_USE_BEDROCK"], false),
            Expected::Method(ThirdParty)
        );
        assert_eq!(
            expected_method(["ANTHROPIC_BASE_URL"], false),
            Expected::Any
        );
        assert_eq!(
            expected_method(["ANTHROPIC_BASE_URL", "CLAUDE_CONFIG_DIR"], false),
            Expected::Any
        );
    }

    #[test]
    fn an_own_folder_expects_a_claude_login_whatever_else_is_in_effect() {
        use AuthMethod::*;
        let own = Expected::Method(ClaudeAi);
        assert_eq!(expected_method([], true), own);
        assert_eq!(expected_method(["CLAUDE_CONFIG_DIR"], true), own);
        assert_eq!(
            expected_method(["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"], true),
            own
        );
        assert_eq!(
            expected_method(["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_USE_BEDROCK"], true),
            own
        );
        assert_eq!(
            expected_method(["CLAUDE_CONFIG_DIR", "ANTHROPIC_PROFILE"], true),
            own
        );
    }

    #[test]
    fn the_credential_names_beyond_the_three_tokens_expect_any_method() {
        for set in [
            ["ANTHROPIC_PROFILE"],
            ["ANTHROPIC_FEDERATION_RULE_ID"],
            ["ANTHROPIC_IDENTITY_TOKEN_FILE"],
            ["CLAUDE_CODE_OAUTH_REFRESH_TOKEN"],
        ] {
            assert_eq!(expected_method(set, false), Expected::Any, "{set:?}");
            assert_eq!(credential(&set), Credential::Resolved(set[0]), "{set:?}");
        }
        // A provider switch and the three tokens outrank them.
        assert_eq!(
            expected_method(["ANTHROPIC_PROFILE", "ANTHROPIC_API_KEY"], false),
            Expected::Method(AuthMethod::ApiKey)
        );
        assert_eq!(
            credential(&["ANTHROPIC_PROFILE", "CLAUDE_CODE_USE_VERTEX"]),
            Credential::Provider
        );
        // Without a provider switch these four names do nothing: they read
        // as none of the above.
        for name in ["AWS_BEARER_TOKEN_BEDROCK", "ANTHROPIC_AWS_API_KEY"] {
            assert_eq!(credential(&[name]), Credential::None, "{name}");
        }
    }

    #[test]
    fn a_token_beside_an_own_folder_reads_other_sign_in() {
        let in_effect = names(&["CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR"]);
        let run = StatusRun::Exited {
            code: 0,
            out: br#"{"loggedIn": true, "authMethod": "oauth_token"}"#.to_vec(),
        };
        let checked = outcome(
            &in_effect,
            Some(Path::new("/path/to/home/claude-config")),
            run,
            at(),
            None,
            true,
        );
        assert_eq!(checked.state, SignInState::OtherSignIn);
        assert_eq!(checked.message.as_deref(), Some("Claude Code, run as the agents, signs in with a token (CLAUDE_CODE_OAUTH_TOKEN), not with the sign-in assigned to them."));
    }

    /// An answer that names `dir` as the configuration folder.
    fn answer_in(dir: &Path) -> StatusRun {
        StatusRun::Exited {
            code: 0,
            out: format!(
                r#"{{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": "{}"}}"#,
                dir.display()
            )
            .into_bytes(),
        }
    }

    // These two repeat (and shadow) the production constants on purpose, to
    // pin the words.
    const NOT_MATCHED: &str = "This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read.";
    const OTHER_FOLDER: &str =
        "Claude Code, run as the agents, uses another configuration folder than this daemon's own.";

    #[test]
    fn another_folder_than_the_daemons_own_holds_by_default_and_is_unknown_with_the_switch_off() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("claude-config");
        std::fs::create_dir(&own).unwrap();
        let other = tmp.path().join("elsewhere");
        std::fs::create_dir(&other).unwrap();
        let own = std::fs::canonicalize(&own).unwrap();
        let n = names(&["CLAUDE_CONFIG_DIR"]);
        let state = |dir: &Path, hold: bool| {
            let c = outcome(&n, Some(&own), answer_in(dir), at(), None, hold);
            (c.state, c.message)
        };
        assert_eq!(state(&own, true).0, SignInState::SignedIn);
        // A trailing slash (R3's case) is the same folder.
        assert_eq!(
            state(&own.join(""), true).0,
            SignInState::SignedIn,
            "a trailing slash"
        );
        let mut slashed = own.clone().into_os_string();
        slashed.push("/");
        assert_eq!(
            state(Path::new(&slashed), true).0,
            SignInState::SignedIn,
            "a trailing slash"
        );
        // The default: a folder that resolves to another folder holds.
        assert_eq!(
            state(&other, true),
            (SignInState::OtherSignIn, Some(OTHER_FOLDER.to_owned()))
        );
        // The switch off: the same reading is unknown, and holds nothing.
        assert_eq!(
            state(&other, false),
            (SignInState::Unknown, Some(NOT_MATCHED.to_owned()))
        );
        // A link to the folder is the same folder.
        #[cfg(unix)]
        {
            let link = tmp.path().join("link-to-own");
            std::os::unix::fs::symlink(&own, &link).unwrap();
            assert_eq!(state(&link, true).0, SignInState::SignedIn);
        }
        // A path that does not resolve is a failed read, not another folder:
        // unknown with either side of the switch.
        let gone = tmp.path().join("gone");
        for hold in [true, false] {
            assert_eq!(
                state(&gone, hold),
                (SignInState::Unknown, Some(NOT_MATCHED.to_owned())),
                "hold {hold}"
            );
        }
        // An answer with no configDirectory (an older Claude Code) is not
        // compared.
        let no_path = || StatusRun::Exited {
            code: 0,
            out: br#"{"loggedIn": true, "authMethod": "claude.ai"}"#.to_vec(),
        };
        for hold in [true, false] {
            let c = outcome(&n, Some(&own), no_path(), at(), None, hold);
            assert_eq!(c.state, SignInState::SignedIn, "hold {hold}");
        }
        // The path is compared and dropped, never kept.
        for hold in [true, false] {
            let c = outcome(&n, Some(&own), answer_in(&other), at(), None, hold);
            assert!(!format!("{c:?}").contains(other.to_str().unwrap()));
            assert!(!format!("{c:?}").contains(own.to_str().unwrap()));
        }
        // Another folder is only read under an own folder: a machine row
        // compares nothing.
        let c = outcome(&n, None, answer_in(&other), at(), None, true);
        assert_eq!(c.state, SignInState::SignedIn);
    }

    #[test]
    fn a_folder_printed_but_unreadable_is_a_failed_read_not_a_folder_that_was_not_printed() {
        let own = Path::new("/path/to/home/claude-config");
        let n = names(&["CLAUDE_CONFIG_DIR"]);
        let too_long = format!(
            r#"{{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": "/{}"}}"#,
            "a".repeat(FOLDER_MAX)
        );
        for body in [
            r#"{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": ""}"#,
            r#"{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": "/a\nb"}"#,
            r#"{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": 5}"#,
            too_long.as_str(),
        ] {
            let run = StatusRun::Exited {
                code: 0,
                out: body.as_bytes().to_vec(),
            };
            for hold in [true, false] {
                let c = outcome(&n, Some(own), run_copy(&run), at(), None, hold);
                assert_eq!(
                    (c.state, c.message.as_deref()),
                    (SignInState::Unknown, Some(NOT_MATCHED)),
                    "{body} hold {hold}"
                );
            }
        }
        // Not printed, or null: not compared.
        for body in [
            r#"{"loggedIn": true, "authMethod": "claude.ai"}"#,
            r#"{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": null}"#,
        ] {
            let run = StatusRun::Exited {
                code: 0,
                out: body.as_bytes().to_vec(),
            };
            let c = outcome(&n, Some(own), run, at(), None, true);
            assert_eq!(c.state, SignInState::SignedIn, "{body}");
        }
    }

    fn run_copy(run: &StatusRun) -> StatusRun {
        match run {
            StatusRun::Exited { code, out } => StatusRun::Exited {
                code: *code,
                out: out.clone(),
            },
            _ => StatusRun::NotStarted,
        }
    }

    #[test]
    fn a_status_reading_prints_its_folder_as_some() {
        let reading = parse_status(
            br#"{"loggedIn": true, "configDirectory": "/path/to/elsewhere", "email": "someone@example.com"}"#,
        )
        .unwrap();
        assert_eq!(
            reading.config_directory.as_deref(),
            Some(Path::new("/path/to/elsewhere"))
        );
        let shown = format!("{reading:?}");
        assert!(
            shown.contains("config_directory: Some(..)") && !shown.contains("/path/to"),
            "{shown}"
        );
        assert!(format!("{:?}", StatusReading::default()).contains("config_directory: None"));
    }

    #[test]
    fn an_own_folder_with_no_login_says_so_and_a_token_ends_in_a_year() {
        let none = outcome(
            &names(&["CLAUDE_CONFIG_DIR"]),
            Some(Path::new("/path/to/home/claude-config")),
            StatusRun::Exited {
                code: 1,
                out: br#"{"loggedIn": false, "authMethod": "none"}"#.to_vec(),
            },
            at(),
            None,
            true,
        );
        assert_eq!(
            (none.state, none.message.as_deref()),
            (
                SignInState::SignedOut,
                Some("This daemon's own Claude Code folder has no login yet.")
            )
        );
        let token = outcome(
            &names(&["CLAUDE_CODE_OAUTH_TOKEN"]),
            None,
            StatusRun::Exited {
                code: 0,
                out: br#"{"loggedIn": true, "authMethod": "oauth_token"}"#.to_vec(),
            },
            at(),
            NaiveDate::from_ymd_opt(2026, 1, 10),
            true,
        );
        let readings = token.readings.unwrap();
        assert_eq!(
            (readings.ends_by, readings.ends_at.map(|t| t.date_naive())),
            (
                Some(EndsBy::TokenYear),
                NaiveDate::from_ymd_opt(2027, 1, 10)
            )
        );
    }

    #[test]
    fn a_login_s_own_end_wins_and_only_a_token_that_is_assigned_has_a_year() {
        let signed_in = |effect: &[&str], body: &str, assigned: Option<NaiveDate>| {
            let run = StatusRun::Exited {
                code: 0,
                out: body.as_bytes().to_vec(),
            };
            outcome(&names(effect), None, run, at(), assigned, true)
        };
        let day = NaiveDate::from_ymd_opt(2026, 1, 10);
        // loginExpiresAt is the end of a login, an assigned date or not.
        let login = signed_in(
            &["CLAUDE_CODE_OAUTH_TOKEN"],
            r#"{"authMethod": "oauth_token", "loginExpiresAt": "2026-12-20T17:04:11Z"}"#,
            day,
        );
        let readings = login.readings.unwrap();
        assert_eq!(
            (readings.ends_by, readings.ends_at),
            (Some(EndsBy::Login), Some(time("2026-12-20T17:04:11Z")))
        );
        // No date assigned: no end is made up.
        let undated = signed_in(
            &["CLAUDE_CODE_OAUTH_TOKEN"],
            r#"{"authMethod": "oauth_token"}"#,
            None,
        );
        let readings = undated.readings.unwrap();
        assert_eq!((readings.ends_by, readings.ends_at), (None, None));
        // An API key does not end in a year.
        let key = signed_in(&["ANTHROPIC_API_KEY"], r#"{"authMethod": "api_key"}"#, day);
        assert_eq!(key.readings.unwrap().ends_by, None);
        // A token that is not the one assigned (another sign-in) has no year.
        let other = signed_in(
            &["ANTHROPIC_API_KEY"],
            r#"{"authMethod": "oauth_token"}"#,
            day,
        );
        assert_eq!(other.state, SignInState::OtherSignIn);
        assert_eq!(other.readings.unwrap().ends_by, None);
    }

    #[test]
    fn the_organization_is_org_name_and_a_made_up_organization_member_is_not_read() {
        let read = parse_status(
            br#"{"loggedIn": true, "email": "someone@example.com", "orgName": "Example Org",
            "organization": "Not An Org", "orgId": "LEAK-5ecret"}"#,
        )
        .unwrap();
        let account = read.account.unwrap();
        assert_eq!(account.organization.as_deref(), Some("Example Org"));
        assert_eq!(account.email.as_deref(), Some("someone@example.com"));
        assert_eq!(
            parse_status(br#"{"organization": "Not An Org"}"#)
                .unwrap()
                .account,
            None
        );
    }

    #[test]
    fn the_status_keeps_three_fields_and_a_bounded_account() {
        let read = parse_status(
            br#"{"loggedIn": true, "authMethod": "claude.ai",
            "loginExpiresAt": "2026-12-20T17:04:11Z", "configDirectory": "/path/to/elsewhere",
            "email": "owner@example.com", "orgName": "Example Org", "subscriptionType": "max",
            "token": "LEAK-5ecret"}"#,
        )
        .unwrap();
        assert_eq!(read.auth_method, Some(AuthMethod::ClaudeAi));
        assert_eq!(read.ends_at, Some(time("2026-12-20T17:04:11Z")));
        assert_eq!(
            read.account,
            Some(Account {
                email: Some("owner@example.com".into()),
                organization: Some("Example Org".into()),
                subscription: Some("max".into())
            })
        );
        let shown = format!("{read:?}");
        assert!(
            !shown.contains("LEAK-5ecret") && !shown.contains("owner@example.com"),
            "{shown}"
        );
        let long = format!(
            r#"{{"authMethod": "oauth_token", "email": "{}@example.com"}}"#,
            "a".repeat(290)
        );
        assert_eq!(parse_status(long.as_bytes()).unwrap().account, None);
        assert_eq!(
            parse_status(br#"{"email": "owner@example.com\nx"}"#)
                .unwrap()
                .account,
            None
        );
        assert_eq!(
            parse_status(br#"{"authMethod": "magic", "loginExpiresAt": "soon"}"#).unwrap(),
            StatusReading::default()
        );
        assert_eq!(
            parse_status(br#"{"loginExpiresAt": 1797786251000}"#)
                .unwrap()
                .ends_at,
            DateTime::from_timestamp_millis(1_797_786_251_000)
        );
        assert_eq!(
            (parse_status(b"not json"), parse_status(b"[1]")),
            (None, None)
        );
    }

    #[test]
    fn each_ending_has_the_design_s_state_and_sentence() {
        use SignInState::*;
        let status = |json: &str| StatusRun::Exited {
            code: 0,
            out: json.as_bytes().to_vec(),
        };
        let token = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
        let cases: Vec<(Vec<String>, StatusRun, SignInState, Option<&str>)> = vec![
            (
                vec![],
                status(r#"{"authMethod": "claude.ai"}"#),
                SignedIn,
                Some("Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares."),
            ),
            (
                vec![],
                StatusRun::Exited { code: 1, out: vec![] },
                SignedOut,
                Some("Claude Code is not signed in on the machine the daemon runs on."),
            ),
            (
                token.clone(),
                StatusRun::Exited { code: 1, out: vec![] },
                SignedOut,
                Some("Claude Code does not sign in with the variables assigned in Secrets."),
            ),
            (
                token.clone(),
                status(r#"{"authMethod": "api_key"}"#),
                OtherSignIn,
                Some("Claude Code, run as the agents, signs in with an API key (ANTHROPIC_API_KEY), not with the sign-in assigned to them."),
            ),
            (
                token.clone(),
                status(r#"{"authMethod": "oauth_token"}"#),
                SignedIn,
                None,
            ),
            (
                token.clone(),
                status(r#"{"authMethod": "magic"}"#),
                Unknown,
                Some("Claude Code's sign-in status could not be read."),
            ),
            (
                vec![],
                status("not json"),
                Unknown,
                Some("Claude Code's sign-in status could not be read."),
            ),
            (
                vec![],
                StatusRun::TooMuch,
                Unknown,
                Some("Claude Code's sign-in status could not be read."),
            ),
            (
                vec![],
                StatusRun::Exited { code: 3, out: vec![] },
                Unknown,
                Some("Claude Code's sign-in status failed (exit status 3)."),
            ),
            (
                vec![],
                StatusRun::NotFound,
                Unknown,
                Some("Claude Code was not found on the machine the daemon runs on."),
            ),
            (
                vec![],
                StatusRun::TimedOut,
                Unknown,
                Some("Claude Code did not answer within 10 s."),
            ),
        ];
        for (effect, run, state, message) in cases {
            let checked = outcome(&effect, None, run, at(), None, true);
            assert_eq!(
                (checked.state, checked.message.as_deref()),
                (state, message)
            );
        }
        // the method words: each of the six spellings gives the design's METHOD
        assert_eq!(
            [
                "none",
                "claude.ai",
                "oauth_token",
                "api_key",
                "api_key_helper",
                "third_party"
            ]
            .map(|s| AuthMethod::parse(s).unwrap().words()),
            [
                "nothing",
                "a Claude login",
                "a token (CLAUDE_CODE_OAUTH_TOKEN)",
                "an API key (ANTHROPIC_API_KEY)",
                "an API key from apiKeyHelper",
                "a cloud provider"
            ]
        );
    }

    #[test]
    fn an_environment_that_fails_names_the_sign_in_or_asks_nothing() {
        let rules = claude_rules();
        let both = EnvFailure::Variables(vec![
            (
                "CLAUDE_CODE_OAUTH_TOKEN".into(),
                "the variable CC_TOKEN_X is not set".into(),
            ),
            ("NPM_TOKEN".into(), "the variable NPM_X is not set".into()),
        ]);
        let c = env_outcome(&rules, &both, at());
        assert_eq!(
            (c.state, c.message.as_deref()),
            (
                SignInState::SignedOut,
                Some("The assigned sign-in cannot be read: CLAUDE_CODE_OAUTH_TOKEN (the variable CC_TOKEN_X is not set).")
            )
        );
        let other = EnvFailure::Variables(vec![(
            "NPM_TOKEN".into(),
            "the variable NPM_X is not set".into(),
        )]);
        let unknown = "The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.";
        assert_eq!(
            env_outcome(&rules, &other, at()).message.as_deref(),
            Some(unknown)
        );
        assert_eq!(
            env_outcome(
                &rules,
                &EnvFailure::File("secrets.toml cannot be used: x".into()),
                at()
            )
            .state,
            SignInState::Unknown
        );
        let several = EnvFailure::Variables(vec![
            ("ANTHROPIC_API_KEY".into(), "A".into()),
            ("CLAUDE_CODE_OAUTH_TOKEN".into(), "B".into()),
        ]);
        assert_eq!(
            env_outcome(&rules, &several, at()).message.as_deref(),
            Some("The assigned sign-in cannot be read: ANTHROPIC_API_KEY (A); CLAUDE_CODE_OAUTH_TOKEN (B).")
        );
    }

    #[test]
    fn a_turned_off_program_s_row_says_so_without_asking_for_a_message() {
        let off = Unusable::TurnedOff {
            program: AgentProgram::ClaudeCode,
            plugin_id: "claude-code".into(),
        };
        let c = unusable_outcome(&off, at());
        assert_eq!(
            (c.state, c.message.as_deref()),
            (
                SignInState::Unknown,
                Some("Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again.")
            )
        );
        assert!(!c.message.unwrap().contains("send again"));
    }

    #[test]
    fn a_program_that_is_missing_or_guarded_says_why() {
        let not_found = Unusable::Missing {
            program: AgentProgram::ClaudeCode,
            why: MissingWhy::NotFound {
                command: "claude".into(),
                installable: false,
                install_url: None,
            },
        };
        assert_eq!(
            unusable_outcome(&not_found, at()).message.as_deref(),
            Some("Claude Code was not found on the machine the daemon runs on.")
        );
        let guarded = Unusable::Missing {
            program: AgentProgram::ClaudeCode,
            why: MissingWhy::Guarded {
                flag: "--claude-bin",
            },
        };
        let c = unusable_outcome(&guarded, at());
        assert_eq!(c.state, SignInState::Unknown);
        assert_eq!(c.message, Some(guarded.for_message()));
    }

    #[test]
    fn a_status_run_never_prints_the_answer() {
        let run = StatusRun::Exited {
            code: 0,
            out: br#"{"email":"owner@example.com","token":"LEAK-5ecret"}"#.to_vec(),
        };
        let shown = format!("{run:?}");
        assert_eq!(shown, "Exited { code: 0, out: 51 bytes }");
        assert_eq!(format!("{:?}", StatusRun::TimedOut), "TimedOut");
    }

    const NONE: &[u8] = include_bytes!("../../tests/fixtures/claude_auth_status_none.json");
    const API_KEY: &[u8] = include_bytes!("../../tests/fixtures/claude_auth_status_api_key.json");
    const OAUTH: &[u8] = include_bytes!("../../tests/fixtures/claude_auth_status_oauth_token.json");

    fn exited(code: i32, out: &[u8]) -> StatusRun {
        StatusRun::Exited {
            code,
            out: out.to_vec(),
        }
    }

    #[test]
    fn the_real_answers_read_as_the_plan_s_states() {
        use SignInState::*;
        let key = vec!["ANTHROPIC_API_KEY".to_owned()];
        let token = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
        // none: exit 1 with the JSON on stdout is signed out
        assert_eq!(
            parse_status(NONE).unwrap().auth_method,
            Some(AuthMethod::Nothing)
        );
        let c = outcome(&[], None, exited(1, NONE), at(), None, true);
        assert_eq!((c.state, c.readings), (SignedOut, None));
        // api_key and oauth_token: with a variable in effect and without
        let cases = [
            (API_KEY, vec![], SignedIn, true),
            (API_KEY, key.clone(), SignedIn, false),
            (API_KEY, token.clone(), OtherSignIn, true),
            (OAUTH, vec![], SignedIn, true),
            (OAUTH, token, SignedIn, false),
            (OAUTH, key, OtherSignIn, true),
        ];
        for (fixture, effect, state, has_message) in cases {
            let c = outcome(&effect, None, exited(0, fixture), at(), None, true);
            assert_eq!(
                (c.state, c.message.is_some()),
                (state, has_message),
                "{effect:?}"
            );
            let readings = c.readings.unwrap();
            assert_eq!(readings.ends_at, None);
            assert_eq!(readings.ends_by, None);
            assert_eq!(readings.account, None);
        }
    }

    #[test]
    fn logged_in_false_reads_signed_out_whatever_the_exit_status() {
        let token = ["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
        for body in [
            r#"{"loggedIn": false}"#,
            r#"{"loggedIn": false, "authMethod": "claude.ai"}"#,
        ] {
            for code in [0, 1, 3] {
                for in_effect in [&[][..], &token[..]] {
                    let c = outcome(
                        in_effect,
                        None,
                        exited(code, body.as_bytes()),
                        at(),
                        None,
                        true,
                    );
                    assert_eq!(c.state, SignInState::SignedOut, "{body} exit {code}");
                }
            }
        }
        // `loggedIn: true`, or no `loggedIn`, changes nothing
        let c = outcome(
            &[],
            None,
            exited(0, br#"{"loggedIn": true, "authMethod": "claude.ai"}"#),
            at(),
            None,
            true,
        );
        assert_eq!(c.state, SignInState::SignedIn);
    }

    #[test]
    fn no_sign_in_reads_signed_out_whatever_the_exit_status() {
        let token = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
        let none = r#"{"authMethod": "none"}"#.as_bytes();
        for code in [0, 1, 3] {
            let c = outcome(&[], None, exited(code, NONE), at(), None, true);
            assert_eq!(c.state, SignInState::SignedOut, "exit {code}");
            assert_eq!(
                c.message.as_deref(),
                Some("Claude Code is not signed in on the machine the daemon runs on.")
            );
            let c = outcome(&token, None, exited(code, none), at(), None, true);
            assert_eq!(c.state, SignInState::SignedOut, "exit {code}");
            assert_eq!(
                c.message.as_deref(),
                Some("Claude Code does not sign in with the variables assigned in Secrets.")
            );
        }
        // an exit of 2 or more with no such answer stays the plan's unknown
        let c = outcome(&[], None, exited(3, b""), at(), None, true);
        assert_eq!(
            c.message.as_deref(),
            Some("Claude Code's sign-in status failed (exit status 3).")
        );
        // an unknown method with nothing expected stays signed in (Decision 10)
        let c = outcome(
            &[],
            None,
            exited(0, br#"{"authMethod": "magic"}"#),
            at(),
            None,
            true,
        );
        assert_eq!(c.state, SignInState::SignedIn);
    }

    #[test]
    fn an_empty_field_is_absent_and_the_email_bound_holds_at_its_edge() {
        let email = |n: usize| {
            let text = format!(r#"{{"email": "{}"}}"#, "a".repeat(n));
            parse_status(text.as_bytes()).unwrap().account
        };
        assert_eq!(email(254).and_then(|a| a.email).map(|e| e.len()), Some(254));
        assert_eq!(email(255), None);
        let empty = br#"{"email": "", "orgName": "", "subscriptionType": ""}"#;
        assert_eq!(parse_status(empty).unwrap().account, None);
        let some = br#"{"email": "", "orgName": "Example Org"}"#;
        assert_eq!(
            parse_status(some).unwrap().account,
            Some(Account {
                email: None,
                organization: Some("Example Org".into()),
                subscription: None
            })
        );
    }

    #[test]
    fn the_paths_of_the_answer_are_never_read() {
        for fixture in [NONE, API_KEY, OAUTH] {
            assert!(String::from_utf8_lossy(fixture).contains("/path/to"));
            let reading = parse_status(fixture).unwrap();
            let shown = format!("{reading:?}");
            assert!(!shown.contains("/path/to"), "{shown}");
            let checked = outcome(&[], None, exited(0, fixture), at(), None, true);
            let shown = format!("{checked:?}");
            assert!(!shown.contains("/path/to"), "{shown}");
        }
    }

    #[test]
    fn a_rule_without_claude_code_puts_nothing_in_effect() {
        let codex = SignInRule {
            variables: &["CODEX_API_KEY"],
            folder: None,
        };
        let rules =
            SignInRules::new(vec![ProgramSignIn::from_rule(AgentProgram::Codex, &codex)]).unwrap();
        let given = AgentEnv::new(vec![(
            "CODEX_API_KEY".into(),
            smithagents_plugin_host::Secret::new("made-up-codex"),
        )]);
        assert!(in_effect(&given, &rules).is_empty());
    }
}
