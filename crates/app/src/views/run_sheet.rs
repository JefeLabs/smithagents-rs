//! The approval sheet: the first screen that can approve a plugin action's
//! run, and the one rule it holds: nothing is approved that was not shown
//! exactly as it is sent.
//!
//! The sheet draws copies of its runs, taken when it opened
//! ([`Shown`]), and nothing swaps them but the person pressing `Show the new
//! plan`. Only a run's status, what it says, its history and its outcome's
//! link follow the run as the model holds it, so the sheet tells how a run
//! went; its plan and its digest are always the copy's. Approve sends what
//! [`Shown::decision`] says at the press, with the digest of the copy shown,
//! and never anything else; no other code path approves a run.
//!
//! Keys, once, here:
//!
//! - `Close` has the focus when the sheet opens, and only then. Enter, which
//!   the dialog layer turns into its `Confirm`, and Escape close the sheet
//!   and do nothing else.
//! - Approve and the cancel button act only on a click, or on Space once the
//!   person has moved the focus to them: each stops an Enter keystroke
//!   before the kit's button turns it into a click, so Enter on a focused
//!   Approve neither approves nor closes.
//!
//! A command waits at most the shell's command timeout, and is given up when
//! the connection drops. A refusal, or no answer, is said in the sheet and
//! the run is read again; when that read fails, or the answer to an approval
//! never came, the sheet is unsure of what the daemon holds and offers no
//! Approve until a newer copy of each run it was unsure of arrives. A sheet
//! that is closed while a command waits keeps the wait, and says the answer
//! in a notification of the window.
//!
//! The app's log holds a run's id, the kind of decision, a count and a
//! refusal's status and code, and nothing of what the run is about.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use chrono::{DateTime, FixedOffset, Utc};
use futures::channel::oneshot;
use futures::future::{select, Either, LocalBoxFuture};
use futures::FutureExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, AppContext as _, AsyncWindowContext, ClickEvent, Context,
    ElementId, Entity, FocusHandle, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_client::ClientError;
use smithagents_core::action::{ActionRun, RunFilter};
use smithagents_core::ids::ActionRunId;

use crate::action_runs::ActionRunsModel;
use crate::action_runs_vm::{record_text, said, RunStatus};
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::sheet_vm::{
    approve_label, cancel_label, digest_text, history_lines, note_text, on_text, outcome_link,
    plan_vm, sheet_title, Decision, PlanVm, SheetRuns, Shown, APPROVAL_SILENT_TEXT,
    CANCEL_SILENT_TEXT, CLOSE_LABEL, COMMAND_LABEL, DETAILS_LABEL, FOLDER_LABEL, GONE_TEXT,
    HIDDEN_COMMAND_TEXT, HIDDEN_REQUEST_TEXT, HISTORY_LABEL, PLAN_CHANGED_TEXT, SHOW_NEW_LABEL,
    SUMMARY_LABEL, UNSURE_TEXT,
};
use crate::shell_state::{
    ConnectionEvent, ConnectionState, PluginsState, ShellServices, ShellState,
};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::keys::without_enter;
use crate::views::{answered, pane_heading};

/// The sheet's frame, drawn while the sheet is open.
pub const RUN_SHEET_ID: &str = "run-sheet";
pub const RUN_SHEET_TITLE_ID: &str = "run-sheet-title";
/// [`on_text`].
pub const RUN_SHEET_ON_ID: &str = "run-sheet-on";
/// [`note_text`], or [`GONE_TEXT`] for a sheet with no copy. Never drawn
/// while the plan changed: it reads the old copy.
pub const RUN_SHEET_NOTE_ID: &str = "run-sheet-note";
/// [`PLAN_CHANGED_TEXT`].
pub const RUN_SHEET_CHANGED_ID: &str = "run-sheet-changed";
pub const RUN_SHEET_SHOW_NEW_ID: &str = "run-sheet-show-new";
/// A refusal's sentence, or what no answer says.
pub const RUN_SHEET_SAID_ID: &str = "run-sheet-said";
/// [`UNSURE_TEXT`].
pub const RUN_SHEET_UNSURE_ID: &str = "run-sheet-unsure";
/// [`NOT_CONNECTED_TEXT`], a line of its own.
pub const RUN_SHEET_OFFLINE_ID: &str = "run-sheet-offline";
/// The text of a notification, after the sheet closed.
pub const RUN_SHEET_NOTICE_ID: &str = "run-sheet-notice";
pub const RUN_SHEET_APPROVE_ID: &str = "run-sheet-approve";
pub const RUN_SHEET_CANCEL_RUN_ID: &str = "run-sheet-cancel-run";
pub const RUN_SHEET_CLOSE_ID: &str = "run-sheet-close";
const RUN_SHEET_SCROLL_ID: &str = "run-sheet-scroll";

/// How wide the sheet is.
const SHEET_WIDTH: f32 = 720.;

fn named(what: &str, run: ActionRunId) -> ElementId {
    ElementId::Name(format!("run-sheet-{what}-{run}").into())
}

/// One run's block: a group named `<record text>: <status text>`.
pub fn sheet_run_id(run: ActionRunId) -> ElementId {
    ElementId::Name(format!("run-sheet-run-{run}").into())
}

/// What the run says ([`said`]).
pub fn sheet_says_id(run: ActionRunId) -> ElementId {
    named("says", run)
}

pub fn sheet_digest_id(run: ActionRunId) -> ElementId {
    named("digest", run)
}

/// Request `n` (from 1) of the run's plan, a group named by its line.
pub fn sheet_request_id(run: ActionRunId, n: usize) -> ElementId {
    ElementId::Name(format!("run-sheet-request-{run}-{n}").into())
}

/// The text of request `n`'s body, in the mono font.
pub fn sheet_body_id(run: ActionRunId, n: usize) -> ElementId {
    ElementId::Name(format!("run-sheet-body-{run}-{n}").into())
}

/// A command plan, named `<program> <arg> <arg> …`.
pub fn sheet_command_id(run: ActionRunId) -> ElementId {
    named("command", run)
}

pub fn sheet_summary_id(run: ActionRunId) -> ElementId {
    named("summary", run)
}

/// Header `i` (from 0) of request `n`.
pub fn sheet_header_id(run: ActionRunId, n: usize, i: usize) -> ElementId {
    ElementId::Name(format!("run-sheet-header-{run}-{n}-{i}").into())
}

/// The credential request `n` names: the header and the keys of the secrets.
pub fn sheet_credential_id(run: ActionRunId, n: usize) -> ElementId {
    ElementId::Name(format!("run-sheet-credential-{run}-{n}").into())
}

/// What a cut body says of its whole size.
pub fn sheet_cut_id(run: ActionRunId, n: usize) -> ElementId {
    ElementId::Name(format!("run-sheet-cut-{run}-{n}").into())
}

/// What a request's, or with `n` 0 a command's, flag says.
pub fn sheet_hidden_id(run: ActionRunId, n: usize) -> ElementId {
    ElementId::Name(format!("run-sheet-hidden-{run}-{n}").into())
}

/// The history's lines, joined by a line break.
pub fn sheet_history_id(run: ActionRunId) -> ElementId {
    named("history", run)
}

/// The outcome's link, named by its address.
pub fn sheet_link_id(run: ActionRunId) -> ElementId {
    named("link", run)
}

/// What a command of the sheet is: the one in flight is a decision or a
/// cancel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Approve,
    Cancel,
}

/// A command's answer: the runs it gives, or why not; `None` when none came
/// in time or the connection dropped.
type Answer = Option<Result<Vec<ActionRun>, LinkError>>;

/// A wait for an answer.
type Wait = LocalBoxFuture<'static, Answer>;

/// The runs the sheet is unsure of: it does not know what the daemon holds
/// of them, and knows once the model holds a newer copy of each.
struct Doubt {
    /// Each run that was open when the doubt began, and when its copy in
    /// the model was last changed then.
    runs: Vec<(ActionRunId, DateTime<Utc>)>,
    /// The run could not be read again: [`UNSURE_TEXT`] is said.
    unread: bool,
}

/// What a run says of how it went, from the run as the model holds it now
/// (the copy when the model holds none).
struct Live {
    status: RunStatus,
    said: Option<String>,
    history: Vec<String>,
    link: Option<String>,
}

impl Live {
    fn of(run: &ActionRun, offset: FixedOffset) -> Live {
        Live {
            status: RunStatus::of(run),
            said: said(run),
            history: history_lines(run, offset),
            link: outcome_link(run),
        }
    }
}

/// Opens the sheet of `which` over the window, drawing copies of its runs as
/// the model holds them now.
pub fn open(services: ShellServices, which: SheetRuns, window: &mut Window, cx: &mut App) {
    let sheet = cx.new(|cx| RunSheet::new(services, which, cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        if first_build.replace(false) {
            let close = sheet.read(cx).close_focus.clone();
            close.focus(window, cx);
        }
        let closed = |sheet: &Entity<RunSheet>| {
            let sheet = sheet.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                sheet.update(cx, |sheet, _| sheet.open = false);
            }
        };
        let (on_ok, on_cancel, on_close) = (closed(&sheet), closed(&sheet), closed(&sheet));
        let content = sheet.clone();
        dialog
            .width(px(SHEET_WIDTH))
            .close_button(false)
            .on_ok(move |event, window, cx| {
                on_ok(event, window, cx);
                true
            })
            .on_cancel(move |event, window, cx| {
                on_cancel(event, window, cx);
                true
            })
            .on_close(on_close)
            .content(move |body, _, _| body.child(content.clone()))
    });
}

struct SheetNotice;

struct RunSheet {
    services: ShellServices,
    which: SheetRuns,
    shown: Shown,
    open: bool,
    said: Option<SharedString>,
    doubt: Option<Doubt>,
    busy: bool,
    scroll: ScrollHandle,
    close_focus: FocusHandle,
    link_focus: HashMap<ActionRunId, FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl RunSheet {
    fn new(services: ShellServices, which: SheetRuns, cx: &mut Context<Self>) -> Self {
        let shown = Shown::take(which, services.plugins.read(cx).action_runs());
        let subscriptions = vec![
            cx.observe(&services.plugins, |this, _, cx| this.on_plugins_changed(cx)),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
        ];
        let mut sheet = Self {
            services,
            which,
            shown,
            open: true,
            said: None,
            doubt: None,
            busy: false,
            scroll: ScrollHandle::new(),
            close_focus: cx.focus_handle(),
            link_focus: HashMap::new(),
            _subscriptions: subscriptions,
        };
        sheet.sync_link_focus(cx);
        sheet
    }

    fn runs<'a>(&self, cx: &'a App) -> &'a ActionRunsModel {
        self.services.plugins.read(cx).action_runs()
    }

    fn sync_link_focus(&mut self, cx: &mut Context<Self>) {
        let model = self.services.plugins.read(cx).action_runs();
        for copy in self.shown.runs() {
            let run = model.run(copy.id).unwrap_or(copy);
            if outcome_link(run).is_some() {
                self.link_focus
                    .entry(copy.id)
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
        }
        let shown_ids: Vec<ActionRunId> = self.shown.runs().iter().map(|copy| copy.id).collect();
        self.link_focus.retain(|id, _| shown_ids.contains(id));
    }

    fn on_plugins_changed(&mut self, cx: &mut Context<Self>) {
        if self.doubt.is_some() && !self.unsure(self.runs(cx)) {
            self.doubt = None;
        }
        self.sync_link_focus(cx);
        cx.notify();
    }

    /// The sheet cannot tell what the daemon holds of a run it was unsure of
    /// until the model holds a newer copy of it.
    fn unsure(&self, model: &ActionRunsModel) -> bool {
        self.doubt.as_ref().is_some_and(|doubt| {
            doubt
                .runs
                .iter()
                .any(|(id, at)| !model.run(*id).is_some_and(|held| held.updated_at > *at))
        })
    }

    /// Starts a doubt about the copies' open runs as the model holds them
    /// now, unless one is on; `unread` says the run could not be read again.
    fn start_doubt(&mut self, unread: bool, cx: &App) {
        match &mut self.doubt {
            Some(doubt) => doubt.unread |= unread,
            None => {
                let model = self.runs(cx);
                let runs = self
                    .shown
                    .runs()
                    .iter()
                    .filter_map(|copy| {
                        let held = model.run(copy.id)?;
                        held.is_open().then_some((copy.id, held.updated_at))
                    })
                    .collect();
                self.doubt = Some(Doubt { runs, unread });
            }
        }
    }

    /// What the sheet is of, for a log line or a notification's key: the id
    /// of the run or of the batch.
    fn key(&self) -> String {
        match self.which {
            SheetRuns::One(id) => id.to_string(),
            SheetRuns::Batch(id) => id.to_string(),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        window.close_dialog(cx);
    }

    /// Takes new copies of the runs, clears what was said and goes back to
    /// the top: the one thing that replaces the copies.
    fn show_new_plan(&mut self, cx: &mut Context<Self>) {
        self.shown = Shown::take(self.which, self.runs(cx));
        self.said = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.sync_link_focus(cx);
        cx.notify();
    }

    fn can_send(&self, cx: &App) -> bool {
        !self.busy && self.services.connection.read(cx).connection() == Connection::Connected
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) || self.unsure(self.runs(cx)) {
            return;
        }
        let Some(decision) = self.shown.decision(self.runs(cx)) else {
            tracing::debug!(sheet = %self.key(), "nothing is offered to approve");
            return;
        };
        let command = {
            let Some(commands) = self.services.connection.read(cx).tool_commands() else {
                return;
            };
            match decision {
                Decision::ApproveOne { id, plan_digest } => {
                    tracing::debug!(run = %id, kind = "approve_one", "approving a run");
                    commands
                        .approve_action_run(id, &plan_digest)
                        .map(|answer| answer.map(|run| vec![run]))
                        .boxed_local()
                }
                Decision::ApproveBatch { id, runs } => {
                    tracing::debug!(batch = %id, kind = "approve_batch", count = runs.len(), "approving a batch");
                    commands
                        .approve_action_batch(id, runs)
                        .map(|answer| answer.map(|batch| batch.runs))
                        .boxed_local()
                }
            }
        };
        self.send(Sent::Approve, command, window, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) || self.shown.cancellable(self.runs(cx)).is_empty() {
            return;
        }
        let command = {
            let Some(commands) = self.services.connection.read(cx).tool_commands() else {
                return;
            };
            match self.which {
                SheetRuns::One(id) => {
                    tracing::debug!(run = %id, "cancelling a run");
                    commands
                        .cancel_action_run(id)
                        .map(|answer| answer.map(|run| vec![run]))
                        .boxed_local()
                }
                SheetRuns::Batch(id) => {
                    tracing::debug!(batch = %id, "cancelling the runs of a batch not started");
                    commands
                        .cancel_action_batch(id)
                        .map(|answer| answer.map(|batch| batch.runs))
                        .boxed_local()
                }
            }
        };
        self.send(Sent::Cancel, command, window, cx);
    }

    fn wait(
        &self,
        command: LocalBoxFuture<'static, Result<Vec<ActionRun>, LinkError>>,
        cx: &App,
    ) -> Wait {
        let timer = cx
            .background_executor()
            .timer(self.services.connection.read(cx).command_timeout());
        Box::pin(answered(command, timer))
    }

    /// Sends `command` on the shell-owned [`ShellCommandHost`], capturing only
    /// weak handles + owned metadata so closing the sheet drops `RunSheet`
    /// immediately and switching Workspaces cancels the hosted task cleanly.
    fn send(
        &mut self,
        sent: Sent,
        command: LocalBoxFuture<'static, Result<Vec<ActionRun>, LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        let conn_entity = self.services.connection.clone();
        let timeout = conn_entity.read(cx).command_timeout();
        let wait = self.wait(command, cx);
        let weak_sheet = cx.weak_entity();
        let weak_plugins = self.services.plugins.downgrade();
        let weak_conn = conn_entity.downgrade();
        let weak_compat = conn_entity.read(cx).compat_weak();
        let which = self.which;
        let title = sheet_title(&self.shown);
        let key = self.key();

        self.services.command_host.clone().update(cx, |host, cx| {
            host.track(cx, |task_id, weak_host, host_cx| {
                let (disc_tx, disc_rx) = oneshot::channel();
                let mut disc_tx = Some(disc_tx);
                let conn_sub =
                    host_cx.subscribe(&conn_entity, move |_, _, ev: &ConnectionEvent, _| {
                        if matches!(ev, ConnectionEvent::Dropped) {
                            if let Some(tx) = disc_tx.take() {
                                tracing::warn!("the connection dropped while a run command waited");
                                let _ = tx.send(());
                            }
                        }
                    });
                let disconnected = disc_rx.shared();
                host_cx.spawn_in(window, async move |_, cx| {
                    let answer = match select(wait, disconnected.clone()).await {
                        Either::Left((ans, _)) => ans,
                        Either::Right(_) => None,
                    };
                    let read: Option<Wait> = if let Some(sheet) = weak_sheet.upgrade() {
                        sheet
                            .update_in(cx, |this, window, cx| {
                                this.finished(sent, answer, window, cx)
                            })
                            .ok()
                            .flatten()
                    } else {
                        finished_detached(
                            sent,
                            answer,
                            which,
                            &title,
                            &key,
                            timeout,
                            &weak_plugins,
                            &weak_conn,
                            weak_compat.as_ref(),
                            cx,
                        )
                    };
                    if let Some(read) = read {
                        let answer = match select(read, disconnected).await {
                            Either::Left((ans, _)) => ans,
                            Either::Right(_) => None,
                        };
                        if let Some(sheet) = weak_sheet.upgrade() {
                            let _ = sheet
                                .update_in(cx, |this, window, cx| this.reread(answer, window, cx));
                        } else {
                            reread_detached(
                                answer,
                                &title,
                                &key,
                                &weak_plugins,
                                weak_compat.as_ref(),
                                cx,
                            );
                        }
                    }
                    drop(conn_sub);
                    if let Some(sheet) = weak_sheet.upgrade() {
                        let _ = sheet.update(cx, |this, cx| {
                            this.busy = false;
                            cx.notify();
                        });
                    }
                    let _ = weak_host.update(cx, |host, _| host.complete(task_id));
                })
            });
        });
        cx.notify();
    }

    fn finished(
        &mut self,
        sent: Sent,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Wait> {
        match answer {
            Some(Ok(runs)) => {
                tracing::debug!(count = runs.len(), "the daemon answered a run command");
                self.said = None;
                self.put_in_model(runs, cx);
                cx.notify();
                return None;
            }
            Some(Err(error)) => {
                log_refusal(&error);
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                self.say(text, false, window, cx);
            }
            None => {
                tracing::warn!("the daemon did not answer a run command in time");
                let text = match sent {
                    Sent::Approve => APPROVAL_SILENT_TEXT,
                    Sent::Cancel => CANCEL_SILENT_TEXT,
                };
                self.start_doubt(false, cx);
                self.say(text.to_owned(), true, window, cx);
            }
        }
        if self.services.connection.read(cx).connection() != Connection::Connected {
            return None;
        }
        let command = {
            let commands = self.services.connection.read(cx).tool_commands();
            commands.map(|commands| match self.which {
                SheetRuns::One(id) => commands
                    .action_run(id)
                    .map(|answer| answer.map(|run| vec![run]))
                    .boxed_local(),
                SheetRuns::Batch(id) => commands
                    .action_runs(RunFilter {
                        batch: Some(id),
                        limit: Some(200),
                        ..RunFilter::default()
                    })
                    .boxed_local(),
            })
        };
        match command {
            Some(command) => Some(self.wait(command, cx)),
            None => {
                self.start_doubt(true, cx);
                None
            }
        }
    }

    fn reread(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        match answer {
            Some(Ok(runs)) => self.put_in_model(runs, cx),
            Some(Err(error)) => {
                log_refusal(&error);
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                self.start_doubt(true, cx);
                self.say_quietly(text, window, cx);
            }
            None => {
                tracing::warn!("the daemon did not answer a read of runs in time");
                self.start_doubt(true, cx);
                self.say_quietly(DAEMON_SILENT_TEXT.to_owned(), window, cx);
            }
        }
        cx.notify();
    }

    fn put_in_model(&self, runs: Vec<ActionRun>, cx: &mut Context<Self>) {
        dispatch_upserted(
            &self.services.plugins.downgrade(),
            self.services.connection.read(cx).compat_weak().as_ref(),
            runs,
            cx,
        );
    }

    /// Says `text` in the sheet, or in a notification once it is closed, so
    /// that the sentence is never lost; `stays` keeps that notification
    /// until it is closed.
    fn say(&mut self, text: String, stays: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.said = Some(text.into());
        } else {
            self.notify(text.into(), stays, window, cx);
        }
        cx.notify();
    }

    /// [`Self::say`] for a sentence that follows one already said. Once the
    /// sheet is closed it replaces that sentence's notification (the same
    /// key), so the last thing the owner can read is the latest, and it
    /// stays: the sheet is unsure of the run.
    fn say_quietly(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.say(text, true, window, cx);
    }

    fn notify(&self, text: SharedString, stays: bool, window: &mut Window, cx: &mut Context<Self>) {
        push_sheet_notice(
            &self.key(),
            &sheet_title(&self.shown),
            text,
            stays,
            window,
            cx,
        );
    }
}

fn push_sheet_notice(
    key: &str,
    title: &str,
    text: SharedString,
    stays: bool,
    window: &mut Window,
    cx: &mut App,
) {
    window.push_notification(
        Notification::new()
            .id1::<SheetNotice>(key.to_owned())
            .with_type(NotificationType::Error)
            .title(title.to_owned())
            .autohide(!stays)
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(RUN_SHEET_NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}

fn dispatch_upserted(
    plugins: &WeakEntity<PluginsState>,
    compat: Option<&WeakEntity<ShellState>>,
    runs: Vec<ActionRun>,
    cx: &mut App,
) {
    let copy = compat.is_some().then(|| runs.clone());
    let _ = plugins.update(cx, |p, cx| {
        if p.apply_action(Action::ActionRunsUpserted(runs)) {
            cx.notify();
        }
    });
    if let (Some(compat), Some(copy)) = (compat, copy) {
        let _ = compat.update(cx, |s, cx| {
            s.dispatch(Action::ActionRunsUpserted(copy), cx);
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn finished_detached(
    sent: Sent,
    answer: Answer,
    which: SheetRuns,
    title: &str,
    key: &str,
    timeout: std::time::Duration,
    plugins: &WeakEntity<PluginsState>,
    conn: &WeakEntity<ConnectionState>,
    compat: Option<&WeakEntity<ShellState>>,
    cx: &mut AsyncWindowContext,
) -> Option<Wait> {
    let mut should_reread = false;
    let _ = cx.update(|window, cx| {
        match answer {
            Some(Ok(runs)) => {
                tracing::debug!(count = runs.len(), "the daemon answered a run command");
                dispatch_upserted(plugins, compat, runs, cx);
                return;
            }
            Some(Err(error)) => {
                log_refusal(&error);
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                push_sheet_notice(key, title, text.into(), false, window, cx);
            }
            None => {
                tracing::warn!("the daemon did not answer a run command in time");
                let text = match sent {
                    Sent::Approve => APPROVAL_SILENT_TEXT,
                    Sent::Cancel => CANCEL_SILENT_TEXT,
                };
                push_sheet_notice(key, title, text.into(), true, window, cx);
            }
        }
        should_reread = conn
            .upgrade()
            .is_some_and(|c| c.read(cx).connection() == Connection::Connected);
    });
    if !should_reread {
        return None;
    }
    let command = cx
        .update(|_, cx| {
            let conn = conn.upgrade()?;
            let commands = conn.read(cx).tool_commands()?;
            Some(match which {
                SheetRuns::One(id) => commands
                    .action_run(id)
                    .map(|answer| answer.map(|run| vec![run]))
                    .boxed_local(),
                SheetRuns::Batch(id) => commands
                    .action_runs(RunFilter {
                        batch: Some(id),
                        limit: Some(200),
                        ..RunFilter::default()
                    })
                    .boxed_local(),
            })
        })
        .ok()
        .flatten()?;
    let timer = cx
        .update(|_, cx| cx.background_executor().timer(timeout))
        .ok()?;
    Some(Box::pin(answered(command, timer)))
}

fn reread_detached(
    answer: Answer,
    title: &str,
    key: &str,
    plugins: &WeakEntity<PluginsState>,
    compat: Option<&WeakEntity<ShellState>>,
    cx: &mut AsyncWindowContext,
) {
    let _ = cx.update(|window, cx| match answer {
        Some(Ok(runs)) => dispatch_upserted(plugins, compat, runs, cx),
        Some(Err(error)) => {
            log_refusal(&error);
            let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
            push_sheet_notice(key, title, text.into(), true, window, cx);
        }
        None => {
            tracing::warn!("the daemon did not answer a read of runs in time");
            push_sheet_notice(key, title, DAEMON_SILENT_TEXT.into(), true, window, cx);
        }
    });
}

/// A refusal is logged by its status and code only: the daemon's message can
/// quote what the run is about.
fn log_refusal(error: &LinkError) {
    match error {
        LinkError::Client(ClientError::Api { status, code, .. }) => {
            tracing::warn!(status, %code, "the daemon refused a run command")
        }
        _ => tracing::warn!("a run command could not be carried out: the link is not usable"),
    }
}

/// Whether `event` is a press a link opens on: a left or middle click, a
/// keyboard click, a tap that is not a long press.
fn opens_a_link(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => {
            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
        }
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

/// The colours one frame of the sheet paints with, all from the theme.
struct Paint {
    foreground: Hsla,
    muted_foreground: Hsla,
    border: Hsla,
    warn: Hsla,
}

/// A line of text, named `text` for assistive technology and for the tests.
fn line(id: ElementId, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Label)
        .test_support()
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .text_sm()
        .text_color(color)
        .child(text)
}

/// A caption over a part of a plan.
fn caption(text: &'static str, paint: &Paint) -> impl IntoElement {
    div()
        .w_full()
        .text_xs()
        .text_color(paint.muted_foreground)
        .child(text)
}

/// A text in the mono font, line breaks kept.
fn mono(id: ElementId, text: impl Into<SharedString>, paint: &Paint, cx: &App) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Label)
        .test_support()
        .aria_label(text.clone())
        .w_full()
        .min_w_0()
        .p_2()
        .rounded_sm()
        .border_1()
        .border_color(paint.border)
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .text_color(paint.foreground)
        .child(text)
}

/// The plan of `run`, drawn from its copy.
fn plan_elements(run: &ActionRun, vm: &PlanVm, paint: &Paint, cx: &App) -> Vec<AnyElement> {
    let id = run.id;
    let mut parts: Vec<AnyElement> = Vec::new();
    if let Some(summary) = &vm.summary {
        parts.push(caption(SUMMARY_LABEL, paint).into_any_element());
        parts
            .push(line(sheet_summary_id(id), summary.clone(), paint.foreground).into_any_element());
    }
    if !vm.details.is_empty() {
        parts.push(caption(DETAILS_LABEL, paint).into_any_element());
        parts.extend(vm.details.iter().map(|detail| {
            div()
                .w_full()
                .min_w_0()
                .text_sm()
                .text_color(paint.foreground)
                .child(SharedString::from(detail.clone()))
                .into_any_element()
        }));
    }
    for (at, request) in vm.requests.iter().enumerate() {
        let n = at + 1;
        let line_text = SharedString::from(request.line.clone());
        let mut block = v_flex()
            .id(sheet_request_id(id, n))
            .role(Role::Group)
            .test_support()
            .aria_label(line_text.clone())
            .w_full()
            .min_w_0()
            .gap_1()
            .p_2()
            .rounded_sm()
            .border_1()
            .border_color(paint.border)
            .child(caption_owned(request.heading.clone(), paint))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(paint.foreground)
                    .child(line_text),
            );
        for (i, header) in request.headers.iter().enumerate() {
            block = block.child(line(
                sheet_header_id(id, n, i),
                header.clone(),
                paint.foreground,
            ));
        }
        if let Some(credential) = &request.credential {
            block = block.child(line(
                sheet_credential_id(id, n),
                credential.clone(),
                paint.foreground,
            ));
        }
        if let Some(body) = &request.body {
            block = block
                .child(caption_owned(body.heading.clone(), paint))
                .child(mono(sheet_body_id(id, n), body.text.clone(), paint, cx));
            if let Some(cut) = &body.cut {
                block = block.child(line(sheet_cut_id(id, n), cut.clone(), paint.warn));
            }
        }
        if request.hidden {
            block = block.child(line(
                sheet_hidden_id(id, n),
                HIDDEN_REQUEST_TEXT,
                paint.warn,
            ));
        }
        parts.push(block.into_any_element());
    }
    if let Some(command) = &vm.command {
        let name = std::iter::once(command.program.as_str())
            .chain(command.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        let mut block = v_flex()
            .id(sheet_command_id(id))
            .role(Role::Group)
            .test_support()
            .aria_label(SharedString::from(name))
            .w_full()
            .min_w_0()
            .gap_1()
            .child(caption(COMMAND_LABEL, paint))
            .child(
                h_flex().w_full().min_w_0().flex_wrap().gap_1().children(
                    std::iter::once(&command.program)
                        .chain(command.args.iter())
                        .map(|part| argument(part, paint, cx)),
                ),
            )
            .child(caption(FOLDER_LABEL, paint))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_sm()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(paint.foreground)
                    .child(SharedString::from(command.cwd.clone())),
            );
        if command.hidden {
            block = block.child(line(
                sheet_hidden_id(id, 0),
                HIDDEN_COMMAND_TEXT,
                paint.warn,
            ));
        }
        parts.push(block.into_any_element());
    }
    parts
}

fn caption_owned(text: String, paint: &Paint) -> impl IntoElement {
    div()
        .w_full()
        .text_xs()
        .text_color(paint.muted_foreground)
        .child(SharedString::from(text))
}

/// One part of a command line, drawn apart from the others.
fn argument(text: &str, paint: &Paint, cx: &App) -> impl IntoElement {
    div()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(paint.border)
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .text_color(paint.foreground)
        .child(SharedString::from(text.to_owned()))
}

impl Render for RunSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (offset, runtime) = {
            let conn = self.services.connection.read(cx);
            let meta = self.services.meta.read(cx);
            (*conn.now().offset(), meta.runtime_name().to_owned())
        };
        let native = self.services.appearance.read(cx).shared_native_theme();
        let model = self.runs(cx);
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        let changed = self.shown.changed(model);
        let note = if changed {
            None
        } else {
            note_text(&self.shown, model)
        };
        let unsure = self.unsure(model);
        let unread = (unsure && self.doubt.as_ref().is_some_and(|doubt| doubt.unread))
            || self.shown.unheld(model);
        let approvals = self.shown.approvals(model).len();
        let approvable = self.shown.decision(model).is_some() && !unsure && connected && !self.busy;
        let cancellable = self.shown.cancellable(model).len();
        let live: Vec<Live> = self
            .shown
            .runs()
            .iter()
            .map(|copy| Live::of(model.run(copy.id).unwrap_or(copy), offset))
            .collect();
        let gone = self.shown.runs().is_empty();
        let paint = Paint {
            foreground: cx.theme().popover_foreground,
            muted_foreground: cx.theme().muted_foreground,
            border: cx.theme().border,
            warn: token_paint(native.as_deref(), "status-warn", cx),
        };
        let statuses: Vec<Hsla> = live
            .iter()
            .map(|live| token_paint(native.as_deref(), live.status.token(), cx))
            .collect();

        let mut blocks: Vec<AnyElement> = Vec::new();
        for ((copy, live), status_color) in self.shown.runs().iter().zip(&live).zip(&statuses) {
            let record = record_text(copy);
            let status = live.status.text();
            let name = SharedString::from(format!("{record}: {status}"));
            let mut block = v_flex()
                .id(sheet_run_id(copy.id))
                .role(Role::Group)
                .test_support()
                .aria_label(name)
                .w_full()
                .min_w_0()
                .gap_2()
                .pb_3()
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .justify_between()
                        .child(
                            div()
                                .min_w_0()
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(paint.foreground)
                                .child(SharedString::from(record)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(*status_color)
                                .child(SharedString::from(status)),
                        ),
                );
            if let Some(said) = &live.said {
                block = block.child(line(sheet_says_id(copy.id), said.clone(), paint.foreground));
            }
            // The outcome's page sits by what the run says, above its plan.
            if let (Some(address), Some(focus)) = (&live.link, self.link_focus.get(&copy.id)) {
                let address = SharedString::from(address.clone());
                let opens = address.clone();
                block = block.child(
                    div()
                        .id(sheet_link_id(copy.id))
                        .role(Role::Link)
                        .test_support()
                        .aria_label(address.clone())
                        .track_focus(focus)
                        .w_full()
                        .min_w_0()
                        .text_sm()
                        .underline()
                        .cursor_pointer()
                        .text_color(paint.foreground)
                        .on_click(move |event, _, cx| {
                            if opens_a_link(event) {
                                tracing::debug!("opening a run's link");
                                cx.open_url(&opens);
                            }
                        })
                        .child(address),
                );
            }
            if let Some(plan) = &copy.plan {
                let vm = plan_vm(plan);
                block = block.children(plan_elements(copy, &vm, &paint, cx));
            }
            if let Some(digest) = digest_text(copy) {
                block = block.child(line(
                    sheet_digest_id(copy.id),
                    digest,
                    paint.muted_foreground,
                ));
            }
            if !live.history.is_empty() {
                block = block.child(caption(HISTORY_LABEL, &paint)).child(line(
                    sheet_history_id(copy.id),
                    live.history.join("\n"),
                    paint.foreground,
                ));
            }
            blocks.push(block.into_any_element());
        }

        let max_height = window.viewport_size().height * 0.55;
        let close = Button::new(RUN_SHEET_CLOSE_ID)
            .label(CLOSE_LABEL)
            .outline()
            .track_focus(&self.close_focus)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let footer = if gone {
            h_flex().w_full().justify_end().child(close)
        } else {
            h_flex()
                .w_full()
                .gap_2()
                .justify_end()
                .child(close)
                .child(
                    without_enter(
                        Button::new(RUN_SHEET_CANCEL_RUN_ID)
                            .label(cancel_label(self.which, cancellable))
                            .outline()
                            .disabled(cancellable == 0 || !connected || self.busy),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                )
                .child(
                    without_enter(
                        Button::new(RUN_SHEET_APPROVE_ID)
                            .label(approve_label(approvals))
                            .primary()
                            .disabled(!approvable),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.approve(window, cx))),
                )
        };

        v_flex()
            .id(RUN_SHEET_ID)
            .test_support()
            .w_full()
            .min_w_0()
            .gap_2()
            .when(!gone, |sheet| {
                sheet
                    .child(
                        pane_heading(
                            RUN_SHEET_TITLE_ID,
                            sheet_title(&self.shown),
                            paint.foreground,
                        )
                        .w_full()
                        .min_w_0(),
                    )
                    .child(line(
                        ElementId::from(RUN_SHEET_ON_ID),
                        on_text(&runtime),
                        paint.muted_foreground,
                    ))
            })
            .when(changed, |sheet| {
                sheet.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(line(
                            ElementId::from(RUN_SHEET_CHANGED_ID),
                            PLAN_CHANGED_TEXT,
                            paint.warn,
                        )))
                        .child(
                            Button::new(RUN_SHEET_SHOW_NEW_ID)
                                .label(SHOW_NEW_LABEL)
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| this.show_new_plan(cx))),
                        ),
                )
            })
            .when_some(note, |sheet, note| {
                sheet.child(line(
                    ElementId::from(RUN_SHEET_NOTE_ID),
                    note,
                    paint.foreground,
                ))
            })
            .when(gone, |sheet| {
                sheet.child(line(
                    ElementId::from(RUN_SHEET_NOTE_ID),
                    GONE_TEXT,
                    paint.foreground,
                ))
            })
            .when(!connected, |sheet| {
                sheet.child(line(
                    ElementId::from(RUN_SHEET_OFFLINE_ID),
                    NOT_CONNECTED_TEXT,
                    paint.warn,
                ))
            })
            .when_some(self.said.clone(), |sheet, said| {
                sheet.child(line(ElementId::from(RUN_SHEET_SAID_ID), said, paint.warn))
            })
            .when(unread, |sheet| {
                sheet.child(line(
                    ElementId::from(RUN_SHEET_UNSURE_ID),
                    UNSURE_TEXT,
                    paint.warn,
                ))
            })
            .when(!gone, |sheet| {
                sheet.child(
                    v_flex()
                        .id(RUN_SHEET_SCROLL_ID)
                        .w_full()
                        .min_w_0()
                        .max_h(max_height)
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .gap_3()
                        .children(blocks),
                )
            })
            .child(footer)
    }
}
