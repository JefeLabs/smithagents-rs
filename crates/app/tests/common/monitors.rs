//! Monitors and alerts for the tests, built by hand as the daemon serves
//! them. Every value is made up.
//!
//! [`FakeMonitors`] stands in for the link's monitor commands: it records
//! each call and answers it when the test says so.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use chrono::{DateTime, TimeDelta, Utc};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::App;
use smithagents_app::link::{LinkError, MonitorCommands};
use smithagents_app::model::{Action, ShellModel};
use smithagents_app::notifier::{Notifier, OsNotice};
use smithagents_client::ClientError;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertState, Compare, Monitor, MonitorKind, MonitorOrigin, MonitorState,
    MonitorTarget, NewMonitor,
};

/// When alert 0 opened; alert `n` opened `n` minutes later.
pub const ALERT_TIME: &str = "2026-12-06T08:00:00Z";

pub fn alert_time() -> DateTime<Utc> {
    ALERT_TIME
        .parse()
        .unwrap_or_else(|e| panic!("ALERT_TIME is a time: {e}"))
}

/// A person's `each` monitor `id` over GitHub's `pulls`, enabled, `ok`, with no open alert.
pub fn monitor(id: &str) -> Monitor {
    Monitor {
        id: id.into(),
        origin: MonitorOrigin::User,
        label: format!("Monitor {id}"),
        target: MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "pulls".into(),
        },
        filter: serde_json::json!({"state": "open"}),
        kind: MonitorKind::Each,
        level: Some(AlertLevel::Warn),
        warn_at: None,
        alert_at: None,
        compare: Compare::AtLeast,
        hold_secs: None,
        renotify_secs: None,
        message: None,
        enabled: true,
        muted: false,
        muted_until: None,
        state: MonitorState::Ok,
        state_since: None,
        stale: false,
        open_alerts: 0,
        notes: vec![],
        evaluated_at: None,
    }
}

/// Alert `n`'s id: `00000000-0000-4000-a000-` and `n` as 12 digits.
pub fn alert_id(n: u32) -> AlertId {
    format!("00000000-0000-4000-a000-{n:012}")
        .parse()
        .unwrap_or_else(|e| panic!("an alert id: {e}"))
}

/// An open, not muted, `warn` alert of `monitor_id`, message `alert <n>`,
/// opened `n` minutes after [`ALERT_TIME`].
pub fn alert(n: u32, monitor_id: &str) -> Alert {
    Alert {
        id: alert_id(n),
        monitor_id: monitor_id.into(),
        level: AlertLevel::Warn,
        state: AlertState::Open,
        record: None,
        message: format!("alert {n}"),
        opened_at: alert_time() + TimeDelta::minutes(i64::from(n)),
        recovered_at: None,
        muted: false,
        muted_until: None,
        notified_at: None,
    }
}

/// `alert` recovered one second after it opened.
pub fn recovered(mut alert: Alert) -> Alert {
    alert.state = AlertState::Recovered;
    alert.recovered_at = Some(alert.opened_at + TimeDelta::seconds(1));
    alert
}

/// A model that applied `MonitorsLoaded` with these lists.
pub fn loaded_with(monitors: Vec<Monitor>, alerts: Vec<Alert>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::MonitorsLoaded {
        monitors,
        alerts,
        capped: false,
    });
    model
}

/// The daemon's event `seq` of `kind`.
pub fn event(seq: u64, kind: EventKind) -> Action {
    Action::Event(Event {
        seq,
        at: alert_time(),
        kind,
    })
}

/// One monitor command, as the Alerts entry sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum MonitorCall {
    Monitors,
    OpenAlerts {
        before: Option<AlertId>,
        limit: u32,
    },
    RecoveredAlerts {
        limit: u32,
    },
    Create(NewMonitor),
    Update {
        id: String,
        new: NewMonitor,
    },
    Delete(String),
    Enable {
        id: String,
        enabled: bool,
    },
    MuteMonitor {
        id: String,
        until: Option<DateTime<Utc>>,
    },
    UnmuteMonitor(String),
    MuteAlert {
        id: AlertId,
        until: Option<DateTime<Utc>>,
    },
    UnmuteAlert(AlertId),
}

/// The answers queued for each kind of call, the calls made and the calls
/// held back.
#[derive(Default)]
struct Inner {
    sent: RefCell<Vec<MonitorCall>>,
    monitors: RefCell<VecDeque<Result<Vec<Monitor>, LinkError>>>,
    open_alerts: RefCell<VecDeque<Result<Vec<Alert>, LinkError>>>,
    recovered: RefCell<VecDeque<Result<Vec<Alert>, LinkError>>>,
    monitor: RefCell<VecDeque<Result<Monitor, LinkError>>>,
    alert: RefCell<VecDeque<Result<Alert, LinkError>>>,
    delete: RefCell<VecDeque<Result<(), LinkError>>>,
    held: Cell<bool>,
    /// Each held call, as what answers it from its queue.
    pending: RefCell<Vec<Box<dyn FnOnce()>>>,
}

/// Which queue answers a call.
type Queue<T> = fn(&Inner) -> &RefCell<VecDeque<Result<T, LinkError>>>;

/// The next answer of `queue`, or the refusal of a call nobody answered.
fn next_answer<T>(inner: &Inner, queue: Queue<T>) -> Result<T, LinkError> {
    queue(inner)
        .borrow_mut()
        .pop_front()
        .unwrap_or_else(|| Err(FakeMonitors::api_error(500, "internal", "no answer queued")))
}

/// Records each call and answers it when the test says so (a queue of
/// answers for each kind of call). While the fake holds answers, a call
/// waits; [`release`](Self::release) lets every waiting call take its
/// queued answer.
#[derive(Default)]
pub struct FakeMonitors {
    inner: Rc<Inner>,
}

impl FakeMonitors {
    /// The daemon's refusal with this status, code and message (as
    /// `FakeTools::api_error`).
    pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }

    /// The answer of the next `monitors` call.
    pub fn answer_monitors(&self, result: Result<Vec<Monitor>, LinkError>) {
        self.inner.monitors.borrow_mut().push_back(result);
    }

    /// The answer of the next open alerts call: one for each page, in order.
    pub fn answer_open_alerts(&self, result: Result<Vec<Alert>, LinkError>) {
        self.inner.open_alerts.borrow_mut().push_back(result);
    }

    /// The answer of the next recovered alerts call.
    pub fn answer_recovered(&self, result: Result<Vec<Alert>, LinkError>) {
        self.inner.recovered.borrow_mut().push_back(result);
    }

    /// The answer of the next create, update, enable, mute or unmute of a
    /// monitor.
    pub fn answer_monitor(&self, result: Result<Monitor, LinkError>) {
        self.inner.monitor.borrow_mut().push_back(result);
    }

    /// The answer of the next mute or unmute of an alert.
    pub fn answer_alert(&self, result: Result<Alert, LinkError>) {
        self.inner.alert.borrow_mut().push_back(result);
    }

    /// The answer of the next delete.
    pub fn answer_delete(&self, result: Result<(), LinkError>) {
        self.inner.delete.borrow_mut().push_back(result);
    }

    /// From now on a call is held until [`release`](Self::release): it never
    /// completes by itself, so a test of a timeout advances the executor's
    /// clock.
    pub fn hold_answers(&self) {
        self.inner.held.set(true);
    }

    /// Ends the hold: each call held so far takes its answer from its queue,
    /// in the order the calls were made.
    pub fn release(&self) {
        self.inner.held.set(false);
        let waiting = std::mem::take(&mut *self.inner.pending.borrow_mut());
        for answer in waiting {
            answer();
        }
    }

    /// The calls made so far, in order.
    pub fn sent(&self) -> Vec<MonitorCall> {
        self.inner.sent.borrow().clone()
    }

    /// Records `call`, then answers it from `queue` at once, or when the
    /// fake is released if it holds answers.
    fn reply<T: 'static>(
        &self,
        call: MonitorCall,
        queue: Queue<T>,
    ) -> LocalBoxFuture<'static, Result<T, LinkError>> {
        self.inner.sent.borrow_mut().push(call);
        if !self.inner.held.get() {
            let answer = next_answer(&self.inner, queue);
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        self.inner.pending.borrow_mut().push(Box::new(move || {
            let _ = tx.send(next_answer(&inner, queue));
        }));
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }
}

impl MonitorCommands for FakeMonitors {
    fn monitors(&self) -> LocalBoxFuture<'static, Result<Vec<Monitor>, LinkError>> {
        self.reply(MonitorCall::Monitors, |i| &i.monitors)
    }

    fn open_alerts(
        &self,
        before: Option<AlertId>,
        limit: u32,
    ) -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>> {
        self.reply(MonitorCall::OpenAlerts { before, limit }, |i| {
            &i.open_alerts
        })
    }

    fn recovered_alerts(
        &self,
        limit: u32,
    ) -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>> {
        self.reply(MonitorCall::RecoveredAlerts { limit }, |i| &i.recovered)
    }

    fn create_monitor(
        &self,
        new: NewMonitor,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.reply(MonitorCall::Create(new), |i| &i.monitor)
    }

    fn update_monitor(
        &self,
        id: String,
        new: NewMonitor,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.reply(MonitorCall::Update { id, new }, |i| &i.monitor)
    }

    fn delete_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.reply(MonitorCall::Delete(id), |i| &i.delete)
    }

    fn set_monitor_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.reply(MonitorCall::Enable { id, enabled }, |i| &i.monitor)
    }

    fn mute_monitor(
        &self,
        id: String,
        until: Option<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.reply(MonitorCall::MuteMonitor { id, until }, |i| &i.monitor)
    }

    fn unmute_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<Monitor, LinkError>> {
        self.reply(MonitorCall::UnmuteMonitor(id), |i| &i.monitor)
    }

    fn mute_alert(
        &self,
        id: AlertId,
        until: Option<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<Alert, LinkError>> {
        self.reply(MonitorCall::MuteAlert { id, until }, |i| &i.alert)
    }

    fn unmute_alert(&self, id: AlertId) -> LocalBoxFuture<'static, Result<Alert, LinkError>> {
        self.reply(MonitorCall::UnmuteAlert(id), |i| &i.alert)
    }
}

/// Records every notification the shell asks the operating system for, and
/// shows none.
#[derive(Default)]
pub struct FakeNotifier {
    posted: RefCell<Vec<OsNotice>>,
}

impl FakeNotifier {
    /// What was asked for so far, in order.
    pub fn posted(&self) -> Vec<OsNotice> {
        self.posted.borrow().clone()
    }
}

impl Notifier for FakeNotifier {
    fn notify(&self, notice: OsNotice, _cx: &mut App) {
        self.posted.borrow_mut().push(notice);
    }
}
