//! Starts a plugin's action for the records an [`Offer`] names ([`ActionStarter`]).
//! A record's detail has one, and so will each view that starts an action;
//! the starter keeps what a start needs to be safe:
//!
//! - **A local action asks first.** The daemon approves a local run in the
//!   moment it is proposed, so pressing is the decision: a question names
//!   the action, the plugin and the records and says that the daemon on
//!   the shown runtime runs the plugin's command there. `Cancel` has the
//!   focus, Enter and Escape are `Cancel`, and with the focus on `Run`
//!   Enter does nothing: only a click, or Space, starts. **A remote action
//!   starts at once**: its start only plans, and the approval sheet it
//!   opens is the decision.
//! - **An action with inputs asks through a form** (`ActionForm`), remote
//!   or local: its button reads `Review plan…` or `Run`, Enter starts
//!   nothing, and a click outside the form does not close it. The values
//!   sent are what the boxes hold when the button is pressed. A refusal, or
//!   a start with no answer, is said in the form, which keeps every value;
//!   after no answer its button stays off.
//! - **An open run first.** The daemon refuses a start whose record has an
//!   open run of the action, after the person went through the question or
//!   a form. When the model holds such a run, one record's press opens that
//!   run's sheet; a press for several records says so and starts nothing.
//! - **One start at a time**, for the offer its button was drawn for, at
//!   most the shell's command timeout, given up at once when the connection
//!   drops. A start that got no answer says to look in Changes before it
//!   is started again; nothing is sent twice by itself.
//! - **Every sentence is one of three**: the daemon's, a plugin's own label,
//!   or a constant or function of [`crate::actions_vm`]. A notification here
//!   is the window's own, and nothing of a start goes to the status bar: its
//!   message is logged, and a plugin's label must not be.
//!
//! The log holds the plugin and action ids, how many records, and a
//! refusal's status and code.

use std::cell::Cell;
use std::rc::Rc;

use futures::channel::oneshot;
use futures::future::{select, Either};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    px, AppContext as _, Context, Entity, EntityId, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::action::{ActionBatch, RunState};

use crate::action_runs::NewsKind;
use crate::action_runs_vm::{handed_over_text, run_notice};
use crate::actions_vm::{
    action_name, form_subtitle, in_progress_text, is_remote, local_question, local_question_title,
    local_runs_text, open_runs, start_failed_title, start_request, started_text, Offer,
    FORM_CANCEL_LABEL, REMOTE_FORM_NOTE, REVIEW_PLAN_LABEL, RUN_LABEL, START_SILENT_TEXT,
};
use crate::form_vm::action_fields;
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::sheet_vm::SheetRuns;
use crate::shell_state::ShellState;
use crate::theme_adapter::token_paint;
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, NOT_CONNECTED_TEXT};
use crate::views::action_runs_watch::notify_run;
use crate::views::input_form::InputForm;
use crate::views::keys::without_enter;
use crate::views::question::{self, Question};
use crate::views::{answered, run_sheet};

/// What an [`ActionStarter`] tells those that observe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterEvent {
    /// A start was answered with its runs.
    Started,
}

/// A notification's text, a `Label`.
pub const ACTION_NOTICE_ID: &str = "action-notice";
/// A local action's question: its title, its text and its two buttons.
pub const LOCAL_QUESTION_TITLE_ID: &str = "action-question-title";
pub const LOCAL_QUESTION_TEXT_ID: &str = "action-question-text";
pub const LOCAL_QUESTION_CANCEL_ID: &str = "action-question-cancel";
pub const LOCAL_QUESTION_RUN_ID: &str = "action-question-run";
/// An action's form: the dialog's content, and its parts.
pub const ACTION_FORM_ID: &str = "action-form";
pub const ACTION_FORM_TITLE_ID: &str = "action-form-title";
pub const ACTION_FORM_SUBTITLE_ID: &str = "action-form-subtitle";
pub const ACTION_FORM_NOTE_ID: &str = "action-form-note";
/// What was said last: a refusal, or that no answer came.
pub const ACTION_FORM_SAID_ID: &str = "action-form-said";
pub const ACTION_FORM_CANCEL_ID: &str = "action-form-cancel";
pub const ACTION_FORM_SUBMIT_ID: &str = "action-form-submit";

/// How wide a form is.
const FORM_WIDTH: f32 = 480.;

/// A start waiting for its answer.
struct Waiting {
    /// Ends the wait at once, as when no answer comes: the connection
    /// dropped.
    give_up: Option<oneshot::Sender<()>>,
    /// The wait; dropping it gives the start up.
    _wait: Task<()>,
}

/// Starts a plugin's action, one at a time.
pub struct ActionStarter {
    state: Entity<ShellState>,
    waiting: Option<Waiting>,
    /// The form on screen, kept until its dialog closes.
    form: Option<Entity<ActionForm>>,
    /// A question was opened and may still be showing.
    asking: bool,
    /// The connection as last seen, to notice it dropping.
    connection: Connection,
    _observe: Subscription,
}

impl EventEmitter<StarterEvent> for ActionStarter {}

impl ActionStarter {
    pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&state, |this, _, cx| this.on_state_changed(cx));
        Self {
            connection: state.read(cx).model().connection(),
            state,
            waiting: None,
            form: None,
            asking: false,
            _observe: observe,
        }
    }

    /// A start waits for its answer.
    pub(crate) fn busy(&self) -> bool {
        self.waiting.is_some()
    }

    /// When the connection drops while a start waits, gives the wait up: its
    /// answer may never come.
    fn on_state_changed(&mut self, cx: &mut Context<Self>) {
        let connection = self.state.read(cx).model().connection();
        let dropped =
            self.connection == Connection::Connected && connection != Connection::Connected;
        self.connection = connection;
        if dropped {
            if let Some(give_up) = self
                .waiting
                .as_mut()
                .and_then(|waiting| waiting.give_up.take())
            {
                tracing::warn!("the connection dropped while a start waited");
                let _ = give_up.send(());
            }
        }
    }

    /// Starts `offer`'s action, as the module doc says. Nothing while a
    /// start waits.
    pub(crate) fn begin(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            tracing::debug!("a start is already in flight");
            return;
        }
        // A form or a question of this starter is open: a second press asks
        // nothing more. The question has no close hook, so a dialog still
        // showing is what says it is open.
        if self.form.is_some() || (self.asking && window.has_active_dialog(cx)) {
            tracing::debug!("a form or a question is already open");
            return;
        }
        self.asking = false;
        let connected = {
            let state = self.state.read(cx);
            state.tool_commands().is_some() && state.model().connection() == Connection::Connected
        };
        if !connected {
            notify_failure(&offer, NOT_CONNECTED_TEXT, false, window, cx);
            return;
        }
        // An open run first: the daemon would refuse this start whole.
        let open: Vec<_> = open_runs(&offer, self.state.read(cx).model().action_runs())
            .iter()
            .map(|run| run.id)
            .collect();
        if offer.targets.len() <= 1 {
            if let Some(id) = open.first() {
                tracing::debug!(plugin = %offer.plugin_id, action = %offer.action.id, "an open run of the action opens its sheet");
                run_sheet::open(self.state.clone(), SheetRuns::One(*id), window, cx);
                return;
            }
        } else if !open.is_empty() {
            tracing::debug!(
                plugin = %offer.plugin_id,
                action = %offer.action.id,
                open = open.len(),
                "an action has open runs on some of the records; nothing started"
            );
            notify_failure(&offer, &in_progress_text(open.len()), false, window, cx);
            return;
        }
        if !offer.action.inputs.is_empty() {
            // Its form is the question, for a local action too.
            self.open_form(offer, window, cx);
        } else if is_remote(&offer.action) {
            self.start(offer, serde_json::json!({}), window, cx);
        } else {
            self.ask_first(offer, window, cx);
        }
    }

    /// Opens the form of an action with inputs. The boxes are made here,
    /// before the dialog opens, and kept until it closes.
    fn open_form(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        let (plugin, runtime) = {
            let state = self.state.read(cx);
            (
                plugin_name(state.model().plugins(), &offer.plugin_id),
                state.runtime_name().to_owned(),
            )
        };
        tracing::debug!(plugin = %offer.plugin_id, action = %offer.action.id, targets = offer.targets.len(), "an action's form opens");
        let remote = is_remote(&offer.action);
        let fields = action_fields(&offer.plugin_id, &offer.action.inputs);
        let input = {
            let state = self.state.clone();
            cx.new(|cx| InputForm::new(state, fields, window, cx))
        };
        let title: SharedString = action_name(&offer.action).into();
        let starter = cx.entity().downgrade();
        let form = cx.new(|_| ActionForm {
            state: self.state.clone(),
            subtitle: form_subtitle(&offer, &plugin).into(),
            note: if remote {
                REMOTE_FORM_NOTE.into()
            } else {
                local_runs_text(&runtime).into()
            },
            submit_label: if remote { REVIEW_PLAN_LABEL } else { RUN_LABEL },
            offer,
            input,
            said: None,
            silent: false,
            busy: false,
            starter: starter.clone(),
        });
        self.form = Some(form.clone());
        let first_build = Rc::new(Cell::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            // The builder runs again whenever the dialog layer rebuilds:
            // focus the first box only on the first run.
            if first_build.replace(false) {
                let input = form.read(cx).input.clone();
                input.update(cx, |input, cx| input.focus_first(window, cx));
            }
            let closed = |starter: &WeakEntity<ActionStarter>, form: &Entity<ActionForm>| {
                let (starter, id) = (starter.clone(), form.entity_id());
                move |cx: &mut gpui_kit::App| {
                    let _ = starter.update(cx, |starter, _| starter.form_closed(id));
                }
            };
            let (on_cancel, on_close) = (closed(&starter, &form), closed(&starter, &form));
            let content = form.clone();
            dialog
                .width(px(FORM_WIDTH))
                .close_button(false)
                // A click outside the form does not close it: what was typed
                // is not lost to a stray click. Escape and `Cancel` close it.
                .overlay_closable(false)
                // Enter, in a field or anywhere, dispatches the dialog's
                // `Confirm`, which runs this: it starts nothing.
                .on_ok(|_, _, _| false)
                .on_cancel(move |_, _, cx| {
                    on_cancel(cx);
                    true
                })
                .on_close(move |_, _, cx| on_close(cx))
                .title(
                    Label::new(title.clone())
                        .id(ACTION_FORM_TITLE_ID)
                        .text_color(cx.theme().popover_foreground),
                )
                .content(move |body, _, _| body.child(content.clone()))
        });
    }

    /// The form `id` closed: the starter no longer holds it.
    fn form_closed(&mut self, id: EntityId) {
        if self
            .form
            .as_ref()
            .is_some_and(|form| form.entity_id() == id)
        {
            self.form = None;
        }
    }

    /// Says `text` in the form, when one is open; `silent` for good keeps its
    /// button disabled. `false` when no form is open.
    fn tell_form(&mut self, text: &str, silent: bool, cx: &mut Context<Self>) -> bool {
        let Some(form) = &self.form else {
            return false;
        };
        form.update(cx, |form, cx| {
            form.said = Some(text.to_owned().into());
            form.silent |= silent;
            cx.notify();
        });
        true
    }

    /// The form's button waits while a start does.
    fn form_waits(&mut self, waits: bool, cx: &mut Context<Self>) {
        if let Some(form) = &self.form {
            form.update(cx, |form, cx| {
                form.busy = waits;
                cx.notify();
            });
        }
    }

    /// A local action asks first: only the question's `Run` goes on to the
    /// start, for the offer the question named.
    fn ask_first(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        let (plugin, runtime) = {
            let state = self.state.read(cx);
            (
                plugin_name(state.model().plugins(), &offer.plugin_id),
                state.runtime_name().to_owned(),
            )
        };
        tracing::debug!(plugin = %offer.plugin_id, action = %offer.action.id, targets = offer.targets.len(), "a local action asks first");
        let label = action_name(&offer.action);
        let asked = Question {
            title_id: LOCAL_QUESTION_TITLE_ID,
            title: local_question_title(&label).into(),
            description_id: LOCAL_QUESTION_TEXT_ID,
            description: local_question(&offer, &plugin, &runtime).into(),
            cancel_id: LOCAL_QUESTION_CANCEL_ID,
            confirm_id: LOCAL_QUESTION_RUN_ID,
            confirm: RUN_LABEL.into(),
            confirm_ignores_enter: true,
        };
        self.asking = true;
        let starter = cx.entity().downgrade();
        question::ask(
            asked,
            move |window, cx| {
                let offer = offer.clone();
                let _ = starter.update(cx, |starter, cx| {
                    starter.start(offer, serde_json::json!({}), window, cx)
                });
            },
            window,
            cx,
        );
    }

    /// Sends the start for `offer` and waits for its answer, at most the
    /// shell's command timeout, raced against the connection dropping.
    fn start(
        &mut self,
        offer: Offer,
        inputs: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            tracing::debug!("a start is already in flight");
            return;
        }
        // The question (or a form) may have been open while the connection
        // dropped: say so at once rather than wait out the timeout.
        let connected = self.state.read(cx).model().connection() == Connection::Connected;
        let command = self
            .state
            .read(cx)
            .tool_commands()
            .filter(|_| connected)
            .map(|commands| {
                commands.start_action_runs(
                    &offer.plugin_id,
                    &offer.action.id,
                    start_request(&offer, inputs),
                )
            });
        let Some(command) = command else {
            if !self.tell_form(NOT_CONNECTED_TEXT, false, cx) {
                notify_failure(&offer, NOT_CONNECTED_TEXT, false, window, cx);
            }
            return;
        };
        tracing::debug!(plugin = %offer.plugin_id, action = %offer.action.id, targets = offer.targets.len(), "starting an action");
        let timer = cx
            .background_executor()
            .timer(self.state.read(cx).command_timeout());
        let (give_up, given_up) = oneshot::channel();
        let wait = cx.spawn_in(window, async move |this, cx| {
            let answer = match select(Box::pin(answered(command, timer)), given_up).await {
                Either::Left((answer, _)) => answer,
                Either::Right(_) => None,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish(offer, answer, window, cx)
            });
        });
        self.waiting = Some(Waiting {
            give_up: Some(give_up),
            _wait: wait,
        });
        self.form_waits(true, cx);
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time or the
    /// connection dropped.
    fn finish(
        &mut self,
        offer: Offer,
        answer: Option<Result<ActionBatch, LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.waiting = None;
        self.form_waits(false, cx);
        match answer {
            None => {
                tracing::warn!("the daemon did not answer a start in time");
                // A form says it itself and keeps its button off for good.
                if !self.tell_form(START_SILENT_TEXT, true, cx) {
                    notify_failure(&offer, START_SILENT_TEXT, true, window, cx);
                }
            }
            Some(Err(error)) => {
                // The error's fixed kind: its text can quote a record or
                // hold an address.
                tracing::warn!(error = %error.logged(), "cannot start an action");
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                // A refused start keeps the form open with every value.
                if !self.tell_form(&text, false, cx) {
                    notify_failure(&offer, &text, false, window, cx);
                }
            }
            Some(Ok(batch)) => {
                // The form closes first.
                if self.form.take().is_some() {
                    window.close_dialog(cx);
                }
                self.started(offer, batch, window, cx)
            }
        }
        cx.notify();
    }

    /// A start's runs go into the model; a remote action's sheet opens, and
    /// a local action's start is said, each run that already ended badly
    /// in a notification of its own.
    fn started(
        &mut self,
        offer: Offer,
        batch: ActionBatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(batch = %batch.id, runs = batch.runs.len(), "a start was answered");
        let runs = batch.runs.clone();
        self.state.update(cx, |state, cx| {
            state.dispatch(Action::ActionRunsUpserted(runs), cx)
        });
        cx.emit(StarterEvent::Started);
        if is_remote(&offer.action) {
            // The sheet is the decision, also when every run failed its
            // first plan: it says why.
            let which = match batch.runs.as_slice() {
                [] => return,
                [run] => SheetRuns::One(run.id),
                _ => SheetRuns::Batch(batch.id),
            };
            run_sheet::open(self.state.clone(), which, window, cx);
            return;
        }
        let label = action_name(&offer.action);
        notify(
            NotificationType::Success,
            label.clone(),
            started_text(&label),
            false,
            window,
            cx,
        );
        for run in &batch.runs {
            if run.is_open() || run.state == RunState::Done {
                continue;
            }
            if let Some(told) = run_notice(run, NewsKind::Ended) {
                // What says to look first stays until it is closed. The
                // notice is the run's own, so a batch of failures shows each.
                let stays = handed_over_text(run).is_some();
                notify_run(run.id, told, stays, window, cx);
            }
        }
    }
}

/// An action's form: what the dialog draws. Its values are read from the
/// boxes at the press of its button and nowhere else.
struct ActionForm {
    state: Entity<ShellState>,
    offer: Offer,
    subtitle: SharedString,
    note: SharedString,
    submit_label: &'static str,
    input: Entity<InputForm>,
    /// What was said last: a refusal, or that no answer came.
    said: Option<SharedString>,
    /// No answer came: the button stays off, as the start may have gone
    /// through.
    silent: bool,
    /// A start waits for its answer.
    busy: bool,
    starter: WeakEntity<ActionStarter>,
}

impl ActionForm {
    /// What the button's press sends: the offer and the form's values; or
    /// nothing, when the form is waiting or not to be sent, or a problem is
    /// drawn under its field.
    fn collect(&mut self, cx: &mut Context<Self>) -> Option<(Offer, serde_json::Value)> {
        if self.busy || self.silent {
            return None;
        }
        match self.input.read(cx).values(cx) {
            Ok(values) => {
                self.said = None;
                cx.notify();
                Some((self.offer.clone(), values))
            }
            Err(problems) => {
                self.input
                    .update(cx, |input, cx| input.show_problems(problems, cx));
                None
            }
        }
    }
}

impl Render for ActionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.state.read(cx).shared_native_theme();
        let destructive = token_paint(native.as_deref(), "destructive", cx);
        let muted = cx.theme().muted_foreground;
        let submittable = !self.busy && !self.silent && self.input.read(cx).can_submit();
        let (form, starter) = (cx.entity().downgrade(), self.starter.clone());
        // Enter never submits: only a click, or Space once the focus is on it.
        let submit = without_enter(
            Button::new(ACTION_FORM_SUBMIT_ID)
                .label(self.submit_label)
                .primary()
                .disabled(!submittable)
                .on_click(move |_, window, cx| {
                    let taken = form.update(cx, |form, cx| form.collect(cx)).ok().flatten();
                    if let Some((offer, values)) = taken {
                        let _ = starter
                            .update(cx, |starter, cx| starter.start(offer, values, window, cx));
                    }
                }),
        );
        let (starter, id) = (self.starter.clone(), cx.entity_id());
        let cancel = Button::new(ACTION_FORM_CANCEL_ID)
            .label(FORM_CANCEL_LABEL)
            .outline()
            .on_click(move |_, window, cx| {
                let _ = starter.update(cx, |starter, _| starter.form_closed(id));
                window.close_dialog(cx);
            });
        v_flex()
            .id(ACTION_FORM_ID)
            .test_support()
            .w_full()
            .gap_3()
            .child(
                Label::new(self.subtitle.clone())
                    .id(ACTION_FORM_SUBTITLE_ID)
                    .text_color(muted),
            )
            .child(
                Label::new(self.note.clone())
                    .id(ACTION_FORM_NOTE_ID)
                    .text_sm()
                    .text_color(muted),
            )
            .child(self.input.clone())
            .children(self.said.clone().map(|said| {
                Label::new(said)
                    .id(ACTION_FORM_SAID_ID)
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

/// The notifications of a start replace each other rather than stack, and
/// are never a run's own ([`crate::views::changes`] and the sheet have
/// their own).
struct ActionNotice;

/// A start that failed: "Could not start <label>" over `text`; `stays` keeps
/// it until it is closed.
fn notify_failure(
    offer: &Offer,
    text: &str,
    stays: bool,
    window: &mut Window,
    cx: &mut Context<ActionStarter>,
) {
    notify(
        NotificationType::Error,
        start_failed_title(&action_name(&offer.action)),
        text.to_owned(),
        stays,
        window,
        cx,
    );
}

/// A notification of `kind`, `title` over `text`, a [`Label`] with id
/// [`ACTION_NOTICE_ID`] (readable by assistive technology and by tests).
fn notify(
    kind: NotificationType,
    title: String,
    text: String,
    stays: bool,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    notice(kind, Some(title), text, stays, window, cx);
}

/// A notification with `text` alone, in place of the start's: a selection
/// of more records than one action takes.
pub(crate) fn notify_text(
    kind: NotificationType,
    text: &str,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    notice(kind, None, text.to_owned(), false, window, cx);
}

fn notice(
    kind: NotificationType,
    title: Option<String>,
    text: String,
    stays: bool,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    let text: SharedString = text.into();
    window.push_notification(
        Notification::new()
            .id::<ActionNotice>()
            .with_type(kind)
            .when_some(title, |notification, title| {
                notification.title(SharedString::from(title))
            })
            .autohide(!stays)
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(ACTION_NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}
