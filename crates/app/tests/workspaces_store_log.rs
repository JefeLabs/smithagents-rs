//! What the store of the list of Workspaces logs when it cannot read, set
//! aside or save the list: fixed words and the error's kind, never the
//! list's path, an error's text or text from the file. Plain test, no
//! window and no daemon; the app home is a scratch folder.
//!
//! A test binary of its own, with one test, for the reason `stores_log.rs`
//! gives: `tracing` keeps whether a statement is enabled in one cache for
//! the whole process.

use smithagents_app::workspaces::{
    save_for_switch, WorkspaceList, WorkspacesStore, WORKSPACES_FILE,
};
use smithagents_test_support::log_capture;

const MARKER: &str = "marker-text-from-the-file";

#[test]
fn the_list_store_logs_no_path_and_no_text_from_the_file() {
    let (_log, captured) = log_capture();
    let dir = tempfile::Builder::new()
        .prefix("marked-folder-")
        .tempdir()
        .unwrap();
    let marked = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase();

    // A list that cannot be read: a folder where the file should be. It is
    // held, so a save then fails too.
    let held = dir.path().join("held");
    std::fs::create_dir_all(held.join(WORKSPACES_FILE)).unwrap();
    let mut store = WorkspacesStore::new(&held);
    let loaded = store.load();
    assert!(loaded.notice.is_some());
    let list = WorkspaceList::local_only();
    assert!(save_for_switch(&store, &list, None).is_some());

    // The same, as a store that another process holds.
    let _ = WorkspacesStore::read_only(&held).load();

    // A list with an entry whose id is not an id, and whose text is a marker.
    let bad = dir.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    let text = format!(
        r#"{{"version": 1, "workspaces": [
            {{"id": "local", "name": "Main", "runtime": {{"kind": "local"}}}},
            {{"id": "{MARKER}", "name": "x", "runtime": {{"kind": "local"}}}}]}}"#
    );
    std::fs::write(bad.join(WORKSPACES_FILE), text).unwrap();
    let loaded = WorkspacesStore::new(&bad).load();
    assert!(loaded.notice.is_some());

    let log = captured.text().to_lowercase();
    assert!(
        log.contains("cannot read the list of workspaces")
            && log.contains("cannot save the list of workspaces")
            && log.contains("is unreadable")
            && log.contains("workspaces[1]"),
        "the lines were reached: {log}"
    );
    assert!(!log.contains(&marked), "no path in the log: {log}");
    assert!(!log.contains(MARKER), "no text from the file: {log}");
    assert!(!log.contains("os error"), "no system text: {log}");
}
