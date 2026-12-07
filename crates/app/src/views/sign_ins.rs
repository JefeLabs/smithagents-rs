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

use std::collections::BTreeMap;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, Context, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, TestSupportExt as _, Window,
};
use smithagents_core::agent::AgentProgram;
use smithagents_theme::native::NativeTheme;

use crate::model::Connection;
use crate::secrets_vm::{secret_error_text, StateTone, CHECKING_LABEL, CHECK_NOW_LABEL};
use crate::shell_state::{
    AppearanceState, ConnectionEvent, ConnectionState, ShellServices, SignInsState,
};
use crate::sign_ins_vm::{
    sign_ins_vm, HeldLineVm, SignInRowVm, SignInsVm, ASSIGN_GOES_ON_TEXT,
    SIGN_IN_CHECK_GOES_ON_TEXT,
};
use crate::theme_adapter::token_paint;
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandMap, CommandOutcome};
use crate::views::settings::{
    AGENTS_CAPTION, AGENTS_GROUP_ID, NO_PLUGIN_SIGN_INS_ID, NO_PLUGIN_SIGN_INS_TEXT,
    OTHERS_CAPTION, OTHERS_GROUP_ID,
};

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
}

impl Asked {
    fn kind(self) -> &'static str {
        match self {
            Asked::Check => "check",
            Asked::CheckAll => "check all",
            Asked::Interval => "interval",
        }
    }

    /// What is said when the daemon is still working on it after the shell's
    /// timeout; none when the command is neither a check nor a row's change
    /// (a change of the interval).
    fn goes_on(self) -> Option<&'static str> {
        match self {
            Asked::Check => Some(SIGN_IN_CHECK_GOES_ON_TEXT),
            Asked::CheckAll => Some(ASSIGN_GOES_ON_TEXT),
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
    checks: CommandMap<String>,
    errors: BTreeMap<String, ErrorLine>,
    _subscriptions: Vec<Subscription>,
}

impl SignInRows {
    pub fn new(place: SignInPlace, services: ShellServices, cx: &mut Context<Self>) -> Self {
        let ShellServices {
            appearance,
            sign_ins,
            connection,
            ..
        } = services;
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&sign_ins, |this, _, cx| {
                // The rows changed: "the daemon is still working on it" has
                // been answered. A refusal stays until the next command.
                this.errors.retain(|_, line| !line.goes_on());
                cx.notify();
            }),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) {
                    this.checks.give_up_all();
                    cx.notify();
                }
            }),
        ];
        Self {
            place,
            appearance,
            sign_ins,
            connection,
            checks: CommandMap::new(),
            errors: BTreeMap::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Check now on the row `id`: one command at a time per row.
    fn check(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.checks.contains_key(&id) {
            tracing::debug!("a check of this row is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            (
                conn.sign_in_commands()
                    .map(|commands| commands.check_sign_ins(Some(&id))),
                conn.command_timeout(),
            )
        };
        self.errors.remove(&id);
        let Some(command) = command else {
            self.errors
                .insert(id, ErrorLine::Failed(NOT_CONNECTED_TEXT.to_owned()));
            cx.notify();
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
            |this, id, outcome, _, cx| this.checked(id, outcome, cx),
        );
    }

    /// A row's check ended.
    fn checked(&mut self, id: String, outcome: CommandOutcome<()>, cx: &mut Context<Self>) {
        if let Heard::Said(line) = heard(outcome, Asked::Check) {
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
        let checking = self.checks.contains_key(&row.id);
        let error = self.errors.get(&row.id).cloned();
        let owned = row.id.clone();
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
            .child(
                h_flex().flex_wrap().gap_2().pt_1().child(
                    Button::new(sign_in_check_id(place, id))
                        .label(if checking {
                            CHECKING_LABEL
                        } else {
                            CHECK_NOW_LABEL
                        })
                        .outline()
                        .small()
                        .loading(checking)
                        .disabled(checking)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.check(owned.clone(), window, cx)
                        })),
                ),
            )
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
            return div().into_any_element();
        };
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let vm = {
            let conn = self.connection.read(cx);
            sign_ins_vm(overview, &[], conn.now().to_utc(), conn.zone().as_ref())
        };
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
