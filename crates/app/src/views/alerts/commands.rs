//! What the Alerts entry's buttons send: a mute or an unmute of an alert or a
//! monitor, a monitor turned on or off, a monitor deleted (after a question),
//! and the read of the recovered history.
//!
//! One command at a time for a row and a kind of change ([`RowKey`], a
//! [`CommandMap`]): the button is disabled while its command is out, so no
//! press sends twice. The answer is given to the model as the action it is
//! ([`Action::MonitorUpserted`], [`Action::AlertUpserted`],
//! [`Action::MonitorRemoved`]); the daemon's event for the same change and
//! the model's re-read settle the rest. A refusal is kept for the row as the
//! daemon gave it; no answer in time, or a connection that dropped (the
//! change may or may not have been made), says [`CHANGE_SILENT_TEXT`].
//!
//! The recovered history is read when asked for and kept here, in the view,
//! never in the model: nothing recovered is told.
//!
//! The app's log holds the kind of change, an id (a monitor's or an alert's)
//! and a refusal's status and code: never a label, a message or the daemon's
//! sentence.

use chrono::{DateTime, Utc};
use futures::future::LocalBoxFuture;
use gpui_kit::{App, Context, Window};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, Monitor};

use super::{
    AlertsView, ALERTS_DELETE_CANCEL_ID, ALERTS_DELETE_CONFIRM_ID, ALERTS_DELETE_TEXT_ID,
    ALERTS_DELETE_TITLE_ID,
};
use crate::alerts_vm::{
    delete_body, MuteFor, CHANGE_SILENT_TEXT, DELETE_CONFIRM_LABEL, DELETE_TITLE,
};
use crate::link::{LinkError, MonitorCommands};
use crate::model::{Action, Connection};
use crate::shell_state::ShellDispatcher;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::CommandOutcome;
use crate::views::question::{self, Question};

/// How many recovered alerts one read asks for.
pub(super) const RECOVERED_LIMIT: u32 = 100;

/// A row of one of the two lists.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Row {
    Alert(AlertId),
    Monitor(String),
}

impl Row {
    /// The row's monitor or alert id, for the log.
    fn id(&self) -> String {
        match self {
            Row::Alert(id) => id.to_string(),
            Row::Monitor(id) => id.clone(),
        }
    }
}

/// A kind of change a row's buttons make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Change {
    /// A mute, and the unmute that ends it.
    Mute,
    /// A monitor turned on or off.
    Enable,
    Delete,
}

impl Change {
    fn logged(self) -> &'static str {
        match self {
            Change::Mute => "mute",
            Change::Enable => "enable",
            Change::Delete => "delete",
        }
    }
}

/// What at most one command at a time is out for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct RowKey {
    pub(super) row: Row,
    pub(super) change: Change,
}

impl RowKey {
    pub(super) fn new(row: Row, change: Change) -> Self {
        Self { row, change }
    }
}

/// One change a button asks for.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Request {
    MuteAlert(AlertId, Option<DateTime<Utc>>),
    UnmuteAlert(AlertId),
    MuteMonitor(String, Option<DateTime<Utc>>),
    UnmuteMonitor(String),
    Enable(String, bool),
    Delete(String),
}

impl Request {
    fn key(&self) -> RowKey {
        match self {
            Request::MuteAlert(id, _) | Request::UnmuteAlert(id) => {
                RowKey::new(Row::Alert(*id), Change::Mute)
            }
            Request::MuteMonitor(id, _) | Request::UnmuteMonitor(id) => {
                RowKey::new(Row::Monitor(id.clone()), Change::Mute)
            }
            Request::Enable(id, _) => RowKey::new(Row::Monitor(id.clone()), Change::Enable),
            Request::Delete(id) => RowKey::new(Row::Monitor(id.clone()), Change::Delete),
        }
    }
}

/// A command on its way, by what its answer is.
enum Sent {
    Monitor(LocalBoxFuture<'static, Result<Monitor, LinkError>>),
    Alert(LocalBoxFuture<'static, Result<Alert, LinkError>>),
    Removed(String, LocalBoxFuture<'static, Result<(), LinkError>>),
}

fn send(commands: &dyn MonitorCommands, request: Request) -> Sent {
    match request {
        Request::MuteAlert(id, until) => Sent::Alert(commands.mute_alert(id, until)),
        Request::UnmuteAlert(id) => Sent::Alert(commands.unmute_alert(id)),
        Request::MuteMonitor(id, until) => Sent::Monitor(commands.mute_monitor(id, until)),
        Request::UnmuteMonitor(id) => Sent::Monitor(commands.unmute_monitor(id)),
        Request::Enable(id, enabled) => Sent::Monitor(commands.set_monitor_enabled(id, enabled)),
        Request::Delete(id) => Sent::Removed(id.clone(), commands.delete_monitor(id)),
    }
}

/// Where the recovered history stands.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Recovered {
    /// Not asked for.
    Hidden,
    Loading,
    /// The newest recovered alerts, newest first.
    Shown(Vec<Alert>),
    /// Why they could not be read, as a person reads it.
    Failed(String),
}

/// A refusal or a silence as one clean line for a row.
fn shown_failure(text: &str) -> String {
    shown_text(text, MAX_SHOWN_MESSAGE_CHARS)
}

impl AlertsView {
    /// Whether a command of `key` is out.
    pub(super) fn busy(&self, key: &RowKey) -> bool {
        self.changing.contains_key(key)
    }

    /// Why the last change of `row` did not go through, when it did not.
    pub(super) fn failure(&self, row: &Row) -> Option<String> {
        self.failures.get(row).cloned()
    }

    /// Drops the failure of every row the model no longer holds, so a monitor
    /// made again under the same id never shows an old failure. Nothing is
    /// dropped while the model does not know its lists: a row not listed then
    /// is not a row that is gone.
    pub(super) fn prune_failures(&mut self, cx: &App) {
        let model = self.services.plugins.read(cx).monitors();
        if !model.known() {
            return;
        }
        self.failures.retain(|row, _| match row {
            Row::Alert(id) => model.alerts().iter().any(|alert| alert.id == *id),
            Row::Monitor(id) => model.monitor(id).is_some(),
        });
    }

    /// Sends `request`, once for its row and kind of change while one is out.
    pub(super) fn request(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = request.key();
        if self.busy(&key) {
            tracing::debug!("a change of the same row is already out");
            return;
        }
        self.failures.remove(&key.row);
        // Nothing is sent while the link is down: the row says so.
        let conn = self.services.connection.read(cx);
        let sent = conn
            .monitor_commands()
            .filter(|_| conn.connection() == Connection::Connected)
            .map(|commands| send(commands, request));
        let Some(sent) = sent else {
            self.failures.insert(key.row, NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        match sent {
            Sent::Monitor(future) => self.run(key, future, Action::MonitorUpserted, window, cx),
            Sent::Alert(future) => self.run(key, future, Action::AlertUpserted, window, cx),
            Sent::Removed(id, future) => self.run(
                key,
                future,
                move |()| Action::MonitorRemoved(id),
                window,
                cx,
            ),
        }
    }

    /// Waits for `future` at most the shell's command timeout and gives what
    /// it answered to the model as `to_action` makes it.
    fn run<T: 'static>(
        &mut self,
        key: RowKey,
        future: LocalBoxFuture<'static, Result<T, LinkError>>,
        to_action: impl FnOnce(T) -> Action + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(change = key.change.logged(), id = %key.row.id(), "a change is sent");
        let timeout = self.services.connection.read(cx).command_timeout();
        self.changing.spawn_in(
            |this| &mut this.changing,
            key,
            timeout,
            future,
            window,
            cx,
            move |this, key, outcome, _, cx| this.finished(key, outcome, to_action, cx),
        );
    }

    fn finished<T>(
        &mut self,
        key: RowKey,
        outcome: CommandOutcome<T>,
        to_action: impl FnOnce(T) -> Action,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(value) => {
                self.failures.remove(&key.row);
                ShellDispatcher::dispatch(&self.services, to_action(value), cx);
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(
                    change = key.change.logged(),
                    id = %key.row.id(),
                    error = %error.logged(),
                    "a change was refused"
                );
                let text = shown_failure(&command_error_text(&error));
                self.failures.insert(key.row, text);
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(
                    change = key.change.logged(),
                    id = %key.row.id(),
                    "a change got no answer"
                );
                self.failures.insert(key.row, CHANGE_SILENT_TEXT.to_owned());
            }
        }
        cx.notify();
    }

    /// Mutes `row` for `choice`, counted from the shell's clock.
    pub(super) fn mute(
        &mut self,
        row: Row,
        choice: MuteFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.services.connection.read(cx).now().with_timezone(&Utc);
        let until = choice.until(now);
        let request = match row {
            Row::Alert(id) => Request::MuteAlert(id, until),
            Row::Monitor(id) => Request::MuteMonitor(id, until),
        };
        self.request(request, window, cx);
    }

    /// Ends the mute of `row`.
    pub(super) fn unmute(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let request = match row {
            Row::Alert(id) => Request::UnmuteAlert(id),
            Row::Monitor(id) => Request::UnmuteMonitor(id),
        };
        self.request(request, window, cx);
    }

    /// Asks before deleting monitor `id`: only a click, or Space, on `Delete`
    /// deletes; Enter means `Cancel`.
    pub(super) fn ask_delete(&self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = self.services.meta.read(cx).runtime_name().to_owned();
        let asked = Question {
            title_id: ALERTS_DELETE_TITLE_ID,
            title: DELETE_TITLE.into(),
            description_id: ALERTS_DELETE_TEXT_ID,
            description: delete_body(&runtime).into(),
            cancel_id: ALERTS_DELETE_CANCEL_ID,
            confirm_id: ALERTS_DELETE_CONFIRM_ID,
            confirm: DELETE_CONFIRM_LABEL.into(),
            confirm_ignores_enter: true,
        };
        let view = cx.entity().downgrade();
        question::ask(
            asked,
            move |window, cx| {
                let id = id.clone();
                let _ = view.update(cx, |this, cx| this.request(Request::Delete(id), window, cx));
            },
            window,
            cx,
        );
    }

    /// `Show recovered` reads the newest [`RECOVERED_LIMIT`] recovered alerts;
    /// `Hide recovered` drops them (and gives up a read still out).
    pub(super) fn toggle_recovered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recovered != Recovered::Hidden {
            self.recovered_read.cancel();
            self.recovered = Recovered::Hidden;
            cx.notify();
            return;
        }
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                // Nothing is sent while the link is down, as `request` does.
                conn.monitor_commands()
                    .filter(|_| conn.connection() == Connection::Connected)
                    .map(|commands| commands.recovered_alerts(RECOVERED_LIMIT)),
                conn.command_timeout(),
            )
        };
        let Some(future) = future else {
            self.recovered = Recovered::Failed(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!(limit = RECOVERED_LIMIT, "the recovered alerts are read");
        self.recovered = Recovered::Loading;
        self.recovered_read.spawn_in(
            |this| &mut this.recovered_read,
            (),
            timeout,
            future,
            window,
            cx,
            |this, (), outcome, _, cx| this.recovered_done(outcome, cx),
        );
    }

    fn recovered_done(&mut self, outcome: CommandOutcome<Vec<Alert>>, cx: &mut Context<Self>) {
        self.recovered = match outcome {
            CommandOutcome::Answered(alerts) => {
                tracing::debug!(count = alerts.len(), "the recovered alerts were read");
                Recovered::Shown(alerts)
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "the recovered alerts were refused");
                Recovered::Failed(shown_failure(&command_error_text(&error)))
            }
            CommandOutcome::TimedOut => {
                tracing::warn!("the recovered alerts got no answer");
                Recovered::Failed(DAEMON_SILENT_TEXT.to_owned())
            }
            CommandOutcome::Disconnected => Recovered::Failed(NOT_CONNECTED_TEXT.to_owned()),
        };
        cx.notify();
    }
}
