//! The dot an open alert puts on the tools that show what it is about.
//!
//! An alert is about the resource its record names (an `each` alert); with no
//! record, about its monitor's target: one resource, or every resource of a
//! shape over the plugins the model holds. A tool shows the resource of its
//! view and, when its view has children, the children's. A muted alert (its
//! own mute, or its monitor's) marks nothing, as it notifies nobody; the
//! Alerts entry still lists it. An alert of a monitor the model does not hold
//! has no target to read and marks nothing, and nothing is marked while the
//! model does not know its lists.
//!
//! GPUI-free and pure.

use std::collections::HashMap;

use smithagents_core::monitor::{Alert, AlertLevel, Monitor, MonitorTarget};
use smithagents_core::plugin::ToolInfo;

use crate::alerts_vm::is_muted;
pub use crate::alerts_vm::level_token;
use crate::monitors::MonitorsModel;
use crate::plugins_model::PluginsModel;

/// What a tool's open alerts come to: the worst level among them and how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertMark {
    pub level: AlertLevel,
    pub open: u32,
}

/// For each tool id the model lists, the worst open alert that is not muted
/// and how many such alerts are about what the tool shows. A tool no alert is
/// about has no entry.
pub fn alert_marks(plugins: &PluginsModel, monitors: &MonitorsModel) -> HashMap<String, AlertMark> {
    let mut marks = HashMap::new();
    if !monitors.known() {
        return marks;
    }
    let open: Vec<&Alert> = monitors
        .alerts()
        .iter()
        .filter(|alert| !is_muted(monitors, alert))
        .collect();
    if open.is_empty() {
        return marks;
    }
    for tool in plugins.tools() {
        let about: Vec<&Alert> = open
            .iter()
            .copied()
            .filter(|alert| is_about(alert, monitors.monitor(&alert.monitor_id), tool, plugins))
            .collect();
        let worst = about.iter().map(|alert| alert.level).max();
        if let (Some(level), Ok(open)) = (worst, u32::try_from(about.len())) {
            marks.insert(tool.id.clone(), AlertMark { level, open });
        }
    }
    marks
}

/// The kinds of the plugin's resources `tool` shows: its view's, and its
/// children's.
fn shown(tool: &ToolInfo) -> impl Iterator<Item = &str> {
    std::iter::once(tool.view.resource.as_str()).chain(
        tool.view
            .children
            .iter()
            .map(|children| children.resource.as_str()),
    )
}

/// Whether `alert` is about something `tool` shows.
fn is_about(
    alert: &Alert,
    monitor: Option<&Monitor>,
    tool: &ToolInfo,
    plugins: &PluginsModel,
) -> bool {
    if let Some(record) = &alert.record {
        return record.plugin_id == tool.plugin_id
            && shown(tool).any(|kind| kind == record.resource);
    }
    match monitor.map(|monitor| &monitor.target) {
        None => false,
        Some(MonitorTarget::Resource {
            plugin_id,
            resource,
        }) => *plugin_id == tool.plugin_id && shown(tool).any(|kind| kind == resource),
        Some(MonitorTarget::Shape { shape }) => shown(tool).any(|kind| {
            plugins
                .resource(&tool.plugin_id, kind)
                .and_then(|status| status.shape.as_deref())
                == Some(shape.as_str())
        }),
    }
}
