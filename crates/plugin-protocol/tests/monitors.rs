//! A manifest's `[[monitors]]`, and the rules every monitor meets.

use smithagents_plugin_protocol::{
    check_rules, render_message, AlertLevel, CheckedRules, Compare, Manifest, ManifestError,
    ManifestNote, MonitorKind, RuleError, Rules,
};

/// The typed fixture's shape: `issue`, with an enum `status` role and the
/// `updated_at` every item has, watched by one monitor. Each case edits it.
const BASE: &str = r#"
id = "tracker"
name = "Tracker"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "todo" },
  { value = "closed", label = "Closed", tone = "neutral", category = "done" },
]

[[monitors]]
id = "stale-issues"
label = "Issues waiting over two days"
resource = "issue"
where = { status = ["open"], updated_at = { older_than = "2d" } }
kind = "each"
level = "warn"
for = "10m"
renotify = "1d"
message = "{title} has waited since {updated_at}"
"#;

/// `BASE` with its first `from` made `to`.
fn replace(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "{from:?} is not in BASE");
    BASE.replacen(from, to, 1)
}

/// `BASE` cut at its `[[monitors]]` header: what comes before it, and the
/// rest of its monitor's table.
fn split_base() -> (&'static str, &'static str) {
    let Some(parts) = BASE.split_once("[[monitors]]") else {
        panic!("BASE declares a monitor");
    };
    parts
}

/// `BASE` with its monitor declared twice.
fn add_monitor_with_same_id() -> String {
    let (_, monitor) = split_base();
    format!("{BASE}\n[[monitors]]{monitor}")
}

/// `BASE`'s resources, watched by 17 monitors.
fn seventeen_monitors() -> String {
    let (resources, _) = split_base();
    let monitors: String = (1..=17)
        .map(|n| {
            format!(
                "\n[[monitors]]\nid = \"m{n}\"\nlabel = \"M{n}\"\nresource = \"issue\"\nkind = \"each\"\nlevel = \"warn\"\n"
            )
        })
        .collect();
    format!("{resources}{monitors}")
}

#[test]
fn a_monitor_parses_and_a_manifest_without_monitors_is_as_it_was() {
    let m = Manifest::parse_strict(BASE).unwrap();
    assert_eq!(m.monitors().len(), 1);
    assert!(m.notes().is_empty(), "{:?}", m.notes());
    let d = &m.monitors()[0];
    assert_eq!(
        (d.kind, d.level, d.hold.as_deref()),
        (MonitorKind::Each, Some(AlertLevel::Warn), Some("10m"))
    );
    let without = BASE.split("[[monitors]]").next().unwrap();
    assert!(Manifest::parse(without).unwrap().monitors().is_empty());
}

/// A key `[[monitors]]` does not have is noted and ignored by the daemon's
/// parse, and refused by the packer's: `shape` (a person's own monitor
/// only) and `on_alert` (D7's) above all. The filter's own keys are field
/// keys, never noted.
#[test]
fn an_unknown_monitor_key_is_noted_and_refused_when_strict() {
    for (key, path) in [
        ("shape = \"ticket\"", "monitors[0].shape"),
        ("on_alert = \"triage\"", "monitors[0].on_alert"),
    ] {
        let text = BASE.replace(
            "resource = \"issue\"",
            &format!("resource = \"issue\"\n{key}"),
        );
        let m = Manifest::parse(&text).unwrap();
        assert_eq!(m.monitors().len(), 1);
        assert!(
            m.notes()
                .iter()
                .any(|n| matches!(n, ManifestNote::UnknownField { path: p } if p == path)),
            "{path}"
        );
        assert!(
            matches!(Manifest::parse_strict(&text), Err(ManifestError::UnknownField { path: p }) if p == path)
        );
    }
}

#[test]
fn the_rules_resolve_the_spans_and_the_default_compare() {
    let rules = Rules {
        kind: MonitorKind::Count,
        level: None,
        warn_at: Some(3),
        alert_at: Some(10),
        compare: None,
        hold: Some("10m"),
        renotify: Some("1d"),
        message: Some("{count}"),
    };
    assert_eq!(
        check_rules(&rules, &[]).unwrap(),
        CheckedRules {
            compare: Compare::AtLeast,
            hold_secs: Some(600),
            renotify_secs: Some(86_400)
        }
    );
    let at_most = Rules {
        warn_at: Some(2),
        alert_at: Some(0),
        compare: Some(Compare::AtMost),
        ..rules
    };
    assert!(check_rules(&at_most, &[]).is_ok());
    let wrong = Rules {
        warn_at: Some(10),
        alert_at: Some(3),
        ..rules
    };
    assert_eq!(
        check_rules(&wrong, &[]),
        Err(RuleError::ThresholdsOutOfOrder)
    );
}

#[test]
fn a_wrong_declaration_is_refused_with_its_rule() {
    // 40 values of 120 characters: each within the grammar's bounds, the
    // whole over 4096 bytes as compact JSON.
    let long_list = format!(
        "[{}]",
        vec![format!("\"{}\"", "x".repeat(120)); 40].join(", ")
    );
    // (what to change in BASE, the rule's words)
    for (edit, rule) in [
        (replace("level = \"warn\"", ""), "needs a level"),
        (
            replace("kind = \"each\"", "kind = \"each\"\nwarn_at = 3"),
            "takes no warn_at",
        ),
        (
            replace("kind = \"each\"", "kind = \"count\""),
            "takes no level",
        ),
        (replace("for = \"10m\"", "for = \"10\""), "for is a span"),
        (
            replace("renotify = \"1d\"", "renotify = \"1 day\""),
            "renotify is a span",
        ),
        (
            replace("{title}", "{nope}"),
            "key the resource does not declare",
        ),
        (
            replace("{title}", "{title"),
            "a brace is only ever part of a whole {key}",
        ),
        (
            replace(
                "message = \"{title} has waited since {updated_at}\"",
                "message = \"\"",
            ),
            "and is not blank",
        ),
        (
            replace(
                "message = \"{title} has waited since {updated_at}\"",
                "message = \"   \"",
            ),
            "and is not blank",
        ),
        (
            replace("resource = \"issue\"", "resource = \"nope\""),
            "is not one of the manifest's resources",
        ),
        (replace("status = [\"open\"]", "status = 3"), "filter"), // Filter::parse's sentence
        (replace("status = [\"open\"]", "nope = [\"x\"]"), "filter"),
        (
            replace("status = [\"open\"]", &format!("status = {long_list}")),
            "longer than 4096 bytes",
        ),
        (add_monitor_with_same_id(), "duplicate monitor id"),
        (
            replace("id = \"stale-issues\"", "id = \"Stale\""),
            "monitor id",
        ),
        (seventeen_monitors(), "more than 16 monitors"),
        (
            replace("label = \"Issues waiting over two days\"", "label = \"\""),
            "label",
        ), // BadText's sentence
    ] {
        let err = Manifest::parse(&edit).unwrap_err();
        assert!(
            err.to_string().contains(rule) || err.rule().contains(rule),
            "{rule}: {err}"
        );
    }
}

/// A filter that `Filter::parse` takes, but one of whose texts is blank or
/// holds a hidden character, is refused, as a view's preset is.
#[test]
fn a_filter_text_that_is_not_shown_text_is_refused() {
    let body = "[[resources.fields]]\nkey = \"body\"\nlabel = \"Body\"\ntype = \"text\"\nfilterable = true\n\n[[monitors]]";
    for contains in ["a\\u202Eb", " "] {
        let text = replace("[[monitors]]", body).replacen(
            "status = [\"open\"]",
            &format!("body = {{ contains = \"{contains}\" }}"),
            1,
        );
        let err = Manifest::parse(&text).unwrap_err();
        assert!(
            matches!(&err, ManifestError::MonitorFilterText { monitor } if monitor == "stale-issues"),
            "{contains}: {err}"
        );
        assert!(
            err.to_string().contains("blank or has a hidden character"),
            "{err}"
        );
    }
}

/// The manifest the guide's monitor examples are appended to: the two
/// resources they name, with the fields they use, and no monitor.
const GUIDE_BASE: &str = r#"
id = "tracker"
name = "Tracker"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "pull_request"
label = "Pull requests"
interval_secs = 300

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "doing" },
  { value = "merged", label = "Merged", tone = "info", category = "done" },
]

[[resources]]
kind = "runner"
label = "Runners"
interval_secs = 300

[[resources.fields]]
key = "state"
label = "State"
type = "enum"
filterable = true
values = [
  { value = "online", label = "Online", tone = "ok" },
  { value = "offline", label = "Offline", tone = "error" },
]
"#;

/// The fenced `toml` blocks of the guide's `## Monitors and alerts`
/// section: from its heading to the next `## ` heading.
fn guide_monitor_blocks() -> Vec<&'static str> {
    let guide = include_str!("../../../docs/plugins.md");
    let Some((_, after)) = guide.split_once("\n## Monitors and alerts\n") else {
        panic!("the guide has no section `## Monitors and alerts`");
    };
    let section = after.split("\n## ").next().unwrap_or(after);
    section
        .split("```toml\n")
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .collect()
}

/// Every manifest example of the guide's monitors section holds only
/// `[[monitors]]` tables and, appended to a manifest that declares the
/// resources it names, passes the packer's strict parse with no note.
#[test]
fn the_guides_monitor_examples_parse() {
    let blocks = guide_monitor_blocks();
    assert!(blocks.len() >= 2, "{} example blocks", blocks.len());
    let mut kinds = Vec::new();
    for block in blocks {
        assert!(
            block.contains("[[monitors]]"),
            "an example without a monitor"
        );
        assert!(
            !block.contains("host = \"command\""),
            "an example is monitors only"
        );
        let text = format!("{GUIDE_BASE}\n{block}");
        let manifest = Manifest::parse_strict(&text)
            .unwrap_or_else(|e| panic!("an example of the guide does not parse: {e}"));
        assert_eq!(
            manifest.monitors().len(),
            block.matches("[[monitors]]").count()
        );
        assert!(manifest.notes().is_empty(), "{:?}", manifest.notes());
        kinds.extend(manifest.monitors().iter().map(|d| (d.kind, d.compare)));
    }
    assert!(
        kinds.contains(&(MonitorKind::Each, None)),
        "an each example"
    );
    assert!(
        kinds.contains(&(MonitorKind::Count, Some(Compare::AtMost))),
        "a count example with at_most"
    );
}

#[test]
fn a_message_is_rendered_cleaned_and_cut() {
    let value = |k: &str| match k {
        "title" => Some("Fix\u{202e}it".to_owned()),
        "n" => Some("3".into()),
        _ => None,
    };
    assert_eq!(render_message("{title}: {n}{gone}!", &value), "Fix it: 3!");
    let long = render_message(&"x".repeat(400), &value);
    assert_eq!(long.chars().count(), 256);
}
