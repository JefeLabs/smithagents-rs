//! What the list of Workspaces logs of the keys this version does not know:
//! nothing, neither their names nor their values, whether the list is read,
//! changed and saved, fails to save, or cannot be read. Every test passes a
//! scratch app home; none touches the real one.
//!
//! A test binary of its own, with one test, for the reason
//! `workspaces_log.rs` gives: a log line a test of another binary reads
//! without a subscriber could be lost to this one.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use smithagents_app::workspaces::{
    save_for_switch, WorkspaceId, WorkspacesStore, LIST_SET_ASIDE_TEXT, WORKSPACES_FILE,
};

const A: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const B: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";

/// The names and values of the keys this version does not know, in the
/// files below: none may be in a log line.
const UNKNOWN: [&str; 6] = [
    "kept_at_the_top",
    "top-value",
    "kept_on_an_entry",
    "entry-value",
    "kept_in_a_runtime",
    "runtime-value",
];

/// A list with a key this version does not know at the top, on two entries
/// and inside their runtimes; `b` is the last entry.
fn file_with(b: Value) -> Value {
    let extra = |id: &str, name: &str| {
        json!({"id": id, "kept_on_an_entry": "entry-value", "name": name,
            "runtime": {"kind": "local", "kept_in_a_runtime": "runtime-value"}})
    };
    json!({"version": 1, "kept_at_the_top": {"a": "top-value"}, "last_opened": null,
        "workspaces": [extra("local", "Local"), extra(A, "Studio"), b]})
}

fn write_file(home: &Path, value: &Value) {
    fs::write(home.join(WORKSPACES_FILE), value.to_string()).unwrap();
}

/// Log lines written while a test runs.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

#[test]
fn a_key_this_version_does_not_know_is_never_logged() {
    let readable = tempfile::tempdir().unwrap();
    write_file(
        readable.path(),
        &file_with(json!({"id": B, "name": "Annex", "runtime": {"kind": "local"}})),
    );
    // The same keys, in a file that cannot be read: the last entry has no name.
    let unreadable = tempfile::tempdir().unwrap();
    write_file(
        unreadable.path(),
        &file_with(json!({"id": B, "runtime": {"kind": "local"}})),
    );

    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        // Read, changed and saved as a create, a rename, a switch and a
        // remove save it.
        let mut store = WorkspacesStore::new(readable.path());
        let mut list = store.load().list;
        list.add_local("New".into());
        store.save(&list).unwrap();
        let studio = WorkspaceId::parse(A).unwrap();
        assert!(list.rename(&studio, "Lab".into()));
        store.save(&list).unwrap();
        list.set_last_opened(&studio);
        assert_eq!(save_for_switch(&store, &list, None), None);
        assert!(list.remove(&WorkspaceId::parse(B).unwrap()));
        store.save(&list).unwrap();
        let written = fs::read_to_string(store.path()).unwrap();
        assert!(
            UNKNOWN.iter().all(|text| written.contains(text)),
            "{written}"
        );

        // A save that fails: the file became a folder holding a file.
        fs::remove_file(store.path()).unwrap();
        fs::create_dir(store.path()).unwrap();
        fs::write(store.path().join("kept"), "").unwrap();
        assert!(save_for_switch(&store, &list, None).is_some());

        // A file that cannot be read, by the process that holds the list and
        // by another.
        let loaded = WorkspacesStore::read_only(unreadable.path()).load();
        assert_eq!(loaded.list.workspaces().len(), 1);
        let loaded = WorkspacesStore::new(unreadable.path()).load();
        assert_eq!(loaded.notice.as_deref(), Some(LIST_SET_ASIDE_TEXT));
    });

    let log = captured.text();
    assert!(
        log.contains("cannot save the list of Workspaces"),
        "the failed save is logged: {log}"
    );
    assert!(
        log.contains("workspaces[2]"),
        "why the file cannot be read is logged: {log}"
    );
    for text in UNKNOWN {
        assert!(!log.contains(text), "{text} in {log}");
    }
}
