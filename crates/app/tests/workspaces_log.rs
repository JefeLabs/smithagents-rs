//! What reading an unreadable `app-workspaces.json` logs: an entry is named by
//! its place and its id only. Every test passes a scratch app home; none
//! touches the real one.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. In a
//! binary whose other tests read unreadable lists on their own threads,
//! without a subscriber, that record can say "never" while this test
//! listens, and the line is lost.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use smithagents_app::workspaces::{WorkspacesStore, LIST_SET_ASIDE_TEXT, WORKSPACES_FILE};

const A: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";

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
fn the_log_names_an_unreadable_entry_by_its_place_and_id_only() {
    // An entry will hold how to reach another machine: none of it but the id
    // is ever logged.
    let local = json!({"id": "local", "name": "Local", "runtime": {"kind": "local"}});
    let ssh = json!({"kind": "ssh", "destination": "dev@build.example"});
    let file = |workspaces: Value| json!({"version": 1, "workspaces": workspaces});
    for (text, place) in [
        (file(json!([local, "dev@build.example"])), "workspaces[1]"),
        (
            file(json!([local, {"id": "../x", "name": "build box", "runtime": ssh}])),
            "workspaces[1]",
        ),
        (
            file(json!([local, {"name": "build box", "runtime": ssh}])),
            "workspaces[1]",
        ),
        (
            file(json!([local, {"id": A, "name": "build box",
                "runtime": {"destination": "dev@build.example"}}])),
            "workspaces[1]",
        ),
        (
            file(json!([local, {"id": A, "runtime": ssh}])),
            "workspaces[1]",
        ),
        (
            file(
                json!([local, {"id": A, "name": "x", "runtime": {"kind": "local"}},
                {"id": A, "name": "build box", "runtime": ssh}]),
            ),
            "workspaces[2]",
        ),
        (
            file(json!([{"id": "local", "name": "build box", "runtime": ssh}])),
            "workspaces[0]",
        ),
        (
            json!({"version": 1, "last_opened": {"name": "build box", "runtime": ssh},
                "workspaces": [local]}),
            "last_opened",
        ),
        // An ssh entry this version cannot read, then one that sets the
        // whole file aside: nothing is said to be kept.
        (
            file(
                json!([local, {"id": A, "name": "build box", "runtime": ssh},
                "dev@build.example"]),
            ),
            "workspaces[2]",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_file(dir.path(), &text);
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let loaded = tracing::subscriber::with_default(subscriber, || {
            WorkspacesStore::new(dir.path()).load()
        });
        assert_eq!(
            loaded.notice.as_deref(),
            Some(LIST_SET_ASIDE_TEXT),
            "{text}"
        );
        let log = captured.text();
        assert!(log.contains(place), "{place} in {log}");
        assert!(!log.contains("dev@build.example"), "{log}");
        assert!(!log.contains("build box"), "{log}");
        // The file was set aside, its entries with it.
        assert!(!log.contains("kept"), "{log}");
    }

    // An entry of kind ssh this version cannot read, whose destination could
    // be read as an option of ssh, is kept: the file is not set aside, and
    // the line that says so names the entry's place, its id and the key,
    // never its values.
    let dir = tempfile::tempdir().unwrap();
    write_file(
        dir.path(),
        &file(json!([local, {"id": A, "name": "build box", "runtime": {
            "kind": "ssh", "destination": "-dev@build.example", "port": null,
            "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
            "https_listen": "0.0.0.0", "https_address": "dev.build.example"}}])),
    );
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let loaded =
        tracing::subscriber::with_default(subscriber, || WorkspacesStore::new(dir.path()).load());
    assert_eq!(loaded.notice, None);
    let log = captured.text();
    assert!(log.contains("workspaces[1]"), "{log}");
    assert!(log.contains(A), "{log}");
    assert!(log.contains("runtime.destination"), "{log}");
    assert!(log.contains("kept"), "{log}");
    assert!(!log.contains("dev@build.example"), "{log}");
    assert!(!log.contains("dev.build.example"), "{log}");
    assert!(!log.contains("build box"), "{log}");
}
