//! The guide's part on monitors and alerts in the app (`docs/plugins.md`'s
//! "Monitors and alerts", `### Alerts and monitors in the app`, and the two
//! places that list what is not built) and the one sentence in
//! `docs/workspaces.md` are pinned to the app's own words: every sentence the
//! guide quotes is read from the app's constants, so a changed sentence fails
//! here until the guide follows. The headings and links of three guides
//! (`docs/plugins.md`, `docs/workspaces.md` and `docs/hosts.md`) are checked
//! too: no two headings share an anchor and every `](#anchor)` link lands on
//! a heading.
//!
//! The words the guides may not use (a Workspace that "runs" somewhere) are
//! `vocabulary.rs`'s: it reads every guide, this one included.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use common::monitors::{alert, monitor};
use smithagents_app::alert_notice_vm::{notice_of, MAX_OS_NOTICES, MORE_TITLE};
use smithagents_app::alerts_vm::{
    ALERTS_LABEL, CAP_TEXT, DELETE_LABEL, EDIT_LABEL, HIDE_RECOVERED_LABEL, MUTE_CHOICES,
    MUTE_LABEL, NO_ALERTS_TEXT, SHOW_RECOVERED_LABEL, TURN_OFF_LABEL, TURN_ON_LABEL, UNMUTE_LABEL,
};
use smithagents_app::monitor_form_vm::{
    fields_for, KEY_LEVEL, NO_CONDITION_TEXT, SAVE_AS_MONITOR_TITLE,
};
use smithagents_app::monitors::MAX_OPEN_ALERTS;
use smithagents_core::monitor::{AlertLevel, MonitorKind};

/// The part's heading.
const PART: &str = "### Alerts and monitors in the app";

/// The one sentence `docs/workspaces.md` holds about an alert of a runtime
/// that is not shown.
const NOT_SHOWN_SENTENCE: &str =
    "An alert on a runtime that is not shown notifies nobody until that runtime is shown.";

/// The two sentences the guide used to say, now false.
const OLD_SENTENCES: [&str; 2] = [
    "The app's \"Alerts\" tool and notifications, and drawing monitors and alerts in the app.",
    "In the app, for monitors: the \"Alerts\" tool, a notification when an alert opens",
];

/// The guides whose headings and links are checked.
const GUIDES: [&str; 3] = ["plugins.md", "workspaces.md", "hosts.md"];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap_or_else(|| panic!("the repository's folder is two folders above crates/app"))
        .to_path_buf()
}

fn guide(name: &str) -> String {
    let path = repository().join("docs").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// `text` as words: code marks and emphasis taken out, runs of white space
/// made one space, so a sentence broken across lines is found.
fn words(text: &str) -> String {
    let plain: String = text.chars().filter(|c| !matches!(c, '`' | '*')).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// For each line of `text`, whether it is inside a fenced code block (the
/// fence lines themselves count as inside).
fn fenced(lines: &[&str]) -> Vec<bool> {
    let mut inside = false;
    lines
        .iter()
        .map(|line| {
            let fence = line.trim_start().starts_with("```");
            if fence {
                inside = !inside;
                true
            } else {
                inside
            }
        })
        .collect()
}

/// How many `#` start a heading line; 0 for any other line.
fn level(line: &str) -> usize {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if hashes > 0 && line[hashes..].starts_with(' ') {
        hashes
    } else {
        0
    }
}

/// Every heading outside a code fence: its line's index, level and text.
fn headings(text: &str) -> Vec<(usize, usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let inside = fenced(&lines);
    lines
        .iter()
        .enumerate()
        .filter(|(at, _)| !inside[*at])
        .filter_map(|(at, line)| {
            let own = level(line);
            (own > 0).then(|| (at, own, line[own..].trim().to_owned()))
        })
        .collect()
}

/// The lines under the heading line `heading`, up to the next heading of the
/// same or a higher level; a heading inside a code fence is no heading.
fn section(text: &str, heading: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let all = headings(text);
    let own = level(heading);
    let start = all
        .iter()
        .find(|(at, _, _)| lines[*at] == heading)
        .map(|(at, _, _)| *at)
        .unwrap_or_else(|| panic!("the guide has no `{heading}` part"));
    let end = all
        .iter()
        .find(|(at, lvl, _)| *at > start && *lvl <= own)
        .map_or(lines.len(), |(at, _, _)| *at);
    lines[start + 1..end].join("\n")
}

/// The guide's part of "Monitors and alerts", as words.
fn in_the_app() -> String {
    let plugins = guide("plugins.md");
    let monitors = section(&plugins, "## Monitors and alerts");
    words(&section(&monitors, PART))
}

/// The anchor GitHub gives a heading: lower case, only letters, digits, `-`
/// and `_` kept, spaces made `-`; code marks and emphasis are not text.
fn slug(heading: &str) -> String {
    heading
        .chars()
        .filter(|c| !matches!(c, '`' | '*'))
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// The anchors `](#anchor)` links of `text` outside code fences name, with
/// their line numbers (from 1).
fn links(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let inside = fenced(&lines);
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate().filter(|(at, _)| !inside[*at]) {
        let mut rest = *line;
        while let Some(open) = rest.find("](#") {
            let after = &rest[open + 3..];
            let Some(close) = after.find(')') else { break };
            found.push((at + 1, after[..close].to_owned()));
            rest = &after[close..];
        }
    }
    found
}

/// The anchors the guides name by hand, `<a id="name"></a>`, outside code
/// fences.
fn explicit_ids(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let inside = fenced(&lines);
    let mut found = Vec::new();
    for (_, line) in lines.iter().enumerate().filter(|(at, _)| !inside[*at]) {
        let mut rest = *line;
        while let Some(open) = rest.find("<a id=\"") {
            let after = &rest[open + 7..];
            let Some(close) = after.find('"') else { break };
            found.push(after[..close].to_owned());
            rest = &after[close..];
        }
    }
    found
}

#[test]
fn the_slug_is_the_one_github_gives() {
    assert_eq!(slug("In the app"), "in-the-app");
    assert_eq!(slug("A monitor's limits"), "a-monitors-limits");
    assert_eq!(slug("Not built / known gaps"), "not-built--known-gaps");
    assert_eq!(
        slug("`for`, `renotify` and `message`"),
        "for-renotify-and-message"
    );
}

#[test]
fn a_heading_in_a_code_fence_is_no_heading_and_a_link_in_one_is_no_link() {
    let text = "# A\n```\n# not a heading\n[x](#nowhere)\n```\n[y](#a)\n";
    assert_eq!(headings(text).len(), 1);
    assert_eq!(links(text), vec![(6, "a".to_owned())]);
}

#[test]
fn no_two_headings_share_an_anchor_and_every_link_lands_on_a_heading() {
    let mut problems = Vec::new();
    for name in GUIDES {
        let text = guide(name);
        let mut anchors: HashMap<String, usize> = HashMap::new();
        for (at, _, heading) in headings(&text) {
            if let Some(first) = anchors.insert(slug(&heading), at + 1) {
                problems.push(format!(
                    "{name}: `{heading}` (line {}) shares its anchor with line {first}",
                    at + 1
                ));
            }
        }
        for id in explicit_ids(&text) {
            if let Some(first) = anchors.insert(id.clone(), 0) {
                problems.push(format!(
                    "{name}: the explicit anchor `{id}` is also the anchor of line {first}"
                ));
            }
        }
        for (line, anchor) in links(&text) {
            if !anchors.contains_key(&anchor) {
                problems.push(format!(
                    "{name}:{line}: no heading has the anchor #{anchor}"
                ));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_part_sits_between_turning_off_and_what_is_not_built() {
    let plugins = guide("plugins.md");
    let monitors = section(&plugins, "## Monitors and alerts");
    let all: Vec<String> = headings(&monitors)
        .into_iter()
        .filter(|(_, lvl, _)| *lvl == 3)
        .map(|(_, _, text)| format!("### {text}"))
        .collect();
    let at = |heading: &str| {
        all.iter()
            .position(|h| h == heading)
            .unwrap_or_else(|| panic!("the section has no `{heading}`: {all:?}"))
    };
    assert!(at("### Turning off and deleting") < at(PART));
    assert!(at(PART) < at("### What is not built"));
    assert_eq!(all.iter().filter(|h| *h == PART).count(), 1);
}

#[test]
fn the_part_quotes_the_apps_own_words() {
    let part = in_the_app();
    let mut quoted = vec![
        ALERTS_LABEL.to_owned(),
        CAP_TEXT.to_owned(),
        NO_ALERTS_TEXT.to_owned(),
        NO_CONDITION_TEXT.to_owned(),
        MORE_TITLE.to_owned(),
        format!("{SAVE_AS_MONITOR_TITLE}…"),
        EDIT_LABEL.to_owned(),
        DELETE_LABEL.to_owned(),
        MUTE_LABEL.to_owned(),
        UNMUTE_LABEL.to_owned(),
        TURN_ON_LABEL.to_owned(),
        TURN_OFF_LABEL.to_owned(),
        SHOW_RECOVERED_LABEL.to_owned(),
        HIDE_RECOVERED_LABEL.to_owned(),
    ];
    quoted.extend(MUTE_CHOICES.iter().map(|choice| choice.label().to_owned()));
    // The sheet's own field labels the guide names: Level (for each record).
    let level = fields_for(MonitorKind::Each)
        .into_iter()
        .find(|field| field.key == KEY_LEVEL)
        .unwrap_or_else(|| panic!("an each monitor's form has a Level"));
    quoted.push(format!("a {} for each record", level.label));
    for text in quoted {
        assert!(part.contains(&text), "the part does not quote `{text}`");
    }
}

#[test]
fn the_status_line_starts_the_way_the_guide_says() {
    let part = in_the_app();
    for (level, word) in [(AlertLevel::Warn, "Warn"), (AlertLevel::Alert, "Alert")] {
        let mut raised = alert(1, "m1");
        raised.level = level;
        raised.message = "Fix the build".into();
        let line = notice_of(&raised, Some(&monitor("m1"))).line;
        let prefix = format!("{word}: ");
        assert!(line.starts_with(&prefix), "the app's line is `{line}`");
        assert!(
            part.contains(&prefix),
            "the part does not show the line's start `{prefix}`"
        );
    }
    assert_eq!(MAX_OS_NOTICES, 3, "the part says three notifications");
    assert_eq!(MAX_OPEN_ALERTS, 1_000, "the part says 1,000");
    assert!(part.contains("at most three notifications"));
}

#[test]
fn the_part_says_what_it_must() {
    let part = in_the_app();
    for needle in [
        "Only the shown runtime's daemon is heard",
        "GET /v1/monitors",
        "never from the catalog's monitors",
        "never in a run from cargo",
        "A muted alert, a recovery, an unmute and a list read again tell nobody",
        "An alert raised as a person switches runtime is listed, not told",
        "never its target or filter",
        "a monitor over a shape is made through the API",
        "can be turned on and off and muted, not edited or deleted",
        "While the app is connected to the daemon",
        "the list can pass 1,000 until it is read again",
        "changes its name, kind, level, thresholds, waits and message",
        "and none while its monitor is muted",
    ] {
        assert!(part.contains(needle), "the part does not say `{needle}`");
    }
}

#[test]
fn the_guide_names_no_decision_plan_or_version_of_the_roadmap() {
    let plugins = guide("plugins.md");
    let monitors = section(&plugins, "## Monitors and alerts");
    let text = format!(
        "{} {} {}",
        words(&section(&monitors, PART)),
        words(&section(&monitors, "### What is not built")),
        words(&section(&plugins, "## Not built yet"))
    );
    for banned in [
        "decision 1",
        "GPUI",
        "a later plan",
        "departure from the design",
    ] {
        assert!(!text.contains(banned), "the guide says `{banned}`");
    }
}

#[test]
fn the_part_uses_the_words_of_the_design() {
    let part = in_the_app();
    for banned in ["Space", "singularity", "Alerts tool", "Alerts\" tool"] {
        assert!(!part.contains(banned), "the part says `{banned}`");
    }
    assert!(
        !part.contains("Workspace runs") && !part.contains("Workspace is on"),
        "a Workspace never runs somewhere"
    );
}

#[test]
fn what_stays_unbuilt_is_said_in_both_places_and_the_old_sentences_are_gone() {
    let plugins = guide("plugins.md");
    let monitors = section(&plugins, "## Monitors and alerts");
    let unbuilt = words(&section(&monitors, "### What is not built"));
    for needle in [
        "only brings the app forward",
        "generic table",
        "not shown",
        "100 recovered alerts",
        "1,000",
    ] {
        assert!(
            unbuilt.contains(needle),
            "the section's not built list does not say `{needle}`"
        );
    }
    let guide_wide = words(&section(&plugins, "## Not built yet"));
    for needle in ["only brings the app forward", "generic table"] {
        assert!(
            guide_wide.contains(needle),
            "the guide's not built list does not say `{needle}`"
        );
    }
    let all = words(&plugins);
    for old in OLD_SENTENCES {
        assert!(
            !all.contains(&words(old)),
            "the old sentence is still there: {old}"
        );
    }
}

#[test]
fn the_workspaces_guide_says_an_unshown_runtimes_alert_notifies_nobody() {
    let workspaces = guide("workspaces.md");
    let bullet = workspaces
        .lines()
        .find(|line| line.starts_with("- **One runtime shown at a time.**"))
        .unwrap_or_else(|| panic!("the bullet `One runtime shown at a time` is gone"));
    assert!(
        words(bullet).contains(NOT_SHOWN_SENTENCE),
        "the bullet lacks the sentence: {bullet}"
    );
    assert_eq!(
        words(&workspaces).matches(NOT_SHOWN_SENTENCE).count(),
        1,
        "the sentence is said once"
    );
}
