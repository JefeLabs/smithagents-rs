//! The guide's part on fields and links in the app (`docs/plugins.md`'s
//! `### Fields and links in the app`) and the places that point at it are
//! pinned to the app's own words: every label the part quotes is read from
//! the app's constants, so a changed label fails here until the guide follows.
//!
//! `monitors_guide.rs` checks that no two headings share an anchor and that
//! every `](#anchor)` link of both guides lands on a heading; this file adds
//! that the part's own anchor exists and is linked. The words the guides may
//! not use are `vocabulary.rs`'s: it reads every guide, this one included.

use std::path::{Path, PathBuf};

use smithagents_app::fields_vm::{
    fields_title, ADD_CAPTION, EDIT_FIELDS_LABEL, GIVE_CATEGORY_LABEL, GIVE_ROLE_LABEL,
    REMOVE_LABEL, SAVE_LABEL,
};
use smithagents_app::record_actions_vm::{OPEN_AGENT_LABEL, OPEN_INTENT_LABEL, START_AGENT_LABEL};

/// The part's heading, and the anchor GitHub gives it.
const PART: &str = "### Fields and links in the app";
const ANCHOR: &str = "#fields-and-links-in-the-app";

/// The sentences the guide used to say of the app's missing editor, now false.
const OLD_SENTENCES: [&str; 2] = [
    "The app has no editor for them yet",
    "the app has no editor for them yet",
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

/// The lines under `PART`, up to the next heading of its level or a higher
/// one (the part holds no code fence).
fn part() -> String {
    let text = guide("plugins.md");
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|line| *line == PART)
        .unwrap_or_else(|| panic!("the guide has no `{PART}` part"));
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.starts_with("## ") || line.starts_with("### "))
        .map_or(lines.len(), |at| start + 1 + at);
    lines[start + 1..end].join("\n")
}

#[test]
fn the_part_has_its_anchor_and_the_guide_links_to_it() {
    let text = guide("plugins.md");
    assert_eq!(
        text.lines().filter(|line| *line == PART).count(),
        1,
        "the heading is in the guide once"
    );
    assert_eq!(
        PART.trim_start_matches("### ")
            .to_lowercase()
            .replace(' ', "-"),
        ANCHOR.trim_start_matches('#'),
        "the heading's anchor is the one the guide links to"
    );
    assert!(
        text.contains(&format!("]({ANCHOR})")),
        "nothing in the guide links to the part"
    );
}

#[test]
fn the_part_quotes_the_apps_own_labels() {
    let part = words(&part());
    let quoted = [
        EDIT_FIELDS_LABEL.to_owned(),
        fields_title("<resource>"),
        GIVE_ROLE_LABEL.to_owned(),
        GIVE_CATEGORY_LABEL.to_owned(),
        ADD_CAPTION.to_owned(),
        REMOVE_LABEL.to_owned(),
        SAVE_LABEL.to_owned(),
        OPEN_AGENT_LABEL.to_owned(),
        OPEN_INTENT_LABEL.to_owned(),
        START_AGENT_LABEL.to_owned(),
    ];
    for text in quoted {
        assert!(part.contains(&text), "the part does not quote `{text}`");
    }
}

#[test]
fn edit_fields_is_never_split_across_a_line() {
    // A code span broken over two lines is not found by a search for the label.
    for name in ["plugins.md", "workspaces.md"] {
        let text = guide(name);
        assert!(
            !text.contains("`Edit\nfields…`"),
            "{name} breaks `{EDIT_FIELDS_LABEL}` across two lines"
        );
    }
    assert!(
        guide("plugins.md").contains(&format!("`{EDIT_FIELDS_LABEL}`")),
        "the guide quotes the label whole"
    );
}

#[test]
fn the_part_says_what_save_sends_and_what_stays_when_it_does_not_go_through() {
    let part = words(&part());
    for needle in [
        "Save sends the whole set the sheet read",
        "goes back as it was read",
        "keeps the sheet open with what was typed",
        "may be sent again",
        "the list and Remove stay",
    ] {
        assert!(part.contains(needle), "the part does not say `{needle}`");
    }
}

#[test]
fn the_old_sentences_about_a_missing_editor_are_gone() {
    for name in ["plugins.md", "workspaces.md"] {
        let all = words(&guide(name));
        for old in OLD_SENTENCES {
            assert!(!all.contains(old), "{name} still says: {old}");
        }
    }
}
