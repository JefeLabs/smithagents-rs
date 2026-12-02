//! What loading `app-state.json` logs: the key's name and fixed words, never
//! a value of the file. Pure: no window, no daemon. The app home is a scratch
//! folder.
//!
//! A test binary of its own, with one test: `tracing` keeps whether a log
//! statement is enabled in one cache for the whole process, so a second test
//! of this binary that runs the same code without a subscriber could switch
//! a line off while this one listens.

use serde_json::json;
use smithagents_app::app_state::AppStateStore;
use smithagents_app::workspaces::{RuntimeId, WorkspaceId};
use smithagents_test_support::log_capture;

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const GPU: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";

#[test]
fn loading_a_file_of_junk_values_logs_no_value() {
    let (_log, captured) = log_capture();
    let home = tempfile::tempdir().unwrap();
    let junk = json!({
        "last_repo_id": "junk-value",
        "collapsed_settings_sections": ["junk-value", 3],
        "right_pane": "junk-value",
        "bottom_tool": "junk-value",
        "runtimes": {GPU: {
            "last_repo_id": "junk-value",
            "bottom_tool": "junk-value",
        }},
    });
    std::fs::write(
        home.path().join("app-state.json"),
        serde_json::to_vec(&junk).unwrap(),
    )
    .unwrap();
    let workspace = WorkspaceId::parse(STUDIO).unwrap();
    let gpu = RuntimeId::parse(GPU).unwrap();
    AppStateStore::new(home.path()).load();
    AppStateStore::for_runtime(home.path(), &workspace, &gpu).load();
    // A home with no file, and a file that is not JSON, read as nothing remembered.
    let empty = tempfile::tempdir().unwrap();
    AppStateStore::new(empty.path()).load();
    let corrupt = tempfile::tempdir().unwrap();
    std::fs::write(corrupt.path().join("app-state.json"), "{not json").unwrap();
    AppStateStore::new(corrupt.path()).load();

    let log = captured.text();
    for folder in [home.path(), empty.path(), corrupt.path()] {
        let folder = folder.to_string_lossy();
        assert!(!log.contains(folder.as_ref()), "{log}");
    }
    for key in [
        "last_repo_id",
        "collapsed section",
        "right_pane",
        "bottom_tool",
    ] {
        assert!(log.contains(key), "no line names {key}: {log}");
    }
    assert!(!log.contains("junk-value"), "{log}");
}
