//! The guide's part on monitors and alerts in the app (`docs/plugins.md`'s
//! "Monitors and alerts", `### In the app`, and the two places that list what
//! is not built) and the one sentence in `docs/workspaces.md` are pinned to
//! the app's own words: every sentence the guide quotes is read from the
//! app's constants, so a changed sentence fails here until the guide follows.
//!
//! The words the guides may not use (a Workspace that "runs" somewhere) are
//! `vocabulary.rs`'s: it reads every guide, this one included.

use std::path::{Path, PathBuf};

use smithagents_app::alert_notice_vm::{MAX_OS_NOTICES, MORE_TITLE};
use smithagents_app::alerts_vm::{
    ALERTS_LABEL, CAP_TEXT, EDIT_LABEL, MUTE_CHOICES, MUTE_LABEL, TURN_OFF_LABEL, TURN_ON_LABEL,
};
use smithagents_app::monitor_form_vm::SAVE_AS_MONITOR_TITLE;

/// The one sentence `docs/workspaces.md` holds about an alert of a runtime
/// that is not shown.
const NOT_SHOWN_SENTENCE: &str =
    "An alert on a runtime that is not shown notifies nobody until that runtime is shown.";

/// The two sentences the guide used to say, now false.
const OLD_SENTENCES: [&str; 2] = [
    "The app's \"Alerts\" tool and notifications, and drawing monitors and alerts in the app.",
    "In the app, for monitors: the \"Alerts\" tool, a notification when an alert opens",
];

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

/// How many `#` start a heading line; 0 for any other line.
fn level(line: &str) -> usize {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if line[hashes..].starts_with(' ') {
        hashes
    } else {
        0
    }
}

/// The lines under the heading line `heading`, up to the next heading of the
/// same or a higher level, found at or after line `from`. Returns the lines
/// and the index of the line after the heading.
fn section_from(text: &str, heading: &str, from: usize) -> Option<(String, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = (from..lines.len()).find(|at| lines[*at] == heading)?;
    let own = level(heading);
    let end = (start + 1..lines.len())
        .find(|at| (1..=own).contains(&level(lines[*at])))
        .unwrap_or(lines.len());
    Some((lines[start + 1..end].join("\n"), start + 1))
}

fn section(text: &str, heading: &str) -> String {
    section_from(text, heading, 0)
        .unwrap_or_else(|| panic!("the guide has no `{heading}` part"))
        .0
}

/// The guide's `### In the app` of "Monitors and alerts", as words.
fn in_the_app() -> String {
    let plugins = guide("plugins.md");
    let monitors = section(&plugins, "## Monitors and alerts");
    words(&section(&monitors, "### In the app"))
}

#[test]
fn the_part_sits_between_turning_off_and_what_is_not_built() {
    let plugins = guide("plugins.md");
    let monitors = section(&plugins, "## Monitors and alerts");
    let headings: Vec<&str> = monitors.lines().filter(|line| level(line) == 3).collect();
    let at = |heading: &str| {
        headings
            .iter()
            .position(|h| *h == heading)
            .unwrap_or_else(|| panic!("the section has no `{heading}`: {headings:?}"))
    };
    assert!(at("### Turning off and deleting") < at("### In the app"));
    assert!(at("### In the app") < at("### What is not built"));
    assert_eq!(
        headings.iter().filter(|h| **h == "### In the app").count(),
        1
    );
}

#[test]
fn the_part_quotes_the_apps_own_words() {
    let part = in_the_app();
    let save = format!("{SAVE_AS_MONITOR_TITLE}…");
    let mut quoted = vec![
        ALERTS_LABEL.to_owned(),
        CAP_TEXT.to_owned(),
        MORE_TITLE.to_owned(),
        save,
        EDIT_LABEL.to_owned(),
        MUTE_LABEL.to_owned(),
        TURN_ON_LABEL.to_owned(),
        TURN_OFF_LABEL.to_owned(),
    ];
    quoted.extend(MUTE_CHOICES.iter().map(|choice| choice.label().to_owned()));
    for text in quoted {
        assert!(part.contains(&text), "the part does not quote `{text}`");
    }
    assert_eq!(MAX_OS_NOTICES, 3, "the part says three notifications");
    assert!(part.contains("at most three"));
}

#[test]
fn the_part_says_what_it_must() {
    let part = in_the_app();
    for needle in [
        "shown runtime",
        "GET /v1/monitors",
        "catalog's monitors",
        "built app",
        "cargo",
        "muted",
        "recovery",
        "unmute",
        "switches runtime",
        "never its target or filter",
        "a monitor over a shape is made through the API",
        "not edited or deleted",
    ] {
        assert!(part.contains(needle), "the part does not say `{needle}`");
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
        "on_system_notification_response",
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
    for needle in ["on_system_notification_response", "generic table"] {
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
