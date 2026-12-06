//! What the app's stores log when a file they read is empty, corrupt or of
//! another version: fixed words and the error's kind, never the file's path
//! or the error's text. Plain test, no window and no daemon; the app home is
//! a scratch folder.
//!
//! A test binary of its own, with one test, for the reason
//! `start_page_log.rs` gives: `tracing` keeps whether a statement is enabled
//! in one cache for the whole process.

use smithagents_app::layout_store::{LayoutStore, LAYOUT_FILE_NAME};
use smithagents_app::settings::AppSettingsStore;
use smithagents_test_support::log_capture;

#[test]
fn the_stores_log_no_path_and_no_error_text_for_a_file_they_cannot_use() {
    let (_log, captured) = log_capture();
    let dir = tempfile::Builder::new()
        .prefix("marked-folder-")
        .tempdir()
        .unwrap();
    let home = dir.path().to_owned();
    let folder = home.display().to_string().to_lowercase();
    let marked = home.file_name().unwrap().to_string_lossy().to_lowercase();

    // A corrupt layout, an empty one, one of another version, a missing one.
    std::fs::write(home.join(LAYOUT_FILE_NAME), "{ not json at all").unwrap();
    assert_eq!(LayoutStore::new(&home).load(), None);
    std::fs::write(home.join(LAYOUT_FILE_NAME), "").unwrap();
    assert_eq!(LayoutStore::new(&home).load(), None);
    std::fs::write(home.join(LAYOUT_FILE_NAME), r#"{"version": 999}"#).unwrap();
    assert_eq!(LayoutStore::new(&home).load(), None);
    std::fs::remove_file(home.join(LAYOUT_FILE_NAME)).unwrap();
    assert_eq!(LayoutStore::new(&home).load(), None);

    // The same for the app's settings.
    let settings = AppSettingsStore::new(&home);
    std::fs::write(settings.path(), "{ not json at all").unwrap();
    let _ = settings.load();
    std::fs::write(settings.path(), "").unwrap();
    let _ = settings.load();
    std::fs::remove_file(settings.path()).unwrap();
    let _ = settings.load();

    let log = captured.text().to_lowercase();
    assert!(
        log.contains("ignoring corrupt dock layout file")
            && log.contains("ignoring corrupt app settings file"),
        "the lines were reached: {log}"
    );
    assert!(!log.contains(&folder), "no path in the log: {log}");
    assert!(!log.contains(&marked), "no folder name in the log: {log}");
    assert!(!log.contains("expected value"), "no parser text: {log}");
    assert!(
        !log.contains("key must be a string"),
        "no parser text: {log}"
    );
    assert!(!log.contains("os error"), "no system text: {log}");
}
