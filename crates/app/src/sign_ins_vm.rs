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

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::{
    Account, AgentsSignIn, EndsBy, SignIn, SignInChoice, SignInHoldReason, SignInKind, SignInState,
    SignInsOverview, TurnFound,
};

use crate::limits_vm::{moment_text, LocalZone};
use crate::secrets_vm::{StateTone, CHECKING_LABEL};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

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
             Claude Code's message."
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

/// The line of a program held for its sign-in.
pub fn held_line(program: AgentProgram) -> String {
    format!(
        "{}'s agents wait until its sign-in is fixed.",
        program.name()
    )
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
        keep_it: machine && !agents.variables.is_empty(),
        ends: ends_line(agents, now, zone),
        last_turn: last_turn_line(program, agents, now, zone),
        assign: if machine {
            AssignButton::Assign
        } else {
            AssignButton::Change
        },
        renew: row.program == Some(AgentProgram::ClaudeCode) && has_token(agents),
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

/// What the popover and the section draw: the held lines, the agents rows
/// in the daemon's order, then the other rows.
#[derive(Debug, Clone, PartialEq)]
pub struct SignInsVm {
    pub held: Vec<String>,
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
            .map(held_line)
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
