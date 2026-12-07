//! What a raised alert says, in the status bar and in the operating system's
//! notification. Every text is one clean line from text a stranger may have
//! typed (a monitor's label, an alert's message, a record's title), cut to a
//! bound. A burst is one line and a few notifications, never one for each.

use smithagents_core::monitor::{Alert, AlertLevel, Monitor};

use crate::notifier::OsNotice;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// The most notifications of their own one dispatch gives the operating system.
pub const MAX_OS_NOTICES: usize = 3;
pub const OS_NOTICE_BODY_CHARS: usize = 200;
pub const MORE_TITLE: &str = "More alerts";
/// The tag of the one notification that counts the rest of a burst.
pub const MORE_TAG: &str = "alerts-more";
/// The most characters of a message in the status bar's line.
const LINE_MESSAGE_CHARS: usize = 256;

/// One raised alert, ready to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertNotice {
    pub tag: String,
    pub title: String,
    pub body: String,
    pub line: String,
}

fn level_word(level: AlertLevel) -> &'static str {
    match level {
        AlertLevel::Warn => "Warn",
        AlertLevel::Alert => "Alert",
    }
}

/// The alert's message as one line of at most `max` characters; when that is
/// nothing, the record's title, else the level.
fn message_text(alert: &Alert, max: usize) -> String {
    let message = shown_text(&alert.message, max);
    if !message.is_empty() {
        return message;
    }
    let title = alert
        .record
        .as_ref()
        .map(|record| shown_text(&record.title, max))
        .unwrap_or_default();
    if title.is_empty() {
        level_word(alert.level).to_owned()
    } else {
        title
    }
}

/// `monitor` is the monitor the model holds for `alert.monitor_id`, if any.
pub fn notice_of(alert: &Alert, monitor: Option<&Monitor>) -> AlertNotice {
    let level = level_word(alert.level);
    let label = monitor
        .map(|monitor| shown_text(&monitor.label, MAX_SHOWN_LABEL_CHARS))
        .unwrap_or_default();
    let title = if label.is_empty() {
        level.to_owned()
    } else {
        format!("{level}: {label}")
    };
    AlertNotice {
        tag: format!("alert-{}", alert.id),
        title,
        body: message_text(alert, OS_NOTICE_BODY_CHARS),
        line: format!("{level}: {}", message_text(alert, LINE_MESSAGE_CHARS)),
    }
}

/// The one status-bar line for a burst of `total` alerts told, of which
/// `notices` are the ones held (`total` can be larger than the list: the model
/// keeps at most `MAX_NEWS`). `None` for `total == 0`, and for one alert with
/// no notice to say it by.
pub fn status_line(notices: &[AlertNotice], total: u64) -> Option<String> {
    match (total, notices.first()) {
        (0, _) | (1, None) => None,
        (1, Some(only)) => Some(only.line.clone()),
        _ => Some(format!("{total} new alerts, in Alerts")),
    }
}

/// The notifications to post: the first [`MAX_OS_NOTICES`] of `notices`, then,
/// when `total` is more, one that counts the rest (`total - posted`).
pub fn os_notices(notices: &[AlertNotice], total: u64) -> Vec<OsNotice> {
    let mut posted: Vec<OsNotice> = notices
        .iter()
        .take(MAX_OS_NOTICES)
        .map(|notice| OsNotice {
            tag: notice.tag.clone(),
            title: notice.title.clone(),
            body: notice.body.clone(),
        })
        .collect();
    let rest = total.saturating_sub(posted.len() as u64);
    if rest > 0 && !posted.is_empty() {
        posted.push(OsNotice {
            tag: MORE_TAG.to_owned(),
            title: MORE_TITLE.to_owned(),
            body: format!("{rest} more new alerts. Open Alerts to read them."),
        });
    }
    posted
}
