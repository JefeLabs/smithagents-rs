//! The Assign form of Settings -> Sign-ins: what a program's agents sign in
//! with on this runtime, and the two small forms beside it, Keep it's (a
//! label and a date) and Renew…'s (a date). [`SignInsSection`](super::sign_ins)
//! opens one under a row at a time; this entity draws it, sends its Save and
//! says when it is done ([`AssignFormEvent`]).
//!
//! The form sends a choice and, for a token or a key, a pointer: never a
//! secret's value. Nothing is optimistic: the rows change when the overview
//! the link reads after the answer arrives, and the form says how much of a
//! change was made when a call of it is refused. Its log lines hold counts and
//! codes only, never a label, a variable's name, a pointer or the daemon's
//! sentence.

use std::cell::Cell;
use std::rc::Rc;

use futures::FutureExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use smithagents_core::agent::AgentProgram;
use smithagents_core::secrets::SecretsOverview;
use smithagents_core::sign_ins::SignIn;

use super::radio_group::{
    caption, next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint,
};
use super::sign_ins::{
    ASSIGN_CANCEL_ID, ASSIGN_CHOICE_HELP_ID, ASSIGN_ERROR_ID, ASSIGN_FAQ_ID, ASSIGN_FIELD_INPUT_ID,
    ASSIGN_FIELD_NOTE_ID, ASSIGN_FIELD_PROBLEM_ID, ASSIGN_FORM_ID, ASSIGN_HALF_DONE_ID,
    ASSIGN_HOW_ID, ASSIGN_LABEL_HELP_ID, ASSIGN_LABEL_INPUT_ID, ASSIGN_LEAVING_ID,
    ASSIGN_MADE_ON_INPUT_ID, ASSIGN_POINTS_TO_ID, ASSIGN_REMOTE_NOTE_ID, ASSIGN_REMOVES_ID,
    ASSIGN_SAVE_ID, KEEP_FORM_ID, RENEW_FORM_ID,
};
use crate::link::AssignStep;
use crate::model::Connection;
use crate::secrets_vm::{
    chosen, field_label, form_start, pointer_of, pointer_problem, points_to_choices,
    secret_error_text, secrets_vm, PointsTo, RowTarget, CANCEL_LABEL, FIELD_NOTE, POINTS_TO_LABEL,
    REMOTE_VARIABLE_NOTE, SAVE_LABEL, VARIABLE_CHOICE_LABEL, VARIABLE_NAME_LABEL,
    VARIABLE_NAME_PLACEHOLDER,
};
use crate::shell_state::{
    AppearanceState, ConnectionEvent, ConnectionState, SecretsState, ShellServices, SignInsState,
    WorkspaceMeta,
};
use crate::sign_ins_vm::{
    assign_choices, assign_form, assign_start, assign_steps, keep_it_offered, keep_it_steps,
    pointer_variable, renew_offered, renew_steps, renew_token_lines, today_text, AssignChoice,
    AssignFormVm, AssignWanted, AGY_FAQ_TEXT, ASSIGN_GOES_ON_TEXT, HALF_DONE_TEXT, HOW_LABEL,
    KEEP_IT_CAPTION, LABEL_LABEL, LABEL_PLACEHOLDER, MADE_ON_LABEL, RENEW_CAPTION,
};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::sign_ins::{heard, link_command, row_of, Asked, ErrorLine, FormButton, Heard};
use crate::workspace_vm::SAVING_LABEL;

/// What the form tells the section that opened it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AssignFormEvent {
    /// The form is done: saved, cancelled, or its row is gone. With
    /// `focus_row` the keyboard's focus goes back to the row's button.
    Closed { focus_row: bool },
}

/// Which form it is: the Assign form, or one of the two small ones under a
/// row's Keep it and Renew….
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FormKind {
    Assign,
    KeepIt,
    Renew,
}

impl FormKind {
    /// The button of the row that opens it, which has the focus back when
    /// the form closes.
    pub(super) fn button(self) -> FormButton {
        match self {
            FormKind::Assign => FormButton::Assign,
            FormKind::KeepIt => FormButton::KeepIt,
            FormKind::Renew => FormButton::Renew,
        }
    }

    /// Whether `row` still offers what the form is for: a small form closes
    /// when its row stops offering its button.
    fn offered_on(self, row: &SignIn) -> bool {
        match self {
            FormKind::Assign => true,
            FormKind::KeepIt => keep_it_offered(row),
            FormKind::Renew => renew_offered(row),
        }
    }

    /// Its name in the log.
    fn word(self) -> &'static str {
        match self {
            FormKind::Assign => "assign",
            FormKind::KeepIt => "keep it",
            FormKind::Renew => "renew",
        }
    }
}

/// What a form starts from, read from the row it is opened for and the
/// daemon's secrets.
pub(super) struct FormStart {
    kind: FormKind,
    program: AgentProgram,
    choice: AssignChoice,
    points_to: PointsTo,
    field: String,
    label: String,
    made_on: String,
}

impl FormStart {
    /// The start of the form `kind` of the row `id`; none when the row is
    /// gone, has no program, or does not offer it.
    pub(super) fn of(services: &ShellServices, id: &str, kind: FormKind, cx: &App) -> Option<Self> {
        let overview = services.sign_ins.read(cx).sign_ins()?;
        let row = row_of(overview, id).filter(|row| kind.offered_on(row))?;
        let choice = assign_start(row)?;
        let program = row.program?;
        let agents = row.agents.as_ref()?;
        if kind != FormKind::Assign {
            // A small form starts from the label the row has; its date is
            // empty (Renew… is given today's when it is made).
            return Some(Self {
                kind,
                program,
                choice,
                points_to: PointsTo::Variable,
                field: String::new(),
                label: agents.label.clone().unwrap_or_default(),
                made_on: String::new(),
            });
        }
        let secrets = services.secrets.read(cx).secrets();
        let (points_to, field) = match (choice, secrets) {
            (AssignChoice::Pointer, Some(secrets)) => pointer_start(secrets, program),
            _ => (PointsTo::Variable, String::new()),
        };
        let kept_token = choice == AssignChoice::Pointer;
        Some(Self {
            kind,
            program,
            choice,
            points_to,
            field,
            label: agents.label.clone().unwrap_or_default(),
            made_on: agents
                .assigned_on
                .filter(|_| kept_token)
                .map(today_text)
                .unwrap_or_default(),
        })
    }
}

/// The choice and the field of the pointer the program's variable has now,
/// from its row in Secrets; else the variable, empty.
fn pointer_start(secrets: &SecretsOverview, program: AgentProgram) -> (PointsTo, String) {
    let name = pointer_variable(program);
    let prefill = secrets_vm(secrets)
        .variables
        .into_iter()
        .find(|row| matches!(&row.target, RowTarget::Variable { name: found } if found == name))
        .and_then(|row| row.prefill);
    form_start(prefill.as_ref(), secrets, true)
}

/// The form of one row's assignment, or one of its two small forms.
pub(super) struct AssignForm {
    /// The wire id of the row the form was opened for.
    id: String,
    kind: FormKind,
    program: AgentProgram,
    appearance: Entity<AppearanceState>,
    sign_ins: Entity<SignInsState>,
    secrets: Entity<SecretsState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    choice: AssignChoice,
    points_to: PointsTo,
    how_focus: Vec<FocusHandle>,
    points_to_focus: Vec<FocusHandle>,
    field: Entity<InputState>,
    placeholder: Option<String>,
    label: Entity<InputState>,
    made_on: Entity<InputState>,
    slot: CommandSlot<()>,
    /// How many calls the last Save made before it stopped.
    done: Rc<Cell<usize>>,
    error: Option<ErrorLine>,
    half_done: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AssignFormEvent> for AssignForm {}

impl AssignForm {
    /// The form of the row `id`, started from `start`.
    pub(super) fn new(
        id: String,
        start: FormStart,
        services: &ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let FormStart {
            kind,
            program,
            choice,
            points_to,
            field,
            label,
            made_on,
        } = start;
        let placeholder = services
            .secrets
            .read(cx)
            .secrets()
            .map_or(Some(VARIABLE_NAME_PLACEHOLDER.to_owned()), |overview| {
                field_label(&points_to, overview, true).1
            });
        let today = {
            let conn = services.connection.read(cx);
            today_text(conn.zone().local(conn.now().to_utc()).date_naive())
        };
        let field = cx.new(|cx| {
            let input = InputState::new(window, cx).default_value(field);
            match &placeholder {
                Some(placeholder) => input.placeholder(placeholder.clone()),
                None => input,
            }
        });
        let label = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(label)
                .placeholder(LABEL_PLACEHOLDER)
        });
        // Renew… starts on today's date, which a new token was made on.
        let made_on_value = if kind == FormKind::Renew {
            today.clone()
        } else {
            made_on
        };
        let made_on = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(made_on_value)
                .placeholder(today)
        });
        let mut subscriptions: Vec<Subscription> = [&field, &label, &made_on]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save(window, cx);
                    }
                })
            })
            .collect();
        subscriptions.extend([
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe_in(&services.sign_ins, window, |this, _, _, cx| {
                this.overview_changed(cx)
            }),
            cx.observe_in(&services.secrets, window, |this, _, window, cx| {
                this.secrets_changed(window, cx)
            }),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        let _ = this.slot.give_up();
                        cx.notify();
                    }
                },
            ),
        ]);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut form = Self {
            id,
            kind,
            program,
            appearance: services.appearance.clone(),
            sign_ins: services.sign_ins.clone(),
            secrets: services.secrets.clone(),
            connection: services.connection.clone(),
            meta: services.meta.clone(),
            choice,
            points_to,
            how_focus: Vec::new(),
            points_to_focus: Vec::new(),
            field,
            placeholder,
            label,
            made_on,
            slot: CommandSlot::new(),
            done: Rc::new(Cell::new(0)),
            error: None,
            half_done: false,
            focus,
            _subscriptions: subscriptions,
        };
        form.sync_handles(cx);
        form
    }

    /// Gives the keyboard's focus to the form.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    fn connected(&self, cx: &App) -> bool {
        self.connection.read(cx).connection() == Connection::Connected
    }

    /// The row the form is for, as the daemon's overview has it; none once
    /// the row is gone or no longer offers what the form is for.
    fn row(&self, cx: &App) -> Option<SignIn> {
        row_of(self.sign_ins.read(cx).sign_ins()?, &self.id)
            .filter(|row| self.kind.offered_on(row))
            .cloned()
    }

    /// The choices of Points to: the variable, and each provider while the
    /// daemon's secrets are known.
    fn points_choices(&self, cx: &App) -> Vec<(PointsTo, String)> {
        match self.secrets.read(cx).secrets() {
            Some(overview) => points_to_choices(overview, true),
            None => vec![(PointsTo::Variable, VARIABLE_CHOICE_LABEL.to_owned())],
        }
    }

    /// The choice of Points to in effect: a provider no longer listed reads
    /// as the variable.
    fn points_in_effect(&self, cx: &App) -> PointsTo {
        match self.secrets.read(cx).secrets() {
            Some(overview) => chosen(&self.points_to, overview, true),
            None => PointsTo::Variable,
        }
    }

    /// The field's label and placeholder for the choice in effect.
    fn field_names(&self, cx: &App) -> (String, Option<String>) {
        match self.secrets.read(cx).secrets() {
            Some(overview) => field_label(&self.points_to, overview, true),
            None => (
                VARIABLE_NAME_LABEL.to_owned(),
                Some(VARIABLE_NAME_PLACEHOLDER.to_owned()),
            ),
        }
    }

    /// Keeps one Tab stop per choice of How and of Points to.
    fn sync_handles(&mut self, cx: &mut Context<Self>) {
        let how = assign_choices(self.program).len();
        sync_focus_handles(&mut self.how_focus, how, cx);
        let points = self.points_choices(cx).len();
        sync_focus_handles(&mut self.points_to_focus, points, cx);
    }

    /// Puts the placeholder of the field in effect into the field.
    fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.field_names(cx).1;
        if self.placeholder == wanted {
            return;
        }
        self.placeholder = wanted.clone();
        self.field.update(cx, |input, cx| {
            input.set_placeholder(wanted.unwrap_or_default(), window, cx)
        });
    }

    fn choose_how(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            return;
        }
        let Some((choice, _)) = assign_choices(self.program).into_iter().nth(ix) else {
            return;
        };
        tracing::debug!("the assign form's choice changed");
        self.choice = choice;
        cx.notify();
    }

    fn step_how(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = next_handle_index(&self.how_focus, self.slot.is_busy(), forward, window)
        else {
            return;
        };
        self.how_focus[next].focus(window, cx);
        self.choose_how(next, window, cx);
    }

    fn choose_points_to(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            return;
        }
        let Some((points_to, _)) = self.points_choices(cx).into_iter().nth(ix) else {
            return;
        };
        tracing::debug!("the assign form's pointer choice changed");
        self.points_to = points_to;
        self.sync_placeholder(window, cx);
        cx.notify();
    }

    fn step_points_to(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) =
            next_handle_index(&self.points_to_focus, self.slot.is_busy(), forward, window)
        else {
            return;
        };
        self.points_to_focus[next].focus(window, cx);
        self.choose_points_to(next, window, cx);
    }

    /// The daemon's secrets changed: the providers may have.
    fn secrets_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_handles(cx);
        self.sync_placeholder(window, cx);
        cx.notify();
    }

    /// The rows changed: "the daemon is still working on it" has been
    /// answered (a refusal stays until the next Save), and a form whose row
    /// is gone closes, unless its Save is still waiting.
    fn overview_changed(&mut self, cx: &mut Context<Self>) {
        if self.error.as_ref().is_some_and(ErrorLine::goes_on) {
            self.error = None;
        }
        if self.row(cx).is_none() && !self.slot.is_busy() {
            tracing::debug!("the assign form's row is gone");
            cx.emit(AssignFormEvent::Closed { focus_row: false });
        }
        cx.notify();
    }

    /// What the person asked of the form.
    fn wanted(&self, cx: &App) -> AssignWanted {
        let pointer = pointer_of(&self.points_in_effect(cx), &self.field.read(cx).value());
        let made_on = self.made_on.read(cx).value().to_string();
        AssignWanted {
            choice: self.choice,
            label: Some(self.label.read(cx).value().to_string()),
            made_on: Some(made_on),
            pointer,
        }
    }

    /// Save can be pressed: connected, nothing waiting, the daemon not said
    /// to be still working (until the next overview), the row still there,
    /// a pointer typed when a token or a key is chosen, and a date when a
    /// token is renewed.
    fn ready(&self, cx: &App) -> bool {
        if self.slot.is_busy()
            || self.error.as_ref().is_some_and(ErrorLine::goes_on)
            || !self.connected(cx)
            || self.row(cx).is_none()
        {
            return false;
        }
        match self.kind {
            FormKind::Assign => {
                self.choice != AssignChoice::Pointer || self.wanted(cx).pointer.is_some()
            }
            FormKind::KeepIt => true,
            FormKind::Renew => !self.made_on.read(cx).value().trim().is_empty(),
        }
    }

    /// The calls Save makes for `row`, from what the form holds.
    fn steps(&self, row: &SignIn, cx: &App) -> Vec<AssignStep> {
        match self.kind {
            FormKind::Assign => assign_steps(row, &self.wanted(cx)),
            FormKind::KeepIt => {
                let label = self.label.read(cx).value().to_string();
                let made_on = self
                    .made_on_drawn(row)
                    .then(|| self.made_on.read(cx).value().to_string());
                keep_it_steps(row, Some(label), made_on)
            }
            FormKind::Renew => {
                let made_on = self.made_on.read(cx).value().trim().to_owned();
                renew_steps(row, made_on)
            }
        }
    }

    /// Made on is part of a small form: Renew…'s, and Keep it's while the
    /// variable kept is Claude Code's token.
    fn made_on_drawn(&self, row: &SignIn) -> bool {
        match self.kind {
            FormKind::Assign => false,
            FormKind::KeepIt => {
                let token = pointer_variable(self.program);
                self.program == AgentProgram::ClaudeCode
                    && row
                        .agents
                        .as_ref()
                        .is_some_and(|agents| agents.variables.iter().any(|name| name == token))
            }
            FormKind::Renew => true,
        }
    }

    fn cancel(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            return;
        }
        tracing::debug!("the assign form is cancelled");
        cx.emit(AssignFormEvent::Closed { focus_row: true });
    }

    /// Save: the row is found again by its wire id, and the steps are made
    /// from the overview as it is now, so a change that stopped half way is
    /// finished by saving again.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let Some(row) = self.row(cx) else {
            return;
        };
        let steps = self.steps(&row, cx);
        if steps.is_empty() {
            return;
        }
        let count = steps.len();
        let done = self.done.clone();
        done.set(0);
        let started = link_command(self.connection.read(cx), |commands| {
            commands
                .assign(steps)
                .map(move |answer| {
                    answer.map_err(|stopped| {
                        done.set(stopped.done);
                        stopped.error
                    })
                })
                .boxed_local()
        });
        self.error = None;
        self.half_done = false;
        let (command, timeout) = match started {
            Ok(started) => started,
            Err(line) => {
                self.error = Some(line);
                cx.notify();
                return;
            }
        };
        tracing::debug!(calls = count, "sending a sign-in assignment");
        self.slot.spawn_in(
            |this| &mut this.slot,
            (),
            timeout,
            command,
            window,
            cx,
            |this, (), outcome, _, cx| this.ended(outcome, cx),
        );
    }

    /// Save ended: the form closes, or says why not.
    fn ended(&mut self, outcome: CommandOutcome<()>, cx: &mut Context<Self>) {
        let done = self.done.get();
        match outcome {
            CommandOutcome::Error(e) => {
                tracing::warn!(
                    "a sign-in command failed: {} {done} {}",
                    self.kind.word(),
                    e.logged()
                );
                self.error = Some(ErrorLine::Failed(secret_error_text(&e)));
                self.half_done = done > 0;
            }
            // A call may have been made before the link went: the line
            // says to look at the rows, which change when the daemon is
            // done, and to save again.
            CommandOutcome::Disconnected => {
                tracing::warn!(
                    "the connection dropped while a sign-in save waited: {} {done}",
                    self.kind.word()
                );
                self.error = Some(ErrorLine::GoesOn(ASSIGN_GOES_ON_TEXT));
            }
            other => match heard(other, Asked::Assign) {
                Heard::Answered(()) => {
                    cx.emit(AssignFormEvent::Closed { focus_row: true });
                    return;
                }
                Heard::Said(line) => self.error = Some(line),
            },
        }
        // The row went while the save waited: nothing is left to show the
        // refusal under, and the form must not come back with the row.
        if self.row(cx).is_none() {
            tracing::debug!("the assign form's row is gone");
            cx.emit(AssignFormEvent::Closed { focus_row: false });
        }
        cx.notify();
    }

    /// Its Save is waiting for the daemon.
    pub(super) fn is_busy(&self) -> bool {
        self.slot.is_busy()
    }

    /// How: the choices of the program, the sentences under the chosen one
    /// and, for agy's machine choice, Google's FAQ.
    fn how(&self, vm: &AssignFormVm, waits: bool, paint: &Paint, cx: &Context<Self>) -> AnyElement {
        let options = assign_choices(self.program)
            .into_iter()
            .map(|(choice, label)| OptionVm {
                label: label.to_owned(),
                selected: choice == self.choice,
            })
            .collect();
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(HOW_LABEL, paint))
            .child(radio_group(
                ASSIGN_HOW_ID,
                HOW_LABEL,
                options,
                &self.how_focus,
                waits,
                paint,
                Self::choose_how,
                Self::step_how,
                cx,
            ))
            .child(
                v_flex()
                    .id(ASSIGN_CHOICE_HELP_ID)
                    .test_support()
                    .gap_1()
                    .children(
                        vm.choice_help
                            .iter()
                            .map(|text| text_line(text.clone(), paint.muted_foreground)),
                    ),
            )
            .when(vm.agy_faq, |this| {
                this.child(line(ASSIGN_FAQ_ID, AGY_FAQ_TEXT, paint.muted_foreground))
            })
            .into_any_element()
    }

    /// Points to and the field, while a token or a key is chosen.
    fn pointer_fields(&self, waits: bool, paint: &Paint, cx: &Context<Self>) -> AnyElement {
        let in_effect = self.points_in_effect(cx);
        let options = self
            .points_choices(cx)
            .into_iter()
            .map(|(choice, label)| OptionVm {
                label,
                selected: choice == in_effect,
            })
            .collect();
        let remote = in_effect == PointsTo::Variable && self.meta.read(cx).workspace_is_remote();
        let field_name: SharedString = self.field_names(cx).0.into();
        let problem = pointer_problem(&self.field.read(cx).value());
        v_flex()
            .w_full()
            .gap_1p5()
            .when(remote, |this| {
                this.child(line(
                    ASSIGN_REMOTE_NOTE_ID,
                    REMOTE_VARIABLE_NOTE,
                    paint.muted_foreground,
                ))
            })
            .child(caption(POINTS_TO_LABEL, paint))
            .child(radio_group(
                ASSIGN_POINTS_TO_ID,
                POINTS_TO_LABEL,
                options,
                &self.points_to_focus,
                waits,
                paint,
                Self::choose_points_to,
                Self::step_points_to,
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground)
                    .child(field_name.clone()),
            )
            .child(
                Input::new(&self.field)
                    .id(ASSIGN_FIELD_INPUT_ID)
                    .aria_label(field_name)
                    .small()
                    .disabled(waits),
            )
            .child(line(
                ASSIGN_FIELD_NOTE_ID,
                FIELD_NOTE,
                paint.muted_foreground,
            ))
            .when_some(problem, |this, text| {
                this.child(status(
                    ASSIGN_FIELD_PROBLEM_ID,
                    text.to_owned(),
                    paint.destructive,
                ))
            })
            .into_any_element()
    }

    /// Label, with its help, and Made on when it is drawn (Claude Code's
    /// token).
    fn label_fields(
        &self,
        label_help: String,
        made_on: bool,
        waits: bool,
        paint: &Paint,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(LABEL_LABEL, paint))
            .child(
                Input::new(&self.label)
                    .id(ASSIGN_LABEL_INPUT_ID)
                    .aria_label(LABEL_LABEL)
                    .small()
                    .disabled(waits),
            )
            .child(line(
                ASSIGN_LABEL_HELP_ID,
                label_help,
                paint.muted_foreground,
            ))
            .when(made_on, |this| this.child(self.made_on_field(waits, paint)))
            .into_any_element()
    }

    /// Made on: the date the token was made.
    fn made_on_field(&self, waits: bool, paint: &Paint) -> AnyElement {
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(MADE_ON_LABEL, paint))
            .child(
                Input::new(&self.made_on)
                    .id(ASSIGN_MADE_ON_INPUT_ID)
                    .aria_label(MADE_ON_LABEL)
                    .small()
                    .disabled(waits),
            )
            .into_any_element()
    }

    /// Save and Cancel.
    fn buttons(&self, waits: bool, cx: &Context<Self>) -> AnyElement {
        h_flex()
            .flex_wrap()
            .gap_2()
            .pt_1()
            .child(
                Button::new(ASSIGN_SAVE_ID)
                    .label(if waits { SAVING_LABEL } else { SAVE_LABEL })
                    .primary()
                    .small()
                    .loading(waits)
                    .disabled(!self.ready(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(
                Button::new(ASSIGN_CANCEL_ID)
                    .label(CANCEL_LABEL)
                    .outline()
                    .small()
                    .disabled(waits)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
            )
            .into_any_element()
    }
}

/// What a form shows between its caption and its buttons: its element id,
/// its caption and its fields.
struct FormBody {
    id: &'static str,
    caption: String,
    fields: AnyElement,
}

impl AssignForm {
    /// The Assign form's fields: its first line, How, the pointer's fields
    /// while a token or a key is chosen, Label, and what leaving costs.
    fn assign_body(
        &self,
        row: &SignIn,
        waits: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Option<FormBody> {
        let vm = assign_form(row, self.choice)?;
        let fields = v_flex()
            .w_full()
            .gap_1p5()
            .child(text_line(vm.first_line.clone(), paint.muted_foreground))
            .child(self.how(&vm, waits, paint, cx))
            .when(self.choice == AssignChoice::Pointer, |this| {
                this.child(self.pointer_fields(waits, paint, cx))
            })
            .child(self.label_fields(vm.label_help.clone(), vm.made_on, waits, paint))
            .when_some(vm.leaving_note.clone(), |this, text| {
                this.child(line(ASSIGN_LEAVING_ID, text, paint.muted_foreground))
            })
            .when_some(vm.removes.clone(), |this, text| {
                this.child(line(ASSIGN_REMOVES_ID, text, paint.muted_foreground))
            })
            .into_any_element();
        Some(FormBody {
            id: ASSIGN_FORM_ID,
            caption: vm.caption,
            fields,
        })
    }

    /// Keep it's small form: Label, and Made on for Claude Code's token.
    fn keep_it_body(&self, row: &SignIn, waits: bool, paint: &Paint) -> Option<FormBody> {
        let help = assign_form(row, AssignChoice::Pointer)?.label_help;
        Some(FormBody {
            id: KEEP_FORM_ID,
            caption: KEEP_IT_CAPTION.to_owned(),
            fields: self.label_fields(help, self.made_on_drawn(row), waits, paint),
        })
    }

    /// Renew…'s small form: how to make a new token, and Made on.
    fn renew_body(&self, waits: bool, paint: &Paint) -> FormBody {
        let fields = v_flex()
            .w_full()
            .gap_1p5()
            .children(
                renew_token_lines()
                    .into_iter()
                    .map(|text| text_line(text, paint.muted_foreground)),
            )
            .child(self.made_on_field(waits, paint))
            .into_any_element();
        FormBody {
            id: RENEW_FORM_ID,
            caption: RENEW_CAPTION.to_owned(),
            fields,
        }
    }
}

impl Render for AssignForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let Some(row) = self.row(cx) else {
            return div().into_any_element();
        };
        let waits = self.slot.is_busy();
        let body = match self.kind {
            FormKind::Assign => self.assign_body(&row, waits, &paint, cx),
            FormKind::KeepIt => self.keep_it_body(&row, waits, &paint),
            FormKind::Renew => Some(self.renew_body(waits, &paint)),
        };
        let Some(FormBody {
            id,
            caption,
            fields,
        }) = body
        else {
            return div().into_any_element();
        };
        let error = self.error.clone();
        v_flex()
            .id(id)
            .role(Role::Group)
            .test_support()
            .aria_label(caption.clone())
            .track_focus(&self.focus)
            // Escape closes the form wherever the focus is in it: the fields
            // take it as an action, anything else as a key.
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    this.cancel(window, cx);
                }
            }))
            .w_full()
            .gap_1p5()
            .pt_2()
            .child(
                Label::new(caption)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(paint.foreground),
            )
            .child(fields)
            .child(self.buttons(waits, cx))
            .when_some(error, |this, error| {
                let color = if error.goes_on() {
                    paint.muted_foreground
                } else {
                    paint.destructive
                };
                this.child(status(ASSIGN_ERROR_ID, error.text().to_owned(), color))
            })
            .when(self.half_done, |this| {
                this.child(status(
                    ASSIGN_HALF_DONE_ID,
                    HALF_DONE_TEXT.to_owned(),
                    paint.muted_foreground,
                ))
            })
            .into_any_element()
    }
}

fn line(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    let id: ElementId = id.into();
    Label::new(text).id(id).text_xs().text_color(color)
}

fn text_line(text: String, color: Hsla) -> impl IntoElement {
    Label::new(text).text_xs().text_color(color)
}

fn status(id: &'static str, text: String, color: Hsla) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(text)
}
