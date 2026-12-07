//! What the Alerts entry says: its rows, as view models. Pure: no window,
//! no clock (`now` and the zone are given). Every text a service sent (a
//! monitor's label, an alert's message, a record's title, a note) is one
//! clean, cut line; a level and a state are chips in the design's tones.

mod common;

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use common::monitors::{alert, monitor};
use common::tools::github_status;
use smithagents_app::alerts_vm::{
    alert_rows, alerts_button_label, alerts_of_text, level_token, monitor_rows, open_not_muted,
    CAP_TEXT, NO_ALERTS_TEXT, UNREAD_TEXT,
};
use smithagents_app::model::{Action, ShellModel};
use smithagents_app::monitors::MonitorsModel;
use smithagents_app::plugins_model::PluginsModel;
use smithagents_app::table_vm::{tone_token, Cell};
use smithagents_app::tools_vm::{MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use smithagents_core::monitor::{
    Alert, AlertLevel, AlertRecord, Monitor, MonitorOrigin, MonitorState, MonitorTarget,
};

/// The moment the rows are read, and where a person is: UTC.
const NOW_TEXT: &str = "2026-12-06T08:30:00Z";
/// A mute's end, as a person in UTC reads it: `Dec 6, 2026, 9:15 AM`.
const MUTE_END_TEXT: &str = "2026-12-06T09:15:00Z";

fn at(text: &str) -> DateTime<Utc> {
    text.parse()
        .unwrap_or_else(|e| panic!("{text} is a time: {e}"))
}

fn now() -> DateTime<Utc> {
    at(NOW_TEXT)
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap_or_else(|| panic!("zero is an offset"))
}

/// What the model holds after a load of these lists.
fn model_of(monitors: Vec<Monitor>, alerts: Vec<Alert>) -> MonitorsModel {
    let mut model = MonitorsModel::default();
    model.load(monitors, alerts, false);
    model
}

/// Monitor `m1` and one alert for each of `levels`, in this order.
fn model_with(levels: &[(AlertLevel, bool)]) -> MonitorsModel {
    let alerts = levels
        .iter()
        .zip(1_u32..)
        .map(|(&(level, muted), n)| {
            let mut a = alert(n, "m1");
            a.level = level;
            a.muted = muted;
            a
        })
        .collect();
    model_of(vec![monitor("m1")], alerts)
}

/// The plugins of a daemon that has GitHub (its resources are `issue`,
/// `pull_request`, `repository` and `branch`).
fn plugins() -> PluginsModel {
    let mut model = ShellModel::new();
    model.apply(Action::PluginsLoaded {
        plugins: vec![github_status()],
        tools: github_status().tools,
    });
    model.plugins().clone()
}

/// Alert `n`, opened `seconds` before now.
fn opened_ago(n: u32, seconds: i64) -> Alert {
    let mut a = alert(n, "m1");
    a.opened_at = now() - TimeDelta::seconds(seconds);
    a
}

fn muted(mut a: Alert, until: Option<&str>) -> Alert {
    a.muted = true;
    a.muted_until = until.map(at);
    a
}

fn evaluated_ago(id: &str, seconds: i64) -> Monitor {
    let mut m = monitor(id);
    m.evaluated_at = Some(now() - TimeDelta::seconds(seconds));
    m
}

fn chip(label: &str, token: &'static str) -> Cell {
    Cell::Chip {
        label: label.into(),
        token,
    }
}

#[test]
fn a_level_is_a_chip_in_its_tones_token() {
    let rows = alert_rows(
        &model_with(&[(AlertLevel::Warn, false), (AlertLevel::Alert, false)]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(rows[0].level, chip("Warn", "status-warn"));
    assert_eq!(rows[1].level, chip("Alert", "status-error"));
    assert_eq!(tone_token(Some("warn")), "status-warn");
    assert_eq!(tone_token(Some("error")), "status-error");
}

#[test]
fn a_monitor_turned_off_reads_off_whatever_state_it_was_stored_in() {
    let mut m = monitor("m1");
    m.state = MonitorState::Alert;
    m.enabled = false;
    let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), now(), utc());
    assert_eq!(rows[0].state, chip("Off", "muted-foreground"));
}

#[test]
fn the_states_take_the_designs_tones() {
    for (state, text, token) in [
        (MonitorState::Ok, "OK", "status-ok"),
        (MonitorState::Warn, "Warn", "status-warn"),
        (MonitorState::Alert, "Alert", "status-error"),
        (MonitorState::NoData, "No data", "muted-foreground"),
    ] {
        let mut m = monitor("m1");
        m.state = state;
        let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), now(), utc());
        assert_eq!(rows[0].state, chip(text, token), "{text}");
    }
}

#[test]
fn an_alert_of_an_unloaded_plugin_names_where_it_is_from() {
    let mut a = alert(1, "m1");
    a.record = Some(AlertRecord {
        plugin_id: "octo-plugin".into(),
        resource: "issue".into(),
        id: "7".into(),
        title: "Fix the build".into(),
    });
    let rows = alert_rows(
        &model_of(vec![monitor("m1")], vec![a]),
        &PluginsModel::default(),
        now(),
        utc(),
    );
    assert_eq!(rows[0].record, "octo-plugin: Fix the build");
}

#[test]
fn text_from_a_service_is_one_clean_cut_line_in_every_row() {
    let dirty = "a\u{202e}b\nc\u{200b}d".to_owned() + &"x".repeat(5_000);
    let mut m = monitor("m1");
    m.label = dirty.clone();
    m.notes = vec![dirty.clone()];
    let mut a = alert(1, "m1");
    a.message = dirty.clone();
    a.record = Some(AlertRecord {
        plugin_id: "p".into(),
        resource: "r".into(),
        id: "1".into(),
        title: dirty,
    });
    let model = model_of(vec![m], vec![a]);
    let alerts = alert_rows(&model, &plugins(), now(), utc());
    let monitors = monitor_rows(&model, &plugins(), now(), utc());
    for text in [
        &alerts[0].message,
        &alerts[0].monitor,
        &alerts[0].record,
        &monitors[0].label,
        &monitors[0].notes[0],
    ] {
        assert!(!text.contains(['\n', '\u{202e}', '\u{200b}']));
        // The record line is a plugin name (<= 128) plus a title (<= 128).
        assert!(text.chars().count() <= MAX_SHOWN_MESSAGE_CHARS + 1);
    }
    // A label and a record's title are cut at the label bound, a message and
    // a note at the message bound.
    assert_eq!(alerts[0].monitor.chars().count(), MAX_SHOWN_LABEL_CHARS);
    assert_eq!(monitors[0].label.chars().count(), MAX_SHOWN_LABEL_CHARS);
    assert_eq!(alerts[0].message.chars().count(), MAX_SHOWN_MESSAGE_CHARS);
    assert_eq!(
        monitors[0].notes[0].chars().count(),
        MAX_SHOWN_MESSAGE_CHARS
    );
    assert!(alerts[0].record.chars().count() <= 1 + 2 + MAX_SHOWN_LABEL_CHARS);
    assert!(alerts[0].message.starts_with("a b c d"));
}

#[test]
fn ages_and_mutes_read_as_the_texts_table_says() {
    // Opened 3h before `now`, 20s before, a muted alert with and without
    // muted_until; a monitor evaluated 5m before and never.
    let rows = alert_rows(
        &model_of(
            vec![monitor("m1")],
            vec![
                opened_ago(1, 3 * 3600),
                opened_ago(2, 20),
                muted(opened_ago(3, 60), Some(MUTE_END_TEXT)),
                muted(opened_ago(4, 60), None),
            ],
        ),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(rows[0].open_for, "Open for 3h");
    assert_eq!(rows[1].open_for, "Just opened");
    assert_eq!(
        rows[2].mute.as_deref(),
        Some("Muted until Dec 6, 2026, 9:15 AM")
    );
    assert_eq!(rows[3].mute.as_deref(), Some("Muted"));
    assert_eq!(rows[0].mute, None);
    assert_eq!(
        rows.iter().map(|r| r.muted).collect::<Vec<_>>(),
        [false, false, true, true]
    );
    let m = monitor_rows(
        &model_of(vec![evaluated_ago("m1", 300), monitor("m2")], vec![]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(
        (m[0].checked.as_str(), m[1].checked.as_str()),
        ("Checked 5m ago", "")
    );
    let just_now = monitor_rows(
        &model_of(vec![evaluated_ago("m1", 10)], vec![]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(just_now[0].checked, "Checked now");
}

#[test]
fn a_monitors_mute_reads_like_an_alerts() {
    let mut until = monitor("m1");
    until.muted = true;
    until.muted_until = Some(at(MUTE_END_TEXT));
    let mut forever = monitor("m2");
    forever.muted = true;
    let rows = monitor_rows(
        &model_of(vec![until, forever, monitor("m3")], vec![]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(
        rows[0].mute.as_deref(),
        Some("Muted until Dec 6, 2026, 9:15 AM")
    );
    assert_eq!(rows[1].mute.as_deref(), Some("Muted"));
    assert_eq!(rows[2].mute, None);
    assert_eq!(
        rows.iter().map(|r| r.muted).collect::<Vec<_>>(),
        [true, true, false]
    );
}

#[test]
fn a_plugins_monitor_is_not_editable_and_a_persons_is() {
    let mut plugin_owned = monitor("github:review-waiting");
    plugin_owned.origin = MonitorOrigin::Plugin {
        plugin_id: "github".into(),
    };
    let rows = monitor_rows(
        &model_of(vec![plugin_owned, monitor("m2")], vec![]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!((rows[0].editable, rows[1].editable), (false, true));
}

#[test]
fn notes_are_kept_in_order_and_at_most_eight() {
    let mut m = monitor("m1");
    m.notes = (0..9).map(|n| format!("note {n}")).collect();
    let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), now(), utc());
    assert_eq!(rows[0].notes.len(), 8);
    assert_eq!(rows[0].notes[0], "note 0");
    assert_eq!(rows[0].notes[7], "note 7");
}

#[test]
fn a_note_of_only_hidden_characters_draws_no_line_and_takes_no_place() {
    let mut m = monitor("m1");
    // Nine notes: a hidden one first, then eight that are read.
    m.notes = std::iter::once("\u{200b}\u{202e}".to_owned())
        .chain((1..=8).map(|n| format!("note {n}")))
        .collect();
    let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), now(), utc());
    assert_eq!(rows[0].notes.len(), 8);
    assert!(rows[0].notes.iter().all(|note| !note.is_empty()));
    assert_eq!(rows[0].notes[0], "note 1");
    assert_eq!(rows[0].notes[7], "note 8");
}

#[test]
fn a_target_names_its_plugin_and_resource_or_its_shape() {
    let mut loaded = monitor("m1");
    loaded.target = MonitorTarget::Resource {
        plugin_id: "github".into(),
        resource: "pull_request".into(),
    };
    let mut unloaded = monitor("m2");
    unloaded.target = MonitorTarget::Resource {
        plugin_id: "octo-plugin".into(),
        resource: "issue".into(),
    };
    let mut shaped = monitor("m3");
    shaped.target = MonitorTarget::Shape {
        shape: "ticket".into(),
    };
    let rows = monitor_rows(
        &model_of(vec![loaded, unloaded, shaped], vec![]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(rows[0].target, "GitHub: Pull requests");
    assert_eq!(rows[1].target, "octo-plugin: issue");
    assert_eq!(rows[2].target, "shape ticket");
}

#[test]
fn rows_say_which_monitor_and_keep_the_models_order() {
    let mut a = alert(1, "gone");
    a.message = "first".into();
    let mut b = alert(2, "m1");
    b.message = "second".into();
    let mut monitors = vec![monitor("m2"), monitor("m1")];
    monitors[1].label = "Reviews waiting".into();
    monitors[0].open_alerts = 4;
    let model = model_of(monitors, vec![a, b]);
    let alerts = alert_rows(&model, &plugins(), now(), utc());
    // The model's order, not sorted; a monitor the model does not hold is named by its id.
    assert_eq!(alerts[0].monitor, "gone");
    assert_eq!(alerts[1].monitor, "Reviews waiting");
    assert_eq!(alerts[0].id, model.alerts()[0].id);
    assert_eq!(alerts[0].record, "");
    let rows = monitor_rows(&model, &plugins(), now(), utc());
    assert_eq!((rows[0].id.as_str(), rows[1].id.as_str()), ("m2", "m1"));
    assert_eq!(rows[0].open_alerts, 4);
    assert!(rows[0].enabled);
}

#[test]
fn a_row_reads_aloud_as_one_sentence() {
    let mut warn = muted(opened_ago(1, 3 * 3600), Some(MUTE_END_TEXT));
    warn.message = "Fix the build has waited".into();
    let mut m = monitor("m1");
    m.label = "Reviews waiting".into();
    let rows = alert_rows(&model_of(vec![m], vec![warn]), &plugins(), now(), utc());
    assert_eq!(
        rows[0].accessible_label(),
        "Warn: Fix the build has waited, Reviews waiting, Open for 3h, Muted until Dec 6, 2026, 9:15 AM"
    );
    let mut plain_alert = opened_ago(2, 20);
    plain_alert.level = AlertLevel::Warn;
    plain_alert.message = "Build is red".into();
    let mut plain_monitor = monitor("m1");
    plain_monitor.label = "Builds".into();
    let plain = alert_rows(
        &model_of(vec![plain_monitor], vec![plain_alert]),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(
        plain[0].accessible_label(),
        "Warn: Build is red, Builds, Just opened"
    );
}

#[test]
fn a_monitor_row_reads_aloud_as_one_sentence() {
    let mut busy = evaluated_ago("m1", 300);
    busy.label = "Reviews waiting".into();
    busy.state = MonitorState::Warn;
    busy.open_alerts = 3;
    busy.muted = true;
    let mut off = monitor("m2");
    off.label = "Builds".into();
    off.enabled = false;
    let rows = monitor_rows(&model_of(vec![busy, off], vec![]), &plugins(), now(), utc());
    assert_eq!(
        rows[0].accessible_label(),
        "Reviews waiting, GitHub: pulls, Warn, 3 open, Checked 5m ago, Muted"
    );
    assert_eq!(rows[1].accessible_label(), "Builds, GitHub: pulls, Off");
}

#[test]
fn the_rails_count_and_tone_leave_out_what_is_muted() {
    let tally = |levels: &[(AlertLevel, bool)]| open_not_muted(&model_with(levels));
    assert_eq!(tally(&[]), (0, None));
    assert_eq!(
        tally(&[(AlertLevel::Warn, false)]),
        (1, Some(AlertLevel::Warn))
    );
    assert_eq!(
        tally(&[
            (AlertLevel::Warn, false),
            (AlertLevel::Alert, false),
            (AlertLevel::Alert, true)
        ]),
        (2, Some(AlertLevel::Alert))
    );
    // Only muted alerts: they are listed, but they count for nothing.
    assert_eq!(tally(&[(AlertLevel::Alert, true)]), (0, None));
    assert_eq!(level_token(AlertLevel::Warn), "status-warn");
    assert_eq!(level_token(AlertLevel::Alert), "status-error");
}

#[test]
fn an_alert_under_a_muted_monitor_reads_muted_before_the_re_read() {
    // The monitor was muted and the alert's own copy has not been read again:
    // the row says what the daemon will say, with the monitor's end time.
    let mut m1 = monitor("m1");
    m1.muted = true;
    m1.muted_until = Some(at(MUTE_END_TEXT));
    let mut m2 = monitor("m2");
    m2.muted = true;
    let rows = alert_rows(
        &model_of(
            vec![m1, m2, monitor("m3")],
            vec![alert(1, "m1"), alert(2, "m2"), alert(3, "m3")],
        ),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(
        rows[0].mute.as_deref(),
        Some("Muted until Dec 6, 2026, 9:15 AM")
    );
    assert_eq!(rows[1].mute.as_deref(), Some("Muted"));
    assert_eq!(rows[2].mute, None);
    assert!(rows[0]
        .accessible_label()
        .ends_with(", Muted until Dec 6, 2026, 9:15 AM"));
    // The alert's own mute is the one it says when it has one.
    let mut own = monitor("m1");
    own.muted = true;
    let rows = alert_rows(
        &model_of(
            vec![own],
            vec![muted(alert(1, "m1"), Some("2026-12-06T10:00:00Z"))],
        ),
        &plugins(),
        now(),
        utc(),
    );
    assert_eq!(
        rows[0].mute.as_deref(),
        Some("Muted until Dec 6, 2026, 10:00 AM")
    );
}

#[test]
fn the_rails_count_leaves_out_what_a_muted_monitor_covers() {
    let mut m1 = monitor("m1");
    m1.muted = true;
    let model = model_of(
        vec![m1, monitor("m2")],
        vec![alert(1, "m1"), alert(2, "m2")],
    );
    assert_eq!(open_not_muted(&model), (1, Some(AlertLevel::Warn)));
}

#[test]
fn the_button_counts_nothing_while_the_lists_are_not_known() {
    // A raise before the first load is held for the load, but the lists are
    // not known: the button says nothing yet, as the rail's dots do.
    let mut model = ShellModel::new();
    model.apply(Action::MonitorsReadStarted);
    model.apply(common::monitors::event(
        5,
        smithagents_core::event::EventKind::AlertRaised(alert(7, "m1")),
    ));
    assert!(!model.monitors().known());
    assert_eq!(model.monitors().alerts().len(), 1);
    assert_eq!(open_not_muted(model.monitors()), (0, None));
}

#[test]
fn the_sentences_are_the_texts_tables() {
    assert_eq!(
        alerts_of_text("this computer"),
        "Alerts and monitors of the daemon on this computer."
    );
    assert_eq!(alerts_button_label(0), "Alerts");
    assert_eq!(alerts_button_label(3), "Alerts (3 open)");
    assert_eq!(NO_ALERTS_TEXT, "No open alerts.");
    assert_eq!(UNREAD_TEXT, "Alerts and monitors could not be read: ");
    assert_eq!(CAP_TEXT, "Showing the newest 1,000 open alerts.");
}
