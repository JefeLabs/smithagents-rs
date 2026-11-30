//! A Workspace's runtimes in `app-workspaces.json`: the first in `runtime`,
//! the others in `more_runtimes`; how their ids, names and `connect` are read,
//! what is kept as read, and what the writer adds to what an older app
//! writes. Every test passes a scratch app home; none touches the real one.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use smithagents_app::workspaces::{
    Kept, Place, RuntimeEntry, RuntimeId, SshRuntime, WorkspaceId, WorkspaceList, WorkspacesStore,
    WORKSPACES_FILE,
};
use smithagents_client::remote::Destination;

/// Studio's id.
const A: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// build box's id.
const B: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";
/// Two runtime ids.
const R1: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
const R2: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";

fn id(text: &str) -> WorkspaceId {
    WorkspaceId::parse(text).unwrap()
}

fn runtime_id(text: &str) -> RuntimeId {
    RuntimeId::parse(text).unwrap()
}

/// A runtime id no file of these tests holds yet.
fn new_id() -> String {
    RuntimeId::random().to_string()
}

/// An `ssh` runtime object with the form's defaults.
fn ssh_json() -> Value {
    json!({"kind": "ssh", "destination": "dev@build.example", "port": null,
           "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
           "https_listen": "0.0.0.0", "https_address": null})
}

/// [`ssh_json`] with the keys of `extra` first, then the runtime's own.
fn ssh(extra: Value) -> Value {
    let mut object = extra.as_object().unwrap().clone();
    for (key, value) in ssh_json().as_object().unwrap() {
        object.entry(key.clone()).or_insert(value.clone());
    }
    Value::Object(object)
}

fn local() -> Value {
    json!({"id": "local", "name": "Local", "runtime": {"kind": "local"}})
}

fn studio() -> Value {
    json!({"id": A, "name": "Studio", "runtime": {"kind": "local"}})
}

fn build_box() -> Value {
    json!({"id": B, "name": "build box", "runtime": ssh_json()})
}

/// Studio with `more_runtimes`.
fn studio_with(more: Vec<Value>) -> Value {
    json!({"id": A, "name": "Studio", "runtime": {"kind": "local"}, "more_runtimes": more})
}

fn file(workspaces: Vec<Value>) -> Value {
    json!({"version": 1, "last_opened": null, "workspaces": workspaces})
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// The list `file` makes, as the app reads it from a scratch app home: it
/// is never set aside.
fn load(file: Value) -> WorkspaceList {
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join(WORKSPACES_FILE), file.to_string()).unwrap();
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None, "the list is read");
    loaded.list
}

/// `list` as the app saves it, in a scratch app home.
fn saved(list: &WorkspaceList) -> Value {
    let home = tempfile::tempdir().unwrap();
    let store = WorkspacesStore::new(home.path());
    store.save(list).unwrap();
    read_json(&store.path())
}

/// The keys of the JSON object `value`, in the order the file has them.
fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect()
}

/// What the reader made of a runtime: ("known", its id), or ("newer", the id
/// it took) or ("unreadable", the id it took).
fn shape(entry: &RuntimeEntry) -> (&'static str, Option<String>) {
    match entry {
        RuntimeEntry::Known(runtime) => ("known", Some(runtime.id.to_string())),
        RuntimeEntry::Kept { why, id, .. } => (
            match why {
                Kept::NewerKind => "newer",
                Kept::Unreadable => "unreadable",
            },
            id.as_ref().map(RuntimeId::to_string),
        ),
    }
}

/// Every id a runtime of `list` took, in the list's order.
fn usable_ids(list: &WorkspaceList) -> Vec<RuntimeId> {
    list.workspaces()
        .iter()
        .flat_map(|workspace| workspace.runtimes())
        .filter_map(RuntimeEntry::id)
        .cloned()
        .collect()
}

#[test]
fn todays_entries_are_workspaces_of_one_runtime_with_their_own_ids() {
    let list = load(file(vec![local(), studio(), build_box()]));
    let ids: Vec<_> = list
        .workspaces()
        .iter()
        .map(|w| {
            (
                w.runtimes().len(),
                w.first().id().unwrap().as_str().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        ids,
        [
            (1, "local".to_owned()),
            (1, A.to_owned()),
            (1, B.to_owned())
        ]
    );
    let far = list.workspace(&id(B)).unwrap().runtime().unwrap();
    assert_eq!(far.name, None);
    assert!(far.connect);
    assert_eq!(
        far.place,
        Place::Ssh(SshRuntime::new(
            Destination::parse("dev@build.example").unwrap()
        ))
    );
    let here = list.workspace(&id(A)).unwrap().runtime().unwrap();
    assert_eq!(
        (here.id.as_str(), &here.name, here.connect, &here.place),
        (A, &None, true, &Place::ThisComputer)
    );
    assert_eq!(saved(&list), file(vec![local(), studio(), build_box()]));
}

#[test]
fn the_built_in_workspace_opens_whatever_its_runtime_holds() {
    // Values rule 5 refuses, and an id of its own: read as absent, and kept.
    let odd = json!({"kind": "local", "id": "x", "name": 5, "connect": "no", "nice": 1});
    // Values it reads, and an `id` of `null`, which is not its own key here.
    let named = json!({"kind": "local", "id": null, "name": "Laptop", "connect": false});
    // Another Workspace's id.
    let studios = json!({"id": A, "kind": "local"});
    for (runtime, name, connect) in [
        (odd, None, true),
        (named, Some("Laptop".to_owned()), false),
        (studios, None, true),
    ] {
        let entry = json!({"id": "local", "name": "Local", "runtime": runtime.clone()});
        let mut list = load(file(vec![entry, studio()]));
        let at_launch = list.at_launch();
        assert_eq!(at_launch.id, WorkspaceId::local(), "{runtime}");
        let read = at_launch.runtime().expect("always usable");
        assert_eq!(
            (read.id.as_str(), &read.name, read.connect, &read.place),
            ("local", &name, connect, &Place::ThisComputer),
            "{runtime}"
        );
        // Studio's runtime keeps its own id.
        assert_eq!(
            shape(list.workspace(&id(A)).unwrap().first()),
            ("known", Some(A.to_owned()))
        );

        // Saved after a rename of Studio: local's runtime is exactly as read.
        assert!(list.rename(&id(A), "Lab".into()));
        let written = saved(&list);
        assert_eq!(written["workspaces"][0]["runtime"], runtime);
        assert_eq!(keys(&written["workspaces"][0]["runtime"]), keys(&runtime));
        assert_eq!(written["workspaces"][1]["name"], "Lab");
    }
}

#[test]
fn the_reader_follows_the_rules_for_ids_names_and_connect() {
    let (new8, new9, new10, new12) = (new_id(), new_id(), new_id(), new_id());
    let items = vec![
        ssh(json!({"id": R1})),
        ssh(json!({"id": R1, "name": "gpu box"})),
        ssh(json!({"id": A})),
        ssh(json!({"id": B})),
        ssh(json!({"id": "local"})),
        ssh(json!({})),
        ssh(json!({"id": 5})),
        ssh(json!({"id": R2.to_uppercase()})),
        ssh(json!({"id": new8, "name": 5})),
        ssh(json!({"id": new9, "connect": "no"})),
        ssh(json!({"id": new10, "name": null, "connect": false})),
        json!({"id": R2, "kind": "orbital"}),
        json!({"id": new12, "kind": "ssh", "destination": "-bad"}),
        json!("dev@build.example"),
    ];
    let list = load(file(vec![local(), studio_with(items), build_box()]));
    let studio = list.get(&id(A)).unwrap();
    assert_eq!(studio.runtimes().len(), 15);
    let unusable = ("unreadable", None);
    let cases = [
        ("known", Some(R1.to_owned())),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        unusable.clone(),
        ("known", Some(new10.clone())),
        ("newer", Some(R2.to_owned())),
        ("unreadable", Some(new12)),
        unusable,
    ];
    for (index, expected) in cases.into_iter().enumerate() {
        assert_eq!(shape(&studio.runtimes()[index + 1]), expected, "{index}");
    }
    // A kept runtime keeps its name when it is a text.
    assert!(matches!(&studio.runtimes()[2],
        RuntimeEntry::Kept { name: Some(name), .. } if name == "gpu box"));
    assert!(matches!(
        &studio.runtimes()[9],
        RuntimeEntry::Kept { name: None, .. }
    ));
    let ten = studio.runtimes()[11].known().unwrap();
    assert_eq!((&ten.name, ten.connect), (&None, false));
    assert_eq!(
        shape(list.get(&id(B)).unwrap().first()),
        ("known", Some(B.to_owned())),
        "build box keeps its id: Studio's item could not take it"
    );
    assert!(list.workspace(&id(A)).is_some(), "Studio still opens");
    assert!(list.workspace(&id(B)).is_some());
}

#[test]
fn a_first_runtime_whose_id_name_or_connect_cannot_be_used_is_kept() {
    for extra in [
        json!({"id": A}),
        json!({"id": "local"}),
        json!({"id": 5}),
        json!({"id": R2.to_uppercase()}),
        json!({"name": 5}),
        json!({"connect": "no"}),
    ] {
        let far = json!({"id": B, "name": "build box", "runtime": ssh(extra.clone())});
        let list = load(file(vec![local(), studio(), far.clone()]));
        assert_eq!(
            shape(list.get(&id(B)).unwrap().first()),
            ("unreadable", None),
            "{extra}"
        );
        assert!(list.workspace(&id(B)).is_none(), "build box opens: {extra}");
        assert_eq!(saved(&list)["workspaces"][2], far, "kept as read: {extra}");
    }
}

#[test]
fn two_runtimes_never_end_with_one_id() {
    let studio = studio_with(vec![ssh(json!({"id": R1, "name": "gpu box"}))]);
    let far = json!({"id": B, "name": "build box", "runtime": ssh(json!({"id": R1}))});

    // Studio first in the file.
    let list = load(file(vec![local(), studio.clone(), far.clone()]));
    let (in_studio, far_first) = (
        &list.get(&id(A)).unwrap().runtimes()[1],
        list.get(&id(B)).unwrap().first(),
    );
    assert_eq!(shape(in_studio), ("known", Some(R1.into())));
    assert_eq!(shape(far_first), ("unreadable", None));
    assert!(list.workspace(&id(B)).is_none(), "build box does not open");
    let ids = usable_ids(&list);
    assert_eq!(ids.len(), ids.iter().collect::<HashSet<_>>().len());

    // build box first in the file.
    let list = load(file(vec![local(), far, studio]));
    assert_eq!(
        shape(list.get(&id(B)).unwrap().first()),
        ("known", Some(R1.into()))
    );
    assert_eq!(
        shape(&list.get(&id(A)).unwrap().runtimes()[1]),
        ("unreadable", None)
    );
    assert!(list.workspace(&id(B)).is_some(), "build box opens");
    let ids = usable_ids(&list);
    assert_eq!(ids.len(), ids.iter().collect::<HashSet<_>>().len());
}

#[test]
fn a_runtime_of_an_unknown_kind_in_more_runtimes_survives_a_save_and_its_workspace_opens() {
    let item = json!({"id": R2, "kind": "orbital", "zone": [1, 2], "name": "gpu box"});
    let mut list = load(file(vec![local(), studio_with(vec![item.clone()])]));
    assert!(list.workspace(&id(A)).is_some());
    assert_eq!(
        shape(&list.get(&id(A)).unwrap().runtimes()[1]),
        ("newer", Some(R2.to_owned()))
    );
    assert!(list.rename(&id(A), "Lab".into()));
    let written = saved(&list);
    assert_eq!(written["workspaces"][1]["more_runtimes"], json!([item]));
    assert_eq!(
        keys(&written["workspaces"][1]["more_runtimes"][0]),
        ["id", "kind", "zone", "name"]
    );
    assert_eq!(written["workspaces"][1]["name"], "Lab");
}

#[test]
fn a_more_runtimes_that_is_not_a_list_of_runtimes_is_kept_as_read() {
    for value in [json!([]), json!(null), json!({"a": 1}), json!("x")] {
        let entry = json!({"id": A, "name": "Studio", "more_runtimes": value,
                           "runtime": {"kind": "local"}});
        let mut list = load(file(vec![local(), entry]));
        assert_eq!(list.get(&id(A)).unwrap().runtimes().len(), 1, "{value}");
        assert!(list.workspace(&id(A)).is_some(), "{value}");
        assert!(list.rename(&id(A), "Lab".into()));
        let written = saved(&list);
        let studio = &written["workspaces"][1];
        assert_eq!(studio["more_runtimes"], value);
        assert_eq!(
            keys(studio),
            ["id", "name", "more_runtimes", "runtime"],
            "{value}"
        );
        assert_eq!(studio["runtime"], json!({"kind": "local"}), "{value}");
    }
}

#[test]
fn the_writer_adds_only_what_differs_from_todays_file() {
    // Studio's runtime with this version's own keys at their defaults, and
    // one key it does not know: its layout is kept for that key.
    let entry = json!({"id": A, "name": "Studio", "runtime":
        {"kind": "local", "id": A, "nice": 1, "name": null, "connect": true}});
    let mut list = load(file(vec![local(), entry]));
    assert!(list.rename(&id(A), "Lab".into()));
    let written = saved(&list);
    assert_eq!(
        written["workspaces"][1]["runtime"],
        json!({"kind": "local", "nice": 1})
    );
    assert_eq!(keys(&written["workspaces"][1]["runtime"]), ["kind", "nice"]);

    // Read again and its runtime named: the name goes at the end.
    let mut list = load(written);
    assert!(list.update_runtime(
        &id(A),
        &RuntimeId::of_workspace(&id(A)),
        Some("Laptop".into()),
        Place::ThisComputer
    ));
    let written = saved(&list);
    assert_eq!(
        keys(&written["workspaces"][1]["runtime"]),
        ["kind", "nice", "name"]
    );
    assert_eq!(written["workspaces"][1]["runtime"]["name"], "Laptop");
    assert!(written["workspaces"][1].get("more_runtimes").is_none());

    // An item that is not connected says so; one that is says nothing.
    let mut off = json!({"id": R1});
    off.as_object_mut()
        .unwrap()
        .extend(ssh_json().as_object().unwrap().clone());
    off["connect"] = json!(false);
    let mut on = off.clone();
    on["connect"] = json!(true);
    for (item, expected) in [
        (off.clone(), off.clone()),
        (on, {
            let mut without = off;
            without.as_object_mut().unwrap().shift_remove("connect");
            without
        }),
    ] {
        let far = json!({"id": B, "name": "build box", "runtime": ssh_json(),
                         "more_runtimes": [item]});
        let mut list = load(file(vec![local(), far]));
        assert!(list.rename(&id(B), "Build box".into()));
        let written = saved(&list);
        let more = &written["workspaces"][1]["more_runtimes"][0];
        assert_eq!(more, &expected);
        assert_eq!(keys(more), keys(&expected));
        assert_eq!(written["workspaces"][1]["runtime"], ssh_json());
    }
}

#[test]
fn a_new_workspace_is_written_as_todays_app_writes_it_and_its_runtime_by_the_designs_example() {
    let mut list = WorkspaceList::local_only();
    let plain = list.add_local("Studio".into());
    let named = list.add("Lab".into(), Some("Laptop".into()), Place::ThisComputer);
    let first = list.get(&named).unwrap().runtime().unwrap();
    assert_eq!(first.id, RuntimeId::of_workspace(&named));
    assert_eq!(
        (&first.name, first.connect),
        (&Some("Laptop".to_owned()), true)
    );
    let written = saved(&list);
    assert_eq!(
        written["workspaces"][1],
        json!({"id": plain.as_str(), "name": "Studio", "runtime": {"kind": "local"}})
    );
    assert_eq!(
        written["workspaces"][2],
        json!({"id": named.as_str(), "name": "Lab", "runtime": {"kind": "local", "name": "Laptop"}})
    );
    assert_eq!(keys(&written["workspaces"][2]["runtime"]), ["kind", "name"]);
    // Read back, the same list.
    assert_eq!(load(written), list);
}

#[test]
fn launching_writes_nothing_also_when_runtimes_carry_no_ids() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let items = vec![ssh(json!({"name": "gpu box"})), json!({"kind": "local"})];
    let text = file(vec![local(), studio_with(items), build_box()]).to_string();
    fs::write(home.join(WORKSPACES_FILE), &text).unwrap();
    for _ in 0..2 {
        let loaded = WorkspacesStore::new(home).load();
        assert_eq!(loaded.notice, None);
        assert_eq!(
            loaded.list.get(&id(A)).unwrap().runtimes().len(),
            3,
            "kept, not dropped"
        );
    }
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        text
    );
    assert_eq!(
        fs::read_dir(home).unwrap().count(),
        1,
        "nothing else is made"
    );
}

#[test]
fn rename_and_update_runtime_keep_every_other_key() {
    let usable = ssh(json!({"id": R1, "zone": "west"}));
    let newer = json!({"id": R2, "kind": "orbital", "zone": [1]});
    let unreadable = ssh(json!({"name": "gpu box"}));
    let entry = json!({"id": A, "pinned": true, "name": "Studio",
        "runtime": {"nice": 5, "kind": "local"},
        "more_runtimes": [usable, newer, unreadable]});
    let mut list = load(file(vec![local(), entry]));
    let before = list.clone();

    // Refused, and nothing changes: another kind of place, a kept runtime,
    // a runtime that is not listed, a Workspace that is not listed.
    let studio = id(A);
    let first = RuntimeId::of_workspace(&studio);
    let far = Place::Ssh(SshRuntime::new(
        Destination::parse("dev@build.example").unwrap(),
    ));
    assert!(!list.update_runtime(&studio, &first, None, far.clone()));
    assert!(!list.update_runtime(&studio, &runtime_id(R1), None, Place::ThisComputer));
    assert!(!list.update_runtime(&studio, &runtime_id(R2), None, Place::ThisComputer));
    assert!(!list.update_runtime(&studio, &RuntimeId::random(), None, Place::ThisComputer));
    assert!(!list.update_runtime(&id(B), &first, None, Place::ThisComputer));
    assert!(!list.rename(&id(B), "x".into()));
    assert_eq!(list, before);

    assert!(list.rename(&studio, "Lab".into()));
    assert!(list.update_runtime(&studio, &first, Some("Laptop".into()), Place::ThisComputer));
    let Place::Ssh(ssh_place) = far else {
        unreachable!()
    };
    let moved = Place::Ssh(SshRuntime {
        https_port: 8443,
        ..ssh_place
    });
    assert!(list.update_runtime(&studio, &runtime_id(R1), None, moved));
    let written = saved(&list);
    let studio = &written["workspaces"][1];
    assert_eq!(
        keys(studio),
        ["id", "pinned", "name", "runtime", "more_runtimes"]
    );
    assert_eq!(studio["pinned"], true);
    assert_eq!(studio["name"], "Lab");
    assert_eq!(
        studio["runtime"],
        json!({"nice": 5, "kind": "local", "name": "Laptop"})
    );
    assert_eq!(keys(&studio["runtime"]), ["nice", "kind", "name"]);
    let mut usable_moved = usable.clone();
    usable_moved["https_port"] = json!(8443);
    assert_eq!(studio["more_runtimes"][0], usable_moved);
    assert_eq!(keys(&studio["more_runtimes"][0]), keys(&usable));
    for (index, kept) in [(1, &newer), (2, &unreadable)] {
        assert_eq!(&studio["more_runtimes"][index], kept);
        assert_eq!(
            serde_json::to_string(&studio["more_runtimes"][index]).unwrap(),
            serde_json::to_string(kept).unwrap(),
            "byte for byte"
        );
    }
}

#[test]
fn a_workspace_whose_first_runtime_is_kept_keeps_its_entrys_order() {
    let far = json!({"name": "far", "runtime": {"kind": "orbital"}, "id": B});
    let mut list = load(file(vec![local(), studio(), far.clone()]));
    assert!(list.get(&id(B)).is_some());
    assert!(list.workspace(&id(B)).is_none(), "never opened");
    assert!(list.rename(&id(A), "Lab".into()));
    let written = saved(&list);
    assert_eq!(written["workspaces"][2], far);
    assert_eq!(keys(&written["workspaces"][2]), ["name", "runtime", "id"]);

    // Renamed itself: its name changes in its place, its runtime does not.
    assert!(list.rename(&id(B), "near".into()));
    let written = saved(&list);
    assert_eq!(keys(&written["workspaces"][2]), ["name", "runtime", "id"]);
    assert_eq!(written["workspaces"][2]["name"], "near");
    assert_eq!(written["workspaces"][2]["runtime"], far["runtime"]);
}

#[test]
fn removing_a_workspace_takes_its_runtimes_with_it() {
    let usable = ssh(json!({"id": R1, "zone": "west"}));
    let mut list = load(file(vec![local(), studio_with(vec![usable]), build_box()]));
    assert!(list.remove(&id(A)));
    assert!(list.get(&id(A)).is_none());
    // Nothing of it is kept, not even what its runtimes held.
    assert_eq!(list, load(file(vec![local(), build_box()])));
    assert_eq!(saved(&list), file(vec![local(), build_box()]));
}

#[test]
fn a_runtime_prints_its_id_and_kind_and_never_its_name_or_values() {
    let here = json!({"kind": "local", "name": "lantern laptop", "glow": "lantern-glow"});
    let kept = json!({"id": R1, "kind": "orbital", "name": "lantern kept",
                      "zone": "lantern-zone", "port": 4321});
    let far = json!({"kind": "ssh", "name": "lantern box", "destination": "dev@lantern.example",
        "port": 2222, "home": "~/lantern-home", "data_path": "port_forward", "https_port": 8443,
        "https_listen": "10.9.8.7", "https_address": "lantern-address.example"});
    let list = load(file(vec![
        local(),
        json!({"id": A, "name": "Studio", "runtime": here, "more_runtimes": [kept]}),
        json!({"id": B, "name": "build box", "runtime": far}),
    ]));
    let studio = list.get(&id(A)).unwrap();
    let build_box = list.get(&id(B)).unwrap();
    let entries = [
        &studio.runtimes()[0],
        &studio.runtimes()[1],
        build_box.first(),
    ];
    assert_eq!(
        entries.map(shape),
        [
            ("known", Some(A.to_owned())),
            ("newer", Some(R1.to_owned())),
            ("known", Some(B.to_owned()))
        ]
    );
    let values = [
        "lantern",
        "orbital",
        "4321",
        "2222",
        "port_forward",
        "8443",
        "10.9.8.7",
        "smithagents",
    ];
    for entry in entries {
        for shown in [format!("{entry:?}"), format!("{entry:#?}")] {
            for value in values {
                assert!(!shown.contains(value), "{value} in {shown}");
            }
        }
    }
    let runtime = build_box.runtime().unwrap();
    for shown in [format!("{runtime:?}"), format!("{runtime:#?}")] {
        for value in values {
            assert!(!shown.contains(value), "{value} in {shown}");
        }
    }
    assert_eq!(
        format!("{runtime:?}"),
        format!("Runtime {{ id: RuntimeId({B:?}), kind: \"ssh\", .. }}")
    );
    assert_eq!(
        format!("{:?}", entries[1]),
        format!("Kept {{ why: NewerKind, id: Some(RuntimeId({R1:?})), .. }}")
    );
}
