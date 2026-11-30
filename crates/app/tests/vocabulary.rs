//! Nothing the app, its binary (`host-desktop`), the client or a guide says has
//! a Workspace run somewhere (the design's D3). `docs/superpowers/` is history
//! and is not read.

use std::path::{Path, PathBuf};

/// What is never said of a Workspace, whatever the case: the design's D3 and
/// D47, and two phrases the reviews of the guides found.
const PHRASES: [&str; 16] = [
    "Where it runs",
    "Workspace on another machine",
    "Workspace on this computer",
    "Workspaces on this computer",
    "Workspace runs",
    "Workspace is on",
    "remote Workspace",
    "local Workspace",
    "SSH Workspace",
    "Workspace's daemon",
    "Workspace's token",
    "Workspace's machine",
    "this Workspace on",
    "Workspace's banner",
    "Workspaces on one computer",
    "daemon of a Workspace",
];

/// How many characters of the text a finding shows on each side of its phrase.
const AROUND: usize = 40;

/// Every file under `dir`, at any depth, in a stable order.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The guides: every `.md` file in `docs` itself, not in its folders.
fn guides(docs: &Path) -> Vec<PathBuf> {
    let mut guides: Vec<PathBuf> = std::fs::read_dir(docs)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", docs.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    guides.sort();
    guides
}

/// `text` as one line: each line trimmed, a leading `//!`, `///`, `//` or `*`
/// taken off, and a trailing `\`, the lines joined by one space, runs of white
/// space made one space, and all of it lower-cased. So a phrase broken across
/// the lines of a comment, a string or a paragraph is found.
fn joined(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| {
            let line = line.trim();
            let line = ["//!", "///", "//", "*"]
                .iter()
                .find_map(|marker| line.strip_prefix(marker))
                .unwrap_or(line);
            line.strip_suffix('\\').unwrap_or(line)
        })
        .collect();
    let words: Vec<&str> = lines
        .iter()
        .flat_map(|line| line.split_whitespace())
        .collect();
    words.join(" ").to_lowercase()
}

/// Where `phrase` occurs in `text` as words: an occurrence counts only when
/// the character after it is not a letter, or it ends the text.
fn occurrences<'a>(text: &'a str, phrase: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(phrase)
        .map(|(at, _)| at)
        .filter(move |at| {
            text[at + phrase.len()..]
                .chars()
                .next()
                .is_none_or(|next| !next.is_alphabetic())
        })
}

/// Whether `phrase` occurs in `text` ([`occurrences`]).
fn occurs(text: &str, phrase: &str) -> bool {
    occurrences(text, phrase).next().is_some()
}

/// The text around the occurrence of `phrase` at `at`: [`AROUND`] characters
/// on each side, where the text has them.
fn around(text: &str, at: usize, phrase: &str) -> String {
    let before: String = text[..at].chars().rev().take(AROUND).collect();
    let before: String = before.chars().rev().collect();
    let after: String = text[at + phrase.len()..].chars().take(AROUND).collect();
    format!("{before}{phrase}{after}")
}

#[test]
fn no_sentence_says_a_workspace_runs_somewhere() {
    // The test's own manifest folder is `crates/app`: the repository is two
    // folders up, wherever the test is run from.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository's folder");
    let mut files = Vec::new();
    for dir in [
        "crates/app/src",
        "crates/client/src",
        "crates/host-desktop/src",
    ] {
        let before = files.len();
        files_under(&root.join(dir), &mut files);
        assert!(files.len() > before, "no file was found under {dir}");
    }
    let docs = guides(&root.join("docs"));
    assert!(!docs.is_empty(), "no guide was found in docs");
    files.extend(docs);

    let phrases: Vec<String> = PHRASES.iter().map(|phrase| phrase.to_lowercase()).collect();
    let mut found = Vec::new();
    for file in &files {
        let shown = file.strip_prefix(root).unwrap_or(file).display();
        let text = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("{shown} cannot be read as UTF-8 text: {e}"));
        let text = joined(&text);
        for phrase in &phrases {
            for at in occurrences(&text, phrase) {
                let around = around(&text, at, phrase);
                found.push(format!("{shown}: {phrase}: …{around}…"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "these files say a Workspace runs somewhere:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_phrase_counts_only_as_a_whole_word_at_its_end() {
    assert!(!occurs("a workspace is only ever shown", "workspace is on"));
    assert!(!occurs("the workspace is one of them", "workspace is on"));
    assert!(occurs("a workspace is on build box", "workspace is on"));
    assert!(occurs("a workspace is on", "workspace is on"));
    assert!(occurs("where it runs.", "where it runs"));
}

#[test]
fn a_phrase_broken_across_lines_is_found() {
    let comment = "/// The banner of a\n    /// Workspace's daemon, said\n";
    assert!(occurs(&joined(comment), "a workspace's daemon"));
    let string = "\"Where it \\\n     runs\"";
    assert!(occurs(&joined(string), "where it runs"));
    let paragraph = "A remote\nWorkspace\n* is on build box.";
    assert!(occurs(&joined(paragraph), "remote workspace is on"));
}
