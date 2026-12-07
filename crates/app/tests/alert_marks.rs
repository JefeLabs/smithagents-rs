//! The dots an open alert puts on the tools that show what it is about: which
//! tools an alert marks (an `each` alert by its record's resource, a `count`
//! alert by its monitor's target, a shape by every resource of that shape),
//! that a muted alert marks nothing, that a tool takes the worse of its
//! plugin's state and its alerts, and what the button says aloud. Pure: no
//! window.

mod common;

use common::monitors::{alert, monitor};
use common::tools::{github_status, needs_auth, with_state};
use smithagents_app::alert_marks::{alert_marks, level_token, AlertMark};
use smithagents_app::model::{Action, ShellModel};
use smithagents_app::monitors::MonitorsModel;
use smithagents_app::plugins_model::PluginsModel;
use smithagents_app::tool_icons::IconCache;
use smithagents_app::tools_vm::{rail_tools, RailToolVm};
use smithagents_core::event::EventKind;
use smithagents_core::monitor::{Alert, AlertLevel, AlertRecord, MonitorTarget};
use smithagents_core::plugin::{PluginState, PluginStatus};

/// A model that has loaded `status` and its tools, as the link does at connect.
fn loaded_with(status: PluginStatus) -> ShellModel {
    let mut model = ShellModel::new();
    let tools = status.tools.clone();
    model.apply(Action::PluginsLoaded {
        plugins: vec![status],
        tools,
    });
    model
}

/// The GitHub plugin and its three tools, ready.
fn github_plugins() -> PluginsModel {
    loaded_with(github_status()).plugins().clone()
}

/// An `each` alert of monitor `m1` whose record is of `resource` of `plugin`.
fn each_alert_for(plugin: &str, resource: &str, level: AlertLevel) -> Alert {
    let mut a = alert(1, "m1");
    a.level = level;
    a.record = Some(AlertRecord {
        plugin_id: plugin.into(),
        resource: resource.into(),
        id: "r1".into(),
        title: "A record".into(),
    });
    a
}

/// A `count` alert (it names no record) of monitor `monitor_id`.
fn count_alert_of(monitor_id: &str) -> Alert {
    alert(1, monitor_id)
}

/// The model after a load of monitor `m1` and `alerts`.
fn model_with_alerts(alerts: Vec<Alert>) -> MonitorsModel {
    let mut model = MonitorsModel::default();
    model.load(vec![monitor("m1")], alerts, false);
    model
}

fn model_with_alert(alert: Alert) -> MonitorsModel {
    model_with_alerts(vec![alert])
}

/// The model after a load of a `count` monitor `m1` over `target` and one alert.
fn model_with_count_alert(target: MonitorTarget) -> MonitorsModel {
    let mut m1 = monitor("m1");
    m1.target = target;
    let mut model = MonitorsModel::default();
    model.load(vec![m1], vec![count_alert_of("m1")], false);
    model
}

#[test]
fn an_each_alert_marks_the_tool_that_shows_its_records_resource() {
    let marks = alert_marks(
        &github_plugins(),
        &model_with_alert(each_alert_for("github", "pull_request", AlertLevel::Warn)),
    );
    assert_eq!(
        marks.get("github:pulls"),
        Some(&AlertMark {
            level: AlertLevel::Warn,
            open: 1
        })
    );
    assert!(!marks.contains_key("github:issues"));
    // The same resource of another plugin is another tool's.
    let other = alert_marks(
        &github_plugins(),
        &model_with_alert(each_alert_for("gitlab", "pull_request", AlertLevel::Warn)),
    );
    assert!(other.is_empty());
}

#[test]
fn a_count_alert_marks_by_the_monitors_target() {
    let by_resource = alert_marks(
        &github_plugins(),
        &model_with_count_alert(MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into(),
        }),
    );
    assert!(by_resource.contains_key("github:issues") && !by_resource.contains_key("github:pulls"));
    // A shape marks every resource whose status has that shape.
    let by_shape = alert_marks(
        &github_plugins(),
        &model_with_count_alert(MonitorTarget::Shape {
            shape: "ticket".into(),
        }),
    );
    assert!(by_shape.contains_key("github:issues"));
    assert!(!by_shape.contains_key("github:pulls") && !by_shape.contains_key("github:repos"));
    // A shape no resource of the model has marks nothing.
    let none = alert_marks(
        &github_plugins(),
        &model_with_count_alert(MonitorTarget::Shape {
            shape: "build".into(),
        }),
    );
    assert!(none.is_empty());
}

#[test]
fn the_tool_takes_the_worse_of_its_plugins_state_and_its_alerts() {
    let mark_of = |state: PluginState, level: AlertLevel| -> Option<&'static str> {
        let mut model = loaded_with(with_state(github_status(), state));
        model.apply(Action::MonitorsLoaded {
            monitors: vec![monitor("m1")],
            alerts: vec![each_alert_for("github", "issue", level)],
            capped: false,
        });
        tool(
            &rail_tools(&model, &IconCache::default(), &[]),
            "github:issues",
        )
        .mark
    };
    // A plugin needing sign-in (warn) with an alert-level alert: error.
    assert_eq!(
        mark_of(needs_auth(), AlertLevel::Alert),
        Some("status-error")
    );
    // A failed plugin (error) with a warn alert: still error.
    assert_eq!(
        mark_of(
            PluginState::Failed {
                message: "stopped".into()
            },
            AlertLevel::Warn
        ),
        Some("status-error")
    );
    // A ready plugin with a warn alert: warn.
    assert_eq!(
        mark_of(PluginState::Ready, AlertLevel::Warn),
        Some("status-warn")
    );
    assert_eq!(
        mark_of(PluginState::Ready, AlertLevel::Alert),
        Some("status-error")
    );
    // Neither: no dot.
    let model = loaded_with(github_status());
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert!(rail.iter().all(|tool| tool.mark.is_none()));
    assert!(rail.iter().all(|tool| tool.alerts.is_none()));
}

#[test]
fn the_worst_level_and_the_count_are_of_the_alerts_about_the_tool() {
    let mut second = each_alert_for("github", "issue", AlertLevel::Alert);
    second.id = common::monitors::alert_id(2);
    let mut other = each_alert_for("github", "pull_request", AlertLevel::Alert);
    other.id = common::monitors::alert_id(3);
    let marks = alert_marks(
        &github_plugins(),
        &model_with_alerts(vec![
            each_alert_for("github", "issue", AlertLevel::Warn),
            second,
            other,
        ]),
    );
    assert_eq!(
        marks.get("github:issues"),
        Some(&AlertMark {
            level: AlertLevel::Alert,
            open: 2
        })
    );
    assert_eq!(marks.get("github:pulls").map(|m| m.open), Some(1));
}

#[test]
fn a_muted_alert_marks_no_tool() {
    let mut a = each_alert_for("github", "pull_request", AlertLevel::Alert);
    a.muted = true;
    assert!(alert_marks(&github_plugins(), &model_with_alert(a)).is_empty());
    // An alert its monitor's mute covers, though its own copy does not say so
    // yet, marks nothing either.
    let mut m1 = monitor("m1");
    m1.muted = true;
    let mut model = MonitorsModel::default();
    model.load(
        vec![m1],
        vec![each_alert_for("github", "pull_request", AlertLevel::Alert)],
        false,
    );
    assert!(alert_marks(&github_plugins(), &model).is_empty());
}

#[test]
fn an_alert_of_a_monitor_the_model_does_not_hold_marks_nothing() {
    let mut model = MonitorsModel::default();
    model.load(vec![], vec![count_alert_of("gone")], false);
    assert!(alert_marks(&github_plugins(), &model).is_empty());
}

#[test]
fn an_alert_about_a_record_marks_its_tool_even_when_its_monitor_is_not_held() {
    // Only an alert that names no record needs its monitor's target; one that
    // names a record is about that record's resource whatever the model holds.
    let mut model = MonitorsModel::default();
    model.load(
        vec![],
        vec![each_alert_for("github", "pull_request", AlertLevel::Warn)],
        false,
    );
    let marks = alert_marks(&github_plugins(), &model);
    assert_eq!(
        marks.get("github:pulls"),
        Some(&AlertMark {
            level: AlertLevel::Warn,
            open: 1
        })
    );
}

#[test]
fn a_child_resource_marks_its_parents_tool() {
    let marks = alert_marks(
        &github_plugins(),
        &model_with_alert(each_alert_for("github", "branch", AlertLevel::Warn)),
    );
    // The branch resource is the repos view's children.
    assert_eq!(marks.get("github:repos").map(|m| m.open), Some(1));
    assert!(!marks.contains_key("github:issues") && !marks.contains_key("github:pulls"));
}

fn tool<'a>(rail: &'a [RailToolVm], id: &str) -> &'a RailToolVm {
    rail.iter()
        .find(|tool| tool.id == id)
        .unwrap_or_else(|| panic!("the rail has no tool {id}"))
}

/// The accessible label of the GitHub issues tool with `alerts` open (the
/// worst level and how many, each about issues) while its plugin does or does
/// not need attention.
fn label(alerts: Option<(AlertLevel, u32)>, attention: bool) -> String {
    let state = if attention {
        needs_auth()
    } else {
        PluginState::Ready
    };
    let mut model = loaded_with(with_state(github_status(), state));
    let open: Vec<Alert> = match alerts {
        None => vec![],
        Some((level, n)) => (1..=n)
            .map(|n| {
                let mut a = each_alert_for("github", "issue", AlertLevel::Warn);
                a.id = common::monitors::alert_id(n);
                // One carries the worst level; the rest are warn.
                a.level = if n == 1 { level } else { AlertLevel::Warn };
                a
            })
            .collect(),
    };
    model.apply(Action::MonitorsLoaded {
        monitors: vec![monitor("m1")],
        alerts: open,
        capped: false,
    });
    tool(
        &rail_tools(&model, &IconCache::default(), &[]),
        "github:issues",
    )
    .accessible_label()
}

#[test]
fn the_accessible_label_says_the_alerts_beside_the_state() {
    assert_eq!(label(None, false), "Issues (GitHub)");
    assert_eq!(label(None, true), "Issues (GitHub, needs attention)");
    assert_eq!(
        label(Some((AlertLevel::Warn, 1)), false),
        "Issues (GitHub, 1 open alert)"
    );
    assert_eq!(
        label(Some((AlertLevel::Alert, 2)), true),
        "Issues (GitHub, needs attention, 2 open alerts)"
    );
}

#[test]
fn nothing_is_marked_while_the_lists_are_not_known() {
    let mut model = MonitorsModel::default();
    model.apply_event(&EventKind::AlertRaised(each_alert_for(
        "github",
        "pull_request",
        AlertLevel::Warn,
    )));
    assert!(!model.known());
    assert!(alert_marks(&github_plugins(), &model).is_empty());
}

#[test]
fn a_level_is_drawn_in_its_token() {
    assert_eq!(level_token(AlertLevel::Warn), "status-warn");
    assert_eq!(level_token(AlertLevel::Alert), "status-error");
}
