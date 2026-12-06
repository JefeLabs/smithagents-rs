//! What a raised alert says, in the status bar and in the operating
//! system's notification: one clean line from text a stranger may have
//! typed, the level first, and a burst counted rather than repeated.
//!
//! Pure: no window, no clock. The counter that decides what is a burst is
//! the watch's (`monitors_tell.rs`).

mod common;

use common::monitors::{alert, monitor};
use smithagents_app::alert_notice_vm::{
    notice_of, os_notices, status_line, MAX_OS_NOTICES, MORE_TITLE, OS_NOTICE_BODY_CHARS,
};
use smithagents_core::monitor::{Alert, AlertLevel, AlertRecord, Monitor};

fn alert_with(level: AlertLevel, message: &str) -> Alert {
    let mut a = alert(1, "m1");
    a.level = level;
    a.message = message.into();
    a
}

fn monitor_labelled(label: &str) -> Monitor {
    let mut m = monitor("m1");
    m.label = label.into();
    m
}

fn with_record_title(mut a: Alert, title: &str) -> Alert {
    a.record = Some(AlertRecord {
        plugin_id: "github".into(),
        resource: "pulls".into(),
        id: "42".into(),
        title: title.into(),
    });
    a
}

#[test]
fn a_notice_names_the_level_the_monitor_and_the_message() {
    let n = notice_of(
        &alert_with(AlertLevel::Warn, "Fix the build has waited"),
        Some(&monitor_labelled("Reviews waiting")),
    );
    assert_eq!(n.line, "Warn: Fix the build has waited");
    assert_eq!(n.title, "Warn: Reviews waiting");
    assert_eq!(n.body, "Fix the build has waited");
    assert!(n.tag.starts_with("alert-"));
    assert_eq!(n.tag, format!("alert-{}", alert(1, "m1").id));
    let n = notice_of(&alert_with(AlertLevel::Alert, "Down"), None);
    assert_eq!(n.line, "Alert: Down");
}

#[test]
fn a_message_with_hidden_characters_is_one_clean_line_everywhere() {
    let n = notice_of(
        &alert_with(AlertLevel::Alert, "pay\u{202e}load\nsecond line\t\u{200b}x"),
        None,
    );
    for text in [&n.line, &n.title, &n.body] {
        assert!(!text.contains('\n') && !text.contains('\u{202e}') && !text.contains('\u{200b}'));
    }
    assert_eq!(n.title, "Alert");
    assert_eq!(n.line, "Alert: pay load second line x");
    // The monitor's label is a stranger's too.
    let labelled = notice_of(
        &alert_with(AlertLevel::Warn, "m"),
        Some(&monitor_labelled("one\u{202e}\ntwo")),
    );
    assert_eq!(labelled.title, "Warn: one two");
    let long = notice_of(&alert_with(AlertLevel::Warn, &"x".repeat(5_000)), None);
    assert!(long.body.chars().count() <= OS_NOTICE_BODY_CHARS);
    assert!(long.line.chars().count() < 300);
}

#[test]
fn a_message_that_is_nothing_is_the_records_title_else_the_level() {
    let blank = alert_with(AlertLevel::Warn, " \u{200b}\n");
    let n = notice_of(&with_record_title(blank.clone(), "Fix the build"), None);
    assert_eq!(n.line, "Warn: Fix the build");
    assert_eq!(n.body, "Fix the build");
    let n = notice_of(&blank, None);
    assert_eq!(n.line, "Warn: Warn");
    assert_eq!(n.body, "Warn");
    // A label that is nothing after cleaning is no label.
    let n = notice_of(&blank, Some(&monitor_labelled("\u{200b}")));
    assert_eq!(n.title, "Warn");
}

#[test]
fn a_burst_is_one_line_and_three_notices_and_a_count() {
    let notices: Vec<_> = (0..7).map(|n| notice_of(&alert(n, "m1"), None)).collect();
    assert_eq!(MAX_OS_NOTICES, 3);
    assert_eq!(
        status_line(&notices, 7).as_deref(),
        Some("7 new alerts, in Alerts")
    );
    let posted = os_notices(&notices, 7);
    assert_eq!(posted.len(), 4);
    assert_eq!(posted[3].title, MORE_TITLE);
    assert_eq!(posted[3].title, "More alerts");
    assert_eq!(posted[3].tag, "alerts-more");
    assert_eq!(
        posted[3].body,
        "4 more new alerts. Open Alerts to read them."
    );
    assert_eq!(os_notices(&notices[..3], 3).len(), 3);
    // the total can be larger than the list the model kept (at most MAX_NEWS)
    let held: Vec<_> = notices.iter().take(3).cloned().collect();
    assert_eq!(
        os_notices(&held, 300)[3].body,
        "297 more new alerts. Open Alerts to read them."
    );
    assert_eq!(
        status_line(&held, 300).as_deref(),
        Some("300 new alerts, in Alerts")
    );
    assert_eq!(
        status_line(&notices[..1], 1).as_deref(),
        Some(notices[0].line.as_str())
    );
    assert_eq!(status_line(&[], 0), None);
    assert!(os_notices(&[], 0).is_empty());
}

#[test]
fn one_alert_with_no_notice_has_no_line() {
    // A lone count with nothing to say it by is no "1 new alerts".
    assert_eq!(status_line(&[], 1), None);
}
