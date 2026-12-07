//! What the shell's model holds of the monitors and the open alerts of the
//! daemon it is connected to, which is the shown runtime's: the lists read
//! at connect (and again after a `monitor_updated`), what a command's answer
//! says, and what the daemon's `alert_raised`, `alert_recovered` and
//! `monitor_updated` events say, with the news of the alerts raised live.
//! GPUI-free; the [`ShellModel`](crate::model::ShellModel) drives it.
//!
//! No list is kept from events alone: `monitor_updated` carries no alerts, a
//! delete is published as a turn off, and a turn off recovers its alerts
//! without an `alert_recovered`. So an event also asks for a re-read
//! ([`MonitorsModel::reread_wanted`]), and a read that began before an event
//! never undoes it: the copies an event changed since the read began are
//! kept over the answer's.
//!
//! Nothing here logs a label, a filter, a message or a note: ids and counts
//! only.

use std::collections::HashSet;

use smithagents_core::event::EventKind;
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, AlertState, Monitor};

/// The most open alerts one read holds; a longer list is cut and `capped()` says so.
pub const MAX_OPEN_ALERTS: usize = 1_000;
/// The most news kept; past it the oldest is dropped.
pub const MAX_NEWS: usize = 64;

/// A raised alert the shell has not yet told, with the copy the event carried.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertNews {
    pub serial: u64,
    pub alert: Alert,
}

/// The monitors and open alerts of one daemon, as the model has them.
#[derive(Debug, Clone, Default)]
pub struct MonitorsModel {
    monitors: Vec<Monitor>,
    /// Newest opened first.
    alerts: Vec<Alert>,
    known: bool,
    capped: bool,
    reread: bool,
    /// Alerts an event or a command changed since the last read began.
    touched_alerts: HashSet<AlertId>,
    /// Monitors an event or a command changed since the last read began.
    touched_monitors: HashSet<String>,
    /// Monitors a person deleted, until a load lacks them.
    removed: HashSet<String>,
    /// The last [`MAX_NEWS`], oldest first.
    news: Vec<AlertNews>,
    /// The serial of the last news made; kept when the lists are dropped.
    serial: u64,
}

impl MonitorsModel {
    /// A load was applied and no forget since: the lists are the daemon's, as of that read.
    pub fn known(&self) -> bool {
        self.known
    }

    /// In the daemon's order (a plugin's, then a person's); a monitor an event adds goes last.
    pub fn monitors(&self) -> &[Monitor] {
        &self.monitors
    }

    /// The monitor `id`, if the model holds it.
    pub fn monitor(&self, id: &str) -> Option<&Monitor> {
        self.monitors.iter().find(|monitor| monitor.id == id)
    }

    /// The open alerts, newest opened first.
    pub fn alerts(&self) -> &[Alert] {
        &self.alerts
    }

    /// The open alerts held of monitor `monitor_id`, in the order held.
    pub fn alerts_of(&self, monitor_id: &str) -> Vec<&Alert> {
        self.alerts
            .iter()
            .filter(|alert| alert.monitor_id == monitor_id)
            .collect()
    }

    /// The last read had more open alerts than [`MAX_OPEN_ALERTS`].
    pub fn capped(&self) -> bool {
        self.capped
    }

    /// An event says the lists may differ from the daemon's: read them again.
    pub fn reread_wanted(&self) -> bool {
        self.reread
    }

    /// The last [`MAX_NEWS`] live raised alerts, oldest first.
    pub fn news(&self) -> &[AlertNews] {
        &self.news
    }

    /// The newest serial given, held or dropped, so a burst past
    /// [`MAX_NEWS`] is still counted.
    pub fn last_serial(&self) -> u64 {
        self.serial
    }

    /// A read is starting: clears `reread_wanted` and what events touched.
    pub fn read_started(&mut self) {
        self.reread = false;
        self.touched_alerts.clear();
        self.touched_monitors.clear();
    }

    /// A person's command may have left the lists wrong: asks for a re-read.
    /// Returns true when it set `reread_wanted` (false when it was already set).
    pub fn mark_stale(&mut self) -> bool {
        !std::mem::replace(&mut self.reread, true)
    }

    /// The lists as a read answered them. A monitor or an alert an event
    /// changed since [`Self::read_started`] keeps the model's copy (or its
    /// absence) over the answer's; the rest is the answer's, in its order.
    /// Tells no news. Returns whether anything held changed.
    pub fn load(&mut self, monitors: Vec<Monitor>, mut alerts: Vec<Alert>, capped: bool) -> bool {
        let cut = alerts.len() > MAX_OPEN_ALERTS;
        alerts.truncate(MAX_OPEN_ALERTS);
        let capped = capped || cut;
        let merged_monitors = self.merge_monitors(monitors);
        let merged_alerts = self.merge_alerts(alerts);
        let changed = !self.known
            || self.monitors != merged_monitors
            || self.alerts != merged_alerts
            || self.capped != capped;
        self.monitors = merged_monitors;
        self.alerts = merged_alerts;
        self.capped = capped;
        self.known = true;
        self.touched_alerts.clear();
        self.touched_monitors.clear();
        tracing::debug!(
            monitors = self.monitors.len(),
            alerts = self.alerts.len(),
            capped,
            "monitors and alerts loaded"
        );
        changed
    }

    fn merge_monitors(&mut self, answer: Vec<Monitor>) -> Vec<Monitor> {
        let answered: HashSet<String> = answer.iter().map(|m| m.id.clone()).collect();
        let mut merged = Vec::with_capacity(answer.len());
        for monitor in answer {
            if self.touched_monitors.contains(&monitor.id) {
                // An event or a command changed it since the read began.
                if let Some(held) = self.monitor(&monitor.id) {
                    merged.push(held.clone());
                }
            } else {
                merged.push(monitor);
            }
        }
        // A monitor an event added while the read was out goes last.
        for held in &self.monitors {
            if self.touched_monitors.contains(&held.id) && !answered.contains(&held.id) {
                merged.push(held.clone());
            }
        }
        // A removed id stays only while a read begun before its delete lists it.
        let touched = &self.touched_monitors;
        self.removed
            .retain(|id| touched.contains(id) && answered.contains(id));
        merged
    }

    fn merge_alerts(&self, answer: Vec<Alert>) -> Vec<Alert> {
        let answered: HashSet<AlertId> = answer.iter().map(|a| a.id).collect();
        let mut merged = Vec::with_capacity(answer.len());
        for alert in answer {
            if self.touched_alerts.contains(&alert.id) {
                if let Some(held) = self.alerts.iter().find(|a| a.id == alert.id) {
                    merged.push(held.clone());
                }
            } else {
                merged.push(alert);
            }
        }
        for held in &self.alerts {
            if self.touched_alerts.contains(&held.id) && !answered.contains(&held.id) {
                insert_by_opened(&mut merged, held.clone());
            }
        }
        merged
    }

    /// Drops the lists, which may be of a daemon that has restarted since,
    /// and what was known of them: also what events touched since the last
    /// read began and the removed ids (a new daemon may reuse one). The news
    /// and its serial stay. Returns whether anything held changed.
    pub fn forget(&mut self) -> bool {
        let changed = self.known
            || self.capped
            || self.reread
            || !self.monitors.is_empty()
            || !self.alerts.is_empty();
        self.monitors.clear();
        self.alerts.clear();
        self.known = false;
        self.capped = false;
        self.reread = false;
        self.touched_alerts.clear();
        self.touched_monitors.clear();
        self.removed.clear();
        changed
    }

    /// A monitor as a command's answer has it. Does not ask for a re-read
    /// (the event the daemon publishes for the same change does). Returns
    /// whether anything held changed.
    pub fn upsert_monitor(&mut self, monitor: Monitor) -> bool {
        if self.removed.contains(&monitor.id) {
            // A new monitor may reuse a deleted id: ask for a read to tell.
            self.reread = true;
            return false;
        }
        self.touched_monitors.insert(monitor.id.clone());
        self.put_monitor(monitor)
    }

    /// A monitor a delete's answer says is gone; its open alerts go with it,
    /// and a late `monitor_updated` for it (a delete is published as a turn
    /// off) is ignored, though it asks for a re-read, until a read made after
    /// the delete lacks it. Returns whether anything held changed.
    pub fn remove_monitor(&mut self, id: &str) -> bool {
        self.removed.insert(id.to_string());
        self.touched_monitors.insert(id.to_string());
        let before = self.monitors.len();
        self.monitors.retain(|monitor| monitor.id != id);
        let dropped = self.drop_alerts_of(id);
        before != self.monitors.len() || dropped
    }

    /// An alert as a command's answer has it (a mute): a recovered one is
    /// removed, an open one is held. Tells no news. Returns whether anything
    /// held changed.
    pub fn upsert_alert(&mut self, alert: Alert) -> bool {
        self.touched_alerts.insert(alert.id);
        match alert.state {
            AlertState::Recovered => self.take_alert(alert.id),
            AlertState::Open => self.put_alert(alert),
        }
    }

    /// `alert_raised`, `alert_recovered` and `monitor_updated`; any other
    /// kind is `false`. Returns whether anything held changed.
    pub fn apply_event(&mut self, kind: &EventKind) -> bool {
        match kind {
            EventKind::AlertRaised(alert) => self.raised(alert),
            EventKind::AlertRecovered(alert) => {
                self.touched_alerts.insert(alert.id);
                self.take_alert(alert.id)
            }
            EventKind::MonitorUpdated(monitor) => self.monitor_updated(monitor),
            _ => false,
        }
    }

    /// `alert_raised`. An open alert is held and, while the lists are known
    /// and it is not muted, becomes news with a serial. One that is not open
    /// is a removal (touched, so a read made before it cannot bring it back),
    /// with no news and no serial.
    fn raised(&mut self, alert: &Alert) -> bool {
        self.touched_alerts.insert(alert.id);
        if alert.state != AlertState::Open {
            return self.take_alert(alert.id);
        }
        let changed = self.put_alert(alert.clone());
        let told = self.known && !self.muted_when_raised(alert);
        if told {
            self.tell(alert.clone());
        }
        changed || told
    }

    /// Whether a raise is silent: the alert's own mute, or its monitor's
    /// while that mute was in force when the alert was raised (its
    /// `notified_at`, else `opened_at`). The daemon ends a timed mute when it
    /// reads it but says so with `monitor_updated` only in its minute pass, so
    /// the held copy of the monitor can still say `muted` for a raise made
    /// after the mute ended. A mute with no end counts. The rows and the rail
    /// keep the plain `alerts_vm::is_muted`.
    fn muted_when_raised(&self, alert: &Alert) -> bool {
        if alert.muted {
            return true;
        }
        let at = alert.notified_at.unwrap_or(alert.opened_at);
        self.monitor(&alert.monitor_id).is_some_and(|monitor| {
            monitor.muted && monitor.muted_until.is_none_or(|until| until > at)
        })
    }

    fn monitor_updated(&mut self, monitor: &Monitor) -> bool {
        // Reported as a change when the mark is newly set, as `mark_stale`
        // does: the daemon sends an unchanged monitor when an alert's mute
        // changes, and the read is the only way to learn it.
        let newly = !std::mem::replace(&mut self.reread, true);
        if self.removed.contains(&monitor.id) {
            // Ignored (a delete is published as a turn off), but a monitor
            // made again under the id is told only by a read.
            return newly;
        }
        self.touched_monitors.insert(monitor.id.clone());
        let dropped = if monitor.open_alerts == 0 {
            self.drop_alerts_of(&monitor.id)
        } else {
            false
        };
        // `put_monitor` runs first: it must not be skipped by `newly`.
        let put = self.put_monitor(monitor.clone());
        newly || put || dropped
    }

    /// Replaces the monitor of that id, or adds it last.
    fn put_monitor(&mut self, monitor: Monitor) -> bool {
        match self.monitors.iter_mut().find(|held| held.id == monitor.id) {
            Some(held) if *held == monitor => false,
            Some(held) => {
                *held = monitor;
                true
            }
            None => {
                self.monitors.push(monitor);
                true
            }
        }
    }

    /// Holds an open alert in place of its older copy, before the first held
    /// alert opened earlier. Returns whether anything held changed.
    fn put_alert(&mut self, alert: Alert) -> bool {
        let Some(at) = self.alerts.iter().position(|held| held.id == alert.id) else {
            insert_by_opened(&mut self.alerts, alert);
            return true;
        };
        if self.alerts[at] == alert {
            return false;
        }
        self.alerts.remove(at);
        insert_by_opened(&mut self.alerts, alert);
        true
    }

    fn take_alert(&mut self, id: AlertId) -> bool {
        let before = self.alerts.len();
        self.alerts.retain(|held| held.id != id);
        before != self.alerts.len()
    }

    /// Drops every held alert of the monitor, marking each touched.
    fn drop_alerts_of(&mut self, monitor_id: &str) -> bool {
        let touched = &mut self.touched_alerts;
        let before = self.alerts.len();
        self.alerts.retain(|alert| {
            let of = alert.monitor_id == monitor_id;
            if of {
                touched.insert(alert.id);
            }
            !of
        });
        before != self.alerts.len()
    }

    fn tell(&mut self, alert: Alert) {
        self.serial += 1;
        if self.news.len() == MAX_NEWS {
            self.news.remove(0);
        }
        self.news.push(AlertNews {
            serial: self.serial,
            alert,
        });
        tracing::trace!(serial = self.serial, "a raised alert is news");
    }
}

/// Puts `alert` before the first alert opened earlier, else last: stable for
/// equal times.
fn insert_by_opened(alerts: &mut Vec<Alert>, alert: Alert) {
    let at = alerts
        .iter()
        .position(|held| held.opened_at < alert.opened_at)
        .unwrap_or(alerts.len());
    alerts.insert(at, alert);
}
