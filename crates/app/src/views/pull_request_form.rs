//! The pull request's form: what an agent's pull request is opened from. It is an
//! [`InputForm`] over the daemon's draft ([`form_fields`], [`form_entries`]) under a first line
//! that names the draft's own branches, and its button is `Review plan…`: Enter presses
//! neither button and a click outside does not close it, so what was typed is not lost to a
//! stray key or click. Only a click on the button, or Space once the focus is on it, sends.
//! Once the request is sent the form cannot be closed (Cancel is off, Escape does nothing)
//! until its answer, the timeout or a dropped connection ends the wait.
//!
//! - **The request** is what the boxes hold when the button is pressed ([`open_request`]). It
//!   waits for its answer in the form's own slot, at most the shell's command timeout, and is
//!   given up at once when the connection drops.
//! - **An answer** closes the form, puts the run in the model and opens the run's sheet, whose
//!   approval is the decision: nothing is sent to the host before it.
//! - **A refusal** is said in the form, in the daemon's own sentence, and the form keeps every
//!   value. **No answer** says so and keeps the button off, as the request may have gone
//!   through.
//!
//! The log holds the agent's id, a refusal's status and code, and nothing of what the form
//! says or holds.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, WindowExt as _};
use gpui_kit::{
    px, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TestSupportExt as _,
    Window,
};
use smithagents_core::action::ActionBatch;
use smithagents_core::hosts::PullRequestDraft;
use smithagents_core::ids::AgentId;

use crate::actions_vm::{FORM_CANCEL_LABEL, REVIEW_PLAN_LABEL, START_SILENT_TEXT};
use crate::model::{Action, Connection};
use crate::pull_request_vm::{first_line_for, form_entries, form_fields, open_request, FORM_TITLE};
use crate::sheet_vm::SheetRuns;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::input_form::InputForm;
use crate::views::keys::without_enter;
use crate::views::run_sheet;

/// The form: the dialog's content, and its parts.
pub const PULL_REQUEST_FORM_ID: &str = "pull-request-form";
/// The line that names the draft's branches and says nothing is sent yet.
pub const PULL_REQUEST_FIRST_LINE_ID: &str = "pull-request-first-line";
/// What was said last: a refusal, or that no answer came.
pub const PULL_REQUEST_SAID_ID: &str = "pull-request-said";
pub const PULL_REQUEST_CANCEL_ID: &str = "pull-request-cancel";
pub const PULL_REQUEST_SUBMIT_ID: &str = "pull-request-submit";

/// How wide the form is.
const FORM_WIDTH: f32 = 520.;

/// Opens the form for `draft` in a dialog. Its `Review plan…` sends the request (the shell's
/// command timeout); an answer closes it, puts the run in the model and opens its sheet.
pub fn open(services: ShellServices, draft: PullRequestDraft, window: &mut Window, cx: &mut App) {
    tracing::debug!(agent = %draft.agent_id, "a pull request's form opens");
    let input = {
        let services = services.clone();
        let (fields, entries) = (form_fields(&draft), form_entries(&draft));
        cx.new(|cx| InputForm::with_entries(services, fields, entries, window, cx))
    };
    let form = cx.new(|cx| PullRequestForm::new(services, &draft, input, cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        // The builder runs again whenever the dialog layer rebuilds: focus the first box
        // only on the first run.
        if first_build.replace(false) {
            let input = form.read(cx).input.clone();
            input.update(cx, |input, cx| input.focus_first(window, cx));
        }
        let content = form.clone();
        dialog
            .width(px(FORM_WIDTH))
            .close_button(false)
            // A click outside the form does not close it: what was typed is not lost to a
            // stray click. Escape and `Cancel` close it, until its request is sent.
            .overlay_closable(false)
            // Enter, in a field or anywhere, dispatches the dialog's `Confirm`, which runs
            // this: it sends nothing.
            .on_ok(|_, _, _| false)
            // Once the request is sent it cannot be cancelled: Escape waits for its answer.
            .on_cancel({
                let form = form.clone();
                move |_, _, cx| !form.read(cx).slot.is_busy()
            })
            .title(Label::new(FORM_TITLE).text_color(cx.theme().popover_foreground))
            .content(move |body, _, _| body.child(content.clone()))
    });
}

/// The dialog's body. Its values are read from the boxes at the press of its button and
/// nowhere else.
struct PullRequestForm {
    services: ShellServices,
    agent: AgentId,
    first_line: SharedString,
    input: Entity<InputForm>,
    /// What was said last: a refusal, or that no answer came.
    said: Option<SharedString>,
    /// No answer came: the button stays off, as the request may have gone through.
    silent: bool,
    slot: CommandSlot,
    _subscriptions: Vec<Subscription>,
}

impl PullRequestForm {
    fn new(
        services: ShellServices,
        draft: &PullRequestDraft,
        input: Entity<InputForm>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, _| {
                    if matches!(event, ConnectionEvent::Dropped) && this.slot.is_busy() {
                        tracing::warn!("the connection dropped while a pull request waited");
                        this.slot.give_up();
                    }
                },
            ),
        ];
        // What the agent was last delivered as, when it was: the form says it opens from that.
        let delivery = services
            .agents
            .read(cx)
            .agent(draft.agent_id)
            .and_then(|agent| agent.delivery.clone());
        Self {
            first_line: first_line_for(draft, delivery.as_ref()).into(),
            services,
            agent: draft.agent_id,
            input,
            said: None,
            silent: false,
            slot: CommandSlot::new(),
            _subscriptions: subscriptions,
        }
    }

    /// What the button's press sends: the form's values; or nothing, when a request waits or
    /// went unanswered, or a problem is drawn under its field.
    fn collect(&mut self, cx: &mut Context<Self>) -> Option<serde_json::Value> {
        if self.slot.is_busy() || self.silent {
            return None;
        }
        match self.input.read(cx).values(cx) {
            Ok(values) => {
                self.said = None;
                cx.notify();
                Some(values)
            }
            Err(problems) => {
                self.input
                    .update(cx, |input, cx| input.show_problems(problems, cx));
                None
            }
        }
    }

    /// Sends the request `values` make and waits for its answer, at most the shell's command
    /// timeout, raced against the connection dropping.
    fn send(&mut self, values: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() {
            tracing::debug!("a pull request is already in flight");
            return;
        }
        let request = open_request(values);
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            (
                conn.host_commands()
                    .filter(|_| connected)
                    .map(|commands| commands.open_agent_pull_request(self.agent, request)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.said = Some(NOT_CONNECTED_TEXT.into());
            cx.notify();
            return;
        };
        tracing::debug!(agent = %self.agent, "opening a pull request");
        self.slot.spawn_in(
            |this| &mut this.slot,
            (),
            timeout,
            command,
            window,
            cx,
            move |this, _, outcome, window, cx| this.finish(outcome, window, cx),
        );
    }

    fn finish(
        &mut self,
        outcome: CommandOutcome<ActionBatch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a pull request in time");
                self.said = Some(START_SILENT_TEXT.into());
                self.silent = true;
            }
            CommandOutcome::Error(error) => {
                // The error's fixed kind: its text can quote a repository or a plugin's words.
                tracing::warn!(error = %error.logged(), "cannot open a pull request");
                self.said =
                    Some(shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS).into());
            }
            CommandOutcome::Answered(batch) => {
                tracing::debug!(runs = batch.runs.len(), "a pull request was planned");
                window.close_dialog(cx);
                let first = batch.runs.first().map(|run| run.id);
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::ActionRunsUpserted(batch.runs),
                    cx,
                );
                // The sheet is the decision, also when the run already failed its plan: it
                // says why.
                if let Some(id) = first {
                    run_sheet::open(self.services.clone(), SheetRuns::One(id), window, cx);
                }
            }
        }
        cx.notify();
    }
}

impl Render for PullRequestForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let destructive = token_paint(native, "destructive", cx);
        let muted = cx.theme().muted_foreground;
        let busy = self.slot.is_busy();
        let submittable = !busy && !self.silent && self.input.read(cx).can_submit();
        let form = cx.entity().downgrade();
        // Enter never sends: only a click, or Space once the focus is on it.
        let submit = without_enter(
            Button::new(PULL_REQUEST_SUBMIT_ID)
                .label(REVIEW_PLAN_LABEL)
                .primary()
                .loading(busy)
                .disabled(!submittable)
                .on_click(move |_, window, cx| {
                    let taken = form.update(cx, |form, cx| form.collect(cx)).ok().flatten();
                    if let Some(values) = taken {
                        let _ = form.update(cx, |form, cx| form.send(&values, window, cx));
                    }
                }),
        );
        let cancel = Button::new(PULL_REQUEST_CANCEL_ID)
            .label(FORM_CANCEL_LABEL)
            .outline()
            // A request that was sent cannot be taken back: its answer is always seen.
            .disabled(busy)
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .id(PULL_REQUEST_FORM_ID)
            .test_support()
            .w_full()
            .gap_3()
            .child(
                Label::new(self.first_line.clone())
                    .id(PULL_REQUEST_FIRST_LINE_ID)
                    .text_sm()
                    .text_color(muted),
            )
            .child(self.input.clone())
            .children(self.said.clone().map(|said| {
                Label::new(said)
                    .id(PULL_REQUEST_SAID_ID)
                    .text_sm()
                    .text_color(destructive)
            }))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(cancel)
                    .child(submit),
            )
    }
}
