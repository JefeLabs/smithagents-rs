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

use futures::channel::oneshot;
use futures::future::{select, Either};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{
    Context, Entity, EventEmitter, IntoElement as _, SharedString, Styled as _, Subscription, Task,
    Window,
};
use smithagents_client::ClientError;
use smithagents_core::action::{ActionBatch, RunState};

use crate::action_runs::NewsKind;
use crate::action_runs_vm::{handed_over_text, run_notice};
use crate::actions_vm::{
    action_name, in_progress_text, is_remote, local_question, local_question_title, open_runs,
    start_failed_title, start_request, started_text, Offer, RUN_LABEL, START_SILENT_TEXT,
};
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::sheet_vm::SheetRuns;
use crate::shell_state::ShellState;
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, NOT_CONNECTED_TEXT};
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
        if is_remote(&offer.action) {
            self.start(offer, window, cx);
        } else {
            self.ask_first(offer, window, cx);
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
        let starter = cx.entity().downgrade();
        question::ask(
            asked,
            move |window, cx| {
                let offer = offer.clone();
                let _ = starter.update(cx, |starter, cx| starter.start(offer, window, cx));
            },
            window,
            cx,
        );
    }

    /// Sends the start for `offer` and waits for its answer, at most the
    /// shell's command timeout, raced against the connection dropping.
    fn start(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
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
                    start_request(&offer, serde_json::json!({})),
                )
            });
        let Some(command) = command else {
            notify_failure(&offer, NOT_CONNECTED_TEXT, false, window, cx);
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
        match answer {
            None => {
                tracing::warn!("the daemon did not answer a start in time");
                notify_failure(&offer, START_SILENT_TEXT, true, window, cx);
            }
            Some(Err(error)) => {
                match &error {
                    // The status and the code only: the daemon's message can
                    // quote a record.
                    LinkError::Client(ClientError::Api { status, code, .. }) => {
                        tracing::warn!(status, %code, "the daemon refused a start")
                    }
                    other => tracing::warn!("cannot start an action: {other}"),
                }
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                notify_failure(&offer, &text, false, window, cx);
            }
            Some(Ok(batch)) => self.started(offer, batch, window, cx),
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
                let kind = if told.error {
                    NotificationType::Error
                } else {
                    NotificationType::Success
                };
                // What says to look first stays until it is closed.
                let stays = handed_over_text(run).is_some();
                notify(kind, told.title, told.text, stays, window, cx);
            }
        }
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
    let text: SharedString = text.into();
    window.push_notification(
        Notification::new()
            .id::<ActionNotice>()
            .with_type(kind)
            .title(SharedString::from(title))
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
