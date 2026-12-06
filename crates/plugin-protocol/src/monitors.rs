//! A plugin's monitors: the manifest's `[[monitors]]`, and the rules every
//! monitor meets, a manifest's and a person's own alike. A monitor is a
//! filter this daemon keeps watching; nothing here evaluates one, and a
//! monitor changes nothing and starts nothing.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use smithagents_plugin_sdk::text::{hidden, line};

use crate::filter::{Filter, Span, MAX_FILTER_BYTES};
use crate::manifest::{check_text, is_dashed_name, Manifest, ManifestError, MAX_LABEL_CHARS};
use crate::views::shows_as_text;

// The limit a fixed sentence names is written once, as a macro that gives
// its number, so that the constant and the sentence cannot differ:
// `concat!` takes a literal, not a constant.
macro_rules! max_message_chars {
    () => {
        256
    };
}

/// The most monitors a plugin declares.
pub const MAX_MONITORS_PER_PLUGIN: usize = 16;
/// The most characters of a monitor's message, as written and as shown.
pub const MAX_MESSAGE_TEMPLATE_CHARS: usize = max_message_chars!();
/// The members every item has that a message may name besides its declared fields.
pub const MESSAGE_BUILT_INS: [&str; 4] = ["id", "title", "url", "updated_at"];
/// The one key a `count` monitor's message may name: how many records match.
pub const COUNT_KEY: &str = "count";

/// The most characters of a monitor id.
const MAX_MONITOR_ID_CHARS: usize = 32;
/// The most characters of a key a message names.
const MAX_MESSAGE_KEY_CHARS: usize = 64;

/// What a monitor alerts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorKind {
    /// Each record that matches its filter, one alert each.
    Each,
    /// How many records match its filter, one alert for the monitor.
    Count,
}

/// How loud an alert is: `Warn` is below `Alert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertLevel {
    Warn,
    Alert,
}

/// Which way a `count` monitor's thresholds point: `AtLeast` (the default)
/// alerts at or above them, `AtMost` at or below them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    AtLeast,
    AtMost,
}

/// `[[monitors]]`: over one resource of the plugin. Like every part of a
/// manifest, it can gain fields: outside this crate one is made by parsing,
/// not written out. A key it does not have is a `ManifestNote::UnknownField`
/// under `Manifest::parse` and refused by `Manifest::parse_strict`, as for
/// every table (no `deny_unknown_fields`). Its `Debug` is derived, as every
/// manifest declaration's (`ViewDecl`'s): its text is file text, never record
/// text, and is never logged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MonitorDecl {
    /// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`, unique in
    /// the plugin.
    pub id: String,
    pub label: String,
    /// A resource kind of the manifest.
    pub resource: String,
    /// The records it watches, in the one filter grammar ([`Filter`]), as
    /// the manifest writes it; [`Manifest::parse`] checks it with
    /// [`Filter::parse`] against the resource. Without one, every record.
    #[serde(default, rename = "where")]
    pub filter: Option<Value>,
    pub kind: MonitorKind,
    /// An `each` monitor's level, which it needs; a `count` monitor has none.
    #[serde(default)]
    pub level: Option<AlertLevel>,
    /// A `count` monitor's thresholds: at least one of the two.
    #[serde(default)]
    pub warn_at: Option<u32>,
    #[serde(default)]
    pub alert_at: Option<u32>,
    /// A `count` monitor's way of comparing; without one, `at_least`.
    #[serde(default)]
    pub compare: Option<Compare>,
    /// `for`: how long the condition must hold before the first alert, a
    /// [`Span`] as a filter writes one (`10m`).
    #[serde(default, rename = "for")]
    pub hold: Option<String>,
    /// How often an open alert is announced again, a [`Span`].
    #[serde(default)]
    pub renotify: Option<String>,
    /// What an alert says, with `{key}` placeholders.
    #[serde(default)]
    pub message: Option<String>,
}

/// The rules of a monitor, the same for a manifest's and a person's own.
#[derive(Debug, Clone, Copy)]
pub struct Rules<'a> {
    pub kind: MonitorKind,
    pub level: Option<AlertLevel>,
    pub warn_at: Option<u32>,
    pub alert_at: Option<u32>,
    pub compare: Option<Compare>,
    pub hold: Option<&'a str>,
    pub renotify: Option<&'a str>,
    pub message: Option<&'a str>,
}

/// What `check_rules` found fit: the spans in seconds, the compare resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckedRules {
    pub compare: Compare,
    pub hold_secs: Option<u64>,
    pub renotify_secs: Option<u64>,
}

/// The rule a monitor breaks. Declared in the order `check_rules` checks
/// them. A later build may have more: the set of variants can grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuleError {
    EachNeedsALevel,
    EachTakesNoThresholds,
    CountTakesNoLevel,
    CountNeedsAThreshold,
    ThresholdsOutOfOrder,
    BadHold,
    BadRenotify,
    BadMessage,
    CountMessageKeys,
    UnknownPlaceholder,
}

impl RuleError {
    /// The rule, in a fixed sentence that quotes nothing from the monitor.
    pub fn rule(self) -> &'static str {
        match self {
            RuleError::EachNeedsALevel => "an each monitor needs a level, warn or alert",
            RuleError::EachTakesNoThresholds => {
                "an each monitor takes no warn_at, alert_at or compare"
            }
            RuleError::CountTakesNoLevel => "a count monitor takes no level: its thresholds decide",
            RuleError::CountNeedsAThreshold => "a count monitor needs warn_at, alert_at or both",
            RuleError::ThresholdsOutOfOrder => {
                "warn_at must come before alert_at: not above it for at_least, not below it for at_most"
            }
            RuleError::BadHold => "for is a span: 1 to 9999 followed by m, h, d or w",
            RuleError::BadRenotify => "renotify is a span: 1 to 9999 followed by m, h, d or w",
            RuleError::BadMessage => concat!(
                "a message is at most ",
                max_message_chars!(),
                " characters, with no hidden character, and a brace is only ever part of a whole {key}, and is not blank"
            ),
            RuleError::CountMessageKeys => "a count monitor's message may only name {count}",
            RuleError::UnknownPlaceholder => "a message names a key the resource does not declare",
        }
    }
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.rule())
    }
}

impl std::error::Error for RuleError {}

/// `declared` are the resource's field keys (empty for a shape: only the built-ins).
///
/// # Errors
///
/// The first rule `rules` breaks, as its [`RuleError`], checked in the enum's
/// order: `EachNeedsALevel`, `EachTakesNoThresholds`, `CountTakesNoLevel`,
/// `CountNeedsAThreshold`, `ThresholdsOutOfOrder`, `BadHold`, `BadRenotify`,
/// `BadMessage`, `CountMessageKeys`, `UnknownPlaceholder`.
pub fn check_rules(rules: &Rules<'_>, declared: &[&str]) -> Result<CheckedRules, RuleError> {
    let compare = check_level(rules)?;
    let hold_secs = span_secs(rules.hold, RuleError::BadHold)?;
    let renotify_secs = span_secs(rules.renotify, RuleError::BadRenotify)?;
    if let Some(template) = rules.message {
        check_message(rules.kind, template, declared)?;
    }
    Ok(CheckedRules {
        compare,
        hold_secs,
        renotify_secs,
    })
}

/// The level or the thresholds `rules` gives its kind, and the compare they
/// resolve to.
fn check_level(rules: &Rules<'_>) -> Result<Compare, RuleError> {
    let compare = rules.compare.unwrap_or(Compare::AtLeast);
    let thresholds = rules.warn_at.is_some() || rules.alert_at.is_some();
    match rules.kind {
        MonitorKind::Each if rules.level.is_none() => Err(RuleError::EachNeedsALevel),
        MonitorKind::Each if thresholds || rules.compare.is_some() => {
            Err(RuleError::EachTakesNoThresholds)
        }
        MonitorKind::Count if rules.level.is_some() => Err(RuleError::CountTakesNoLevel),
        MonitorKind::Count if !thresholds => Err(RuleError::CountNeedsAThreshold),
        MonitorKind::Count => match (rules.warn_at, rules.alert_at) {
            (Some(warn), Some(alert)) if !in_order(compare, warn, alert) => {
                Err(RuleError::ThresholdsOutOfOrder)
            }
            _ => Ok(compare),
        },
        MonitorKind::Each => Ok(compare),
    }
}

/// Whether `warn` comes before `alert` as `compare` counts: not above it for
/// `AtLeast`, not below it for `AtMost`.
fn in_order(compare: Compare, warn: u32, alert: u32) -> bool {
    match compare {
        Compare::AtLeast => warn <= alert,
        Compare::AtMost => warn >= alert,
    }
}

/// The seconds of the span `text`, if there is one; `bad` when it is not a
/// span.
fn span_secs(text: Option<&str>, bad: RuleError) -> Result<Option<u64>, RuleError> {
    text.map(|text| Span::parse(text).map(|span| span.secs).ok_or(bad))
        .transpose()
}

/// That `template` is a message a monitor of `kind` may have: a `count`
/// monitor's names only `{count}`, an `each` monitor's only `declared` keys
/// and the built-ins.
fn check_message(kind: MonitorKind, template: &str, declared: &[&str]) -> Result<(), RuleError> {
    if template.trim().is_empty() {
        return Err(RuleError::BadMessage);
    }
    let keys = message_keys(template)?;
    let known = |key: &&str| declared.contains(key) || MESSAGE_BUILT_INS.contains(key);
    match kind {
        MonitorKind::Count if keys.iter().any(|key| *key != COUNT_KEY) => {
            Err(RuleError::CountMessageKeys)
        }
        MonitorKind::Each if !keys.iter().all(known) => Err(RuleError::UnknownPlaceholder),
        MonitorKind::Count | MonitorKind::Each => Ok(()),
    }
}

/// The `{key}`s of `template`.
///
/// # Errors
///
/// [`RuleError::BadMessage`] for a brace that is not a whole `{key}`
/// (`^[a-z][a-z0-9_]{0,63}$`), or a template over 256 characters or holding a
/// hidden character (`smithagents_plugin_sdk::text::hidden`).
pub fn message_keys(template: &str) -> Result<Vec<&str>, RuleError> {
    if template.chars().count() > MAX_MESSAGE_TEMPLATE_CHARS || template.chars().any(hidden) {
        return Err(RuleError::BadMessage);
    }
    let mut keys = Vec::new();
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        let (key, len) = placeholder(&rest[at..]).ok_or(RuleError::BadMessage)?;
        keys.push(key);
        rest = &rest[at + len..];
    }
    Ok(keys)
}

/// The key of the whole `{key}` that `text` starts with, and the bytes the
/// placeholder takes; `None` when `text` does not start with one.
fn placeholder(text: &str) -> Option<(&str, usize)> {
    let inner = text.strip_prefix('{')?;
    let key = &inner[..inner.find('}')?];
    is_message_key(key).then_some((key, key.len() + 2))
}

/// `^[a-z][a-z0-9_]{0,63}$`: the form of a field key.
fn is_message_key(key: &str) -> bool {
    let b = key.as_bytes();
    b.len() <= MAX_MESSAGE_KEY_CHARS
        && b.first().is_some_and(u8::is_ascii_lowercase)
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// `template` with each `{key}` replaced by `value(key)` (`None`: nothing), then
/// made one line and cut by `smithagents_plugin_sdk::text::line(&text, MAX_MESSAGE_TEMPLATE_CHARS)`.
/// A brace that is not part of a whole `{key}` is kept as it is, and what a
/// value holds is never read as a placeholder.
pub fn render_message(template: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        match placeholder(rest) {
            Some((key, len)) => {
                if let Some(shown) = value(key) {
                    text.push_str(&shown);
                }
                rest = &rest[len..];
            }
            None => {
                text.push('{');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    line(&text, MAX_MESSAGE_TEMPLATE_CHARS)
}

/// Whether every text in a filter is shown text: none blank, none with a hidden
/// character. The check a view's `where` gets (`views.rs`' `shows_as_text`, made
/// `pub(crate)` and called here), for a person's filter too.
pub fn filter_shows_as_text(raw: &Value) -> bool {
    shows_as_text(raw)
}

/// The manifest's `[[monitors]]` against its own resources. Runs once their
/// fields are checked, so that the fields a role or a parent makes
/// filterable are.
pub(crate) fn check_monitors(m: &Manifest) -> Result<(), ManifestError> {
    if m.monitors().len() > MAX_MONITORS_PER_PLUGIN {
        return Err(ManifestError::TooManyMonitors);
    }
    let mut seen = HashSet::new();
    for (i, d) in m.monitors().iter().enumerate() {
        if !is_monitor_id(&d.id) {
            return Err(ManifestError::BadMonitorId(d.id.clone()));
        }
        if !seen.insert(d.id.as_str()) {
            return Err(ManifestError::DuplicateMonitorId(d.id.clone()));
        }
        check_monitor(i, d, m)?;
    }
    Ok(())
}

/// The monitor `d`, the `i`th of `m`, whose id is checked: its label, its
/// resource, its filter and its rules.
fn check_monitor(i: usize, d: &MonitorDecl, m: &Manifest) -> Result<(), ManifestError> {
    check_text(&d.label, MAX_LABEL_CHARS, || format!("monitors[{i}].label"))?;
    let monitor = || d.id.clone();
    let r = m
        .resource(&d.resource)
        .ok_or_else(|| ManifestError::MonitorResource { monitor: monitor() })?;
    if let Some(raw) = &d.filter {
        Filter::parse(raw, r).map_err(|why| ManifestError::MonitorFilter {
            monitor: monitor(),
            why,
        })?;
        if !filter_shows_as_text(raw) {
            return Err(ManifestError::MonitorFilterText { monitor: monitor() });
        }
        // As a client sends it: compact JSON.
        if raw.to_string().len() > MAX_FILTER_BYTES {
            return Err(ManifestError::MonitorFilterTooLong { monitor: monitor() });
        }
    }
    // A count monitor's message names only the count, never a field.
    let declared: Vec<&str> = match d.kind {
        MonitorKind::Each => r.fields.iter().map(|f| f.key.as_str()).collect(),
        MonitorKind::Count => Vec::new(),
    };
    check_rules(&rules_of(d), &declared).map_err(|why| ManifestError::BadMonitor {
        monitor: monitor(),
        why,
    })?;
    Ok(())
}

/// The rules the declaration `d` writes.
fn rules_of(d: &MonitorDecl) -> Rules<'_> {
    Rules {
        kind: d.kind,
        level: d.level,
        warn_at: d.warn_at,
        alert_at: d.alert_at,
        compare: d.compare,
        hold: d.hold.as_deref(),
        renotify: d.renotify.as_deref(),
        message: d.message.as_deref(),
    }
}

/// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`.
fn is_monitor_id(id: &str) -> bool {
    id.len() <= MAX_MONITOR_ID_CHARS && is_dashed_name(id)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_filter_shows_as_text_when_no_text_is_blank_or_hidden() {
        assert!(filter_shows_as_text(&json!({"status": ["open"]})));
        assert!(!filter_shows_as_text(&json!({"status": ["a\u{202e}b"]})));
        assert!(!filter_shows_as_text(&json!({"status": [" "]})));
    }

    #[test]
    fn a_message_names_whole_keys_only() {
        assert_eq!(message_keys("{a}{b_1}"), Ok(vec!["a", "b_1"]));
        assert_eq!(message_keys("no key here"), Ok(vec![]));
        let longest = "x".repeat(MAX_MESSAGE_TEMPLATE_CHARS);
        assert_eq!(message_keys(&longest), Ok(vec![]));
        let too_long = "x".repeat(MAX_MESSAGE_TEMPLATE_CHARS + 1);
        for bad in ["{}", "{A}", "{a b}", "}", "{a", "a\u{202e}b", &too_long] {
            assert_eq!(message_keys(bad), Err(RuleError::BadMessage), "{bad:?}");
        }
    }

    #[test]
    fn a_brace_that_is_no_key_is_rendered_as_it_is() {
        let value = |k: &str| (k == "a").then(|| "{a}".to_owned());
        assert_eq!(render_message("{a} {} {A} }", &value), "{a} {} {A} }");
    }

    #[test]
    fn each_rule_is_refused_with_its_error() {
        let each = Rules {
            kind: MonitorKind::Each,
            level: Some(AlertLevel::Alert),
            warn_at: None,
            alert_at: None,
            compare: None,
            hold: None,
            renotify: None,
            message: Some("{title} {state}"),
        };
        let count = Rules {
            kind: MonitorKind::Count,
            level: None,
            alert_at: Some(1),
            message: None,
            ..each
        };
        let cases: [(Rules<'_>, &[&str], RuleError); 6] = [
            (
                Rules {
                    level: None,
                    ..each
                },
                &["state"],
                RuleError::EachNeedsALevel,
            ),
            (
                Rules {
                    compare: Some(Compare::AtMost),
                    ..each
                },
                &["state"],
                RuleError::EachTakesNoThresholds,
            ),
            (each, &[], RuleError::UnknownPlaceholder),
            (
                Rules {
                    level: Some(AlertLevel::Warn),
                    ..count
                },
                &[],
                RuleError::CountTakesNoLevel,
            ),
            (
                Rules {
                    alert_at: None,
                    ..count
                },
                &[],
                RuleError::CountNeedsAThreshold,
            ),
            (
                Rules {
                    message: Some("{count} of {title}"),
                    ..count
                },
                &["title"],
                RuleError::CountMessageKeys,
            ),
        ];
        for (rules, declared, error) in cases {
            assert_eq!(check_rules(&rules, declared), Err(error), "{error}");
        }
        assert!(check_rules(&each, &["state"]).is_ok());
        assert!(check_rules(&count, &[]).is_ok());
    }

    /// The numbers the monitors' sentences write out are their constants':
    /// a constant changed alone fails here.
    #[test]
    fn the_sentences_restate_their_constants() {
        let monitor = || "stale-issues".to_owned();
        for (e, rule, shown) in [
            (
                ManifestError::TooManyMonitors,
                format!("more than {MAX_MONITORS_PER_PLUGIN} monitors"),
                Some(format!("more than {MAX_MONITORS_PER_PLUGIN} monitors")),
            ),
            (
                ManifestError::BadMonitorId(monitor()),
                format!("up to {} lower-case", MAX_MONITOR_ID_CHARS - 1),
                Some(format!("up to {} lower-case", MAX_MONITOR_ID_CHARS - 1)),
            ),
            (
                ManifestError::MonitorFilterTooLong { monitor: monitor() },
                format!("longer than {MAX_FILTER_BYTES} bytes"),
                Some(format!("longer than {MAX_FILTER_BYTES} bytes")),
            ),
            (
                ManifestError::BadMonitor {
                    monitor: monitor(),
                    why: RuleError::BadMessage,
                },
                format!("at most {MAX_MESSAGE_TEMPLATE_CHARS} characters"),
                Some(format!("at most {MAX_MESSAGE_TEMPLATE_CHARS} characters")),
            ),
            (
                ManifestError::BadMonitor {
                    monitor: monitor(),
                    why: RuleError::CountMessageKeys,
                },
                format!("only name {{{COUNT_KEY}}}"),
                None,
            ),
        ] {
            assert!(e.rule().contains(&rule), "{}: {rule}", e.rule());
            if let Some(shown) = shown {
                assert!(e.to_string().contains(&shown), "{e}: {shown}");
            }
        }
    }
}
