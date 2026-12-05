//! The watch that reads the runs of plugins' actions for the shell's model.
//!
//! When the model's connection becomes `Connected` (and when the watch is
//! made while it already is), the watch sends two listings at once through
//! the shell's tool commands, each given up after the command timeout: the
//! runs that await a decision, then the newest 200. Both answered, the model
//! is given them (`Action::ActionRunsLoaded`); either refused or silent, the
//! model drops what it holds (`Action::ActionRunsUnknown`) and the watch says
//! why, so the reads never fail a connect. When the connection drops, the
//! reads in flight are given up and the watch is idle again; what the model
//! holds stays until the next connect reads it again.
//!
//! An older page ([`ActionRunsWatch::read_older`]) is asked for with the
//! model's epoch at the moment it is sent, and given back with it: the
//! model applies the page only while no listing was read since. The watch
//! is not "reading" an older page any more once the answer came back,
//! whether or not the model kept it.
//!
//! The app's log holds counts and a refusal's status and code, and nothing
//! of a run.

use std::collections::HashMap;

use futures::future::join;
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{
    Context, ElementId, IntoElement as _, SharedString, Styled as _, Subscription, Task, Window,
};
use smithagents_core::action::{ActionRun, RunFilter, RunState};
use smithagents_core::ids::{ActionBatchId, ActionRunId};

use crate::action_runs::NewsKind;
use crate::action_runs_vm::{
    action_label, handed_over_text, more_done_text, more_done_title, notice, RunNotice,
    MAX_DONE_NOTICES,
};
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT};
use crate::views::answered;

/// How many runs each of the two listings at connect asks for.
const FIRST_PAGE: u32 = 200;
/// How many runs an older page asks for.
const OLDER_PAGE: u32 = 50;

/// Where one reading of the runs stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunsRead {
    /// None is in flight, and the last one did not fail (or the connection
    /// dropped since).
    Idle,
    Reading,
    /// The last one was refused or got no answer; the reason as a person
    /// reads it.
    Failed(String),
}

/// Marks the notification of one run's ending or plan change, keyed by the
/// run: a later notice of the run replaces an earlier one, and no start's or
/// sheet's notice replaces it.
struct RunNoticeKey;

/// Marks the one notification that counts a batch's `done` runs past
/// [`MAX_DONE_NOTICES`], keyed by the batch.
struct MoreDoneKey;

/// The text of a run's notification, a `Label`.
pub fn run_notice_id(run: ActionRunId) -> ElementId {
    ElementId::Name(format!("run-notice-{run}").into())
}

/// The text of a batch's count notification, a `Label`.
pub fn more_done_id(batch: ActionBatchId) -> ElementId {
    ElementId::Name(format!("run-notice-more-{batch}").into())
}

/// A notification of one run, keyed by the run as the watch's own are: a
/// later notice of the run replaces it and no other run's does. A start
/// that answered with a run already ended uses it.
pub(crate) fn notify_run(
    run: ActionRunId,
    told: RunNotice,
    stays: bool,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    Push::Run {
        run,
        title: told.title,
        text: told.text,
        error: told.error,
        stays,
    }
    .send(window, cx);
}

/// A listing's answer: the runs, or why not; `None` when none came in time.
type Answer = Option<Result<Vec<ActionRun>, LinkError>>;

/// Reads the runs of the shell's model; made by the shell.
pub struct ActionRunsWatch {
    services: ShellServices,
    /// The two listings at connect.
    first: RunsRead,
    /// The older page asked for.
    older: RunsRead,
    /// The serial of the last news told; 0 at first.
    told: u64,
    /// How many `done` runs of each batch were told.
    done_told: HashMap<ActionBatchId, usize>,
    first_task: Option<Task<()>>,
    older_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ActionRunsWatch {
    /// Watches `services.connection`, and reads at once when it is connected.
    pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let subscriptions = vec![cx.subscribe(
            &services.connection,
            |this, _, event: &ConnectionEvent, cx| match event {
                ConnectionEvent::Connected => this.read_again(cx),
                ConnectionEvent::Dropped => this.on_connection_dropped(cx),
            },
        )];
        let mut watch = Self {
            services,
            first: RunsRead::Idle,
            older: RunsRead::Idle,
            told: 0,
            done_told: HashMap::new(),
            first_task: None,
            older_task: None,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.read_again(cx);
        }
        watch
    }

    /// The two listings at connect.
    pub(crate) fn first(&self) -> &RunsRead {
        &self.first
    }

    /// The older page asked for.
    pub(crate) fn older(&self) -> &RunsRead {
        &self.older
    }

    /// Reads at connect, and again after a connect that failed. Sends
    /// nothing with no commands, while not connected, or while a reading is
    /// in flight.
    pub(crate) fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.first == RunsRead::Reading {
            return;
        }
        let (awaiting, newest, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            let Some(commands) = conn.tool_commands() else {
                return;
            };
            (
                commands.action_runs(RunFilter {
                    approved: Some(false),
                    limit: Some(FIRST_PAGE),
                    ..RunFilter::default()
                }),
                commands.action_runs(RunFilter {
                    limit: Some(FIRST_PAGE),
                    ..RunFilter::default()
                }),
                conn.command_timeout(),
            )
        };
        let (awaiting_timer, newest_timer) = {
            let executor = cx.background_executor();
            (executor.timer(timeout), executor.timer(timeout))
        };
        tracing::debug!("reading the runs of plugin actions");
        self.first = RunsRead::Reading;
        self.first_task = Some(cx.spawn(async move |this, cx| {
            let (awaiting, newest) = join(
                answered(awaiting, awaiting_timer),
                answered(newest, newest_timer),
            )
            .await;
            let _ = this.update(cx, |this, cx| this.first_answered(awaiting, newest, cx));
        }));
        cx.notify();
    }

    /// Pushes the notifications of the model's news it has not told yet,
    /// each once, in order. Nothing is told while the model does not know
    /// its runs: that news waits. A run that ended well is told on its own
    /// only for the first [`MAX_DONE_NOTICES`] of its batch; the rest are one
    /// count. A notice that says to look first stays until it is closed.
    pub(crate) fn tell_news(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (last_serial, pushes) = {
            let plugins_state = self.services.plugins.read(cx);
            let runs = plugins_state.action_runs();
            if !runs.known() {
                return;
            }
            // A batch of which the model holds no run any more is forgotten,
            // so the counts stay as many as the batches held.
            self.done_told
                .retain(|batch, _| !runs.batch(*batch).is_empty());
            let fresh: Vec<_> = runs
                .news()
                .iter()
                .filter(|news| news.serial > self.told)
                .copied()
                .collect();
            let Some(last) = fresh.last() else {
                return;
            };
            let mut pushes = Vec::new();
            for news in &fresh {
                let Some(shown) = notice(news, runs) else {
                    continue;
                };
                let Some(run) = runs.run(news.run) else {
                    continue;
                };
                tracing::debug!(run = %news.run, kind = ?news.kind, "a run's news is told");
                let ended_well = news.kind == NewsKind::Ended && run.state == RunState::Done;
                if ended_well {
                    let told = self.done_told.entry(run.batch_id).or_insert(0);
                    *told += 1;
                    if *told > MAX_DONE_NOTICES {
                        pushes.push(Push::More {
                            batch: run.batch_id,
                            label: action_label(run),
                            more: *told - MAX_DONE_NOTICES,
                        });
                        continue;
                    }
                }
                pushes.push(Push::Run {
                    run: news.run,
                    title: shown.title,
                    text: shown.text,
                    error: shown.error,
                    stays: handed_over_text(run).is_some(),
                });
            }
            (last.serial, pushes)
        };
        self.told = last_serial;
        for push in pushes {
            push.send(window, cx);
        }
    }

    /// Reads the page of runs after the last one the model's listings
    /// reached. Does nothing while one is being read, when nothing older is
    /// left, with no such run, with no commands, or while not connected.
    pub(crate) fn read_older(&mut self, cx: &mut Context<Self>) {
        if self.older == RunsRead::Reading {
            return;
        }
        let (epoch, before, page, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            let plugins_state = self.services.plugins.read(cx);
            let runs = plugins_state.action_runs();
            if runs.complete() {
                return;
            }
            let Some(before) = runs.older_before() else {
                return;
            };
            let Some(commands) = conn.tool_commands() else {
                return;
            };
            // The epoch is taken as the page is asked for.
            (
                runs.epoch(),
                before,
                commands.action_runs(RunFilter {
                    before: Some(before),
                    limit: Some(OLDER_PAGE),
                    ..RunFilter::default()
                }),
                conn.command_timeout(),
            )
        };
        let timer = cx.background_executor().timer(timeout);
        tracing::debug!(%before, "reading an older page of runs");
        self.older = RunsRead::Reading;
        self.older_task = Some(cx.spawn(async move |this, cx| {
            let answer = answered(page, timer).await;
            let _ = this.update(cx, |this, cx| this.older_answered(epoch, answer, cx));
        }));
        cx.notify();
    }

    /// Gives every reading up when the connection drops.
    fn on_connection_dropped(&mut self, cx: &mut Context<Self>) {
        if self.first_task.is_some() || self.older_task.is_some() {
            tracing::debug!("the connection dropped while runs were being read");
        }
        self.first_task = None;
        self.older_task = None;
        self.first = RunsRead::Idle;
        self.older = RunsRead::Idle;
        cx.notify();
    }

    /// Both listings are over: loads the runs, or drops them and says why.
    fn first_answered(&mut self, awaiting: Answer, newest: Answer, cx: &mut Context<Self>) {
        self.first_task = None;
        match (awaiting, newest) {
            (Some(Ok(awaiting)), Some(Ok(newest))) => {
                tracing::debug!(
                    newest = newest.len(),
                    awaiting = awaiting.len(),
                    "the runs of plugin actions were read"
                );
                self.first = RunsRead::Idle;
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::ActionRunsLoaded { newest, awaiting },
                    cx,
                );
            }
            (awaiting, newest) => {
                let reason = [awaiting, newest]
                    .into_iter()
                    .find_map(|answer| match answer {
                        Some(Err(error)) => Some(reason_text(&error)),
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        tracing::warn!("the daemon did not answer a listing of runs in time");
                        DAEMON_SILENT_TEXT.to_owned()
                    });
                self.first = RunsRead::Failed(reason);
                ShellDispatcher::dispatch(&self.services, Action::ActionRunsUnknown, cx);
            }
        }
        cx.notify();
    }

    /// The older page is back: gives it to the model with the epoch it was
    /// asked for under, which keeps it or not. Reading is over either way.
    fn older_answered(&mut self, epoch: u64, answer: Answer, cx: &mut Context<Self>) {
        self.older_task = None;
        match answer {
            Some(Ok(page)) => {
                tracing::debug!(count = page.len(), "an older page of runs was read");
                self.older = RunsRead::Idle;
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::ActionRunsOlderLoaded { epoch, page },
                    cx,
                );
            }
            Some(Err(error)) => self.older = RunsRead::Failed(reason_text(&error)),
            None => {
                tracing::warn!("the daemon did not answer a listing of older runs in time");
                self.older = RunsRead::Failed(DAEMON_SILENT_TEXT.to_owned());
            }
        }
        cx.notify();
    }
}

/// A refusal as a person reads it, logged by its status and code only: the
/// daemon's message can quote what a run is about.
fn reason_text(error: &LinkError) -> String {
    tracing::warn!(error = %error.logged(), "a listing of runs could not be read");
    shown_text(&command_error_text(error), MAX_SHOWN_MESSAGE_CHARS)
}

/// One notification the watch has decided on.
enum Push {
    /// A run's own, keyed by the run.
    Run {
        run: ActionRunId,
        title: String,
        text: String,
        error: bool,
        /// It says to look first: it stays until it is closed.
        stays: bool,
    },
    /// The count of a batch's `done` runs past [`MAX_DONE_NOTICES`], keyed
    /// by the batch.
    More {
        batch: ActionBatchId,
        label: String,
        more: usize,
    },
}

impl Push {
    fn send(self, window: &mut Window, cx: &mut gpui_kit::App) {
        let (notification, label_id, title, text, kind, stays) = match self {
            Push::Run {
                run,
                title,
                text,
                error,
                stays,
            } => (
                Notification::new().id1::<RunNoticeKey>(run_notice_id(run)),
                run_notice_id(run),
                title,
                text,
                if error {
                    NotificationType::Error
                } else {
                    NotificationType::Success
                },
                stays,
            ),
            Push::More { batch, label, more } => (
                Notification::new().id1::<MoreDoneKey>(more_done_id(batch)),
                more_done_id(batch),
                more_done_title(&label),
                more_done_text(more),
                NotificationType::Success,
                false,
            ),
        };
        let text: SharedString = text.into();
        window.push_notification(
            notification
                .with_type(kind)
                .title(SharedString::from(title))
                .autohide(!stays)
                .content(move |_, _, cx| {
                    Label::new(text.clone())
                        .id(label_id.clone())
                        .text_sm()
                        .text_color(cx.theme().popover_foreground)
                        .into_any_element()
                }),
            cx,
        );
    }
}
