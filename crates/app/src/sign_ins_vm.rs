//! What the sign-ins' rows, the card's button and the held lines say, from
//! the daemon's sign-ins overview: each state's word and tone, how long ago
//! a row was checked, the assignment's line and the last turn's, when a
//! token or a login ends, which buttons a row has, and the held line of a
//! program. Pure functions: the popover, the Settings section and the card
//! draw what they return.
//!
//! Every text of the daemon (a row's name, its message, an account's fields,
//! a label a person typed) is shown cleaned (one line, no control character)
//! and cut ([`MAX_SHOWN_LABEL_CHARS`], [`MAX_SHOWN_MESSAGE_CHARS`]); the app
//! adds only the words of this module. A sign-in belongs to a runtime's
//! daemon, so a sentence says "this runtime".

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::intent::Intent;
use smithagents_core::secrets::PointerInput;
use smithagents_core::sign_ins::{
    Account, AgentsSignIn, EndsBy, HowToSignIn, SignIn, SignInChoice, SignInHoldReason, SignInKind,
    SignInState, SignInsOverview, TurnFound,
};

use crate::limits_vm::{moment_text, LocalZone};
use crate::link::AssignStep;
use crate::secrets_vm::{StateTone, CHECKING_LABEL, COMMAND_BY_HAND_NOTE};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::workspaces::{Place, Runtime};

/// The title of the popover and of the Settings section.
pub const SIGN_INS_TITLE: &str = "Sign-ins";
/// Under a row whose command outlasted the shell's command timeout.
pub const SIGN_IN_CHECK_GOES_ON_TEXT: &str =
    "The daemon is still working on it: the row changes when it is done.";
/// While the daemon has said nothing of what it is signed in to.
pub const SIGN_INS_NOT_SAID_TEXT: &str = "The daemon has not said what it is signed in to yet.";
pub const CHECK_ALL_LABEL: &str = "Check all";
pub const SETTINGS_LABEL: &str = "Settings…";
pub const SIGN_IN_LABEL: &str = "Sign in";
pub const SIGN_OUT_LABEL: &str = "Sign out";
pub const TRY_AGAIN_LABEL: &str = "Try again";
pub const ASSIGN_LABEL: &str = "Assign…";
pub const CHANGE_LABEL: &str = "Change…";
pub const RENEW_LABEL: &str = "Renew…";
pub const KEEP_IT_LABEL: &str = "Keep it";
pub const COPY_LABEL: &str = "Copy";
/// On agy's row, and under agy's machine choice.
pub const AGY_FAQ_TEXT: &str = "Google's Antigravity FAQ says that running agy inside another application is not supported on consumer plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps within it.";

/// The variable of Claude Code's token, the one a token's date is about.
const TOKEN_VARIABLE: &str = "CLAUDE_CODE_OAUTH_TOKEN";
/// How many days before a token's end its line says to renew it.
const TOKEN_FAR_DAYS: i64 = 30;
/// How many days before a login's end its line says to sign in again.
const LOGIN_NEAR_DAYS: i64 = 10;
/// A date as the rows read it: `29 Nov 2026`.
const DATE_FORMAT: &str = "%-d %b %Y";

/// A row's state as a word; `checking` reads in its place.
pub fn state_word(state: SignInState, checking: bool) -> &'static str {
    if checking {
        return CHECKING_LABEL;
    }
    match state {
        SignInState::SignedIn => "Signed in",
        SignInState::SignedOut => "Signed out",
        SignInState::Refused => "Refused",
        SignInState::OtherSignIn => "Another sign-in",
        SignInState::Unknown => "Cannot tell",
        SignInState::Unchecked => "Not checked",
    }
}

/// The tone of a state's mark; neutral while a check runs.
pub fn state_tone(state: SignInState, checking: bool) -> StateTone {
    if checking {
        return StateTone::Neutral;
    }
    match state {
        SignInState::SignedIn => StateTone::Ok,
        SignInState::SignedOut => StateTone::Warn,
        SignInState::Refused | SignInState::OtherSignIn => StateTone::Error,
        SignInState::Unknown | SignInState::Unchecked => StateTone::Neutral,
    }
}

/// How long ago a row was checked: `checked 12 s ago`, `checked 4 min ago`,
/// `checked 3 h ago`, `checked 1 day ago`, `checked 2 days ago`; a time
/// ahead of `now` reads as 0 s; none is `never checked`.
pub fn checked_text(checked_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(at) = checked_at else {
        return "never checked".to_owned();
    };
    let secs = now.signed_duration_since(at).num_seconds().max(0);
    match secs {
        0..=59 => format!("checked {secs} s ago"),
        60..=3599 => format!("checked {} min ago", secs / 60),
        3600..=86_399 => format!("checked {} h ago", secs / 3600),
        86_400..=172_799 => "checked 1 day ago".to_owned(),
        _ => format!("checked {} days ago", secs / 86_400),
    }
}

/// `Account: ` and the fields present (email, organization, subscription),
/// cleaned and joined by ` · `; none, no line.
pub fn account_line(account: &Account) -> Option<String> {
    let fields: Vec<String> = [&account.email, &account.organization, &account.subscription]
        .into_iter()
        .filter_map(|field| field.as_deref())
        .map(|field| shown_text(field, MAX_SHOWN_LABEL_CHARS))
        .filter(|field| !field.is_empty())
        .collect();
    (!fields.is_empty()).then(|| format!("Account: {}", fields.join(" · ")))
}

/// The sign-in variables of an agents row, cleaned and sorted.
fn variable_names(agents: &AgentsSignIn) -> Vec<String> {
    let mut names: Vec<String> = agents
        .variables
        .iter()
        .map(|name| shown_text(name, MAX_SHOWN_LABEL_CHARS))
        .collect();
    names.sort();
    names
}

/// What a single sign-in variable is, for the assignment's line.
fn variable_kind(name: &str) -> &'static str {
    match name {
        "CLAUDE_CODE_OAUTH_TOKEN" => "a token",
        "CODEX_API_KEY" => "an OpenAI API key",
        "GEMINI_API_KEY" => "a Gemini API key",
        "CLAUDE_CONFIG_DIR" => "a configuration folder",
        "ANTHROPIC_API_KEY" => "an API key",
        _ => "sign-in variables",
    }
}

/// The line of what the program's agents are assigned.
pub fn assignment_line(program: AgentProgram, agents: &AgentsSignIn) -> String {
    let names = variable_names(agents);
    match agents.choice {
        SignInChoice::OwnFolder => {
            format!("Assigned: this runtime's own {} folder", program.name())
        }
        SignInChoice::Secrets if names.is_empty() => "Assigned, but gone from Secrets".to_owned(),
        SignInChoice::Secrets => {
            let kind = match names.as_slice() {
                [only] => variable_kind(only),
                _ => "sign-in variables",
            };
            format!("Assigned: {kind} in Secrets ({})", names.join(", "))
        }
        SignInChoice::Machine if names.is_empty() => {
            "Not assigned: the machine's own sign-in".to_owned()
        }
        SignInChoice::Machine => format!(
            "In Secrets ({}), not kept: if it is removed there, {} uses the machine's own \
             sign-in.",
            names.join(", "),
            program.name()
        ),
    }
}

/// What the program's last turn showed of the sign-in; none when no turn
/// ended since the daemon started, or when the turn's finding is shown
/// elsewhere (`other` and `refused` are the state's and the hold's words).
pub fn last_turn_line(
    program: AgentProgram,
    agents: &AgentsSignIn,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<String> {
    let turn = agents.last_turn.as_ref()?;
    let time = moment_text(turn.at, now, zone);
    let name = program.name();
    match turn.found {
        TurnFound::Assigned
            if agents.choice == SignInChoice::Machine && agents.variables.is_empty() =>
        {
            Some(format!("The last turn, {time}, signed in."))
        }
        TurnFound::Assigned => Some(format!("The last turn, {time}, used the assigned sign-in.")),
        TurnFound::Ran => Some(format!(
            "The last turn, {time}, ran, so {name} is signed in. It does not say with which \
             account."
        )),
        TurnFound::Other | TurnFound::Refused => None,
        TurnFound::NotSignIn => Some(format!(
            "The last turn, {time}, failed for another reason than the sign-in. Its chat shows \
             {name}'s message."
        )),
        TurnFound::Nothing => Some(format!(
            "The last turn, {time}, did not say which sign-in it used or why it failed, so the \
             daemon cannot tell whether it used the assigned one. This version of {name} may \
             not print it."
        )),
    }
}

/// Whether the row's choice is Claude Code's token in Secrets.
fn has_token(agents: &AgentsSignIn) -> bool {
    agents.choice == SignInChoice::Secrets
        && agents.variables.iter().any(|name| name == TOKEN_VARIABLE)
}

/// Keep it is offered on `row`: the machine's own sign-in with a variable in
/// Secrets that is not kept, on a program's row (the one that has a form).
pub fn keep_it_offered(row: &SignIn) -> bool {
    program_of(row).is_some()
        && row.agents.as_ref().is_some_and(|agents| {
            agents.choice == SignInChoice::Machine && !agents.variables.is_empty()
        })
}

/// Renew… is offered on `row`: Claude Code's token kept in Secrets.
pub fn renew_offered(row: &SignIn) -> bool {
    row.program == Some(AgentProgram::ClaudeCode) && row.agents.as_ref().is_some_and(has_token)
}

/// A token's line (it ends about a year after it was made).
fn token_end_line(agents: &AgentsSignIn, ends_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let end = ends_at.format(DATE_FORMAT);
    let left = ends_at.signed_duration_since(now);
    if left <= TimeDelta::zero() {
        "The token was made over a year ago and has likely ended. Renew it.".to_owned()
    } else if left > TimeDelta::days(TOKEN_FAR_DAYS) {
        match agents.assigned_on {
            Some(made) => format!("Token made on {}; it ends about {end}.", format_day(made)),
            None => format!("The token ends about {end}."),
        }
    } else {
        format!("The token ends about {end}. Renew it before then.")
    }
}

/// A day as the rows read it.
fn format_day(day: NaiveDate) -> String {
    day.format(DATE_FORMAT).to_string()
}

/// When Claude Code's token or login ends; none for the others.
pub fn ends_line(
    agents: &AgentsSignIn,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<String> {
    match (agents.ends_by, agents.ends_at) {
        (Some(EndsBy::TokenYear), Some(ends_at)) => Some(token_end_line(agents, ends_at, now)),
        (Some(EndsBy::Login), Some(ends_at)) => {
            let end = zone.local(ends_at).format(DATE_FORMAT);
            let mut line = format!("The login ends by {end}, perhaps up to three days earlier.");
            if ends_at.signed_duration_since(now) <= TimeDelta::days(LOGIN_NEAR_DAYS) {
                line.push_str(" Sign in again before then.");
            }
            Some(line)
        }
        _ => has_token(agents)
            .then(|| "When the token was made is not known. Renew… lets you say.".to_owned()),
    }
}

/// The agents row of `program` in `overview`.
fn agents_row(overview: &SignInsOverview, program: AgentProgram) -> Option<&SignIn> {
    overview
        .sign_ins
        .iter()
        .find(|row| row.kind == SignInKind::Agents && row.program == Some(program))
}

/// Whether a hold's reason is one a sign-in sets, as the held line and the
/// row's Try again read it.
fn is_sign_in_reason(reason: SignInHoldReason) -> bool {
    matches!(
        reason,
        SignInHoldReason::Refused
            | SignInHoldReason::AccountOnHold
            | SignInHoldReason::Organization
            | SignInHoldReason::SignedOut
            | SignInHoldReason::OtherSignIn
            | SignInHoldReason::Gone
    )
}

/// The program's hold, when it is a sign-in's: `refused`, `account_on_hold`,
/// `organization`, `signed_out`, `other_sign_in` or `gone`. A `limit`, a
/// `failing` or a reason this build does not know is not.
pub fn sign_in_hold(overview: &SignInsOverview, program: AgentProgram) -> Option<SignInHoldReason> {
    let hold = agents_row(overview, program)?
        .agents
        .as_ref()?
        .hold
        .as_ref()?;
    is_sign_in_reason(hold.reason).then_some(hold.reason)
}

/// The sign-in hold that makes `intent` wait: the hold of the program it
/// runs under (its own, else `default`), with that program. The one rule of
/// "a held program with an intent that waits", for the runtime's line and
/// for the intent's reason alike; the caller says the intent is queued.
pub fn intent_sign_in_hold(
    overview: &SignInsOverview,
    intent: &Intent,
    default: AgentProgram,
) -> Option<(AgentProgram, SignInHoldReason)> {
    let program = intent.program.unwrap_or(default);
    Some((program, sign_in_hold(overview, program)?))
}

/// Each program's sign-in hold, in [`AgentProgram::ALL`] order, for the
/// programs that have one; none without an overview.
pub fn sign_in_holds(overview: Option<&SignInsOverview>) -> Vec<(AgentProgram, SignInHoldReason)> {
    let Some(overview) = overview else {
        return Vec::new();
    };
    AgentProgram::ALL
        .into_iter()
        .filter_map(|program| Some((program, sign_in_hold(overview, program)?)))
        .collect()
}

/// The line of a program held for its sign-in.
pub fn held_line(program: AgentProgram) -> String {
    format!(
        "{}'s agents wait until its sign-in is fixed.",
        program.name()
    )
}

/// The runtime's info line while `program` is held for its sign-in and an
/// intent of it is queued: `Queue held: Claude Code is not signed in`. None
/// for a reason that is not a sign-in's.
pub fn queue_held_sign_in_text(program: AgentProgram, reason: SignInHoldReason) -> Option<String> {
    let name = program.name();
    match reason {
        SignInHoldReason::Refused
        | SignInHoldReason::AccountOnHold
        | SignInHoldReason::Organization => {
            Some(format!("Queue held: {name}'s sign-in was refused"))
        }
        SignInHoldReason::SignedOut | SignInHoldReason::Gone => {
            Some(format!("Queue held: {name} is not signed in"))
        }
        SignInHoldReason::OtherSignIn => Some(format!("Queue held: {name} uses another sign-in")),
        _ => None,
    }
}

/// A queued intent's reason while its program is held for its sign-in:
/// `Waiting: Claude Code is not signed in. Sign-ins says how.` None for a
/// reason that is not a sign-in's.
pub fn waiting_sign_in_text(program: AgentProgram, reason: SignInHoldReason) -> Option<String> {
    let name = program.name();
    match reason {
        SignInHoldReason::Refused
        | SignInHoldReason::AccountOnHold
        | SignInHoldReason::Organization => Some(format!(
            "Waiting: {name}'s sign-in was refused. Sign it in again, then Check now in Sign-ins."
        )),
        SignInHoldReason::SignedOut | SignInHoldReason::Gone => Some(format!(
            "Waiting: {name} is not signed in. Sign-ins says how."
        )),
        SignInHoldReason::OtherSignIn => Some(format!(
            "Waiting: {name} uses another sign-in than the one assigned. Sign-ins says which."
        )),
        _ => None,
    }
}

/// Whether Try again shows for a hold of `reason`: only the reasons it can
/// lift (`refused`, `account_on_hold`, `organization`). `signed_out`,
/// `other_sign_in` and `gone` have their own ways out.
pub fn try_again_offered(reason: SignInHoldReason) -> bool {
    matches!(
        reason,
        SignInHoldReason::Refused
            | SignInHoldReason::AccountOnHold
            | SignInHoldReason::Organization
    )
}

/// The line of a program whose hold is being probed.
pub fn probing_text(program: AgentProgram) -> String {
    format!("{} is being tried again with one intent.", program.name())
}

/// The programs whose agents rows have the choice `secrets`: the ones whose
/// removal of a variable holds the program.
pub fn kept_programs(overview: &SignInsOverview) -> Vec<AgentProgram> {
    overview
        .sign_ins
        .iter()
        .filter(|row| row.kind == SignInKind::Agents)
        .filter_map(|row| {
            let agents = row.agents.as_ref()?;
            (agents.choice == SignInChoice::Secrets)
                .then_some(row.program)
                .flatten()
        })
        .collect()
}

/// Which button an agents row draws to choose its sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignButton {
    /// `Assign…`: the program is on the machine's own sign-in.
    Assign,
    /// `Change…`: it has an assignment.
    Change,
}

/// One row, as text and as the buttons it draws.
#[derive(Debug, Clone, PartialEq)]
pub struct SignInRowVm {
    /// The wire id.
    pub id: String,
    pub program: Option<AgentProgram>,
    /// `Claude Code · Max (personal)`: an agents row with a label; else the
    /// row's own name.
    pub name: String,
    pub word: &'static str,
    pub tone: StateTone,
    pub time: String,
    pub message: Option<String>,
    pub account: Option<String>,
    pub assignment: Option<String>,
    /// Keep it is drawn: the machine's own sign-in with a variable in
    /// Secrets that is not kept.
    pub keep_it: bool,
    pub ends: Option<String>,
    pub last_turn: Option<String>,
    pub agy_faq: bool,
    /// Sign in is drawn.
    pub sign_in: bool,
    /// Sign out is drawn.
    pub sign_out: bool,
    pub try_again: bool,
    /// Agents rows only.
    pub assign: Option<AssignButton>,
    pub renew: bool,
}

/// The cleaned text of a daemon's sentence, none when it is blank.
fn shown_message(message: Option<&str>) -> Option<String> {
    let shown = shown_text(message?, MAX_SHOWN_MESSAGE_CHARS);
    (!shown.is_empty()).then_some(shown)
}

/// A row's name: `{PROGRAM} · {label}` for an agents row with a label.
fn row_name(row: &SignIn, program: Option<AgentProgram>) -> String {
    let label = row
        .agents
        .as_ref()
        .and_then(|agents| agents.label.as_deref())
        .map(|label| shown_text(label, MAX_SHOWN_LABEL_CHARS))
        .filter(|label| !label.is_empty());
    match (program, label) {
        (Some(program), Some(label)) => format!("{} · {label}", program.name()),
        _ => shown_text(&row.name, MAX_SHOWN_LABEL_CHARS),
    }
}

/// The parts of a row only an agents row has.
struct AgentsParts {
    assignment: String,
    keep_it: bool,
    ends: Option<String>,
    last_turn: Option<String>,
    assign: AssignButton,
    renew: bool,
    try_again: bool,
}

fn agents_parts(
    program: AgentProgram,
    row: &SignIn,
    agents: &AgentsSignIn,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> AgentsParts {
    let machine = agents.choice == SignInChoice::Machine;
    AgentsParts {
        assignment: assignment_line(program, agents),
        keep_it: keep_it_offered(row),
        ends: ends_line(agents, now, zone),
        last_turn: last_turn_line(program, agents, now, zone),
        assign: if machine {
            AssignButton::Assign
        } else {
            AssignButton::Change
        },
        renew: renew_offered(row),
        try_again: agents
            .hold
            .as_ref()
            .is_some_and(|hold| try_again_offered(hold.reason)),
    }
}

fn row_vm(row: &SignIn, now: DateTime<Utc>, zone: &dyn LocalZone) -> SignInRowVm {
    let program = row.program.filter(|_| row.kind == SignInKind::Agents);
    let parts = match (program, row.agents.as_ref()) {
        (Some(program), Some(agents)) => Some(agents_parts(program, row, agents, now, zone)),
        _ => None,
    };
    SignInRowVm {
        id: row.id.clone(),
        program,
        name: row_name(row, program),
        word: state_word(row.state, row.checking),
        tone: state_tone(row.state, row.checking),
        time: checked_text(row.checked_at, now),
        message: shown_message(row.message.as_deref()),
        account: row
            .agents
            .as_ref()
            .and_then(|agents| agents.account.as_ref())
            .and_then(account_line),
        agy_faq: program == Some(AgentProgram::Agy),
        sign_in: row.state != SignInState::SignedIn && row.sign_in.is_some(),
        sign_out: row.sign_out.is_some(),
        assignment: parts.as_ref().map(|p| p.assignment.clone()),
        keep_it: parts.as_ref().is_some_and(|p| p.keep_it),
        ends: parts.as_ref().and_then(|p| p.ends.clone()),
        last_turn: parts.as_ref().and_then(|p| p.last_turn.clone()),
        try_again: parts.as_ref().is_some_and(|p| p.try_again),
        assign: parts.as_ref().map(|p| p.assign),
        renew: parts.as_ref().is_some_and(|p| p.renew),
    }
}

/// The line of a program held for its sign-in, and whose it is (its id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldLineVm {
    pub program: AgentProgram,
    pub text: String,
}

/// What the popover and the section draw: the held lines, the agents rows
/// in the daemon's order, then the other rows.
#[derive(Debug, Clone, PartialEq)]
pub struct SignInsVm {
    pub held: Vec<HeldLineVm>,
    pub agents: Vec<SignInRowVm>,
    pub others: Vec<SignInRowVm>,
}

/// A row of this daemon's overview that is shown: an agents row of a
/// program, or any other kind a daemon sends except `app` (the app's own
/// rows come only from the app).
fn is_agents_row(row: &SignIn) -> bool {
    row.kind == SignInKind::Agents && row.program.is_some() && row.agents.is_some()
}

/// The daemon's rows (a daemon's `app` row dropped), then `app_rows`.
pub fn sign_ins_vm(
    overview: &SignInsOverview,
    app_rows: &[SignIn],
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> SignInsVm {
    let daemon = overview
        .sign_ins
        .iter()
        .filter(|row| row.kind != SignInKind::App);
    let agents: Vec<&SignIn> = daemon.clone().filter(|row| is_agents_row(row)).collect();
    let others = daemon
        .filter(|row| !is_agents_row(row))
        .chain(app_rows.iter());
    SignInsVm {
        held: agents
            .iter()
            .filter_map(|row| row.program)
            .filter(|program| sign_in_hold(overview, *program).is_some())
            .map(|program| HeldLineVm {
                program,
                text: held_line(program),
            })
            .collect(),
        agents: agents.iter().map(|row| row_vm(row, now, zone)).collect(),
        others: others.map(|row| row_vm(row, now, zone)).collect(),
    }
}

/// The card's Sign-ins button.
#[derive(Debug, Clone, PartialEq)]
pub struct CardButtonVm {
    pub text: String,
    pub tone: StateTone,
    pub a11y_label: String,
}

/// The rows the card counts: the daemon's (a daemon's `app` row dropped),
/// then the app's.
fn counted_rows<'a>(
    overview: &'a SignInsOverview,
    app_rows: &'a [SignIn],
) -> impl Iterator<Item = &'a SignIn> {
    overview
        .sign_ins
        .iter()
        .filter(|row| row.kind != SignInKind::App)
        .chain(app_rows.iter())
}

/// How many rows count as signed out (`signed_out`, `refused` and
/// `other_sign_in`).
pub fn signed_out_count(overview: &SignInsOverview, app_rows: &[SignIn]) -> usize {
    counted_rows(overview, app_rows)
        .filter(|row| row.state.counts_as_signed_out())
        .count()
}

/// The card's button: `{n} signed out` while any row is, `Signed in` when
/// every row is, else `Sign-ins`. None while not connected or before the
/// daemon has said anything.
pub fn card_button(
    overview: Option<&SignInsOverview>,
    app_rows: &[SignIn],
    connected: bool,
) -> Option<CardButtonVm> {
    let overview = overview.filter(|_| connected)?;
    let signed_out = signed_out_count(overview, app_rows);
    let mut rows = counted_rows(overview, app_rows).peekable();
    let any = rows.peek().is_some();
    let all_in = rows.all(|row| row.state == SignInState::SignedIn);
    let (text, tone, a11y_label) = if signed_out > 0 {
        (
            format!("{signed_out} signed out"),
            StateTone::Warn,
            format!("Sign-ins: {signed_out} signed out"),
        )
    } else if any && all_in {
        (
            "Signed in".to_owned(),
            StateTone::Neutral,
            "Sign-ins: all signed in".to_owned(),
        )
    } else {
        (
            SIGN_INS_TITLE.to_owned(),
            StateTone::Neutral,
            SIGN_INS_TITLE.to_owned(),
        )
    };
    Some(CardButtonVm {
        text,
        tone,
        a11y_label,
    })
}

/// The label of `program`'s agents row, cleaned; None without one.
pub fn default_label(overview: Option<&SignInsOverview>, program: AgentProgram) -> Option<String> {
    let label = agents_row(overview?, program)?
        .agents
        .as_ref()?
        .label
        .as_deref()?;
    let shown = shown_text(label, MAX_SHOWN_LABEL_CHARS);
    (!shown.is_empty()).then_some(shown)
}

// Signing in and out: what a person runs, and where.

/// Under a form that stopped part way.
pub const HALF_DONE_TEXT: &str =
    "Part of the change was made, not all of it. Save again to finish it.";
/// After a change outlasted the shell's command timeout.
pub const ASSIGN_GOES_ON_TEXT: &str =
    "The daemon is still working on it: the rows change when it is done.";
/// The caption of Keep it's small form.
pub const KEEP_IT_CAPTION: &str = "Keep it: if it is removed from Secrets, the agents then wait instead of using the machine's own sign-in.";
/// The caption of Renew…'s form.
pub const RENEW_CAPTION: &str = "Renew the token";
pub const LABEL_LABEL: &str = "Label";
pub const LABEL_PLACEHOLDER: &str = "Max (personal)";
pub const MADE_ON_LABEL: &str = "Made on";
pub const HOW_LABEL: &str = "How";

const THEN_CHECK_NOW: &str = "Then Check now.";
const SET_IN_SECRETS: &str = "Set where it points in Settings, Secrets.";
const OWN_FOLDER_SIGN_IN: &str = "Sign in with the account of the subscription this runtime's agents should use. If no browser opens there, copy the address it shows into a browser here, and paste back the code it gives you.";
const AGY_RUN_ONCE: &str = "Run agy once in that terminal and sign in with Google when it asks, then quit it. agy has no login command.";
const AGY_SIGN_OUT: &str = "To sign agy out, run agy there, then type /logout. That signs out agy for your whole user there, every runtime that uses its stored sign-in, and Antigravity's own app.";
const CLAUDE_TOKEN_MADE: &str = "On a computer with a browser, run claude setup-token and sign in with the account of the subscription these agents should use. It prints a token that lasts a year.";
const OPENAI_KEY_MADE: &str = "Create an API key for these agents in your OpenAI account's API settings. It is billed at API prices, not by your ChatGPT plan.";
const GEMINI_KEY_MADE: &str = "Create a Gemini API key for these agents in Google AI Studio. It is billed by AI Studio, not by your Google AI plan.";
const KEEP_THE_TOKEN: &str = "Keep the token where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself.";
const KEEP_THE_KEY: &str = "Keep the key where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself.";
const CODEX_KEY_THEN: &str = "Then send a message: codex login status does not check a key, and the first turn says whether it works.";
const GEMINI_KEY_THEN: &str = "Then send a message: agy's check does not see a key, and the first turn says whether it works.";

/// Where the runtime's daemon is, for the where line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    ThisComputer,
    Ssh {
        destination: String,
        port: Option<u16>,
    },
}

/// Where `runtime`'s daemon is; with no runtime, this computer.
pub fn where_of(runtime: Option<&Runtime>) -> Where {
    match runtime.map(|runtime| &runtime.place) {
        Some(Place::Ssh(ssh)) => Where::Ssh {
            destination: ssh.destination.as_str().to_owned(),
            port: ssh.port,
        },
        Some(Place::ThisComputer) | None => Where::ThisComputer,
    }
}

/// The sentence above a command: where to run it.
pub fn where_line(place: &Where) -> String {
    match place {
        Where::ThisComputer => "In a terminal on this computer, run:".to_owned(),
        Where::Ssh {
            destination,
            port: None,
        } => format!(
            "In a terminal, run ssh {}, then:",
            shell_quoted(destination)
        ),
        Where::Ssh {
            destination,
            port: Some(port),
        } => format!(
            "In a terminal, run ssh -p {port} {}, then:",
            shell_quoted(destination)
        ),
    }
}

/// `arg` as one word of a POSIX shell: as it is when it holds only ASCII
/// letters, digits and `_./:@%+=,-`, else in single quotes with each quote
/// inside written `'\''`.
pub fn shell_quoted(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:@%+=,-".contains(c));
    if plain {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// Whether `name` is a shell variable's name, which a line can set unquoted.
fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A command as a person types it: each `env` entry as `NAME=value` in name
/// order, then the arguments, each quoted for a POSIX shell. None when a name
/// is not a shell variable's (a line with it would not run as shown), or
/// when there is nothing to run.
pub fn command_line(run: &[String], env: &BTreeMap<String, String>) -> Option<String> {
    if run.is_empty() || !env.keys().all(|name| is_variable_name(name)) {
        return None;
    }
    Some(
        env.iter()
            .map(|(name, value)| format!("{name}={}", shell_quoted(value)))
            .chain(run.iter().map(|arg| shell_quoted(arg)))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// What a person reads and does to sign in or out by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInStepsVm {
    /// Sentences above the where line.
    pub before: Vec<String>,
    pub where_line: Option<String>,
    /// The command, with Copy.
    pub command: Option<String>,
    pub after: Vec<String>,
    /// `Open Settings, Secrets` is drawn.
    pub open_secrets: bool,
}

/// The daemon's help text, cleaned; none when it has none or is blank.
fn help_line(help: Option<&str>) -> Option<String> {
    shown_message(help)
}

/// The program of an agents row.
fn program_of(row: &SignIn) -> Option<AgentProgram> {
    row.program.filter(|_| row.kind == SignInKind::Agents)
}

/// The steps of a row's sign-in; none when it has no way to sign in.
pub fn sign_in_steps(row: &SignIn, place: &Where) -> Option<SignInStepsVm> {
    match row.sign_in.as_ref()? {
        HowToSignIn::Run { run, env, help, .. } => {
            let on_own_folder = row
                .agents
                .as_ref()
                .is_some_and(|agents| agents.choice == SignInChoice::OwnFolder);
            let command = command_line(run, env);
            // The sentences above a command say nothing without one.
            let before = match program_of(row) {
                _ if command.is_none() => Vec::new(),
                Some(AgentProgram::Agy) => vec![AGY_RUN_ONCE.to_owned()],
                Some(_) if on_own_folder => vec![OWN_FOLDER_SIGN_IN.to_owned()],
                _ => Vec::new(),
            };
            let mut after: Vec<String> = help_line(help.as_deref()).into_iter().collect();
            after.push(THEN_CHECK_NOW.to_owned());
            Some(SignInStepsVm {
                before,
                where_line: command.is_some().then(|| where_line(place)),
                command,
                after,
                open_secrets: false,
            })
        }
        HowToSignIn::Token { variable } => Some(token_steps(variable)),
        HowToSignIn::Secrets { help } => {
            let mut after = vec![SET_IN_SECRETS.to_owned()];
            after.extend(help_line(help.as_deref()));
            Some(SignInStepsVm {
                before: Vec::new(),
                where_line: None,
                command: None,
                after,
                open_secrets: true,
            })
        }
    }
}

/// How to make a token or a key by hand and point `variable` at it.
fn token_steps(variable: &str) -> SignInStepsVm {
    let (made, keep, last) = match variable {
        "CLAUDE_CODE_OAUTH_TOKEN" => (CLAUDE_TOKEN_MADE, KEEP_THE_TOKEN, THEN_CHECK_NOW),
        "CODEX_API_KEY" => (OPENAI_KEY_MADE, KEEP_THE_KEY, CODEX_KEY_THEN),
        "GEMINI_API_KEY" => (GEMINI_KEY_MADE, KEEP_THE_KEY, GEMINI_KEY_THEN),
        _ => {
            return SignInStepsVm {
                before: Vec::new(),
                where_line: None,
                command: None,
                after: vec![SET_IN_SECRETS.to_owned()],
                open_secrets: true,
            }
        }
    };
    let point = format!(
        "Point {variable} at it: in Settings, Secrets for a variable or a provider, or by hand in \
         secrets.toml under [agent_env] for a command."
    );
    SignInStepsVm {
        before: Vec::new(),
        where_line: None,
        command: None,
        after: vec![made.to_owned(), keep.to_owned(), point, last.to_owned()],
        open_secrets: true,
    }
}

/// The four lines Renew…'s form shows: how to make a new Claude Code token
/// by hand and point its variable at it.
pub fn renew_token_lines() -> Vec<String> {
    token_steps(TOKEN_VARIABLE).after
}

/// What Sign out does on a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignOutVm {
    /// The daemon runs it, after this question, drawn under the row.
    Confirm {
        title: String,
        text: String,
    },
    Steps(SignInStepsVm),
}

/// Sign out on `row`; none when it has no way to sign out.
pub fn sign_out_vm(row: &SignIn, place: &Where) -> Option<SignOutVm> {
    let out = row.sign_out.as_ref()?;
    let label = shown_text(&out.label, MAX_SHOWN_LABEL_CHARS);
    let program = program_of(row);
    if out.by_daemon {
        let name = program.map_or_else(|| label.clone(), |program| program.name().to_owned());
        return Some(SignOutVm::Confirm {
            title: format!("Sign this runtime's {name} agents out?"),
            text: format!(
                "{name} forgets the login kept in this runtime's own folder. Its queued intents \
                 wait until you sign in again."
            ),
        });
    }
    let mut after: Vec<String> = help_line(out.help.as_deref()).into_iter().collect();
    let command = out.run.as_ref().and_then(|run| command_line(run, &out.env));
    let Some(command) = command else {
        if program == Some(AgentProgram::Agy) {
            after.push(AGY_SIGN_OUT.to_owned());
        }
        // Nothing to run and nothing to say: no Sign out.
        if after.is_empty() {
            return None;
        }
        return Some(SignOutVm::Steps(SignInStepsVm {
            before: Vec::new(),
            where_line: None,
            command: None,
            after,
            open_secrets: false,
        }));
    };
    after.push(sign_out_tail(program, &label, out.env.is_empty()));
    Some(SignOutVm::Steps(SignInStepsVm {
        before: vec![sign_out_first_line(&label, place)],
        where_line: None,
        command: Some(command),
        after,
        open_secrets: false,
    }))
}

/// `To sign {label} out, run on this computer:`; over SSH, `To sign {label}
/// out, ` and the where line with its first letter lowercased.
fn sign_out_first_line(label: &str, place: &Where) -> String {
    match place {
        Where::ThisComputer => format!("To sign {label} out, run on this computer:"),
        Where::Ssh { .. } => {
            let line = where_line(place);
            let mut letters = line.chars();
            let lowered: String = letters
                .next()
                .map(|first| first.to_lowercase().chain(letters).collect())
                .unwrap_or_default();
            format!("To sign {label} out, {lowered}")
        }
    }
}

/// What a shown sign-out ends, after its command.
fn sign_out_tail(program: Option<AgentProgram>, label: &str, no_env: bool) -> String {
    match program {
        Some(program) if no_env => format!(
            "That signs out your own {} there, and every runtime there without a sign-in of its \
             own. Then Check now.",
            program.name()
        ),
        Some(_) => THEN_CHECK_NOW.to_owned(),
        None => format!(
            "That signs out every program of yours that uses {label} there, not only \
             SmithAgents. Then Check now."
        ),
    }
}

// The Assign form.

/// What the Assign form's How offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignChoice {
    OwnFolder,
    Pointer,
    Machine,
}

/// The choices of `program`'s form, in order, with their names.
pub fn assign_choices(program: AgentProgram) -> Vec<(AssignChoice, &'static str)> {
    const MACHINE: (AssignChoice, &str) = (AssignChoice::Machine, "The machine's own sign-in");
    match program {
        AgentProgram::ClaudeCode => vec![
            (AssignChoice::OwnFolder, "This runtime's own sign-in folder"),
            (AssignChoice::Pointer, "A token from claude setup-token"),
            MACHINE,
        ],
        AgentProgram::Codex => vec![
            (AssignChoice::OwnFolder, "This runtime's own Codex folder"),
            (AssignChoice::Pointer, "An OpenAI API key (CODEX_API_KEY)"),
            MACHINE,
        ],
        AgentProgram::Agy => vec![
            (AssignChoice::Pointer, "A Gemini API key (GEMINI_API_KEY)"),
            MACHINE,
        ],
    }
}

/// The program of a form's row; none for a row that is not an agents row,
/// which has no form and sends no choice.
fn form_program(row: &SignIn) -> Option<AgentProgram> {
    program_of(row)
}

/// The choice a form starts on: the row's own, or the program's first; none
/// for a row with no program.
pub fn assign_start(row: &SignIn) -> Option<AssignChoice> {
    let program = form_program(row)?;
    Some(match row.agents.as_ref().map(|agents| agents.choice) {
        Some(SignInChoice::OwnFolder) => AssignChoice::OwnFolder,
        Some(SignInChoice::Secrets) => AssignChoice::Pointer,
        Some(SignInChoice::Machine) | None => {
            if program == AgentProgram::Agy {
                AssignChoice::Pointer
            } else {
                AssignChoice::OwnFolder
            }
        }
    })
}

/// The variable a program's token or key choice points.
pub fn pointer_variable(program: AgentProgram) -> &'static str {
    match program {
        AgentProgram::ClaudeCode => TOKEN_VARIABLE,
        AgentProgram::Codex => "CODEX_API_KEY",
        AgentProgram::Agy => "GEMINI_API_KEY",
    }
}

/// What the Assign form says for the chosen choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignFormVm {
    pub caption: String,
    pub first_line: String,
    /// Under the chosen choice.
    pub choice_help: Vec<String>,
    pub label_help: String,
    /// Made on is drawn: Claude Code's token only.
    pub made_on: bool,
    /// The second folder sentence, when the row leaves its own folder.
    pub leaving_note: Option<String>,
    /// `Save removes … from Secrets.`
    pub removes: Option<String>,
    pub agy_faq: bool,
}

/// What a new session of an own folder's program loses.
fn new_session_sentence(program: AgentProgram) -> String {
    format!(
        "Each agent's next message starts a new {} session: what the agents remember of \
         earlier turns stays with the folder they used before. Their chats are kept.",
        program.name()
    )
}

/// Where the program keeps its own folder's login: the row's folder once the
/// daemon made it, else its name in the daemon's home folder.
fn own_folder_text(row: &SignIn, made_as: &str) -> String {
    let made = row
        .agents
        .as_ref()
        .filter(|agents| agents.choice == SignInChoice::OwnFolder)
        .and_then(|agents| agents.folder.as_deref())
        .map(|folder| shown_text(folder, MAX_SHOWN_MESSAGE_CHARS))
        .filter(|folder| !folder.is_empty());
    made.unwrap_or_else(|| format!("{made_as} in the daemon's home folder"))
}

/// The sentences under the chosen choice.
fn choice_help(row: &SignIn, program: AgentProgram, chosen: AssignChoice) -> Vec<String> {
    match (chosen, program) {
        (AssignChoice::Machine, _) => vec![
            "Shared with every runtime on that machine that has no sign-in of its own.".to_owned(),
        ],
        (AssignChoice::OwnFolder, AgentProgram::ClaudeCode) => vec![
            format!(
                "You sign in once with claude auth login. Claude Code keeps the login in {} and \
                 renews it.",
                own_folder_text(row, "claude-config")
            ),
            "Agents with this runtime's own sign-in folder do not use your own Claude Code \
             settings, plugins, skills, memory or connected (MCP) servers: those stay in ~/.claude \
             and ~/.claude.json, and these agents start from an empty folder. What a repository \
             keeps in its own .claude folder and .mcp.json still applies."
                .to_owned(),
            new_session_sentence(program),
        ],
        (AssignChoice::OwnFolder, AgentProgram::Codex) => vec![
            format!(
                "You sign in once with codex login. Codex keeps the login in {}.",
                own_folder_text(row, "codex-home")
            ),
            "Agents with this runtime's own Codex folder do not use your own Codex settings, MCP \
             servers or skills: those stay in ~/.codex, and these agents start from an empty \
             folder."
                .to_owned(),
            new_session_sentence(program),
        ],
        // agy has no folder of its own to choose.
        (AssignChoice::OwnFolder, AgentProgram::Agy) => Vec::new(),
        (AssignChoice::Pointer, AgentProgram::ClaudeCode) => vec![
            "It lasts a year, and is found through a pointer: a variable of the daemon or a \
             provider."
                .to_owned(),
            COMMAND_BY_HAND_NOTE.to_owned(),
        ],
        (AssignChoice::Pointer, AgentProgram::Codex) => vec![
            "Billed at API prices, not by your ChatGPT plan, and found through a pointer: a \
             variable of the daemon or a provider."
                .to_owned(),
            COMMAND_BY_HAND_NOTE.to_owned(),
        ],
        (AssignChoice::Pointer, AgentProgram::Agy) => vec![
            "Billed by Google AI Studio, not by your Google AI plan, found through a pointer. \
             The only way to give this runtime an agy sign-in of its own."
                .to_owned(),
            COMMAND_BY_HAND_NOTE.to_owned(),
        ],
    }
}

/// The form for `row` with `chosen` chosen; none for a row with no program.
pub fn assign_form(row: &SignIn, chosen: AssignChoice) -> Option<AssignFormVm> {
    let program = form_program(row)?;
    let name = program.name();
    let label_help = if program == AgentProgram::ClaudeCode {
        "A name for the subscription, shown on the card. Claude Code may also name the account \
         once it is checked; when it does not, the label is all there is."
            .to_owned()
    } else {
        format!(
            "A name for the account, shown on the card. {name} does not name it, so the label is \
             all there is."
        )
    };
    let on_own_folder = row
        .agents
        .as_ref()
        .is_some_and(|agents| agents.choice == SignInChoice::OwnFolder);
    let leaving =
        on_own_folder && chosen != AssignChoice::OwnFolder && program != AgentProgram::Agy;
    Some(AssignFormVm {
        caption: format!("Assign a {name} sign-in"),
        first_line: format!(
            "This runtime's {name} agents use the account you sign in with here. Other runtimes \
             and programs are not changed."
        ),
        choice_help: choice_help(row, program, chosen),
        label_help,
        made_on: chosen == AssignChoice::Pointer && program == AgentProgram::ClaudeCode,
        leaving_note: leaving.then(|| new_session_sentence(program)),
        removes: removes_text(row, chosen),
        agy_faq: program == AgentProgram::Agy && chosen == AssignChoice::Machine,
    })
}

/// `Save removes NAME, NAME from Secrets.` while the row has sign-in
/// variables and the choice leaves them.
fn removes_text(row: &SignIn, chosen: AssignChoice) -> Option<String> {
    let agents = row.agents.as_ref()?;
    (chosen != AssignChoice::Pointer && !agents.variables.is_empty()).then(|| {
        format!(
            "Save removes {} from Secrets.",
            variable_names(agents).join(", ")
        )
    })
}

/// What the person asked of the form.
#[derive(Debug, Clone, PartialEq)]
pub struct AssignWanted {
    pub choice: AssignChoice,
    pub label: Option<String>,
    pub made_on: Option<String>,
    pub pointer: Option<PointerInput>,
}

/// A typed text without its edges; none when nothing is left.
fn trimmed(text: Option<String>) -> Option<String> {
    let text = text?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The calls that make `wanted`, in the order that keeps the program on a
/// sign-in that exists meanwhile: the token or key choice sends the choice
/// `secrets` and then the variable; leaving sign-in variables sends the
/// choice `secrets` first when they are not kept, then each removal, then
/// the new choice. A token or key with no pointer typed sends nothing, nor
/// does a row with no program.
pub fn assign_steps(row: &SignIn, wanted: &AssignWanted) -> Vec<AssignStep> {
    let Some(program) = form_program(row) else {
        return Vec::new();
    };
    let label = trimmed(wanted.label.clone());
    let choice = |choice, assigned_on| AssignStep::Choice {
        program,
        choice,
        label: label.clone(),
        assigned_on,
    };
    if wanted.choice == AssignChoice::Pointer {
        let Some(pointer) = wanted.pointer.clone() else {
            return Vec::new();
        };
        let made_on = if program == AgentProgram::ClaudeCode {
            trimmed(wanted.made_on.clone())
        } else {
            None
        };
        return vec![
            choice(SignInChoice::Secrets, made_on),
            AssignStep::SetVariable {
                name: pointer_variable(program).to_owned(),
                pointer,
            },
        ];
    }
    let new_choice = match wanted.choice {
        AssignChoice::OwnFolder => SignInChoice::OwnFolder,
        AssignChoice::Machine | AssignChoice::Pointer => SignInChoice::Machine,
    };
    let mut steps = Vec::new();
    if let Some(agents) = row.agents.as_ref().filter(|a| !a.variables.is_empty()) {
        if agents.choice != SignInChoice::Secrets {
            steps.push(choice(SignInChoice::Secrets, None));
        }
        steps.extend(
            agents
                .variables
                .iter()
                .map(|name| AssignStep::RemoveVariable { name: name.clone() }),
        );
    }
    steps.push(choice(new_choice, None));
    steps
}

/// Keep it: the choice `secrets`, with the label and the date of its form;
/// nothing for a row with no program.
pub fn keep_it_steps(
    row: &SignIn,
    label: Option<String>,
    made_on: Option<String>,
) -> Vec<AssignStep> {
    form_program(row)
        .map(|program| AssignStep::Choice {
            program,
            choice: SignInChoice::Secrets,
            label: trimmed(label),
            assigned_on: trimmed(made_on),
        })
        .into_iter()
        .collect()
}

/// Renew…: the choice `secrets` again, with the date asked for and the label
/// the row has, trimmed as Keep it's; nothing for a row with no program.
pub fn renew_steps(row: &SignIn, made_on: String) -> Vec<AssignStep> {
    form_program(row)
        .map(|program| AssignStep::Choice {
            program,
            choice: SignInChoice::Secrets,
            label: trimmed(row.agents.as_ref().and_then(|agents| agents.label.clone())),
            assigned_on: Some(made_on),
        })
        .into_iter()
        .collect()
}

/// Today as the forms read a day: `2026-12-07`.
pub fn today_text(today: NaiveDate) -> String {
    today.format("%Y-%m-%d").to_string()
}
