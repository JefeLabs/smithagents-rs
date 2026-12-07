//! What the Alerts entry says: the rows of its two lists, as view models.
//!
//! The entry is a built-in view of the bottom pane with its own rows, not
//! the plugins' generic table (the plan's decision 1): alerts and monitors
//! come from their own routes and change by buttons. The rows are drawn with
//! the table's own pieces: [`Cell`] chips in the table's tone tokens, the
//! intent view's ages and dates, and the tools' one-line shown text.
//!
//! Every text a plugin, a person or a service typed (a monitor's label, a
//! plugin's name, a note, an alert's message, a record's title) goes through
//! [`shown_text`]: one clean line, cut to a bound. A list the model does not
//! know is never "none": the view says which of the other texts here fits.
//!
//! GPUI-free and pure: `now` and the zone are given.

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{
    Alert, AlertLevel, Monitor, MonitorOrigin, MonitorState, MonitorTarget,
};

use crate::intent_vm::{age_text, created_text};
use crate::monitors::MonitorsModel;
use crate::plugins_model::PluginsModel;
use crate::table_vm::{tone_token, Cell};
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

pub const ALERTS_LABEL: &str = "Alerts";
pub const OPEN_ALERTS_HEADING: &str = "Open alerts";
pub const MONITORS_HEADING: &str = "Monitors";
pub const NO_ALERTS_TEXT: &str = "No open alerts.";
pub const NO_MONITORS_TEXT: &str =
    "No monitors yet. Turn on one a plugin ships, or save a table's filter as a monitor.";
pub const UNREAD_TEXT: &str = "Alerts and monitors could not be read: ";
pub const CAP_TEXT: &str = "Showing the newest 1,000 open alerts.";

pub const MUTE_LABEL: &str = "Mute";
pub const UNMUTE_LABEL: &str = "Unmute";
pub const TURN_ON_LABEL: &str = "Turn on";
pub const TURN_OFF_LABEL: &str = "Turn off";
pub const EDIT_LABEL: &str = "Edit…";
pub const DELETE_LABEL: &str = "Delete…";
pub const SHOW_RECOVERED_LABEL: &str = "Show recovered";
pub const HIDE_RECOVERED_LABEL: &str = "Hide recovered";
pub const RECOVERED_NOTE: &str = "Recovered alerts, newest first.";
pub const NO_RECOVERED_TEXT: &str = "No recovered alerts.";
/// What a row says when the daemon gave no answer to a change of it.
pub const CHANGE_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look at the monitor's row to see whether it changed.";
pub const DELETE_TITLE: &str = "Delete this monitor?";
/// The delete question's confirm button; its cancel button is
/// `question::ask`'s own `Cancel`.
pub const DELETE_CONFIRM_LABEL: &str = "Delete";

/// The delete question's text: "Its alerts and their history are removed from
/// the daemon on `<runtime>`. This cannot be undone." where `runtime` is
/// already a name in a sentence (`ShellState::runtime_name()`).
pub fn delete_body(runtime: &str) -> String {
    format!(
        "Its alerts and their history are removed from the daemon on {runtime}. \
         This cannot be undone."
    )
}

/// How long a mute lasts: the three choices of the Mute menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteFor {
    Hour,
    Day,
    /// Until the person unmutes: no end time.
    Unmuted,
}

/// The Mute menu's choices, in order.
pub const MUTE_CHOICES: [MuteFor; 3] = [MuteFor::Hour, MuteFor::Day, MuteFor::Unmuted];

impl MuteFor {
    /// The choice's words: "For an hour", "For a day", "Until I unmute".
    pub fn label(self) -> &'static str {
        match self {
            MuteFor::Hour => "For an hour",
            MuteFor::Day => "For a day",
            MuteFor::Unmuted => "Until I unmute",
        }
    }

    /// When the mute ends if it starts at `now`; none for "until I unmute".
    pub fn until(self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            MuteFor::Hour => Some(now + TimeDelta::hours(1)),
            MuteFor::Day => Some(now + TimeDelta::days(1)),
            MuteFor::Unmuted => None,
        }
    }
}

/// The most notes of a monitor shown.
const MAX_NOTES: usize = 8;
const MUTED_TEXT: &str = "Muted";

/// "Alerts and monitors of the daemon on `<runtime>`." where `runtime` is
/// already a name in a sentence (`ShellState::runtime_name()`).
pub fn alerts_of_text(runtime: &str) -> String {
    format!("Alerts and monitors of the daemon on {runtime}.")
}

/// The rail's button: "Alerts", or "Alerts (`open` open)" when some are.
pub fn alerts_button_label(open: usize) -> String {
    if open == 0 {
        ALERTS_LABEL.to_owned()
    } else {
        format!("{ALERTS_LABEL} ({open} open)")
    }
}

/// One open alert, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertRowVm {
    pub id: AlertId,
    /// A chip: `Warn` in `status-warn`, `Alert` in `status-error`.
    pub level: Cell,
    pub message: String,
    /// The monitor's label as shown, else its id.
    pub monitor: String,
    /// "`<plugin name>`: `<record title>`", or "" for a count alert.
    pub record: String,
    /// "Open for 3h", or "Just opened"; "" for a recovered alert.
    pub open_for: String,
    /// "Muted", or "Muted until `<time>`".
    pub mute: Option<String>,
    pub muted: bool,
    /// Whether the alert's monitor, as the model holds it, is muted: the
    /// monitor's mute covers the alert, so the row offers no mute of its own.
    pub monitor_muted: bool,
}

impl AlertRowVm {
    /// "`<level>`: `<message>`, `<monitor>`[, `<open_for>`][, `<mute>`]".
    pub fn accessible_label(&self) -> String {
        let mut label = format!(
            "{}: {}, {}",
            chip_label(&self.level),
            self.message,
            self.monitor
        );
        for part in [self.open_for.as_str(), self.mute.as_deref().unwrap_or("")] {
            if !part.is_empty() {
                label.push_str(", ");
                label.push_str(part);
            }
        }
        label
    }
}

/// One monitor, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorRowVm {
    pub id: String,
    pub label: String,
    /// "`<plugin name>`: `<resource label>`", or "shape `<name>`".
    pub target: String,
    /// A chip: `OK`, `Warn`, `Alert`, `No data`, or `Off` for a monitor
    /// turned off, whatever state it was stored in.
    pub state: Cell,
    pub open_alerts: u32,
    /// "Checked 5m ago", "Checked now", or "" before the first evaluation.
    pub checked: String,
    pub mute: Option<String>,
    pub muted: bool,
    pub enabled: bool,
    /// A person's monitor: a plugin's is turned on and off and muted only.
    pub editable: bool,
    /// Each as shown, at most [`MAX_NOTES`], in the daemon's order.
    pub notes: Vec<String>,
}

impl MonitorRowVm {
    /// "`<label>`, `<target>`, `<state>`[, `<n>` open][, `<checked>`][, `<mute>`]".
    pub fn accessible_label(&self) -> String {
        let mut label = format!(
            "{}, {}, {}",
            self.label,
            self.target,
            chip_label(&self.state)
        );
        if self.open_alerts > 0 {
            label.push_str(&format!(", {} open", self.open_alerts));
        }
        for part in [self.checked.as_str(), self.mute.as_deref().unwrap_or("")] {
            if !part.is_empty() {
                label.push_str(", ");
                label.push_str(part);
            }
        }
        label
    }
}

/// The theme token a level is drawn in: `status-warn` or `status-error`.
pub fn level_token(level: AlertLevel) -> &'static str {
    match level {
        AlertLevel::Warn => tone_token(Some("warn")),
        AlertLevel::Alert => tone_token(Some("error")),
    }
}

/// What the rail's button says: how many open alerts the model holds that
/// are not muted, and the worst level among them (none when there are none).
/// A muted alert is still listed, but it marks nothing. While the lists are
/// not known it says nothing (`(0, None)`), as the rail's dots and the
/// Changes button do.
pub fn open_not_muted(model: &MonitorsModel) -> (usize, Option<AlertLevel>) {
    if !model.known() {
        return (0, None);
    }
    let open = model
        .alerts()
        .iter()
        .filter(|alert| !is_muted(model, alert));
    let count = open.clone().count();
    (count, open.map(|alert| alert.level).max())
}

/// Whether `alert` is muted, by its own mute or by its monitor's as the model
/// holds it. The daemon reads an alert as muted by either; a copy of the alert
/// read before its monitor was muted does not say so yet.
pub fn is_muted(model: &MonitorsModel, alert: &Alert) -> bool {
    alert.muted
        || model
            .monitor(&alert.monitor_id)
            .is_some_and(|monitor| monitor.muted)
}

/// A chip's words; "" for any other cell.
fn chip_label(cell: &Cell) -> &str {
    match cell {
        Cell::Chip { label, .. } => label,
        // Rows built by `alert_rows` and `monitor_rows` hold chips only, but
        // `Cell`'s fields are `pub`, so a row built by hand could hold another
        // kind of cell: it has no words to say.
        _ => "",
    }
}

fn chip(label: &str, token: &'static str) -> Cell {
    Cell::Chip {
        label: label.to_owned(),
        token,
    }
}

fn level_cell(level: AlertLevel) -> Cell {
    match level {
        AlertLevel::Warn => chip("Warn", level_token(level)),
        AlertLevel::Alert => chip("Alert", level_token(level)),
    }
}

fn state_cell(monitor: &Monitor) -> Cell {
    if !monitor.enabled {
        return chip("Off", tone_token(None));
    }
    match monitor.state {
        MonitorState::Ok => chip("OK", tone_token(Some("ok"))),
        MonitorState::Warn => chip("Warn", tone_token(Some("warn"))),
        MonitorState::Alert => chip("Alert", tone_token(Some("error"))),
        MonitorState::NoData => chip("No data", tone_token(None)),
    }
}

/// The mute of an alert or a monitor, when it has one.
fn mute_text(muted: bool, until: Option<DateTime<Utc>>, offset: FixedOffset) -> Option<String> {
    if !muted {
        return None;
    }
    Some(match until {
        Some(end) => format!("{MUTED_TEXT} until {}", created_text(end, offset)),
        None => MUTED_TEXT.to_owned(),
    })
}

/// The monitor's label as shown, else its id as shown.
fn monitor_label(monitor: &Monitor) -> String {
    let label = shown_text(&monitor.label, MAX_SHOWN_LABEL_CHARS);
    if label.is_empty() {
        shown_text(&monitor.id, MAX_SHOWN_LABEL_CHARS)
    } else {
        label
    }
}

/// "Open for 3h", or "Just opened" for the first minute.
fn open_for_text(opened_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match age_text(opened_at, now).as_str() {
        "now" => "Just opened".to_owned(),
        age => format!("Open for {age}"),
    }
}

/// "Checked 5m ago", "Checked now", or "" before the first evaluation.
fn checked_text(evaluated_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    match evaluated_at.map(|at| age_text(at, now)).as_deref() {
        None => String::new(),
        Some("now") => "Checked now".to_owned(),
        Some(age) => format!("Checked {age} ago"),
    }
}

/// "`<plugin name>`: `<resource label>`" (the resource's kind as shown when
/// the model does not hold it), or "shape `<name>`".
fn target_text(monitor: &Monitor, plugins: &PluginsModel) -> String {
    match &monitor.target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => {
            let label = plugins
                .resource(plugin_id, resource)
                .map(|status| shown_text(&status.label, MAX_SHOWN_LABEL_CHARS))
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| shown_text(resource, MAX_SHOWN_LABEL_CHARS));
            format!("{}: {label}", plugin_name(plugins, plugin_id))
        }
        MonitorTarget::Shape { shape } => {
            format!("shape {}", shown_text(shape, MAX_SHOWN_LABEL_CHARS))
        }
    }
}

fn alert_row(
    alert: &Alert,
    model: &MonitorsModel,
    plugins: &PluginsModel,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> AlertRowVm {
    let monitor = model.monitor(&alert.monitor_id).map_or_else(
        || shown_text(&alert.monitor_id, MAX_SHOWN_LABEL_CHARS),
        monitor_label,
    );
    let record = alert.record.as_ref().map_or_else(String::new, |record| {
        format!(
            "{}: {}",
            plugin_name(plugins, &record.plugin_id),
            shown_text(&record.title, MAX_SHOWN_LABEL_CHARS)
        )
    });
    AlertRowVm {
        id: alert.id,
        level: level_cell(alert.level),
        message: shown_text(&alert.message, MAX_SHOWN_MESSAGE_CHARS),
        monitor,
        record,
        open_for: open_for_text(alert.opened_at, now),
        mute: alert_mute_text(alert, model, offset),
        muted: alert.muted,
        monitor_muted: model
            .monitor(&alert.monitor_id)
            .is_some_and(|monitor| monitor.muted),
    }
}

/// The alert's own mute when it has one, else its monitor's: a row under a
/// muted monitor says so at once, not after the alert is read again.
fn alert_mute_text(alert: &Alert, model: &MonitorsModel, offset: FixedOffset) -> Option<String> {
    mute_text(alert.muted, alert.muted_until, offset).or_else(|| {
        let monitor = model.monitor(&alert.monitor_id)?;
        mute_text(monitor.muted, monitor.muted_until, offset)
    })
}

fn monitor_row(
    monitor: &Monitor,
    plugins: &PluginsModel,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> MonitorRowVm {
    MonitorRowVm {
        id: monitor.id.clone(),
        label: monitor_label(monitor),
        target: target_text(monitor, plugins),
        state: state_cell(monitor),
        open_alerts: monitor.open_alerts,
        checked: checked_text(monitor.evaluated_at, now),
        mute: mute_text(monitor.muted, monitor.muted_until, offset),
        muted: monitor.muted,
        enabled: monitor.enabled,
        editable: monitor.origin == MonitorOrigin::User,
        notes: monitor
            .notes
            .iter()
            .map(|note| shown_text(note, MAX_SHOWN_MESSAGE_CHARS))
            // A note of only hidden characters is empty once shown: it neither
            // draws a blank line nor takes one of the places.
            .filter(|note| !note.is_empty())
            .take(MAX_NOTES)
            .collect(),
    }
}

/// The open alerts the model holds, in its order (newest opened first).
pub fn alert_rows(
    model: &MonitorsModel,
    plugins: &PluginsModel,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Vec<AlertRowVm> {
    model
        .alerts()
        .iter()
        .map(|alert| alert_row(alert, model, plugins, now, offset))
        .collect()
}

/// Recovered alerts read on demand, as rows: the cells of an open row
/// without its age or its mute (a recovered alert has neither), in the order
/// read (newest first).
pub fn recovered_rows(
    alerts: &[Alert],
    model: &MonitorsModel,
    plugins: &PluginsModel,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Vec<AlertRowVm> {
    alerts
        .iter()
        .map(|alert| AlertRowVm {
            open_for: String::new(),
            mute: None,
            ..alert_row(alert, model, plugins, now, offset)
        })
        .collect()
}

/// The monitors the model holds, in the daemon's order.
pub fn monitor_rows(
    model: &MonitorsModel,
    plugins: &PluginsModel,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Vec<MonitorRowVm> {
    model
        .monitors()
        .iter()
        .map(|monitor| monitor_row(monitor, plugins, now, offset))
        .collect()
}
