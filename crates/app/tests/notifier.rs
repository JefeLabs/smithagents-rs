//! The seam to the operating system's notifications is pinned, and nothing
//! here shows a notification: a shell with no notifier does nothing, the one
//! that posts is built in one place, and what it would post carries no action
//! buttons.

use std::path::{Path, PathBuf};

use smithagents_app::notifier::{system_notification, OsNotice};
use smithagents_app::shell::ShellOptions;

/// The needles are built in parts so that this file does not match itself.
const PRODUCTION: &str = concat!("Platform", "Notifier");
const SYSTEM_CALL: &str = concat!("show_system", "_notification");

/// Every `.rs` file under `dir`, found by walking it.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("could not read {dir:?}: {e}"))?;
    for entry in entries {
        let path = entry
            .map_err(|e| format!("could not read an entry of {dir:?}: {e}"))?
            .path();
        if path.is_dir() {
            rust_files(&path, found)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
    Ok(())
}

/// Every `.rs` file under `crates/*/src` and `crates/*/tests`, with its text
/// and its path from the `crates` folder (`app/src/lib.rs`).
fn sources() -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let crates = crates
        .canonicalize()
        .unwrap_or_else(|e| panic!("could not find the crates folder: {e}"));
    let mut files = Vec::new();
    let members = std::fs::read_dir(&crates)
        .unwrap_or_else(|e| panic!("could not read the crates folder: {e}"));
    for member in members {
        let member = member
            .unwrap_or_else(|e| panic!("could not read a crate: {e}"))
            .path();
        for folder in ["src", "tests"] {
            let dir = member.join(folder);
            if dir.is_dir() {
                rust_files(&dir, &mut files).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    }
    files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("could not read {path:?}: {e}"));
            let relative = path
                .strip_prefix(&crates)
                .map_or(path.clone(), Path::to_path_buf);
            (relative, text)
        })
        .collect()
}

/// The text of `source` from the first `start` to the next `\nfn `.
fn function_text<'a>(source: &'a str, start: &str) -> &'a str {
    let Some(from) = source.find(start) else {
        panic!("no `{start}` in the source");
    };
    let rest = &source[from..];
    let end = rest[start.len()..]
        .find("\nfn ")
        .map_or(rest.len(), |at| at + start.len());
    &rest[..end]
}

#[test]
fn no_notifier_is_the_default_and_the_platform_one_is_built_in_one_place() {
    let sources = sources();
    assert!(
        sources
            .iter()
            .any(|(path, _)| path == Path::new("app/src/lib.rs")),
        "the scan did not find the app's lib.rs"
    );
    for (path, text) in sources {
        let name = path.display();
        let in_notifier = path == Path::new("app/src/notifier.rs");
        let in_lib = path == Path::new("app/src/lib.rs");
        assert!(
            in_notifier || !text.contains(SYSTEM_CALL),
            "{name} makes the system call: only the app's notifier.rs may"
        );
        if in_notifier {
            continue;
        }
        if in_lib {
            let factory = function_text(&text, "fn open_main_window");
            let outside = text.replace(factory, "");
            assert!(
                factory.contains(PRODUCTION),
                "the production shell factory does not build the production notifier"
            );
            assert!(
                !outside.contains(PRODUCTION),
                "{name} names the production notifier outside the production shell factory"
            );
            continue;
        }
        assert!(
            !text.contains(PRODUCTION),
            "{name} names the production notifier: only notifier.rs and the production shell factory may"
        );
    }
}

#[test]
fn a_default_shell_option_names_no_notifier() {
    assert!(ShellOptions::default().notifier.is_none());
}

#[test]
fn a_platform_notice_carries_no_action_buttons() {
    let n = system_notification(&OsNotice {
        tag: "alert-1".into(),
        title: "T".into(),
        body: "B".into(),
    });
    assert!(n.actions.is_empty());
    assert_eq!(
        (n.tag.as_str(), n.title.as_str(), n.body.as_str()),
        ("alert-1", "T", "B")
    );
}
