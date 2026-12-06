//! Monitors and alerts for the tests, built by hand as the daemon serves
//! them. Every value is made up.

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_app::model::{Action, ShellModel};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertState, Compare, Monitor, MonitorKind, MonitorOrigin, MonitorState,
    MonitorTarget,
};

/// When alert 0 opened; alert `n` opened `n` minutes later.
pub const ALERT_TIME: &str = "2026-12-06T08:00:00Z";

fn alert_time() -> DateTime<Utc> {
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
