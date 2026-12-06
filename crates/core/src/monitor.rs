//! Monitors and alerts on the wire: what a client sends to make a monitor,
//! and what the daemon gives back and publishes.
//!
//! A monitor is a filter this daemon keeps watching; an alert is a monitor,
//! and for `each` a record, being out of `ok`. The daemon logs a monitor or an
//! alert by id and kind only, so the types that hold a record's text, a
//! filter's values, a label or a message implement `Debug` by hand and print
//! ids, kinds and counts.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::AlertId;
use crate::plugin::ResourceItem;

use smithagents_plugin_protocol as protocol;

/// The most monitors one daemon keeps.
pub const MAX_MONITORS: usize = 200;

/// What a monitor alerts on. The wire's own copy of the protocol's enum (the
/// protocol crate has no `schemars`), with the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MonitorKind {
    /// Each record that matches its filter, one alert each.
    Each,
    /// How many records match its filter, one alert for the monitor.
    Count,
}

impl MonitorKind {
    /// `"each"` or `"count"`, for the server's log lines (a `MonitorKind` is
    /// not a `tracing::Value`).
    pub fn as_str(self) -> &'static str {
        match self {
            MonitorKind::Each => "each",
            MonitorKind::Count => "count",
        }
    }
}

/// How loud an alert is: `Warn` is below `Alert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AlertLevel {
    Warn,
    Alert,
}

/// Which way a `count` monitor's thresholds point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    /// Alerts at or above the thresholds (the default).
    AtLeast,
    /// Alerts at or below the thresholds.
    AtMost,
}

impl From<protocol::MonitorKind> for MonitorKind {
    fn from(kind: protocol::MonitorKind) -> Self {
        match kind {
            protocol::MonitorKind::Each => MonitorKind::Each,
            protocol::MonitorKind::Count => MonitorKind::Count,
        }
    }
}

impl From<MonitorKind> for protocol::MonitorKind {
    fn from(kind: MonitorKind) -> Self {
        match kind {
            MonitorKind::Each => protocol::MonitorKind::Each,
            MonitorKind::Count => protocol::MonitorKind::Count,
        }
    }
}

impl From<protocol::AlertLevel> for AlertLevel {
    fn from(level: protocol::AlertLevel) -> Self {
        match level {
            protocol::AlertLevel::Warn => AlertLevel::Warn,
            protocol::AlertLevel::Alert => AlertLevel::Alert,
        }
    }
}

impl From<AlertLevel> for protocol::AlertLevel {
    fn from(level: AlertLevel) -> Self {
        match level {
            AlertLevel::Warn => protocol::AlertLevel::Warn,
            AlertLevel::Alert => protocol::AlertLevel::Alert,
        }
    }
}

impl From<protocol::Compare> for Compare {
    fn from(compare: protocol::Compare) -> Self {
        match compare {
            protocol::Compare::AtLeast => Compare::AtLeast,
            protocol::Compare::AtMost => Compare::AtMost,
        }
    }
}

impl From<Compare> for protocol::Compare {
    fn from(compare: Compare) -> Self {
        match compare {
            Compare::AtLeast => protocol::Compare::AtLeast,
            Compare::AtMost => protocol::Compare::AtMost,
        }
    }
}

/// Where a monitor's state stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MonitorState {
    Ok,
    Warn,
    Alert,
    NoData,
}

/// Who made a monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MonitorOrigin {
    /// Declared in a plugin's manifest.
    Plugin { plugin_id: String },
    /// Made by a person.
    User,
}

/// What a monitor watches: one resource of a plugin, or every resource of a shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum MonitorTarget {
    Resource { plugin_id: String, resource: String },
    Shape { shape: String },
}

fn empty_filter() -> serde_json::Value {
    serde_json::json!({})
}

/// A person's monitor as `POST` and `PUT` take it. Unknown keys are refused
/// (`on_alert` arrives with the prompt-based operations).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NewMonitor {
    pub label: String,
    pub target: MonitorTarget,
    /// An object; `{}` is no condition.
    #[serde(default = "empty_filter")]
    pub filter: serde_json::Value,
    pub kind: MonitorKind,
    #[serde(default)]
    pub level: Option<AlertLevel>,
    #[serde(default)]
    pub warn_at: Option<u32>,
    #[serde(default)]
    pub alert_at: Option<u32>,
    #[serde(default)]
    pub compare: Option<Compare>,
    #[serde(default)]
    pub hold_secs: Option<u64>,
    #[serde(default)]
    pub renotify_secs: Option<u64>,
    #[serde(default)]
    pub message: Option<String>,
}

/// The target as a log line may hold it: a plugin id and a resource, or a shape.
struct TargetDebug<'a>(&'a MonitorTarget);

impl fmt::Debug for TargetDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            MonitorTarget::Resource {
                plugin_id,
                resource,
            } => write!(f, "{plugin_id}/{resource}"),
            MonitorTarget::Shape { shape } => write!(f, "shape {shape}"),
        }
    }
}

impl fmt::Debug for NewMonitor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewMonitor")
            .field("target", &TargetDebug(&self.target))
            .field("kind", &self.kind)
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

/// A monitor as the routes and `monitor_updated` give it: what it is and what
/// the daemon has found.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Monitor {
    pub id: String,
    pub origin: MonitorOrigin,
    pub label: String,
    pub target: MonitorTarget,
    pub filter: serde_json::Value,
    pub kind: MonitorKind,
    pub level: Option<AlertLevel>,
    pub warn_at: Option<u32>,
    pub alert_at: Option<u32>,
    pub compare: Compare,
    pub hold_secs: Option<u64>,
    pub renotify_secs: Option<u64>,
    pub message: Option<String>,
    pub enabled: bool,
    /// A mute is in force now (set and not past its end).
    pub muted: bool,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub muted_until: Option<DateTime<Utc>>,
    pub state: MonitorState,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub state_since: Option<DateTime<Utc>>,
    /// Every resource it watches has no data.
    pub stale: bool,
    pub open_alerts: u32,
    /// Why it is not fully honoured or watching all it names.
    pub notes: Vec<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub evaluated_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for Monitor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let origin = match &self.origin {
            MonitorOrigin::Plugin { .. } => "plugin",
            MonitorOrigin::User => "user",
        };
        f.debug_struct("Monitor")
            .field("id", &self.id)
            .field("origin", &origin)
            .field("kind", &self.kind)
            .field("state", &self.state)
            .field("open_alerts", &self.open_alerts)
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

/// Whether an alert is still going.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AlertState {
    Open,
    Recovered,
}

/// The record an `each` alert is about.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AlertRecord {
    pub plugin_id: String,
    pub resource: String,
    pub id: String,
    pub title: String,
}

impl fmt::Debug for AlertRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AlertRecord")
            .field("plugin_id", &self.plugin_id)
            .field("resource", &self.resource)
            .finish_non_exhaustive()
    }
}

/// An alert: a monitor, and for `each` a record, being out of `ok`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Alert {
    pub id: AlertId,
    pub monitor_id: String,
    pub level: AlertLevel,
    pub state: AlertState,
    pub record: Option<AlertRecord>,
    pub message: String,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub opened_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub recovered_at: Option<DateTime<Utc>>,
    pub muted: bool,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub muted_until: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub notified_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for Alert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Alert")
            .field("id", &self.id)
            .field("monitor_id", &self.monitor_id)
            .field("level", &self.level)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// The body of a mute: no `until` is for ever.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Mute {
    #[serde(default)]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub until: Option<DateTime<Utc>>,
}

/// One record of `GET /v1/records`, with the resource it came from.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ShapeRecord {
    pub plugin_id: String,
    pub resource: String,
    pub item: ResourceItem,
}

impl fmt::Debug for ShapeRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShapeRecord")
            .field("plugin_id", &self.plugin_id)
            .field("resource", &self.resource)
            .finish_non_exhaustive()
    }
}

/// A resource of a shape that `GET /v1/records` could not filter, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LeftOut {
    pub plugin_id: String,
    pub resource: String,
    pub reason: String,
}

/// The answer of `GET /v1/records`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ShapeRecords {
    pub records: Vec<ShapeRecord>,
    pub more: bool,
    pub left_out: Vec<LeftOut>,
}

impl fmt::Debug for ShapeRecords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShapeRecords")
            .field("records", &self.records.len())
            .field("more", &self.more)
            .field("left_out", &self.left_out.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventKind;

    const ALERT_ID: &str = "7d2e4b90-3c1a-4f86-b5e7-9a0c2d4e6f18";

    fn time(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn sample_alert() -> Alert {
        Alert {
            id: ALERT_ID.parse().unwrap(),
            monitor_id: "github:review-waiting".into(),
            level: AlertLevel::Warn,
            state: AlertState::Open,
            record: None,
            message: "waiting".into(),
            opened_at: time("2026-12-05T08:00:00Z"),
            recovered_at: None,
            muted: false,
            muted_until: None,
            notified_at: None,
        }
    }

    fn sample_monitor() -> Monitor {
        Monitor {
            id: "github:review-waiting".into(),
            origin: MonitorOrigin::Plugin {
                plugin_id: "github".into(),
            },
            label: "Reviews waiting".into(),
            target: MonitorTarget::Resource {
                plugin_id: "github".into(),
                resource: "pulls".into(),
            },
            filter: serde_json::json!({}),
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

    #[test]
    fn a_new_monitor_refuses_an_unknown_key_and_defaults_its_filter() {
        let ok: NewMonitor = serde_json::from_str(
            r#"{"label":"Open","target":{"by":"shape","shape":"ticket"},"kind":"count","alert_at":5}"#,
        )
        .unwrap();
        assert_eq!(ok.filter, serde_json::json!({}));
        assert!(serde_json::from_str::<NewMonitor>(
            r#"{"label":"x","target":{"by":"shape","shape":"ticket"},"kind":"each","level":"warn","on_alert":"triage"}"#
        )
        .is_err());
    }

    #[test]
    fn debug_holds_ids_and_kinds_only() {
        let alert = Alert {
            message: "SECRET-MESSAGE".into(),
            record: Some(AlertRecord {
                plugin_id: "github".into(),
                resource: "issue".into(),
                id: "SECRET-ID".into(),
                title: "SECRET-TITLE".into(),
            }),
            ..sample_alert()
        };
        let monitor = Monitor {
            label: "SECRET-LABEL".into(),
            filter: serde_json::json!({"title": "SECRET-FILTER"}),
            message: Some("SECRET-TEMPLATE".into()),
            notes: vec!["SECRET-NOTE".into()],
            ..sample_monitor()
        };
        let new = NewMonitor {
            label: "SECRET-LABEL".into(),
            target: MonitorTarget::Resource {
                plugin_id: "github".into(),
                resource: "issue".into(),
            },
            filter: serde_json::json!({"title": "SECRET-FILTER"}),
            kind: MonitorKind::Each,
            level: Some(AlertLevel::Warn),
            warn_at: None,
            alert_at: None,
            compare: None,
            hold_secs: None,
            renotify_secs: None,
            message: Some("SECRET-MESSAGE".into()),
        };
        let item = ResourceItem {
            id: "SECRET-ID".into(),
            title: "SECRET-TITLE".into(),
            url: Some("https://example.invalid/SECRET-URL".into()),
            updated_at: None,
            version: None,
            fields: serde_json::json!({"body": "SECRET-VALUE"}),
            synced_at: time("2026-12-05T08:00:00Z"),
        };
        let record = ShapeRecord {
            plugin_id: "github".into(),
            resource: "issue".into(),
            item,
        };
        let records = ShapeRecords {
            records: vec![record.clone()],
            more: false,
            left_out: vec![LeftOut {
                plugin_id: "github".into(),
                resource: "issue".into(),
                reason: "SECRET-REASON".into(),
            }],
        };
        let texts = [
            format!("{alert:?}"),
            format!("{monitor:?}"),
            format!("{new:?}"),
            format!("{record:?}"),
            format!("{records:?}"),
            format!("{:?}", EventKind::AlertRaised(alert.clone())),
            format!("{:?}", EventKind::AlertRecovered(alert.clone())),
            format!("{:?}", EventKind::MonitorUpdated(monitor.clone())),
        ];
        for text in texts {
            assert!(!text.contains("SECRET"), "{text}");
        }
    }

    #[test]
    fn a_monitors_state_names_are_on_the_wire_as_snake_case() {
        assert_eq!(
            serde_json::to_string(&MonitorState::NoData).unwrap(),
            r#""no_data""#
        );
    }

    #[test]
    fn the_wire_enums_say_what_the_manifest_says() {
        use smithagents_plugin_protocol as p;
        for (wire, decl) in [
            (MonitorKind::Each, p::MonitorKind::Each),
            (MonitorKind::Count, p::MonitorKind::Count),
        ] {
            assert_eq!(MonitorKind::from(decl), wire);
            assert_eq!(p::MonitorKind::from(wire), decl);
            assert_eq!(
                serde_json::to_value(wire).unwrap(),
                serde_json::to_value(decl).unwrap()
            );
        }
        for (wire, decl) in [
            (AlertLevel::Warn, p::AlertLevel::Warn),
            (AlertLevel::Alert, p::AlertLevel::Alert),
        ] {
            assert_eq!(AlertLevel::from(decl), wire);
            assert_eq!(p::AlertLevel::from(wire), decl);
            assert_eq!(
                serde_json::to_value(wire).unwrap(),
                serde_json::to_value(decl).unwrap()
            );
        }
        for (wire, decl) in [
            (Compare::AtLeast, p::Compare::AtLeast),
            (Compare::AtMost, p::Compare::AtMost),
        ] {
            assert_eq!(Compare::from(decl), wire);
            assert_eq!(p::Compare::from(wire), decl);
            assert_eq!(
                serde_json::to_value(wire).unwrap(),
                serde_json::to_value(decl).unwrap()
            );
        }
        assert!(AlertLevel::Warn < AlertLevel::Alert);
        assert_eq!(MonitorKind::Each.as_str(), "each");
        assert_eq!(MonitorKind::Count.as_str(), "count");
    }
}
