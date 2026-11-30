//! What reading a list logs of a runtime it keeps as read: the entry's
//! place, the Workspace's id, the runtime's place and a reason, never a
//! value of the file. Every test passes a scratch app home; none touches the
//! real one.
//!
//! A test binary of its own, with one test, for the reason
//! `workspaces_log.rs` gives: a log line a test of another binary reads
//! without a subscriber could be lost to this one.

use std::fs;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use smithagents_app::workspaces::{WorkspaceId, WorkspacesStore, WORKSPACES_FILE};

/// Studio's id.
const A: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// build box's id.
const B: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";
/// A runtime id, said twice.
const R1: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
/// A runtime id that can be used.
const R2: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";
/// The id of a Workspace whose first runtime is of a newer kind.
const C: &str = "3b2f1a9e-5c4d-4e6f-8a7b-9c0d1e2f3a4b";

/// An `ssh` runtime object on a host whose name must never be logged, with
/// the keys of `extra` first.
fn ssh(extra: Value) -> Value {
    let mut object = extra.as_object().unwrap().clone();
    let runtime = json!({"kind": "ssh", "destination": "dev@logged-host.example", "port": null,
        "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
        "https_listen": "0.0.0.0", "https_address": null});
    for (key, value) in runtime.as_object().unwrap() {
        object.entry(key.clone()).or_insert(value.clone());
    }
    Value::Object(object)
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
fn a_kept_runtime_is_logged_by_its_place_and_ids_only() {
    let more = json!([
        ssh(json!({"id": R1, "name": "logged name"})),
        ssh(json!({"id": R1, "name": "logged name"})),
        ssh(json!({"id": R2, "name": 5})),
        ssh(json!({"name": "logged name"})),
        {"id": "3c4d5e6f-7a8b-4c9d-8e0f-1a2b3c4d5e6f", "kind": "orbital", "name": "logged name"},
    ]);
    // build box's own runtime has a destination ssh would take for an option.
    let far = json!({"kind": "ssh", "destination": "-dev@build.example", "port": null,
        "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
        "https_listen": "0.0.0.0", "https_address": null});
    let file = json!({"version": 1, "last_opened": null, "workspaces": [
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": A, "name": "logged name", "runtime": {"kind": "local"}, "more_runtimes": more},
        {"id": B, "name": "logged name", "runtime": far},
        {"id": C, "name": "logged name", "runtime": {"kind": "orbital", "name": "logged name"}}]});
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(WORKSPACES_FILE), file.to_string()).unwrap();

    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let loaded =
        tracing::subscriber::with_default(subscriber, || WorkspacesStore::new(dir.path()).load());
    assert_eq!(
        loaded.notice, None,
        "nothing about a runtime sets the file aside"
    );
    let studio = loaded.list.get(&WorkspaceId::parse(A).unwrap()).unwrap();
    assert_eq!(studio.runtimes().len(), 6);

    let log = captured.text();
    let line = |place: &str| -> String {
        log.lines()
            .find(|line| line.contains(place))
            .unwrap_or_else(|| panic!("{place} in {log}"))
            .to_owned()
    };
    for (place, reason) in [
        ("more_runtimes[1]", "its id is taken"),
        ("more_runtimes[2]", "its name or connect cannot be read"),
        ("more_runtimes[3]", "its id cannot be used"),
        ("more_runtimes[4]", "a kind this version does not know"),
    ] {
        let line = line(place);
        assert!(line.contains("workspaces[1]"), "{line}");
        assert!(line.contains(A), "{line}");
        assert!(line.contains(reason), "{line}");
        assert!(line.contains("kept"), "{line}");
    }
    let far_line = line("workspaces[2]");
    assert!(far_line.contains(B), "{far_line}");
    assert!(far_line.contains("runtime.destination"), "{far_line}");
    let newer_line = line("workspaces[3]");
    for said in [C, "runtime", "a kind this version does not know", "kept"] {
        assert!(newer_line.contains(said), "{said}: {newer_line}");
    }
    assert!(!log.contains("more_runtimes[0]"), "a runtime in use: {log}");
    for value in [
        "logged-host",
        "logged name",
        "build.example",
        "~/.smithagents",
        R1,
        R2,
        "3c4d5e6f",
        "orbital",
    ] {
        assert!(!log.contains(value), "{value} in {log}");
    }
}
