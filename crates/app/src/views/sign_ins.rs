//! The sign-ins' rows: the held lines, then each of the daemon's sign-ins
//! with its state, when it was checked and what the program is assigned,
//! and Check now. The Settings section draws them in two groups; the card's
//! popover draws them as one list.
//!
//! [`SignInRows`] is an entity of its own: it draws what
//! [`sign_ins_vm`](crate::sign_ins_vm) says of the shell's sign-ins overview
//! and keeps, per row, the command in flight and its error line. Nothing is
//! optimistic: a row changes when the overview the link reads after an
//! answer arrives.
//!
//! A row also has Sign in, Sign out and Try again. Sign in and Sign out open
//! one panel under the row (a second click on the button closes it): the
//! steps of a sign-in by hand, with its command and Copy; Sign out's
//! question, which the daemon's own sign-out asks, or the steps of a
//! sign-out by hand. The question is drawn under its row, never as a
//! window-wide dialog, and keeps the rules of the app's questions by hand:
//! Cancel has the focus once it opens, Enter on Cancel and Escape cancel,
//! Enter on Sign out does nothing, and however it closes the focus goes to
//! the row's Sign out button.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AnyView, App, ClipboardItem, Context, ElementId, Entity, EventEmitter,
    FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, TestSupportExt as _, Window,
};
use smithagents_core::agent::AgentProgram;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sign_ins::{
    LastTurn, SignIn, SignInHold, SignInKind, SignInState, SignInsOverview,
};
use smithagents_theme::native::NativeTheme;

use crate::link::{SignInAnswer, SignInCommands};
use crate::model::Connection;
use crate::secrets_vm::{
    secret_error_text, StateTone, CHECKING_LABEL, CHECK_NOW_LABEL, OPEN_SECRETS_LABEL,
};
use crate::shell_state::{
    AppearanceState, ChromeState, ConnectionEvent, ConnectionState, ShellServices, SignInsState,
    WorkspaceMeta,
};
use crate::sign_ins_vm::{
    probing_text, sign_in_steps, sign_ins_vm, sign_out_vm, where_of, AssignButton, HeldLineVm,
    SignInRowVm, SignInStepsVm, SignInsVm, SignOutVm, Where, ASSIGN_GOES_ON_TEXT, ASSIGN_LABEL,
    CHANGE_LABEL, COPY_LABEL, KEEP_IT_LABEL, RENEW_LABEL, SIGN_IN_CHECK_GOES_ON_TEXT,
    SIGN_IN_LABEL, SIGN_OUT_LABEL, TRY_AGAIN_LABEL,
};
use crate::theme_adapter::token_paint;
use crate::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandMap, CommandOutcome};
use crate::views::keys::without_enter;
use crate::views::settings::{
    AGENTS_CAPTION, AGENTS_GROUP_ID, NO_PLUGIN_SIGN_INS_ID, NO_PLUGIN_SIGN_INS_TEXT,
    OTHERS_CAPTION, OTHERS_GROUP_ID,
};

const CANCEL_LABEL: &str = "Cancel";

const MARK_SIZE: f32 = 6.;

/// Names the element of one of a row's lines.
type LineId = fn(SignInPlace, &str) -> ElementId;

/// Where the rows are drawn: the card's popover or the Settings section.
/// Each has its own element ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInPlace {
    Popover,
    Settings,
}

impl SignInPlace {
    fn word(self) -> &'static str {
        match self {
            SignInPlace::Popover => "popover",
            SignInPlace::Settings => "settings",
        }
    }
}

fn row_stem(place: SignInPlace, id: &str) -> String {
    format!("sign-in-{}-{id}", place.word())
}

fn row_part(place: SignInPlace, id: &str, part: &str) -> ElementId {
    ElementId::Name(format!("{}/{part}", row_stem(place, id)).into())
}

/// A row's group.
pub fn sign_in_row_id(place: SignInPlace, id: &str) -> ElementId {
    ElementId::Name(row_stem(place, id).into())
}

/// The word of a row's state.
pub fn sign_in_state_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "state")
}

/// The 6 px mark before a row's state, in its tone's colour.
pub fn sign_in_mark_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "state-mark")
}

/// How long ago a row was checked.
pub fn sign_in_time_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "time")
}

/// The daemon's sentence about a row.
pub fn sign_in_message_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "message")
}

/// `Account: …`.
pub fn sign_in_account_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "account")
}

/// What the program is assigned.
pub fn sign_in_assignment_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "assignment")
}

/// When a token or a login ends.
pub fn sign_in_ends_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "ends")
}

/// What the program's last turn showed.
pub fn sign_in_last_turn_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "last-turn")
}

/// agy's sentence of Google's FAQ.
pub fn sign_in_faq_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "faq")
}

/// A row's Check now.
pub fn sign_in_check_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "check")
}

/// The sentence under a row when its last command failed or goes on.
pub fn sign_in_row_error_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "error")
}

/// A row's Sign in.
pub fn sign_in_open_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "sign-in")
}

/// The steps Sign in opens under a row.
pub fn sign_in_steps_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "steps")
}

/// Copy, beside the command of Sign in's or Sign out's steps.
pub fn sign_in_copy_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "copy")
}

/// `Open Settings, Secrets`, under a row's steps.
pub fn sign_in_open_secrets_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "open-secrets")
}

/// A row's Sign out.
pub fn sign_out_open_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "sign-out")
}

/// The question Sign out asks under a row.
pub fn sign_out_question_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "sign-out-question")
}

/// The command Sign out shows under a row when the daemon does not run it.
pub fn sign_out_steps_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "sign-out-steps")
}

/// The question's Sign out.
pub fn sign_out_confirm_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "sign-out-confirm")
}

/// The question's Cancel.
pub fn sign_out_cancel_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "sign-out-cancel")
}

/// A row's Assign… or Change… (Settings only).
pub fn assign_open_id(id: &str) -> ElementId {
    row_part(SignInPlace::Settings, id, "assign")
}

/// A row's Keep it (Settings only).
pub fn keep_it_id(id: &str) -> ElementId {
    row_part(SignInPlace::Settings, id, "keep-it")
}

/// A row's Renew… (Settings only).
pub fn renew_id(id: &str) -> ElementId {
    row_part(SignInPlace::Settings, id, "renew")
}

/// A row's Try again.
pub fn try_again_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "try-again")
}

/// The line that says the program is being tried again.
pub fn sign_in_probing_id(place: SignInPlace, id: &str) -> ElementId {
    row_part(place, id, "probing")
}

/// The rows' own element: the focus goes to it when the row it was to go to
/// is no longer drawn.
pub fn sign_in_rows_id(place: SignInPlace) -> ElementId {
    ElementId::Name(format!("sign-in-{}-rows", place.word()).into())
}

/// The line of a program whose agents wait for their sign-in.
pub fn held_line_id(place: SignInPlace, program: AgentProgram) -> ElementId {
    ElementId::Name(format!("sign-in-{}-held-{}", place.word(), program.adapter()).into())
}

/// The mark before a held line.
pub fn held_mark_id(place: SignInPlace, program: AgentProgram) -> ElementId {
    ElementId::Name(format!("sign-in-{}-held-{}/mark", place.word(), program.adapter()).into())
}

/// Which sign-in command ended, for the log's words and for what is said
/// when the command outlasts the shell's timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Check,
    CheckAll,
    Interval,
    SignOut,
    TryAgain,
    /// The Assign form's Save (its failure is logged with how many calls
    /// were made, by the form).
    Assign,
}

impl Asked {
    fn kind(self) -> &'static str {
        match self {
            Asked::Check => "check",
            Asked::CheckAll => "check all",
            Asked::Interval => "interval",
            Asked::SignOut => "sign out",
            Asked::TryAgain => "try again",
            Asked::Assign => "assign",
        }
    }

    /// What is said when the daemon is still working on it after the shell's
    /// timeout; none when the command is neither a check nor a row's change
    /// (a change of the interval).
    fn goes_on(self) -> Option<&'static str> {
        match self {
            Asked::Check | Asked::SignOut | Asked::TryAgain => Some(SIGN_IN_CHECK_GOES_ON_TEXT),
            Asked::CheckAll | Asked::Assign => Some(ASSIGN_GOES_ON_TEXT),
            Asked::Interval => None,
        }
    }
}

/// The line under a row or under Check all after a command: its kind says
/// how it is drawn, never its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ErrorLine {
    /// A refusal, or the daemon's silence: drawn as an error.
    Failed(String),
    /// The command outlasted the shell's timeout and the daemon goes on:
    /// drawn muted, and gone when the rows next change.
    GoesOn(&'static str),
}

impl ErrorLine {
    pub(crate) fn text(&self) -> &str {
        match self {
            ErrorLine::Failed(text) => text,
            ErrorLine::GoesOn(text) => text,
        }
    }

    pub(crate) fn goes_on(&self) -> bool {
        matches!(self, ErrorLine::GoesOn(_))
    }
}

/// How a command ended: the answer, or the line that says why not.
pub(crate) enum Heard<T> {
    Answered(T),
    Said(ErrorLine),
}

/// Reads a command's end and logs it, as counts and codes only.
pub(crate) fn heard<T>(outcome: CommandOutcome<T>, asked: Asked) -> Heard<T> {
    match outcome {
        CommandOutcome::Answered(value) => {
            tracing::debug!(kind = asked.kind(), "a sign-in command is answered");
            Heard::Answered(value)
        }
        CommandOutcome::Error(e) => {
            tracing::warn!("a sign-in command failed: {} {}", asked.kind(), e.logged());
            Heard::Said(ErrorLine::Failed(secret_error_text(&e)))
        }
        CommandOutcome::TimedOut => Heard::Said(timed_out(asked)),
        CommandOutcome::Disconnected => {
            tracing::warn!(
                kind = asked.kind(),
                "the connection dropped while a sign-in command waited"
            );
            Heard::Said(ErrorLine::Failed(DAEMON_SILENT_TEXT.to_owned()))
        }
    }
}

/// A command of the link's sign-in commands, built by `build`, with the
/// shell's command timeout; or the line that says there is no link to send it
/// through. The card's popover and the Settings section start their commands
/// (Check all, Check every) with this.
pub(crate) fn link_command<T>(
    connection: &ConnectionState,
    build: impl FnOnce(&dyn SignInCommands) -> SignInAnswer<T>,
) -> Result<(SignInAnswer<T>, Duration), ErrorLine> {
    match connection.sign_in_commands() {
        Some(commands) => Ok((build(commands), connection.command_timeout())),
        None => Err(ErrorLine::Failed(NOT_CONNECTED_TEXT.to_owned())),
    }
}

fn timed_out(asked: Asked) -> ErrorLine {
    match asked.goes_on() {
        Some(text) => {
            tracing::debug!(
                kind = asked.kind(),
                "the daemon is still working on a sign-in"
            );
            ErrorLine::GoesOn(text)
        }
        None => {
            tracing::warn!(
                kind = asked.kind(),
                "the daemon did not answer a sign-in command"
            );
            ErrorLine::Failed(DAEMON_SILENT_TEXT.to_owned())
        }
    }
}

/// The colours the rows are drawn in.
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    destructive: Hsla,
    warn: Hsla,
    tones: [Hsla; 4],
}

impl Paint {
    fn new(native: Option<&NativeTheme>, cx: &App) -> Self {
        let token = |name: &str| token_paint(native, name, cx);
        let tone = |tone: StateTone| token(tone.token());
        Self {
            foreground: token("foreground"),
            muted: token("muted-foreground"),
            destructive: token("destructive"),
            warn: tone(StateTone::Warn),
            tones: [
                tone(StateTone::Neutral),
                tone(StateTone::Ok),
                tone(StateTone::Warn),
                tone(StateTone::Error),
            ],
        }
    }

    fn of(&self, tone: StateTone) -> Hsla {
        match tone {
            StateTone::Neutral => self.tones[0],
            StateTone::Ok => self.tones[1],
            StateTone::Warn => self.tones[2],
            StateTone::Error => self.tones[3],
        }
    }
}

/// The sign-ins' rows of one place. It reads the shell's sign-ins overview
/// and the connection, and keeps each row's command in flight and its error
/// line.
pub struct SignInRows {
    place: SignInPlace,
    appearance: Entity<AppearanceState>,
    sign_ins: Entity<SignInsState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    chrome: Entity<ChromeState>,
    checks: CommandMap<String>,
    sign_outs: CommandMap<String>,
    tries: CommandMap<String>,
    errors: BTreeMap<String, ErrorLine>,
    /// The panel open under each row.
    panels: BTreeMap<String, Panel>,
    /// The programs whose hold is being probed, with what their rows said
    /// when the daemon answered.
    probes: BTreeMap<AgentProgram, Probe>,
    /// Cancel's focus, which the open question takes once.
    cancel_focus: FocusHandle,
    /// The rows' own focus ([`sign_in_rows_id`]), where the focus goes when
    /// the row it was to go to is no longer in the overview.
    section_focus: FocusHandle,
    /// Each row's Sign out button, which has the focus when its question
    /// closes.
    out_focus: BTreeMap<String, FocusHandle>,
    /// Each row's Assign… or Change…, Keep it and Renew… buttons, one of
    /// which has the focus when the section's form it opened closes.
    form_focus: BTreeMap<(FormButton, String), FocusHandle>,
    /// Each row itself, which has the focus when the form it opened closes
    /// and none of its buttons is left to take it.
    row_focus: BTreeMap<String, FocusHandle>,
    /// The form the section draws under the row of that wire id.
    under: Option<(String, AnyView)>,
    _subscriptions: Vec<Subscription>,
}

/// What a row asks of the place that draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInRowEvent {
    /// Assign… or Change… pressed on the row of this wire id (Settings
    /// only).
    Assign(String),
    /// Keep it pressed on the row of this wire id (Settings only).
    KeepIt(String),
    /// Renew… pressed on the row of this wire id (Settings only).
    Renew(String),
}

/// The buttons of a row that open a form under it (Settings only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FormButton {
    /// Assign… or Change….
    Assign,
    KeepIt,
    Renew,
}

impl FormButton {
    /// The element of this button on the row `id`.
    fn element(self, id: &str) -> ElementId {
        match self {
            FormButton::Assign => assign_open_id(id),
            FormButton::KeepIt => keep_it_id(id),
            FormButton::Renew => renew_id(id),
        }
    }

    /// What pressing it asks of the section, for the row `id`.
    fn event(self, id: String) -> SignInRowEvent {
        match self {
            FormButton::Assign => SignInRowEvent::Assign(id),
            FormButton::KeepIt => SignInRowEvent::KeepIt(id),
            FormButton::Renew => SignInRowEvent::Renew(id),
        }
    }

    /// The log line of pressing it.
    fn opening_text(self) -> &'static str {
        match self {
            FormButton::Assign => "opening the form of a sign-in's assignment",
            FormButton::KeepIt => "opening the form that keeps a sign-in",
            FormButton::Renew => "opening the form that renews a sign-in",
        }
    }
}

impl EventEmitter<SignInRowEvent> for SignInRows {}

/// What a row has open under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    /// Sign in's steps.
    SignIn,
    /// The command Sign out shows when the daemon does not run it.
    SignOutSteps,
    /// Sign out's question.
    Question,
}

/// A program's hold and last turn as its row said them when the daemon
/// answered that it was probing: the probe is over when either changes.
struct Probe {
    hold: Option<SignInHold>,
    last_turn: Option<LastTurn>,
}

/// The row `id` of `overview`.
pub(crate) fn row_of<'a>(overview: &'a SignInsOverview, id: &str) -> Option<&'a SignIn> {
    overview.sign_ins.iter().find(|row| row.id == id)
}

/// Keeps what `kept` holds for the rows `overview` still has, by wire id; with
/// no overview, nothing.
fn retain_rows_of<V>(kept: &mut BTreeMap<String, V>, overview: Option<&SignInsOverview>) {
    kept.retain(|id, _| overview.is_some_and(|overview| row_of(overview, id).is_some()));
}

/// Whether `row` still offers what `panel` is the panel of.
fn offers(row: &SignIn, panel: Panel, place: &Where) -> bool {
    match panel {
        Panel::SignIn => row.state != SignInState::SignedIn && row.sign_in.is_some(),
        Panel::SignOutSteps => matches!(sign_out_vm(row, place), Some(SignOutVm::Steps(_))),
        Panel::Question => matches!(sign_out_vm(row, place), Some(SignOutVm::Confirm { .. })),
    }
}

/// Whether the agents row of `program` still has the hold and the last turn
/// the probe was started on.
fn probe_holds(overview: &SignInsOverview, program: AgentProgram, probe: &Probe) -> bool {
    overview
        .sign_ins
        .iter()
        .filter(|row| row.kind == SignInKind::Agents && row.program == Some(program))
        .filter_map(|row| row.agents.as_ref())
        .any(|agents| agents.hold == probe.hold && agents.last_turn == probe.last_turn)
}

impl SignInRows {
    pub fn new(place: SignInPlace, services: ShellServices, cx: &mut Context<Self>) -> Self {
        let ShellServices {
            appearance,
            sign_ins,
            connection,
            meta,
            chrome,
            ..
        } = services;
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&meta, |_, _, cx| cx.notify()),
            cx.observe(&sign_ins, |this, _, cx| this.overview_changed(cx)),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) {
                    // A refusal came from a daemon that may be mended when
                    // the link is back; only the lines the commands still
                    // in flight give up below are drawn.
                    this.errors.clear();
                    this.checks.give_up_all();
                    this.sign_outs.give_up_all();
                    this.tries.give_up_all();
                    this.probes.clear();
                    // No question or steps are kept over a lost link.
                    this.panels.clear();
                    cx.notify();
                }
            }),
        ];
        Self {
            place,
            appearance,
            sign_ins,
            connection,
            meta,
            chrome,
            checks: CommandMap::new(),
            sign_outs: CommandMap::new(),
            tries: CommandMap::new(),
            errors: BTreeMap::new(),
            panels: BTreeMap::new(),
            probes: BTreeMap::new(),
            cancel_focus: cx.focus_handle(),
            section_focus: cx.focus_handle(),
            out_focus: BTreeMap::new(),
            form_focus: BTreeMap::new(),
            row_focus: BTreeMap::new(),
            under: None,
            _subscriptions: subscriptions,
        }
    }

    /// The overview changed: "the daemon is still working on it" has been
    /// answered (a refusal stays until the next command, until the link is
    /// lost, or until its row leaves the overview), and a probe whose row's
    /// hold or last turn changed is over.
    fn overview_changed(&mut self, cx: &mut Context<Self>) {
        let overview = self.sign_ins.read(cx).sign_ins().cloned();
        self.errors.retain(|id, line| {
            !line.goes_on()
                && overview
                    .as_ref()
                    .is_some_and(|overview| row_of(overview, id).is_some())
        });
        self.probes.retain(|program, probe| {
            overview
                .as_ref()
                .is_some_and(|overview| probe_holds(overview, *program, probe))
        });
        // A panel is kept only while its row still offers what opened it,
        // so a question the row stopped drawing does not come back by itself.
        let place = self.where_now(cx);
        self.panels.retain(|id, panel| {
            overview
                .as_ref()
                .and_then(|overview| row_of(overview, id))
                .is_some_and(|row| offers(row, *panel, &place))
        });
        retain_rows_of(&mut self.out_focus, overview.as_ref());
        retain_rows_of(&mut self.row_focus, overview.as_ref());
        self.form_focus.retain(|(_, id), _| {
            overview
                .as_ref()
                .is_some_and(|overview| row_of(overview, id).is_some())
        });
        cx.notify();
    }

    /// Draws the section's open form under the row of that wire id; `None`
    /// draws nothing under any row.
    pub fn set_under_row(&mut self, under: Option<(String, AnyView)>, cx: &mut Context<Self>) {
        self.under = under;
        cx.notify();
    }

    /// Gives the keyboard's focus to the button `button` of the row `id`
    /// (the one that opened a form) while the row, as the overview has it,
    /// still draws it; else to its Renew… button when it draws that; else
    /// to the row itself. The focus is never lost.
    pub fn focus_form_button(
        &mut self,
        button: FormButton,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drawn = self.drawn_form_buttons(id, cx);
        let handle = match [button, FormButton::Renew]
            .into_iter()
            .find(|candidate| drawn.contains(candidate))
        {
            Some(found) => self
                .form_focus
                .entry((found, id.to_owned()))
                .or_insert_with(|| cx.focus_handle())
                .clone(),
            None if self.overview_row(id, cx).is_some() => self.row_focus_of(id, cx),
            // The row is gone: the focus stays inside the section.
            None => self.section_focus.clone(),
        };
        handle.focus(window, cx);
    }

    /// The form buttons the row `id` draws in the section, as the overview
    /// has it now.
    fn drawn_form_buttons(&self, id: &str, cx: &App) -> Vec<FormButton> {
        let Some(overview) = self.sign_ins.read(cx).sign_ins() else {
            return Vec::new();
        };
        let vm = {
            let conn = self.connection.read(cx);
            sign_ins_vm(overview, &[], conn.now().to_utc(), conn.zone().as_ref())
        };
        vm.agents
            .iter()
            .chain(vm.others.iter())
            .find(|row| row.id == id)
            .map(|row| {
                [
                    (FormButton::Assign, row.assign.is_some()),
                    (FormButton::KeepIt, row.keep_it),
                    (FormButton::Renew, row.renew),
                ]
                .into_iter()
                .filter_map(|(button, drawn)| drawn.then_some(button))
                .collect()
            })
            .unwrap_or_default()
    }

    /// The focus handle of the row `id` itself.
    fn row_focus_of(&mut self, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.row_focus
            .entry(id.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Whether one of its rows has Sign out's question open.
    pub fn question_open(&self) -> bool {
        self.panels.values().any(|panel| *panel == Panel::Question)
    }

    /// Nothing stays open under a row: the place the rows are drawn in was
    /// closed.
    pub fn forget_panels(&mut self, cx: &mut Context<Self>) {
        if !self.panels.is_empty() {
            self.panels.clear();
            cx.notify();
        }
    }

    /// Closes the open question as its Cancel does and focuses its row's
    /// Sign out button.
    pub fn close_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<String> = self
            .panels
            .iter()
            .filter(|(_, panel)| **panel == Panel::Question)
            .map(|(id, _)| id.clone())
            .collect();
        self.panels.retain(|_, panel| *panel != Panel::Question);
        for id in open {
            self.out_focus_of(&id, cx).focus(window, cx);
        }
        cx.notify();
    }

    /// The focus handle of the row `id`'s Sign out button.
    fn out_focus_of(&mut self, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.out_focus
            .entry(id.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// The row `id` as the daemon's overview has it.
    fn overview_row(&self, id: &str, cx: &App) -> Option<SignIn> {
        let overview = self.sign_ins.read(cx).sign_ins()?;
        row_of(overview, id).cloned()
    }

    /// Where the shown runtime's daemon is.
    fn where_now(&self, cx: &App) -> Where {
        where_of(self.meta.read(cx).shown_runtime())
    }

    /// Sign in on the row `id`: its steps open under it, or close.
    fn toggle_sign_in(&mut self, id: String, cx: &mut Context<Self>) {
        if self.panels.get(&id) == Some(&Panel::SignIn) {
            self.panels.remove(&id);
        } else {
            tracing::debug!("opening a sign-in's steps");
            self.panels.insert(id, Panel::SignIn);
        }
        cx.notify();
    }

    /// Sign out on the row `id`: its question or its steps open under it, or
    /// close.
    fn toggle_sign_out(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.panels.get(&id),
            Some(Panel::SignOutSteps | Panel::Question)
        ) {
            self.panels.remove(&id);
            cx.notify();
            return;
        }
        let place = self.where_now(cx);
        let vm = self
            .overview_row(&id, cx)
            .and_then(|row| sign_out_vm(&row, &place));
        match vm {
            Some(SignOutVm::Confirm { .. }) => {
                tracing::debug!("asking before signing a program out");
                self.panels.retain(|_, panel| *panel != Panel::Question);
                self.panels.insert(id, Panel::Question);
                self.cancel_focus.focus(window, cx);
            }
            Some(SignOutVm::Steps(_)) => {
                tracing::debug!("showing how to sign out by hand");
                self.panels.insert(id, Panel::SignOutSteps);
            }
            None => {}
        }
        cx.notify();
    }

    /// Copy on a command of a row's steps.
    fn copy(&mut self, command: String, cx: &mut Context<Self>) {
        tracing::debug!("copying a command");
        cx.write_to_clipboard(ClipboardItem::new_string(command));
    }

    /// Escape cancels the question; so does Enter while Cancel has the focus.
    fn question_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let cancels = match event.keystroke.key.as_str() {
            "escape" => true,
            "enter" => self.cancel_focus.is_focused(window),
            _ => false,
        };
        if cancels {
            cx.stop_propagation();
            self.close_question(window, cx);
        }
    }

    /// The question's Sign out: the question closes, and the daemon signs the
    /// row's program out of its own folder.
    fn sign_out_confirmed(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_question(window, cx);
        let program = self.overview_row(&id, cx).and_then(|row| row.program);
        let Some(program) = program else {
            return;
        };
        if self.sign_outs.contains_key(&id) {
            return;
        }
        let Some((command, timeout)) =
            self.prepare(&id, cx, |commands| commands.sign_agents_out(program))
        else {
            return;
        };
        tracing::debug!("signing a program out");
        self.sign_outs.spawn_in(
            |this| &mut this.sign_outs,
            id,
            timeout,
            command,
            window,
            cx,
            |this, id, outcome, _, cx| this.ended(id, outcome, Asked::SignOut, cx),
        );
    }

    /// Try again on the row `id`: the daemon ends the program's hold and
    /// probes it with one intent.
    fn try_again(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.tries.contains_key(&id) {
            return;
        }
        let program = self.overview_row(&id, cx).and_then(|row| row.program);
        let Some(program) = program else {
            return;
        };
        let Some((command, timeout)) =
            self.prepare(&id, cx, |commands| commands.try_again(program))
        else {
            return;
        };
        tracing::debug!("trying a program again");
        self.tries.spawn_in(
            |this| &mut this.tries,
            id,
            timeout,
            command,
            window,
            cx,
            |this, id, outcome, _, cx| this.tried(id, outcome, cx),
        );
    }

    /// Try again was answered: when the daemon says the program is being
    /// probed, its row keeps the hold and the last turn it has now, and
    /// says so until either changes.
    fn tried(
        &mut self,
        id: String,
        outcome: CommandOutcome<ProgramsStatus>,
        cx: &mut Context<Self>,
    ) {
        match heard(outcome, Asked::TryAgain) {
            Heard::Answered(status) => self.start_probe(&id, &status, cx),
            Heard::Said(line) => {
                self.errors.insert(id, line);
            }
        }
        cx.notify();
    }

    fn start_probe(&mut self, id: &str, status: &ProgramsStatus, cx: &App) {
        let Some(row) = self.overview_row(id, cx) else {
            return;
        };
        let Some(program) = row.program else {
            return;
        };
        let probing = status.programs.iter().any(|one| {
            one.program == program && one.hold.as_ref().is_some_and(|hold| hold.probing)
        });
        if !probing {
            self.probes.remove(&program);
            return;
        }
        let agents = row.agents.as_ref();
        self.probes.insert(
            program,
            Probe {
                hold: agents.and_then(|agents| agents.hold.clone()),
                last_turn: agents.and_then(|agents| agents.last_turn.clone()),
            },
        );
    }

    /// What every row command starts with: the connected check, the command
    /// from the shell's sign-in commands and its timeout, and the row's old
    /// error line gone. None when the connection is not up (nothing is
    /// said) or when the shell has no commands (the row says so).
    fn prepare<T>(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        make: impl FnOnce(&dyn SignInCommands) -> SignInAnswer<T>,
    ) -> Option<(SignInAnswer<T>, Duration)> {
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return None;
            }
            (conn.sign_in_commands().map(make), conn.command_timeout())
        };
        self.errors.remove(id);
        match command {
            Some(command) => Some((command, timeout)),
            None => {
                self.errors.insert(
                    id.to_owned(),
                    ErrorLine::Failed(NOT_CONNECTED_TEXT.to_owned()),
                );
                cx.notify();
                None
            }
        }
    }

    /// Check now on the row `id`: one command at a time per row.
    fn check(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.checks.contains_key(&id) {
            tracing::debug!("a check of this row is already in flight");
            return;
        }
        let Some((command, timeout)) =
            self.prepare(&id, cx, |commands| commands.check_sign_ins(Some(&id)))
        else {
            return;
        };
        tracing::debug!("checking a sign-in");
        self.checks.spawn_in(
            |this| &mut this.checks,
            id,
            timeout,
            command,
            window,
            cx,
            |this, id, outcome, _, cx| this.ended(id, outcome, Asked::Check, cx),
        );
    }

    /// A command of the row `id` ended: what it left under the row.
    fn ended(
        &mut self,
        id: String,
        outcome: CommandOutcome<()>,
        asked: Asked,
        cx: &mut Context<Self>,
    ) {
        if let Heard::Said(line) = heard(outcome, asked) {
            self.errors.insert(id, line);
        }
        cx.notify();
    }

    fn held_line(&self, held: &HeldLineVm, paint: &Paint) -> impl IntoElement {
        let place = self.place;
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .items_start()
            .child(mark(held_mark_id(place, held.program), paint.warn).mt(px(5.)))
            .child(line(
                held_line_id(place, held.program),
                held.text.clone(),
                paint.warn,
            ))
    }

    fn row(&self, row: &SignInRowVm, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let place = self.place;
        let id = row.id.as_str();
        let error = self.errors.get(&row.id).cloned();
        let probing = row
            .program
            .filter(|program| self.probes.contains_key(program));
        let lines: [(Option<&String>, LineId); 5] = [
            (row.message.as_ref(), sign_in_message_id),
            (row.account.as_ref(), sign_in_account_id),
            (row.assignment.as_ref(), sign_in_assignment_id),
            (row.ends.as_ref(), sign_in_ends_id),
            (row.last_turn.as_ref(), sign_in_last_turn_id),
        ];
        v_flex()
            .id(sign_in_row_id(place, id))
            .role(Role::Group)
            .test_support()
            .when_some(self.row_focus.get(id), |this, focus| {
                this.track_focus(focus)
            })
            .aria_label(row.name.clone())
            .w_full()
            .min_w_0()
            .gap_0p5()
            .child(
                Label::new(row.name.clone())
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.foreground),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(mark(sign_in_mark_id(place, id), paint.of(row.tone)))
                    .child(line(
                        sign_in_state_id(place, id),
                        row.word,
                        paint.foreground,
                    ))
                    .child(line(
                        sign_in_time_id(place, id),
                        row.time.clone(),
                        paint.muted,
                    )),
            )
            .children(lines.into_iter().filter_map(|(text, element)| {
                text.map(|text| line(element(place, id), text.clone(), paint.muted))
            }))
            .when(row.agy_faq, |this| {
                this.child(line(
                    sign_in_faq_id(place, id),
                    crate::sign_ins_vm::AGY_FAQ_TEXT,
                    paint.muted,
                ))
            })
            .when_some(probing, |this, program| {
                this.child(line(
                    sign_in_probing_id(place, id),
                    probing_text(program),
                    paint.muted,
                ))
            })
            .child(self.buttons(row, cx))
            .when_some(self.panel(row, paint, cx), |this, panel| this.child(panel))
            .when_some(self.under_row(&row.id), |this, form| this.child(form))
            .when_some(error, |this, line| {
                let color = if line.goes_on() {
                    paint.muted
                } else {
                    paint.destructive
                };
                this.child(status_line(
                    sign_in_row_error_id(place, id),
                    line.text().to_owned(),
                    color,
                ))
            })
    }

    /// A row's buttons: Check now, then Sign in, Sign out and Try again
    /// where the row has them.
    fn buttons(&self, row: &SignInRowVm, cx: &Context<Self>) -> impl IntoElement {
        let (place, id) = (self.place, row.id.as_str());
        let checking = self.checks.contains_key(&row.id);
        let owned = row.id.clone();
        let mut buttons = vec![Button::new(sign_in_check_id(place, id))
            .label(if checking {
                CHECKING_LABEL
            } else {
                CHECK_NOW_LABEL
            })
            .outline()
            .small()
            .loading(checking)
            .disabled(checking)
            .on_click(cx.listener(move |this, _, window, cx| this.check(owned.clone(), window, cx)))
            .into_any_element()];
        if row.sign_in {
            let owned = row.id.clone();
            buttons.push(
                Button::new(sign_in_open_id(place, id))
                    .label(SIGN_IN_LABEL)
                    .outline()
                    .small()
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_sign_in(owned.clone(), cx)),
                    )
                    .into_any_element(),
            );
        }
        if row.sign_out {
            buttons.push(self.sign_out_button(row, cx));
        }
        if row.try_again {
            let owned = row.id.clone();
            let trying = self.tries.contains_key(&row.id);
            buttons.push(
                Button::new(try_again_id(place, id))
                    .label(TRY_AGAIN_LABEL)
                    .outline()
                    .small()
                    .loading(trying)
                    .disabled(trying)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.try_again(owned.clone(), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        if place == SignInPlace::Settings {
            if let Some(assign) = row.assign {
                let label = match assign {
                    AssignButton::Assign => ASSIGN_LABEL,
                    AssignButton::Change => CHANGE_LABEL,
                };
                buttons.push(self.form_button(FormButton::Assign, &row.id, label, cx));
            }
            if row.keep_it {
                buttons.push(self.form_button(FormButton::KeepIt, &row.id, KEEP_IT_LABEL, cx));
            }
            if row.renew {
                buttons.push(self.form_button(FormButton::Renew, &row.id, RENEW_LABEL, cx));
            }
        }
        h_flex().flex_wrap().gap_2().pt_1().children(buttons)
    }

    /// Assign… (the program is on the machine's own sign-in) or Change…, Keep
    /// it or Renew…: the section draws the form it opens under the row.
    fn form_button(
        &self,
        kind: FormButton,
        id: &str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let owned = id.to_owned();
        let button = Button::new(kind.element(id))
            .label(label)
            .outline()
            .small()
            .on_click(cx.listener(move |_, _, _, cx| {
                tracing::debug!("{}", kind.opening_text());
                cx.emit(kind.event(owned.clone()))
            }));
        match self.form_focus.get(&(kind, id.to_owned())) {
            Some(focus) => button.track_focus(focus),
            None => button,
        }
        .into_any_element()
    }

    /// The section's form, when it is open under the row `id`.
    fn under_row(&self, id: &str) -> Option<AnyView> {
        self.under
            .as_ref()
            .filter(|(row, _)| row == id)
            .map(|(_, form)| form.clone())
    }

    fn sign_out_button(&self, row: &SignInRowVm, cx: &Context<Self>) -> AnyElement {
        let owned = row.id.clone();
        let signing_out = self.sign_outs.contains_key(&row.id);
        let button = Button::new(sign_out_open_id(self.place, &row.id))
            .label(SIGN_OUT_LABEL)
            .outline()
            .small()
            .loading(signing_out)
            .disabled(signing_out)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_sign_out(owned.clone(), window, cx)
            }));
        match self.out_focus.get(&row.id) {
            Some(focus) => button.track_focus(focus),
            None => button,
        }
        .into_any_element()
    }

    /// What is open under the row: Sign in's steps, Sign out's command or
    /// its question.
    fn panel(&self, row: &SignInRowVm, paint: &Paint, cx: &Context<Self>) -> Option<AnyElement> {
        let panel = *self.panels.get(&row.id)?;
        let overview_row = self.overview_row(&row.id, cx)?;
        let place = self.where_now(cx);
        let id = row.id.as_str();
        match panel {
            Panel::SignIn if row.sign_in => {
                let steps = sign_in_steps(&overview_row, &place)?;
                Some(self.steps(sign_in_steps_id(self.place, id), id, &steps, paint, cx))
            }
            Panel::SignOutSteps if row.sign_out => match sign_out_vm(&overview_row, &place)? {
                SignOutVm::Steps(steps) => {
                    Some(self.steps(sign_out_steps_id(self.place, id), id, &steps, paint, cx))
                }
                SignOutVm::Confirm { .. } => None,
            },
            Panel::Question if row.sign_out => match sign_out_vm(&overview_row, &place)? {
                SignOutVm::Confirm { title, text } => {
                    Some(self.question(id, title, text, paint, cx))
                }
                SignOutVm::Steps(_) => None,
            },
            _ => None,
        }
    }

    /// The steps of a sign-in or a sign-out by hand: the lines before, where
    /// to run the command, the command in the monospace face with Copy, the
    /// lines after, and Open Settings, Secrets when asked.
    fn steps(
        &self,
        panel_id: ElementId,
        id: &str,
        steps: &SignInStepsVm,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let place = self.place;
        let text = |text: &String| Label::new(text.clone()).text_xs().text_color(paint.muted);
        v_flex()
            .id(panel_id)
            .test_support()
            .w_full()
            .min_w_0()
            .gap_1()
            .pt_1()
            .children(steps.before.iter().map(text))
            .children(steps.where_line.iter().map(text))
            .children(steps.command.iter().map(|command| {
                let copied = command.clone();
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Label::new(command.clone())
                            .min_w_0()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(paint.foreground),
                    )
                    .child(
                        Button::new(sign_in_copy_id(place, id))
                            .label(COPY_LABEL)
                            .outline()
                            .small()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.copy(copied.clone(), cx)),
                            ),
                    )
            }))
            .children(steps.after.iter().map(text))
            .when(steps.open_secrets, |this| this.child(self.open_secrets(id)))
            .into_any_element()
    }

    fn open_secrets(&self, id: &str) -> impl IntoElement {
        let chrome = self.chrome.downgrade();
        Button::new(sign_in_open_secrets_id(self.place, id))
            .label(OPEN_SECRETS_LABEL)
            .outline()
            .small()
            .on_click(move |_, _, cx| {
                tracing::debug!("opening Settings, Secrets from a sign-in's steps");
                let _ = chrome.update(cx, |chrome, cx| {
                    chrome.request_settings_focus(SettingsSection::Secrets, cx)
                });
            })
    }

    /// Sign out's question, under its row: its title and text, Cancel (which
    /// has the focus) and the danger Sign out.
    fn question(
        &self,
        id: &str,
        title: String,
        text: String,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let place = self.place;
        let owned = id.to_owned();
        v_flex()
            .id(sign_out_question_id(place, id))
            .role(Role::Group)
            .test_support()
            .aria_label(title.clone())
            .w_full()
            .min_w_0()
            .gap_1()
            .pt_1()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.question_key(event, window, cx)
            }))
            .child(
                Label::new(title)
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.foreground),
            )
            .child(Label::new(text).min_w_0().text_xs().text_color(paint.muted))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(sign_out_cancel_id(place, id))
                            .label(CANCEL_LABEL)
                            .outline()
                            .small()
                            .track_focus(&self.cancel_focus)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_question(window, cx)),
                            ),
                    )
                    .child(without_enter(
                        Button::new(sign_out_confirm_id(place, id))
                            .label(SIGN_OUT_LABEL)
                            .danger()
                            .small()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.sign_out_confirmed(owned.clone(), window, cx)
                            })),
                    )),
            )
            .into_any_element()
    }

    /// The Settings place's two groups: the agents' rows, then the plugins'
    /// and providers'.
    fn groups(&self, vm: &SignInsVm, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap_3()
            .child(
                v_flex()
                    .id(AGENTS_GROUP_ID)
                    .role(Role::Group)
                    .test_support()
                    .aria_label(AGENTS_CAPTION)
                    .w_full()
                    .gap_2()
                    .child(caption(AGENTS_CAPTION, paint))
                    .children(vm.agents.iter().map(|row| self.row(row, paint, cx))),
            )
            .child(if vm.others.is_empty() {
                line(NO_PLUGIN_SIGN_INS_ID, NO_PLUGIN_SIGN_INS_TEXT, paint.muted).into_any_element()
            } else {
                v_flex()
                    .id(OTHERS_GROUP_ID)
                    .role(Role::Group)
                    .test_support()
                    .aria_label(OTHERS_CAPTION)
                    .w_full()
                    .gap_2()
                    .child(caption(OTHERS_CAPTION, paint))
                    .children(vm.others.iter().map(|row| self.row(row, paint, cx)))
                    .into_any_element()
            })
    }
}

impl Render for SignInRows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = self.connection.read(cx).connection() == Connection::Connected;
        let overview = self.sign_ins.read(cx).sign_ins();
        let (true, Some(overview)) = (connected, overview) else {
            return div()
                .id(sign_in_rows_id(self.place))
                .test_support()
                .track_focus(&self.section_focus)
                .into_any_element();
        };
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let vm = {
            let conn = self.connection.read(cx);
            sign_ins_vm(overview, &[], conn.now().to_utc(), conn.zone().as_ref())
        };
        // Each Sign out and each Assign…, Keep it and Renew… button has its
        // focus handle before it is drawn.
        for row in vm.agents.iter().chain(vm.others.iter()) {
            if row.sign_out {
                self.out_focus_of(&row.id, cx);
            }
            if self.place == SignInPlace::Settings {
                self.row_focus_of(&row.id, cx);
                for (button, drawn) in [
                    (FormButton::Assign, row.assign.is_some()),
                    (FormButton::KeepIt, row.keep_it),
                    (FormButton::Renew, row.renew),
                ] {
                    if drawn {
                        self.form_focus
                            .entry((button, row.id.clone()))
                            .or_insert_with(|| cx.focus_handle());
                    }
                }
            }
        }
        let body = match self.place {
            SignInPlace::Settings => self.groups(&vm, &paint, cx).into_any_element(),
            SignInPlace::Popover => v_flex()
                .w_full()
                .gap_2()
                .children(
                    vm.agents
                        .iter()
                        .chain(vm.others.iter())
                        .map(|row| self.row(row, &paint, cx)),
                )
                .into_any_element(),
        };
        v_flex()
            .id(sign_in_rows_id(self.place))
            .test_support()
            .track_focus(&self.section_focus)
            .w_full()
            .gap_3()
            .children(vm.held.iter().map(|held| self.held_line(held, &paint)))
            .child(body)
            .into_any_element()
    }
}

fn caption(text: &'static str, paint: &Paint) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(paint.muted)
        .child(text)
}

fn line(id: impl Into<ElementId>, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    Label::new(text).id(id).text_xs().text_color(color)
}

fn status_line(id: ElementId, text: String, color: Hsla) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(text)
}

fn mark(id: ElementId, color: Hsla) -> impl IntoElement + Styled {
    div()
        .id(id)
        .test_support()
        .flex_none()
        .size(px(MARK_SIZE))
        .rounded_full()
        .bg(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An overview with one plugin row, `plugin:github`.
    fn one_plugin() -> SignInsOverview {
        serde_json::from_value(serde_json::json!({
            "interval_mins": null,
            "sign_ins": [{
                "id": "plugin:github", "kind": "plugin", "program": null,
                "plugin_id": "github", "name": "GitHub", "state": "signed_out",
                "checking": false, "message": null, "checked_at": null,
                "sign_in": null, "sign_out": null, "agents": null
            }]
        }))
        .unwrap_or_else(|e| panic!("the overview is not the daemon's: {e}"))
    }

    fn two_kept() -> BTreeMap<String, u8> {
        BTreeMap::from([
            ("agents:claude_code".to_owned(), 1),
            ("plugin:github".to_owned(), 2),
        ])
    }

    #[test]
    fn what_is_kept_for_a_row_that_disappears_is_dropped() {
        let mut kept = two_kept();
        retain_rows_of(&mut kept, Some(&one_plugin()));
        assert_eq!(kept, BTreeMap::from([("plugin:github".to_owned(), 2)]));
    }

    #[test]
    fn with_no_overview_nothing_is_kept() {
        let mut kept = two_kept();
        retain_rows_of(&mut kept, None);
        assert!(kept.is_empty());
    }
}
