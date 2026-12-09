//! An older SmithAgents and this one on one `app-workspaces.json`: the
//! older app's reader and writer, frozen in [`older_app`], read what this one
//! writes and set nothing aside, and what they write back loses no runtime,
//! name, id or kept item. Every test passes a scratch app home; none touches
//! the real one.

#[allow(dead_code)]
mod older_app;

use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use smithagents_app::workspaces::{
    Place, RemoveRefused, RuntimeEntry, RuntimeId, RuntimeRef, SshRuntime, Workspace, WorkspaceId,
    WorkspaceList, WorkspacesStore, WORKSPACES_FILE,
};
use smithagents_client::remote::Destination;

/// Studio's id.
const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// build box's id; its first runtime is a usable `ssh` one in every file.
const BUILD_BOX: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";
/// Another Workspace's id, on an entry without keys this version does not know.
const ANNEX: &str = "3b2f1a9e-5c4d-4e6f-8a7b-9c0d1e2f3a4b";
/// Runtime ids.
const R1: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
const R2: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";
const R3: &str = "1f2e3d4c-5b6a-4978-8a9b-0c1d2e3f4a5b";
const R4: &str = "6e5d4c3b-2a19-4f8e-9d7c-6b5a49382716";

fn id(text: &str) -> WorkspaceId {
    WorkspaceId::parse(text).unwrap()
}

fn older_id(text: &str) -> older_app::WorkspaceId {
    older_app::WorkspaceId::parse(text).unwrap()
}

fn build_example() -> Destination {
    Destination::parse("dev@build.example").unwrap()
}

/// An `ssh` runtime object with the form's defaults.
fn ssh_json() -> Value {
    json!({"kind": "ssh", "destination": "dev@build.example", "port": null,
           "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
           "https_listen": "0.0.0.0", "https_address": null})
}

/// [`ssh_json`] on `destination`, with the keys of `extra` first.
fn ssh(destination: &str, extra: Value) -> Value {
    let mut object = extra.as_object().unwrap().clone();
    let mut runtime = ssh_json();
    runtime["destination"] = json!(destination);
    for (key, value) in runtime.as_object().unwrap() {
        object.entry(key.clone()).or_insert(value.clone());
    }
    Value::Object(object)
}

/// The edit an older app makes to build box's first runtime.
fn edited_ssh() -> older_app::Runtime {
    older_app::Runtime::Ssh(older_app::SshRuntime {
        https_port: 8443,
        ..older_app::SshRuntime::new(build_example())
    })
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// The older app removes Studio from the list in `home`: this version then
/// reads every other Workspace as it read them in `list`, and the file holds
/// every other entry as it was.
fn older_app_removes_studio(home: &Path, list: &WorkspaceList, case: &str) {
    let path = home.join(WORKSPACES_FILE);
    let before = read_json(&path);
    let mut older = older_app::read(&fs::read(&path).unwrap()).expect(case);
    assert!(older.remove(&older_id(STUDIO)), "{case}");
    fs::write(&path, older_app::write(&older)).unwrap();

    let after = WorkspacesStore::new(home).load();
    assert_eq!(after.notice, None, "{case}");
    let mut without = list.clone();
    assert!(without.remove(&id(STUDIO)), "{case}");
    assert_eq!(runtimes_of(&after.list), runtimes_of(&without), "{case}");
    let others: Vec<Value> = before["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["id"] != STUDIO)
        .cloned()
        .collect();
    assert_eq!(read_json(&path)["workspaces"], json!(others), "{case}");
}

/// The list `file` makes as this version reads it, from a scratch app home.
fn load(file: &Value) -> WorkspaceList {
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join(WORKSPACES_FILE), file.to_string()).unwrap();
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None, "{file}");
    loaded.list
}

/// Every Workspace of `list` with what this version reads of its runtimes.
fn runtimes_of(list: &WorkspaceList) -> Vec<Workspace> {
    list.workspaces().to_vec()
}

/// The items of every `more_runtimes` of `file` that this version keeps as
/// read, each written out with its keys in their order.
fn kept_items(file: &Value) -> Vec<String> {
    let list = load(file);
    let mut items = Vec::new();
    for workspace in list.workspaces() {
        let Some(entry) = file["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == workspace.id.as_str())
        else {
            continue;
        };
        for (n, runtime) in workspace.runtimes().iter().enumerate().skip(1) {
            if let RuntimeEntry::Kept { .. } = runtime {
                items.push(serde_json::to_string(&entry["more_runtimes"][n - 1]).unwrap());
            }
        }
    }
    items
}

#[test]
fn todays_file_read_and_saved_with_nothing_changed_is_what_todays_app_writes() {
    // Keys this version does not know at the top, on an entry and inside a
    // runtime, and an entry whose keys are not in the order the app writes.
    let today = json!({"version": 1, "theme": {"accent": "teal"}, "last_opened": STUDIO,
        "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": STUDIO, "pinned": true, "name": "Studio", "runtime": {"kind": "local"}},
            {"name": "Annex", "id": ANNEX, "runtime": {"kind": "local", "nice": 1}},
            {"id": BUILD_BOX, "name": "build box", "runtime": ssh("dev@build.example",
                json!({"jump": "bastion"}))}]});
    let todays = older_app::write(&older_app::read(today.to_string().as_bytes()).unwrap());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(WORKSPACES_FILE);
    fs::write(&path, &todays).unwrap();
    let mut store = WorkspacesStore::new(dir.path());
    let loaded = store.load();
    assert_eq!(loaded.notice, None);
    assert_eq!(fs::read(&path).unwrap(), todays, "loading writes nothing");
    store.save(&loaded.list).unwrap();
    assert_eq!(
        String::from_utf8(fs::read(&path).unwrap()).unwrap(),
        String::from_utf8(todays).unwrap(),
        "byte for byte"
    );
}

#[test]
fn an_older_app_reads_what_this_one_writes_and_keeps_every_runtime() {
    // In every file: a key this version does not know on Studio's entry, one
    // inside its first runtime, and one inside a usable item of its
    // `more_runtimes`.
    let usable = || ssh("dev@gpu.example", json!({"id": R1, "zone": "west"}));
    let studio = |runtime: Value, mut more: Vec<Value>| {
        more.insert(0, usable());
        json!({"id": STUDIO, "pinned": true, "name": "Studio", "runtime": runtime,
               "more_runtimes": more})
    };
    let here = || json!({"kind": "local", "nice": 1});
    let unusable = |extra: Value| ssh("dev@lab.example", extra);
    let table = [
        (
            "several runtimes",
            studio(
                here(),
                vec![ssh("dev@lab.example", json!({"id": R2, "name": "lab box"}))],
            ),
        ),
        (
            "a named first runtime",
            studio(
                json!({"kind": "local", "nice": 1, "name": "Laptop"}),
                vec![],
            ),
        ),
        (
            "a runtime of an unknown kind",
            studio(
                here(),
                vec![json!({"id": R3, "kind": "orbital", "zone": [1, 2], "name": "far"})],
            ),
        ),
        (
            "a first runtime whose id is its own",
            studio(json!({"kind": "local", "id": R4, "nice": 1}), vec![]),
        ),
        (
            "a runtime it does not connect to",
            studio(
                here(),
                vec![ssh("dev@lab.example", json!({"id": R2, "connect": false}))],
            ),
        ),
        (
            "an id twice in one Workspace",
            studio(here(), vec![unusable(json!({"id": R1}))]),
        ),
        (
            "its own Workspace's id",
            studio(here(), vec![unusable(json!({"id": STUDIO}))]),
        ),
        (
            "another Workspace's id",
            studio(here(), vec![unusable(json!({"id": BUILD_BOX}))]),
        ),
        (
            "local",
            studio(here(), vec![unusable(json!({"id": "local"}))]),
        ),
        ("no id", studio(here(), vec![unusable(json!({}))])),
        (
            "an id that is not text",
            studio(here(), vec![unusable(json!({"id": 7}))]),
        ),
        (
            "a name of another shape",
            studio(here(), vec![unusable(json!({"id": R2, "name": ["x"]}))]),
        ),
        (
            "a connect of another shape",
            studio(here(), vec![unusable(json!({"id": R2, "connect": "no"}))]),
        ),
    ];
    for (case, entry) in table {
        let file = json!({"version": 1, "last_opened": null, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            entry,
            {"id": BUILD_BOX, "name": "build box", "runtime": ssh_json()}]});
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::write(home.join(WORKSPACES_FILE), file.to_string()).unwrap();
        let mut store = WorkspacesStore::new(home);
        let loaded = store.load();
        assert_eq!(loaded.notice, None, "{case}");
        let mut list = loaded.list;
        assert!(list.rename(&id(STUDIO), "Studio 2".into()), "{case}");
        store.save(&list).unwrap();
        let written = fs::read(store.path()).unwrap();

        // Read whole: before any edit, the older app writes it back byte for byte.
        let older = older_app::read(&written).expect(case);
        assert_eq!(
            String::from_utf8(older_app::write(&older)).unwrap(),
            String::from_utf8(written.clone()).unwrap(),
            "{case}"
        );

        // The older app renames Studio and edits build box's first runtime.
        let mut older = older_app::read(&written).expect(case);
        assert!(older.rename(&older_id(STUDIO), "Lab".into()), "{case}");
        assert!(
            older.update(&older_id(BUILD_BOX), "build box".into(), edited_ssh()),
            "{case}"
        );
        fs::write(store.path(), older_app::write(&older)).unwrap();
        let again = WorkspacesStore::new(home).load();
        assert_eq!(again.notice, None, "{case}");

        // Everything this version read before is read again, with the two edits.
        let mut before_with_edits = list.clone();
        assert!(before_with_edits.rename(&id(STUDIO), "Lab".into()));
        assert!(before_with_edits.update_runtime(
            &id(BUILD_BOX),
            &RuntimeId::of_workspace(&id(BUILD_BOX)),
            None,
            Place::Ssh(SshRuntime {
                https_port: 8443,
                ..SshRuntime::new(build_example())
            }),
        ));
        assert_eq!(
            runtimes_of(&again.list),
            runtimes_of(&before_with_edits),
            "{case}"
        );
        // Every kept item is in the file exactly as it was first read.
        assert_eq!(
            kept_items(&read_json(&store.path())),
            kept_items(&file),
            "{case}"
        );
        // And the keys this version does not know are where they were.
        let studio = &read_json(&store.path())["workspaces"][1];
        assert_eq!(studio["pinned"], true, "{case}");
        assert_eq!(studio["runtime"]["nice"], 1, "{case}");
        assert_eq!(studio["more_runtimes"][0]["zone"], "west", "{case}");

        older_app_removes_studio(home, &again.list, case);
    }
}

#[test]
fn an_older_app_keeps_the_shapes_this_version_writes_first() {
    let built_in = |runtime: Value| json!({"id": "local", "name": "Local", "runtime": runtime});
    let plain_built_in = || built_in(json!({"kind": "local"}));
    let studio = || {
        json!({"id": STUDIO, "pinned": true, "name": "Studio",
               "runtime": {"kind": "local", "nice": 1}})
    };
    let far = |extra: Value| {
        json!({"id": BUILD_BOX, "name": "build box",
               "runtime": ssh("dev@build.example", extra)})
    };
    // Each case: the file's three entries; whether the older app opens
    // Studio (and so can rename it); and what the file holds after the
    // older app's edit, where that is this version's.
    let table = [
        (
            "the built-in Workspace's runtime with a name",
            [
                built_in(json!({"kind": "local", "name": "Laptop"})),
                studio(),
                far(json!({})),
            ],
            true,
            vec![("/workspaces/0/runtime/name", json!("Laptop"))],
        ),
        (
            "the built-in Workspace's runtime not connected",
            [
                built_in(json!({"kind": "local", "connect": false})),
                studio(),
                far(json!({})),
            ],
            true,
            vec![("/workspaces/0/runtime/connect", json!(false))],
        ),
        (
            "build box's runtime named and not connected",
            [
                plain_built_in(),
                studio(),
                far(json!({"name": "gpu box", "connect": false})),
            ],
            true,
            vec![
                ("/workspaces/2/runtime/name", json!("gpu box")),
                ("/workspaces/2/runtime/connect", json!(false)),
            ],
        ),
        (
            "a first runtime of a kind this version does not know",
            [
                plain_built_in(),
                json!({"id": STUDIO, "pinned": true, "name": "Studio",
                       "runtime": {"kind": "orbital", "zone": [1, 2], "name": "far"},
                       "more_runtimes": [ssh("dev@gpu.example", json!({"id": R1}))]}),
                far(json!({})),
            ],
            false,
            vec![
                (
                    "/workspaces/1/runtime",
                    json!({"kind": "orbital", "zone": [1, 2], "name": "far"}),
                ),
                ("/workspaces/1/more_runtimes/0/id", json!(R1)),
            ],
        ),
        (
            "more_runtimes that is not a list",
            [
                plain_built_in(),
                json!({"id": STUDIO, "pinned": true, "name": "Studio",
                       "runtime": {"kind": "local"}, "more_runtimes": {}}),
                far(json!({})),
            ],
            true,
            vec![("/workspaces/1/more_runtimes", json!({}))],
        ),
    ];
    for (case, entries, older_opens_studio, kept) in table {
        let file = json!({"version": 1, "last_opened": null, "workspaces": entries});
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::write(home.join(WORKSPACES_FILE), file.to_string()).unwrap();
        let mut store = WorkspacesStore::new(home);
        let loaded = store.load();
        assert_eq!(loaded.notice, None, "{case}");
        let mut list = loaded.list;
        assert!(list.rename(&id(STUDIO), "Studio 2".into()), "{case}");
        store.save(&list).unwrap();
        let written = fs::read(store.path()).unwrap();

        // Read whole: before any edit, the older app writes it back byte for byte.
        let older = older_app::read(&written).expect(case);
        assert_eq!(
            String::from_utf8(older_app::write(&older)).unwrap(),
            String::from_utf8(written.clone()).unwrap(),
            "{case}"
        );

        // The older app renames Studio when it opens it, and edits build
        // box's first runtime, which may hold this version's keys.
        let mut older = older_app::read(&written).expect(case);
        assert_eq!(
            older.rename(&older_id(STUDIO), "Lab".into()),
            older_opens_studio,
            "{case}"
        );
        assert!(
            older.update(&older_id(BUILD_BOX), "build box".into(), edited_ssh()),
            "{case}"
        );
        fs::write(store.path(), older_app::write(&older)).unwrap();
        let again = WorkspacesStore::new(home).load();
        assert_eq!(again.notice, None, "{case}");

        // This version reads what it read before, with the older app's edits.
        let mut before_with_edits = list.clone();
        if older_opens_studio {
            assert!(before_with_edits.rename(&id(STUDIO), "Lab".into()));
        }
        let far_name = list
            .workspace(&id(BUILD_BOX))
            .and_then(|far| far.first_usable())
            .expect("build box opens")
            .name
            .clone();
        assert!(before_with_edits.update_runtime(
            &id(BUILD_BOX),
            &RuntimeId::of_workspace(&id(BUILD_BOX)),
            far_name,
            Place::Ssh(SshRuntime {
                https_port: 8443,
                ..SshRuntime::new(build_example())
            }),
        ));
        assert_eq!(
            runtimes_of(&again.list),
            runtimes_of(&before_with_edits),
            "{case}"
        );

        // The file is what this version wrote, with the two edits and
        // nothing else.
        let mut expected: Value = serde_json::from_slice(&written).unwrap();
        if older_opens_studio {
            expected["workspaces"][1]["name"] = json!("Lab");
        }
        expected["workspaces"][2]["runtime"]["https_port"] = json!(8443);
        let after_edits = read_json(&store.path());
        assert_eq!(after_edits, expected, "{case}");
        for (pointer, value) in &kept {
            assert_eq!(
                after_edits.pointer(pointer),
                Some(value),
                "{case}: {pointer}"
            );
        }

        older_app_removes_studio(home, &again.list, case);
    }
}

/// The older app reads `written` (what this version saved of `list`), writes
/// it back, renames Studio when it opens it and edits build box's first
/// runtime, writes again; this version then finds every runtime, name and id
/// it had but for those two edits, and the older app removes Studio without
/// loss of another entry.
fn older_app_edits_and_removes(written: &[u8], list: &WorkspaceList, case: &str) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join(WORKSPACES_FILE);
    fs::write(&path, written).unwrap();

    let older = older_app::read(written).expect(case);
    assert_eq!(
        String::from_utf8(older_app::write(&older)).unwrap(),
        String::from_utf8(written.to_vec()).unwrap(),
        "{case}"
    );
    let mut older = older_app::read(written).expect(case);
    let renamed = older.rename(&older_id(STUDIO), "Lab".into());
    assert!(
        older.update(&older_id(BUILD_BOX), "build box".into(), edited_ssh()),
        "{case}"
    );
    fs::write(&path, older_app::write(&older)).unwrap();
    let again = WorkspacesStore::new(home).load();
    assert_eq!(again.notice, None, "{case}");

    let mut expected = list.clone();
    if renamed {
        assert!(expected.rename(&id(STUDIO), "Lab".into()), "{case}");
    }
    let far_name = list
        .workspace(&id(BUILD_BOX))
        .and_then(|far| far.first_usable())
        .expect("build box opens")
        .name
        .clone();
    assert!(
        expected.update_runtime(
            &id(BUILD_BOX),
            &RuntimeId::of_workspace(&id(BUILD_BOX)),
            far_name,
            Place::Ssh(SshRuntime {
                https_port: 8443,
                ..SshRuntime::new(build_example())
            }),
        ),
        "{case}"
    );
    assert_eq!(runtimes_of(&again.list), runtimes_of(&expected), "{case}");
    older_app_removes_studio(home, &again.list, case);
}

#[test]
fn an_older_app_reads_a_list_whose_runtimes_were_added_and_removed() {
    let today = json!({"version": 1, "last_opened": null, "workspaces": [
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "pinned": true, "name": "Studio", "runtime": {"kind": "local", "nice": 1}},
        {"id": BUILD_BOX, "name": "build box", "runtime": ssh_json()}]});
    let dir = tempfile::tempdir().unwrap();
    let mut store = WorkspacesStore::new(dir.path());
    fs::write(store.path(), today.to_string()).unwrap();
    let loaded = store.load();
    assert_eq!(loaded.notice, None);
    let mut list = loaded.list;

    // This version adds two runtimes to Studio and saves.
    for (name, destination) in [
        ("gpu box", "dev@gpu.example"),
        ("lab box", "dev@lab.example"),
    ] {
        let place = Place::Ssh(SshRuntime::new(Destination::parse(destination).unwrap()));
        list.add_runtime(&id(STUDIO), Some(name.into()), place, None)
            .unwrap();
    }
    store.save(&list).unwrap();
    let written = fs::read(store.path()).unwrap();
    assert_eq!(
        read_json(&store.path())["workspaces"][1]["more_runtimes"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    older_app_edits_and_removes(&written, &list, "two runtimes added");

    // Then removes Studio's first runtime and saves.
    let first = RuntimeRef::Id(RuntimeId::of_workspace(&id(STUDIO)));
    assert_eq!(list.remove_runtime(&id(STUDIO), &first), Ok(()));
    store.save(&list).unwrap();
    let written = fs::read(store.path()).unwrap();
    let studio = &read_json(&store.path())["workspaces"][1];
    assert_eq!(studio["runtime"]["name"], "gpu box");
    assert_eq!(studio["more_runtimes"].as_array().map(Vec::len), Some(1));
    older_app_edits_and_removes(&written, &list, "the first runtime removed");

    // A kept item after the first, whose first is removed: the older app
    // lists Studio as a kind it does not know, keeps the entry whole, and
    // its write is byte for byte this version's.
    let kept = json!({"id": R3, "kind": "orbital"});
    let file = json!({"version": 1, "last_opened": null, "workspaces": [
        {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local"}, "more_runtimes": [kept]},
        {"id": BUILD_BOX, "name": "build box", "runtime": ssh_json()}]});
    let mut list = load(&file);
    let first = RuntimeRef::Id(RuntimeId::of_workspace(&id(STUDIO)));
    assert_eq!(list.remove_runtime(&id(STUDIO), &first), Ok(()));
    let home = tempfile::tempdir().unwrap();
    let store = WorkspacesStore::new(home.path());
    store.save(&list).unwrap();
    let written = fs::read(store.path()).unwrap();
    assert_eq!(read_json(&store.path())["workspaces"][1]["runtime"], kept);
    let mut older = older_app::read(&written).unwrap();
    assert!(
        !older.rename(&older_id(STUDIO), "Lab".into()),
        "Studio is a kind it does not know"
    );
    assert_eq!(
        String::from_utf8(older_app::write(&older)).unwrap(),
        String::from_utf8(written).unwrap()
    );
}

#[test]
fn a_blank_name_never_lets_a_remove_break_the_list_for_an_older_app() {
    // Studio's name is blank in the file (a hand edit) and its first runtime
    // is of a kind this version does not know.
    for next in [
        ssh("dev@gpu.example", json!({"id": R1})),
        json!({"id": R1, "kind": "local"}),
    ] {
        let file = json!({"version": 1, "last_opened": null, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": STUDIO, "name": " ", "runtime": {"kind": "orbital"}, "more_runtimes": [next]}]});
        let mut list = load(&file);
        let first = RuntimeRef::Id(RuntimeId::of_workspace(&id(STUDIO)));
        let home = tempfile::tempdir().unwrap();
        let mut store = WorkspacesStore::new(home.path());
        let save = |store: &WorkspacesStore, list: &WorkspaceList| {
            store.save(list).unwrap();
            fs::read(store.path()).unwrap()
        };
        // The refusal changes nothing: the older app accepts the file.
        assert_eq!(
            list.remove_runtime(&id(STUDIO), &first),
            Err(RemoveRefused::NextCannotStandFirst)
        );
        let after_refusal = save(&store, &list);
        // The rename lifts it, and the remove then goes through.
        assert!(list.rename(&id(STUDIO), "Studio".into()));
        assert_eq!(list.remove_runtime(&id(STUDIO), &first), Ok(()));
        let after_remove = save(&store, &list);
        for written in [after_refusal, after_remove] {
            let older = older_app::read(&written).expect("the older app accepts the file");
            // Its own write is read back by this version with every runtime
            // and nothing set aside.
            fs::write(store.path(), older_app::write(&older)).unwrap();
            let loaded = store.load();
            assert_eq!(loaded.notice, None);
            assert_eq!(runtimes_of(&loaded.list).len(), 2);
            let studio = loaded.list.get(&id(STUDIO)).unwrap();
            assert_eq!(studio.runtimes().len(), list_runtime_count(&written));
        }
    }
}

/// The runtimes Studio has in `written`: its `runtime` and `more_runtimes`.
fn list_runtime_count(written: &[u8]) -> usize {
    let file: Value = serde_json::from_slice(written).unwrap();
    let studio = &file["workspaces"][1];
    1 + studio["more_runtimes"].as_array().map_or(0, Vec::len)
}
