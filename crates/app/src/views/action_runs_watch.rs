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

use futures::future::join;
use gpui_kit::{Context, Entity, Subscription, Task};
use smithagents_client::ClientError;
use smithagents_core::action::{ActionRun, RunFilter};

use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::shell_state::ShellState;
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

/// A listing's answer: the runs, or why not; `None` when none came in time.
type Answer = Option<Result<Vec<ActionRun>, LinkError>>;

/// Reads the runs of the shell's model; made by the shell.
pub struct ActionRunsWatch {
    state: Entity<ShellState>,
    /// The two listings at connect.
    first: RunsRead,
    /// The older page asked for.
    older: RunsRead,
    /// Whether the model was connected when it last changed.
    connected: bool,
    first_task: Option<Task<()>>,
    older_task: Option<Task<()>>,
    _observe: Subscription,
}

impl ActionRunsWatch {
    /// Watches `state`'s model, and reads at once when it is connected.
    pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self {
        let connected = state.read(cx).model().connection() == Connection::Connected;
        let observe = cx.observe(&state, |this, _, cx| this.on_state_changed(cx));
        let mut watch = Self {
            state,
            first: RunsRead::Idle,
            older: RunsRead::Idle,
            connected,
            first_task: None,
            older_task: None,
            _observe: observe,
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
            let state = self.state.read(cx);
            if state.model().connection() != Connection::Connected {
                return;
            }
            let Some(commands) = state.tool_commands() else {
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
                state.command_timeout(),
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

    /// Reads the page of runs after the last one the model's listings
    /// reached. Does nothing while one is being read, when nothing older is
    /// left, with no such run, with no commands, or while not connected.
    pub(crate) fn read_older(&mut self, cx: &mut Context<Self>) {
        if self.older == RunsRead::Reading {
            return;
        }
        let (epoch, before, page, timeout) = {
            let state = self.state.read(cx);
            let model = state.model();
            if model.connection() != Connection::Connected {
                return;
            }
            let runs = model.action_runs();
            if runs.complete() {
                return;
            }
            let Some(before) = runs.older_before() else {
                return;
            };
            let Some(commands) = state.tool_commands() else {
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
                state.command_timeout(),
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

    /// Reads again when the connection comes back, and gives every reading
    /// up when it drops.
    fn on_state_changed(&mut self, cx: &mut Context<Self>) {
        let connected = self.state.read(cx).model().connection() == Connection::Connected;
        if connected == self.connected {
            return;
        }
        self.connected = connected;
        if connected {
            self.read_again(cx);
        } else {
            if self.first_task.is_some() || self.older_task.is_some() {
                tracing::debug!("the connection dropped while runs were being read");
            }
            self.first_task = None;
            self.older_task = None;
            self.first = RunsRead::Idle;
            self.older = RunsRead::Idle;
            cx.notify();
        }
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
                self.state.update(cx, |state, cx| {
                    state.dispatch(Action::ActionRunsLoaded { newest, awaiting }, cx)
                });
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
                self.state.update(cx, |state, cx| {
                    state.dispatch(Action::ActionRunsUnknown, cx)
                });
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
                self.state.update(cx, |state, cx| {
                    state.dispatch(Action::ActionRunsOlderLoaded { epoch, page }, cx)
                });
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
    match error {
        LinkError::Client(ClientError::Api { status, code, .. }) => {
            tracing::warn!(status, %code, "the daemon refused a listing of runs")
        }
        _ => tracing::warn!("a listing of runs could not be read: the link is not usable"),
    }
    shown_text(&command_error_text(error), MAX_SHOWN_MESSAGE_CHARS)
}
