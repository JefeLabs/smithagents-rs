//! The list of Workspaces and `app-workspaces.json`. Every test passes a scratch
//! app home; none touches the real one. A runtime on another machine is
//! reached through `fake-ssh` only: no test runs the real `ssh`.

mod common;

use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use common::remote::{FakeRemote, READY_PATIENCE};
use serde_json::{json, Value};
use smithagents_app::link::{DaemonLink, DaemonPlace};
use smithagents_app::model::{Action, Connection};
use smithagents_app::workspaces::{
    make_workspace_folder, save_for_switch, sign_in_folders, workspace_folder, DataPathChoice,
    Kept, LoadedList, Place, Runtime, RuntimeEntry, RuntimeId, SignInFolders, SshRuntime,
    Workspace, WorkspaceId, WorkspaceList, WorkspacesStore, BUILT_IN_NAME, LIST_READ_ONLY_TEXT,
    LIST_SET_ASIDE_TEXT, SET_ASIDE_FILE, WORKSPACES_FILE,
};
use smithagents_app::{shell_options, AppConfig};
use smithagents_client::remote::{Destination, HttpsListen, RemoteHome};
use smithagents_core::agent::Isolation;
use smithagents_core::daemon::read_lockfile;

const A: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const B: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";

#[test]
fn the_sign_in_folders_are_found_without_reading_inside() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let folder = dir.path();
    let none = SignInFolders::default();
    assert_eq!(sign_in_folders(folder), none, "nothing in it");

    // A folder with no permission at all is found, never opened.
    let claude = folder.join("claude-config");
    fs::create_dir(&claude).unwrap_or_else(|e| panic!("no folder: {e}"));
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o000))
        .unwrap_or_else(|e| panic!("no mode: {e}"));
    let found = sign_in_folders(folder);
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o700))
        .unwrap_or_else(|e| panic!("no mode back: {e}"));
    assert_eq!(
        found,
        SignInFolders {
            claude_config: true,
            ..none
        }
    );

    // A file with the name of one is not one; nor is a link to a folder.
    fs::write(folder.join("codex-home"), b"not a folder")
        .unwrap_or_else(|e| panic!("no file: {e}"));
    assert!(!sign_in_folders(folder).codex_home);
    let elsewhere = dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap_or_else(|e| panic!("no folder: {e}"));
    fs::remove_dir(&claude).unwrap_or_else(|e| panic!("no removal: {e}"));
    std::os::unix::fs::symlink(&elsewhere, &claude).unwrap_or_else(|e| panic!("no link: {e}"));
    assert!(!sign_in_folders(folder).claude_config, "a link is not it");

    // agy's two places each count; only the first is a direct child.
    fs::create_dir_all(folder.join("logs").join("agy")).unwrap_or_else(|e| panic!("no: {e}"));
    assert!(sign_in_folders(folder).agy, "logs/agy");
    fs::remove_dir(folder.join("logs").join("agy")).unwrap_or_else(|e| panic!("no: {e}"));
    assert!(!sign_in_folders(folder).agy);
    fs::create_dir(folder.join("agy-home")).unwrap_or_else(|e| panic!("no: {e}"));
    assert!(sign_in_folders(folder).agy, "agy-home");
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn write_file(home: &Path, value: &Value) {
    fs::write(home.join(WORKSPACES_FILE), value.to_string()).unwrap();
}

fn names(list: &WorkspaceList) -> Vec<&str> {
    list.workspaces()
        .iter()
        .map(|workspace| workspace.name.as_str())
        .collect()
}

fn id(text: &str) -> WorkspaceId {
    WorkspaceId::parse(text).unwrap()
}

/// The built-in Workspace as a file holds it under the name `name`: the
/// name is the file's, never [`BUILT_IN_NAME`] by itself.
fn built_in_named(name: &str) -> Workspace {
    let mut local = Workspace::local();
    local.name = name.to_owned();
    local
}

/// The app's configuration with the app home `home`: a daemon and an `ssh`
/// program at paths where nothing is (no test here starts either).
fn app_config(home: &Path) -> AppConfig {
    AppConfig {
        app_home: home.to_owned(),
        daemon_bin: "/path/to/smithagentsd".into(),
        version: "0.1.0".into(),
        ssh_program: "/path/to/fake-ssh".into(),
    }
}

fn build_example() -> Destination {
    Destination::parse("dev@build.example").unwrap()
}

#[test]
fn a_missing_file_is_local_alone_and_nothing_is_written() {
    let home = tempfile::tempdir().unwrap();
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None);
    assert_eq!(loaded.list.at_launch(), &Workspace::local());
    assert_eq!(loaded.list.workspaces().len(), 1);
    assert!(!home.path().join(WORKSPACES_FILE).exists());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn the_list_round_trips_and_is_private() {
    let home = tempfile::tempdir().unwrap();
    let mut store = WorkspacesStore::new(home.path());
    assert_eq!(store.path(), home.path().join(WORKSPACES_FILE));
    let mut list = WorkspaceList::local_only();
    let studio = list.add_local("Studio".into());
    list.set_last_opened(&studio);
    store.save(&list).unwrap();
    assert_eq!(mode(&store.path()), 0o600);
    assert_eq!(
        read_json(&store.path()),
        json!({"version": 1, "last_opened": studio.as_str(),
            "workspaces": [{"id": "local", "name": "Main", "runtime": {"kind": "local"}},
                           {"id": studio.as_str(), "name": "Studio", "runtime": {"kind": "local"}}]})
    );
    let loaded = store.load();
    assert_eq!(loaded.notice, None);
    assert_eq!(loaded.list, list);
    assert_eq!(loaded.list.at_launch().name, "Studio");
    assert_eq!(WorkspaceId::parse(studio.as_str()), Some(studio));
}

#[test]
fn a_file_without_local_gets_it_back_first() {
    let home = tempfile::tempdir().unwrap();
    write_file(
        home.path(),
        &json!({"version": 1, "last_opened": A,
            "workspaces": [{"id": A, "name": "Studio", "runtime": {"kind": "local"}}]}),
    );
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None);
    let list = loaded.list;
    assert_eq!(names(&list), ["Main", "Studio"]);
    assert_eq!(list.workspaces()[0], Workspace::local());
    assert_eq!(list.at_launch().name, "Studio");
    assert_eq!(list.at_launch().id, id(A));
}

#[test]
fn a_new_home_names_the_built_in_workspace_main_and_an_old_one_keeps_its_name() {
    assert_eq!(BUILT_IN_NAME, "Main");

    // A new home, with no file: the built-in Workspace is "Main", opened at
    // launch, and nothing is written.
    let dir = tempfile::tempdir().unwrap();
    let loaded = WorkspacesStore::new(dir.path()).load();
    assert_eq!(loaded.notice, None);
    assert_eq!(loaded.list.at_launch().id, WorkspaceId::local());
    assert_eq!(loaded.list.at_launch().name, "Main");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

    // A file without local: it is added first, named "Main".
    let dir = tempfile::tempdir().unwrap();
    write_file(
        dir.path(),
        &json!({"version": 1,
            "workspaces": [{"id": A, "name": "Studio", "runtime": {"kind": "local"}}]}),
    );
    let loaded = WorkspacesStore::new(dir.path()).load();
    assert_eq!(loaded.notice, None);
    assert_eq!(names(&loaded.list), ["Main", "Studio"]);

    // A file today's app wrote, whose built-in Workspace is "Local": the
    // name is the owner's and stays.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let local = json!({"id": "local", "name": "Local", "runtime": {"kind": "local"}});
    write_file(
        &home,
        &json!({"version": 1, "workspaces": [local.clone(),
            {"id": A, "name": "Studio", "runtime": {"kind": "local"}}]}),
    );
    let before = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    // A launch: the list is read and the Workspace opened at launch gets
    // its shell's options. It writes nothing.
    let mut store = WorkspacesStore::new(&home);
    let LoadedList { mut list, notice } = store.load();
    assert_eq!(notice, None);
    assert_eq!(names(&list), ["Local", "Studio"]);
    let opened = list.at_launch().clone();
    assert_eq!(
        (opened.id.clone(), opened.name.as_str()),
        (WorkspaceId::local(), "Local")
    );
    let _options = shell_options(
        &app_config(&home),
        &opened,
        opened.first_usable().unwrap(),
        &workspace_folder(&home, &opened.id),
    );
    assert_eq!(
        fs::read(home.join(WORKSPACES_FILE)).unwrap(),
        before,
        "a launch writes nothing"
    );
    // A switch to Studio saves the list; then Studio is renamed and saved.
    let studio = id(A);
    list.set_last_opened(&studio);
    assert_eq!(save_for_switch(&store, &list, None), None);
    assert_eq!(read_json(&store.path())["workspaces"][0], local);
    assert!(list.rename(&studio, "Lab".into()));
    store.save(&list).unwrap();
    let saved = read_json(&store.path());
    assert_eq!(saved["workspaces"][0], local);
    assert_eq!(saved["last_opened"], A);
    let loaded = store.load();
    assert_eq!(names(&loaded.list), ["Local", "Lab"]);
    assert_eq!(
        loaded.list.get(&WorkspaceId::local()).unwrap().name,
        "Local"
    );
}

#[test]
fn a_last_opened_that_names_no_entry_is_dropped() {
    for last_opened in [json!(B), json!("../x"), json!(null)] {
        let home = tempfile::tempdir().unwrap();
        write_file(
            home.path(),
            &json!({"version": 1, "last_opened": last_opened,
                "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                               {"id": A, "name": "Studio", "runtime": {"kind": "local"}}]}),
        );
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load();
        assert_eq!(loaded.notice, None, "{last_opened}");
        assert_eq!(
            loaded.list.at_launch(),
            &built_in_named("Local"),
            "{last_opened}"
        );
        store.save(&loaded.list).unwrap();
        assert_eq!(read_json(&store.path())["last_opened"], Value::Null);
    }
}

#[test]
fn an_entry_of_a_newer_kind_is_kept_as_it_is() {
    let home = tempfile::tempdir().unwrap();
    let newer = json!({"id": B, "name": "build box", "extra": [1, 2],
                       "runtime": {"kind": "orbital", "destination": "dev@build.example", "port": null}});
    write_file(
        home.path(),
        &json!({"version": 1, "last_opened": B,
            "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}}, newer]}),
    );
    let mut store = WorkspacesStore::new(home.path());
    let loaded = store.load();
    assert_eq!(loaded.notice, None);
    let mut list = loaded.list;
    let id_b = id(B);
    let listed = &list.workspaces()[1];
    assert_eq!(listed.name, "build box");
    assert!(matches!(
        listed.first(),
        RuntimeEntry::Kept {
            why: Kept::NewerKind,
            ..
        }
    ));
    assert_eq!(listed.id, id_b);
    assert_eq!(list.workspace(&id_b), None);
    assert_eq!(
        list.at_launch().id,
        WorkspaceId::local(),
        "a newer kind is never opened"
    );
    list.add_local("Studio".into());
    store.save(&list).unwrap();
    let written = read_json(&store.path());
    assert_eq!(written["workspaces"][1], newer);
    assert_eq!(written["last_opened"], B, "last_opened is written back");
    assert_eq!(names(&store.load().list), ["Local", "build box", "Studio"]);

    // It can be renamed: its runtime is written back exactly as read.
    assert!(list.rename(&id_b, "x".into()));
    store.save(&list).unwrap();
    let written = read_json(&store.path());
    let mut renamed = newer.clone();
    renamed["name"] = json!("x");
    assert_eq!(written["workspaces"][1], renamed);
    assert_eq!(keys(&written["workspaces"][1]), keys(&newer));
    assert_eq!(
        keys(&written["workspaces"][1]["runtime"]),
        keys(&newer["runtime"])
    );
    assert_eq!(names(&store.load().list), ["Local", "x", "Studio"]);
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

/// The file at `path` still has, in their places, the keys this version
/// does not know of the file written by
/// [`keys_this_version_does_not_know_are_written_back_in_their_places`].
fn assert_unknown_keys_kept(path: &Path, step: &str) {
    let file = read_json(path);
    assert_eq!(
        keys(&file),
        ["version", "theme", "last_opened", "workspaces"],
        "{step}"
    );
    assert_eq!(
        file["theme"],
        json!({"accent": "teal", "rows": [1, 2]}),
        "{step}"
    );
    let local = &file["workspaces"][0];
    assert_eq!(keys(local), ["id", "pinned", "name", "runtime"], "{step}");
    assert_eq!(local["id"], "local", "{step}");
    assert_eq!(local["pinned"], true, "{step}");
    assert_eq!(keys(&local["runtime"]), ["nice", "kind"], "{step}");
    assert_eq!(
        local["runtime"],
        json!({"nice": 5, "kind": "local"}),
        "{step}"
    );
}

#[test]
fn keys_this_version_does_not_know_are_written_back_in_their_places() {
    let home = tempfile::tempdir().unwrap();
    // A key this version does not know at the top, one on local and one
    // inside its runtime, each between or before keys it knows.
    let text = format!(
        r#"{{"version": 1, "theme": {{"accent": "teal", "rows": [1, 2]}}, "last_opened": null,
            "workspaces": [
              {{"id": "local", "pinned": true, "name": "Local",
                "runtime": {{"nice": 5, "kind": "local"}}}},
              {{"id": "{A}", "name": "Studio", "runtime": {{"kind": "local"}}}},
              {{"id": "{B}", "name": "Annex", "runtime": {{"kind": "local"}}}}]}}"#
    );
    fs::write(home.path().join(WORKSPACES_FILE), text).unwrap();
    let mut store = WorkspacesStore::new(home.path());
    let loaded = store.load();
    assert_eq!(loaded.notice, None);
    let mut list = loaded.list;
    assert_eq!(names(&list), ["Local", "Studio", "Annex"]);

    // A create.
    let created = list.add_local("New".into());
    store.save(&list).unwrap();
    assert_unknown_keys_kept(&store.path(), "after a create");
    assert_eq!(
        read_json(&store.path())["workspaces"][3],
        json!({"id": created.as_str(), "name": "New", "runtime": {"kind": "local"}})
    );

    // A rename of another entry.
    assert!(list.rename(&id(A), "Lab".into()));
    store.save(&list).unwrap();
    assert_unknown_keys_kept(&store.path(), "after a rename");
    assert_eq!(read_json(&store.path())["workspaces"][1]["name"], "Lab");

    // A switch.
    list.set_last_opened(&id(A));
    assert_eq!(save_for_switch(&store, &list, None), None);
    assert_unknown_keys_kept(&store.path(), "after a switch");
    assert_eq!(read_json(&store.path())["last_opened"], A);

    // A remove of another entry.
    assert!(list.remove(&id(B)));
    store.save(&list).unwrap();
    assert_unknown_keys_kept(&store.path(), "after a remove");
    assert_eq!(
        names(&store.load().list),
        ["Local", "Lab", "New"],
        "the list reads back"
    );

    // Read again and saved as it is: the same file.
    let written = fs::read(store.path()).unwrap();
    let again = store.load().list;
    store.save(&again).unwrap();
    assert_eq!(fs::read(store.path()).unwrap(), written);
}

#[test]
fn an_unreadable_file_is_set_aside_and_the_list_starts_over() {
    // Named `app-…`, as the app's other files in the app home are.
    assert_eq!(WORKSPACES_FILE, "app-workspaces.json");
    assert_eq!(SET_ASIDE_FILE, "app-workspaces.json.unreadable");
    assert_eq!(
        LIST_SET_ASIDE_TEXT,
        "The list of Workspaces could not be read. \
         It was set aside as app-workspaces.json.unreadable."
    );
    let local = r#"{"id": "local", "name": "Local", "runtime": {"kind": "local"}}"#;
    let upper_a = A.to_uppercase();
    for text in [
        "{not json".to_owned(),
        "[]".to_owned(),
        r#"{"version": 1}"#.to_owned(),
        r#"{"version": 2, "workspaces": []}"#.to_owned(),
        r#"{"version": 1, "last_opened": 7, "workspaces": []}"#.to_owned(),
        r#"{"version": 1, "workspaces": [{"id": "../x", "name": "x", "runtime": {"kind": "local"}}]}"#
            .to_owned(),
        format!(
            r#"{{"version": 1, "workspaces": [{local},
                {{"id": "{A}", "name": "one", "runtime": {{"kind": "local"}}}},
                {{"id": "{A}", "name": "two", "runtime": {{"kind": "ssh"}}}}]}}"#
        ),
        r#"{"version": 1, "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "ssh"}}]}"#
            .to_owned(),
        format!(
            r#"{{"version": 1, "workspaces": [{{"id": "{A}", "name": "   ", "runtime": {{"kind": "local"}}}}]}}"#
        ),
        format!(r#"{{"version": 1, "workspaces": [{{"id": "{A}", "runtime": {{"kind": "local"}}}}]}}"#),
        format!(
            r#"{{"version": 1, "workspaces": [{{"id": "{A}", "name": 7, "runtime": {{"kind": "ssh"}}}}]}}"#
        ),
        format!(r#"{{"version": 1, "workspaces": [{{"id": "{A}", "name": "x", "runtime": {{}}}}]}}"#),
        format!(
            r#"{{"version": 1, "workspaces": [{{"id": "{upper_a}", "name": "x", "runtime": {{"kind": "local"}}}}]}}"#
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::write(home.join(WORKSPACES_FILE), &text).unwrap();
        let mut store = WorkspacesStore::new(home);
        let loaded = store.load();
        assert_eq!(loaded.notice.as_deref(), Some(LIST_SET_ASIDE_TEXT), "{text}");
        assert!(!store.is_held(), "{text}");
        assert_eq!(
            fs::read_to_string(home.join(SET_ASIDE_FILE)).unwrap(),
            text
        );
        assert!(!home.join(WORKSPACES_FILE).exists(), "{text}");
        assert_eq!(loaded.list, WorkspaceList::local_only(), "{text}");

        // A save afterwards writes a fresh file and leaves the set-aside one as it was.
        store.save(&loaded.list).unwrap();
        assert_eq!(
            fs::read_to_string(home.join(SET_ASIDE_FILE)).unwrap(),
            text
        );
        assert_eq!(store.load().list, WorkspaceList::local_only(), "{text}");
    }
}

#[test]
fn a_list_that_cannot_be_set_aside_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    // A folder holding a file at the set-aside name, so setting aside fails
    // where a write would not.
    fs::create_dir(home.join(SET_ASIDE_FILE)).unwrap();
    fs::write(home.join(SET_ASIDE_FILE).join("kept"), "kept").unwrap();
    let mut store = WorkspacesStore::new(home);
    let loaded = store.load();
    let notice = loaded.notice.unwrap();
    assert!(
        notice.starts_with("The list of Workspaces could not be read or set aside ("),
        "{notice}"
    );
    assert!(
        notice.ends_with("). Changes to the list are not saved."),
        "{notice}"
    );
    assert_eq!(loaded.list, WorkspaceList::local_only());
    assert!(store.is_held());
    assert!(store.save(&loaded.list).is_err());
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        "{not json"
    );
    assert_eq!(
        fs::read_to_string(home.join(SET_ASIDE_FILE).join("kept")).unwrap(),
        "kept"
    );
}

#[test]
fn an_older_set_aside_file_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(home.join(SET_ASIDE_FILE), "the older list").unwrap();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    let mut store = WorkspacesStore::new(home);
    let loaded = store.load();
    let notice = loaded.notice.unwrap();
    assert!(
        notice.starts_with("The list of Workspaces could not be read or set aside ("),
        "{notice}"
    );
    assert!(store.save(&loaded.list).is_err());
    assert_eq!(
        fs::read_to_string(home.join(SET_ASIDE_FILE)).unwrap(),
        "the older list"
    );
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE)).unwrap(),
        "{not json"
    );
}

#[test]
fn a_workspace_folder_never_leaves_the_workspaces_folder() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    assert_eq!(workspace_folder(home, &WorkspaceId::local()), home);
    let id = WorkspaceId::random();
    assert!(!id.is_local());
    assert_eq!(
        workspace_folder(home, &id),
        home.join("app-workspaces").join(id.as_str())
    );
    assert_eq!(id.to_string(), id.as_str());
    assert!(WorkspaceId::local().is_local());
    assert_eq!(WorkspaceId::parse("local"), Some(WorkspaceId::local()));
    for text in [
        "../x",
        "a/b",
        "",
        ".",
        "LOCAL",
        "7C0E6C1E-6F0B-4C53-9D0B-1F6F0F5E2A11",
        "7c0e6c1e6f0b4c539d0b1f6f0f5e2a11",
        "{7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11}",
        "urn:uuid:7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
    ] {
        assert_eq!(WorkspaceId::parse(text), None, "{text:?}");
    }
}

#[test]
fn a_workspace_keeps_its_daemon_and_its_app_files_in_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let app = app_config(&home);
    let studio_id = WorkspaceId::random();
    let studio = Workspace::new(
        studio_id.clone(),
        "Studio".into(),
        Runtime::first_of(&studio_id, Place::ThisComputer),
    );
    let folder = workspace_folder(&home, &studio.id);
    let options = shell_options(&app, &studio, studio.first_usable().unwrap(), &folder);
    let link = options.link.as_ref().unwrap();
    assert_eq!(link.home(), Some(folder.as_path()));
    let DaemonPlace::Local { daemon_bin, .. } = &link.daemon else {
        panic!("not a local daemon: {:?}", link.daemon);
    };
    assert_eq!(daemon_bin, Path::new("/path/to/smithagentsd"));
    assert_eq!(link.version, "0.1.0");
    assert_eq!(
        options.app_state.as_ref().unwrap().path(),
        folder.join("app-state.json")
    );
    let feedback = options.feedback.as_ref().unwrap();
    assert_eq!(
        feedback.store.as_ref().unwrap().dir(),
        folder.join("feedback").join("draft")
    );
    assert!(feedback.capturer.is_none() && feedback.picker.is_none());
    assert_eq!(options.page_origin, None);
    assert_eq!(
        options.layout.as_ref().unwrap().path(),
        home.join("app-layout.json")
    );
    assert_eq!(
        options.settings.as_ref().unwrap().path(),
        home.join("app-settings.json")
    );
    assert_eq!(options.workspace_name, None, "the root names the Workspace");
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0, "nothing is made");
}

#[test]
fn local_keeps_every_path_the_app_used_before_there_were_several() {
    // A person who upgrades finds their daemon, their agents and their app
    // files where they were: all in the app home.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let app = app_config(&home);
    let local = Workspace::local();
    let options = shell_options(
        &app,
        &local,
        local.first_usable().unwrap(),
        &workspace_folder(&home, &WorkspaceId::local()),
    );
    assert_eq!(options.link.as_ref().unwrap().home(), Some(home.as_path()));
    assert_eq!(
        options.app_state.as_ref().unwrap().path(),
        home.join("app-state.json")
    );
    assert_eq!(
        options
            .feedback
            .as_ref()
            .unwrap()
            .store
            .as_ref()
            .unwrap()
            .dir(),
        home.join("feedback").join("draft")
    );
    assert_eq!(
        options.layout.as_ref().unwrap().path(),
        home.join("app-layout.json")
    );
    assert_eq!(
        options.layout.as_ref().unwrap().window_path(),
        home.join("app-window.json")
    );
    assert_eq!(
        options.settings.as_ref().unwrap().path(),
        home.join("app-settings.json")
    );
}

#[test]
fn local_is_never_removed_and_the_others_are() {
    let home = tempfile::tempdir().unwrap();
    write_file(
        home.path(),
        &json!({"version": 1, "last_opened": B,
            "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
                           {"id": B, "name": "build box", "runtime": {"kind": "orbital"}}]}),
    );
    let mut list = WorkspacesStore::new(home.path()).load().list;
    let newer_id = id(B);
    let studio = list.add_local("Studio".into());
    list.set_last_opened(&studio);
    assert!(!list.remove(&WorkspaceId::local()));
    assert!(list.rename(&WorkspaceId::local(), "Laptop".into()));
    assert!(list.rename(&studio, "Studio 2".into()));
    assert_eq!(list.workspace(&studio).unwrap().name, "Studio 2");
    assert!(list.remove(&studio));
    assert!(!list.remove(&studio), "it is gone already");
    assert_eq!(
        list.at_launch().id,
        WorkspaceId::local(),
        "the removed Workspace is no longer opened at launch"
    );
    assert!(list.remove(&newer_id));
    assert_eq!(names(&list), ["Laptop"]);
    assert_eq!(list.at_launch().name, "Laptop");
}

#[test]
fn a_folder_at_the_file_name_is_held_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::create_dir(home.join(WORKSPACES_FILE)).unwrap();
    fs::write(home.join(WORKSPACES_FILE).join("kept"), "kept").unwrap();
    let mut store = WorkspacesStore::new(home);
    let loaded = store.load();
    let notice = loaded.notice.unwrap();
    assert!(
        notice.starts_with("The list of Workspaces could not be read or set aside ("),
        "{notice}"
    );
    assert_eq!(loaded.list, WorkspaceList::local_only());
    assert!(store.save(&loaded.list).is_err());
    assert_eq!(
        fs::read_to_string(home.join(WORKSPACES_FILE).join("kept")).unwrap(),
        "kept"
    );
    assert!(!home.join(SET_ASIDE_FILE).exists());
}

#[test]
fn a_file_that_cannot_be_read_is_held_where_it_is() {
    // Only a file that was read and could not be understood is set aside: one
    // the app may not read may well be a good list.
    if rustix::process::geteuid().is_root() {
        // Root reads a file of mode 000, so there is nothing to test.
        eprintln!("skipped: run as root, which reads a file of mode 000");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    write_file(
        home,
        &json!({"version": 1, "last_opened": A, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": A, "name": "Studio", "runtime": {"kind": "local"}}]}),
    );
    let file = home.join(WORKSPACES_FILE);
    let written = fs::read(&file).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();

    let mut store = WorkspacesStore::new(home);
    let loaded = store.load();

    let notice = loaded.notice.unwrap();
    assert!(
        notice.starts_with("The list of Workspaces could not be read or set aside ("),
        "{notice}"
    );
    assert!(
        notice.ends_with("). Changes to the list are not saved."),
        "{notice}"
    );
    assert!(store.is_held());
    assert_eq!(loaded.list, WorkspaceList::local_only());
    assert!(store.save(&loaded.list).is_err());
    assert!(!home.join(SET_ASIDE_FILE).exists(), "not set aside");
    assert_eq!(mode(&file), 0o000, "left as it is");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::read(&file).unwrap(), written, "never written over");
}

#[test]
fn a_held_list_is_not_saved_for_a_switch_and_its_notice_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    // A folder at the set-aside name: the file cannot be set aside.
    fs::create_dir(home.join(SET_ASIDE_FILE)).unwrap();
    let mut store = WorkspacesStore::new(home);
    let LoadedList { mut list, notice } = store.load();
    let notice = notice.expect("a notice");
    assert!(store.is_held());
    // A list with one more entry, opened last.
    let studio = list.add_local("Studio".to_owned());
    list.set_last_opened(&studio);

    assert_eq!(
        save_for_switch(&store, &list, Some(&notice)),
        Some(notice.clone())
    );
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), b"{not json");
}

#[test]
fn a_switch_saves_the_list_or_says_why_it_could_not() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    write_file(
        home,
        &json!({"version": 1, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": A, "name": "Studio", "runtime": {"kind": "local"}}]}),
    );
    let mut store = WorkspacesStore::new(home);
    let mut list = store.load().list;
    let studio = WorkspaceId::parse(A).unwrap();
    list.set_last_opened(&studio);

    assert_eq!(save_for_switch(&store, &list, None), None);
    assert_eq!(read_json(&home.join(WORKSPACES_FILE))["last_opened"], A);

    // The file becomes a folder holding a file: no save can replace it.
    let file = home.join(WORKSPACES_FILE);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    fs::write(file.join("kept"), "").unwrap();
    let said = save_for_switch(&store, &list, None).expect("a failure is said");
    assert!(
        said.starts_with("Could not save the list of Workspaces: "),
        "{said}"
    );
    assert!(file.join("kept").is_file());
}

// ---- Another app process holds the list --------------------------------------

#[test]
fn a_read_only_store_reads_the_whole_list_and_never_writes_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    write_file(
        home,
        &json!({"version": 1, "last_opened": A, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": A, "name": "Studio", "runtime": {"kind": "local"}},
            {"id": B, "name": "build box", "runtime": {"kind": "orbital"}}]}),
    );
    let written = fs::read(home.join(WORKSPACES_FILE)).unwrap();
    let mut store = WorkspacesStore::read_only(home);
    let LoadedList { mut list, notice } = store.load();

    assert_eq!(names(&list), ["Local", "Studio", "build box"]);
    assert_eq!(list.at_launch().id, id(A));
    assert_eq!(notice.as_deref(), Some(LIST_READ_ONLY_TEXT));
    assert_eq!(
        LIST_READ_ONLY_TEXT,
        "SmithAgents is already open on this computer. \
         Changes to the list of Workspaces are not saved in this window."
    );
    assert!(store.is_read_only());
    assert!(!store.is_held(), "a third state, not a held list");
    list.add_local("Annex".to_owned());
    assert!(store.save(&list).is_err());
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
    // A switch says the notice and saves nothing.
    assert_eq!(
        save_for_switch(&store, &list, Some(LIST_READ_ONLY_TEXT)),
        Some(LIST_READ_ONLY_TEXT.to_owned())
    );
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), written);
}

#[test]
fn a_read_only_store_never_sets_a_file_aside_nor_makes_one() {
    // The file is the other process's: an unreadable one is left where it is.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(home.join(WORKSPACES_FILE), "{not json").unwrap();
    let mut store = WorkspacesStore::read_only(home);
    let loaded = store.load();
    assert_eq!(names(&loaded.list), ["Main"]);
    assert_eq!(loaded.notice.as_deref(), Some(LIST_READ_ONLY_TEXT));
    assert_eq!(fs::read(home.join(WORKSPACES_FILE)).unwrap(), b"{not json");
    assert!(!home.join(SET_ASIDE_FILE).exists());

    let dir = tempfile::tempdir().unwrap();
    let mut store = WorkspacesStore::read_only(dir.path());
    let loaded = store.load();
    assert_eq!(names(&loaded.list), ["Main"]);
    assert_eq!(loaded.notice.as_deref(), Some(LIST_READ_ONLY_TEXT));
    assert!(store.save(&loaded.list).is_err());
    assert!(!dir.path().join(WORKSPACES_FILE).exists());
}

// ---- A Workspace's folder ------------------------------------------------------

#[test]
fn a_workspace_folder_is_made_owner_only_and_says_whether_this_call_made_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let a = id(A);
    let folder = workspace_folder(home, &a);

    assert!(make_workspace_folder(home, &a).unwrap());
    assert_eq!(mode(&home.join("app-workspaces")), 0o700);
    assert_eq!(mode(&folder), 0o700);
    // Already there: kept as it is, and not this call's.
    assert!(!make_workspace_folder(home, &a).unwrap());

    // An `app-workspaces/` of the owner's keeps its mode.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::create_dir(home.join("app-workspaces")).unwrap();
    fs::set_permissions(
        home.join("app-workspaces"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert!(make_workspace_folder(home, &a).unwrap());
    assert_eq!(mode(&home.join("app-workspaces")), 0o755);
    assert_eq!(mode(&workspace_folder(home, &a)), 0o700);
}

#[test]
fn something_that_is_not_a_folder_is_never_taken_for_one() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let a = id(A);
    let folder = workspace_folder(home, &a);
    fs::create_dir(home.join("app-workspaces")).unwrap();
    fs::write(&folder, "").unwrap();
    let (at, e) = make_workspace_folder(home, &a).unwrap_err();
    assert_eq!(at, folder);
    assert_eq!(e.to_string(), "something that is not a folder is there");
    assert!(folder.is_file(), "left as it is");

    // The same one level up.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(home.join("app-workspaces"), "").unwrap();
    let (at, e) = make_workspace_folder(home, &a).unwrap_err();
    assert_eq!(at, home.join("app-workspaces"));
    assert_eq!(e.to_string(), "something that is not a folder is there");
}

// ---- A runtime on another machine ---------------------------------------------

/// An `ssh` runtime in the design's shape, with the form's defaults.
fn ssh_runtime_json() -> Value {
    json!({"kind": "ssh", "destination": "dev@build.example", "port": null,
           "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
           "https_listen": "0.0.0.0", "https_address": null})
}

#[test]
fn a_runtime_on_another_machine_round_trips_in_the_designs_shape() {
    let home = tempfile::tempdir().unwrap();
    let mut store = WorkspacesStore::new(home.path());
    let mut list = WorkspaceList::local_only();
    let ssh = SshRuntime::new(build_example());
    assert_eq!(
        ssh,
        SshRuntime {
            destination: build_example(),
            port: None,
            home: RemoteHome::parse("~/.smithagents").unwrap(),
            data_path: DataPathChoice::Auto,
            https_port: 7443,
            https_listen: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            https_address: None,
        },
        "the form's defaults"
    );
    let id = list.add("build box".into(), None, Place::Ssh(ssh.clone()), None);
    store.save(&list).unwrap();
    let written = read_json(&store.path());
    assert_eq!(
        written["workspaces"][1],
        json!({"id": id.as_str(), "name": "build box", "runtime": ssh_runtime_json()})
    );
    assert_eq!(
        keys(&written["workspaces"][1]["runtime"]),
        [
            "kind",
            "destination",
            "port",
            "home",
            "data_path",
            "https_port",
            "https_listen",
            "https_address"
        ]
    );
    assert_eq!(store.load().list, list);

    // Every value set, and the port-forward.
    let every = SshRuntime {
        port: Some(2222),
        home: RemoteHome::parse("/path/to/smithagents").unwrap(),
        data_path: DataPathChoice::PortForward,
        https_port: 8443,
        https_listen: "::".parse().unwrap(),
        https_address: Some("build.example".into()),
        ..ssh
    };
    assert!(list.update_runtime(
        &id,
        &RuntimeId::of_workspace(&id),
        None,
        Place::Ssh(every.clone())
    ));
    store.save(&list).unwrap();
    assert_eq!(
        read_json(&store.path())["workspaces"][1]["runtime"],
        json!({"kind": "ssh", "destination": "dev@build.example", "port": 2222,
               "home": "/path/to/smithagents", "data_path": "port_forward", "https_port": 8443,
               "https_listen": "::", "https_address": "build.example"})
    );
    let loaded = store.load().list;
    assert_eq!(loaded, list);
    assert_eq!(
        loaded.workspace(&id).unwrap().first_usable().unwrap().place,
        Place::Ssh(every)
    );
}

#[test]
fn an_ssh_entry_keeps_the_keys_this_version_does_not_know() {
    let home = tempfile::tempdir().unwrap();
    let mut runtime = ssh_runtime_json();
    runtime
        .as_object_mut()
        .unwrap()
        .insert("jump".into(), json!("bastion"));
    let entry = json!({"id": A, "name": "build box", "pinned": true, "runtime": runtime});
    write_file(
        home.path(),
        &json!({"version": 1, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}}, entry]}),
    );
    let mut store = WorkspacesStore::new(home.path());
    let mut list = store.load().list;
    let Place::Ssh(ssh) = list
        .workspace(&id(A))
        .unwrap()
        .first_usable()
        .unwrap()
        .place
        .clone()
    else {
        panic!("build box's runtime is not another machine");
    };
    let ssh = SshRuntime {
        https_port: 8443,
        ..ssh
    };
    assert!(list.update_runtime(
        &id(A),
        &RuntimeId::of_workspace(&id(A)),
        None,
        Place::Ssh(ssh)
    ));
    assert!(list.rename(&id(A), "Build box".into()));
    store.save(&list).unwrap();
    let written = &read_json(&store.path())["workspaces"][1];
    assert_eq!(keys(written), ["id", "name", "pinned", "runtime"]);
    assert_eq!(written["name"], "Build box");
    assert_eq!(written["runtime"]["jump"], "bastion");
    assert_eq!(written["runtime"]["https_port"], 8443);
    assert_eq!(keys(&written["runtime"]).last(), Some(&"jump"));
}

#[test]
fn an_ssh_entry_this_version_cannot_read_is_kept_as_read_and_never_opened() {
    let local = json!({"id": "local", "name": "Local", "runtime": {"kind": "local"}});
    let studio = json!({"id": B, "name": "Studio", "runtime": {"kind": "local"}});
    let with = |key: &str, value: Value| {
        let mut runtime = ssh_runtime_json();
        runtime.as_object_mut().unwrap().insert(key.into(), value);
        runtime
    };
    let without = |key: &str| {
        let mut runtime = ssh_runtime_json();
        runtime.as_object_mut().unwrap().remove(key);
        runtime
    };
    // An extra key first, so the order of an entry's keys is seen kept.
    let entry =
        |runtime: Value| json!({"pinned": 1, "id": A, "name": "build box", "runtime": runtime});
    let mut bad: Vec<Value> = [
        ("destination", json!("-oProxyCommand=x")),
        ("destination", json!("dev@build example")),
        ("destination", json!("dev@-x")),
        ("destination", json!(7)),
        ("port", json!(0)),
        ("port", json!(65536)),
        ("port", json!("22")),
        ("home", json!("relative")),
        ("home", json!("~/it's")),
        ("home", json!("~/wow!")),
        ("data_path", json!("sometimes")),
        ("https_port", json!(0)),
        ("https_port", json!(70000)),
        ("https_port", json!(null)),
        ("https_listen", json!("nowhere")),
        ("https_address", json!("-x")),
        ("https_address", json!("dev@build.example")),
    ]
    .into_iter()
    .map(|(key, value)| entry(with(key, value)))
    .collect();
    for key in [
        "destination",
        "home",
        "data_path",
        "https_port",
        "https_listen",
    ] {
        bad.push(entry(without(key)));
    }
    bad.push(json!({"id": A, "name": "  ", "runtime": ssh_runtime_json()}));
    for entry in bad {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let file = json!({"version": 1, "last_opened": A,
            "workspaces": [local, entry, studio]});
        write_file(home, &file);
        let mut store = WorkspacesStore::new(home);
        let loaded = store.load();

        // Not set aside: the other Workspaces are there as before.
        assert_eq!(loaded.notice, None, "{entry}");
        assert!(!home.join(SET_ASIDE_FILE).exists(), "{entry}");
        let mut list = loaded.list;
        assert_eq!(
            names(&list),
            ["Local", entry["name"].as_str().unwrap(), "Studio"]
        );
        assert!(list.workspace(&id(B)).is_some(), "Studio opens");
        // Kept, and never opened or edited.
        let kept = &list.workspaces()[1];
        assert!(
            kept.id == id(A)
                && kept.name == entry["name"].as_str().unwrap()
                && matches!(
                    kept.first(),
                    RuntimeEntry::Kept {
                        why: Kept::Unreadable,
                        ..
                    }
                ),
            "{entry}: {kept:?}"
        );
        assert_eq!(list.workspace(&id(A)), None, "{entry}");
        assert_eq!(list.at_launch(), &built_in_named("Local"), "{entry}");
        let first = RuntimeId::of_workspace(&id(A));
        assert!(!list.update_runtime(&id(A), &first, None, Place::ThisComputer));
        assert!(!list.update_runtime(
            &id(A),
            &first,
            None,
            Place::Ssh(SshRuntime::new(build_example()))
        ));
        list.set_last_opened(&id(A));

        // Written back as read, value for value and its keys in order, with
        // the list's other changes.
        list.add_local("New".into());
        list.set_last_opened(&id(B));
        store.save(&list).unwrap();
        let written = read_json(&store.path());
        assert_eq!(written["workspaces"][1], entry);
        assert_eq!(keys(&written["workspaces"][1]), keys(&entry));
        assert_eq!(
            keys(&written["workspaces"][1]["runtime"]),
            keys(&entry["runtime"])
        );
        assert_eq!(written["last_opened"], B);
        assert_eq!(
            names(&store.load().list),
            ["Local", "build box", "Studio", "New"].map(|name| if name == "build box" {
                entry["name"].as_str().unwrap()
            } else {
                name
            })
        );
        // Removed like any other.
        assert!(list.remove(&id(A)));
        assert_eq!(names(&list), ["Local", "Studio", "New"]);
    }

    // What is still set aside: one that runs here but says ssh, and one
    // without a name in text.
    for entry in [
        json!({"id": "local", "name": "Local", "runtime": ssh_runtime_json()}),
        json!({"id": A, "name": 7, "runtime": with("port", json!(0))}),
        json!({"id": A, "runtime": with("port", json!(0))}),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let workspaces = if entry["id"] == "local" {
            json!([entry])
        } else {
            json!([local, entry])
        };
        let text = json!({"version": 1, "workspaces": workspaces}).to_string();
        fs::write(home.join(WORKSPACES_FILE), &text).unwrap();
        let loaded = WorkspacesStore::new(home).load();
        assert_eq!(
            loaded.notice.as_deref(),
            Some(LIST_SET_ASIDE_TEXT),
            "{text}"
        );
        assert_eq!(loaded.list, WorkspaceList::local_only(), "{text}");
        assert_eq!(
            fs::read_to_string(home.join(SET_ASIDE_FILE)).unwrap(),
            text,
            "set aside as it was"
        );
    }

    // The keys that may be null may also be left out.
    let dir = tempfile::tempdir().unwrap();
    let mut runtime = ssh_runtime_json();
    runtime.as_object_mut().unwrap().remove("port");
    runtime.as_object_mut().unwrap().remove("https_address");
    write_file(
        dir.path(),
        &json!({"version": 1, "workspaces": [local, entry(runtime)]}),
    );
    let loaded = WorkspacesStore::new(dir.path()).load();
    assert_eq!(loaded.notice, None);
    assert_eq!(
        loaded
            .list
            .workspace(&id(A))
            .unwrap()
            .first_usable()
            .unwrap()
            .place,
        Place::Ssh(SshRuntime::new(build_example()))
    );
}

#[test]
fn a_workspace_whose_runtime_is_another_machine_gets_a_remote_link_and_keeps_its_app_files_here() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let app = app_config(&home);
    let ssh = SshRuntime {
        port: Some(2222),
        https_address: Some("build.example".into()),
        ..SshRuntime::new(build_example())
    };
    let far = WorkspaceId::random();
    let workspace = Workspace::new(
        far.clone(),
        "build box".into(),
        Runtime::first_of(&far, Place::Ssh(ssh.clone())),
    );
    let folder = workspace_folder(&home, &workspace.id);
    let options = shell_options(&app, &workspace, workspace.first_usable().unwrap(), &folder);
    let link = options.link.as_ref().expect("a link");
    assert_eq!(link.home(), None, "no daemon home on this computer");
    assert_eq!(link.version, "0.1.0");
    let DaemonPlace::Remote { remote, runtime } = &link.daemon else {
        panic!("not a remote daemon: {:?}", link.daemon);
    };
    let config = ssh.remote_config(Path::new("/path/to/fake-ssh"));
    assert_eq!(remote.config(), &config);
    // The runtime's name in a sentence: the Workspace is named "build box".
    assert_eq!(runtime, "dev@build.example");
    assert_eq!(config.ssh_program, PathBuf::from("/path/to/fake-ssh"));
    assert_eq!(config.destination, build_example());
    assert_eq!(config.ssh_port, Some(2222));
    assert_eq!(config.home, RemoteHome::parse("~/.smithagents").unwrap());
    assert_eq!(
        config.https,
        Some(HttpsListen {
            ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 7443
        })
    );
    assert_eq!(config.https_address.as_deref(), Some("build.example"));
    // Always the port-forward: the daemon opens no network port.
    let forward = SshRuntime {
        data_path: DataPathChoice::PortForward,
        ..ssh
    };
    assert_eq!(
        forward.remote_config(Path::new("/path/to/fake-ssh")).https,
        None
    );

    // Its app files are on this computer, in its folder.
    assert_eq!(
        options.app_state.as_ref().unwrap().path(),
        folder.join("app-state.json")
    );
    assert_eq!(
        options
            .feedback
            .as_ref()
            .unwrap()
            .store
            .as_ref()
            .unwrap()
            .dir(),
        folder.join("feedback").join("draft")
    );
    assert_eq!(
        options.layout.as_ref().unwrap().path(),
        home.join("app-layout.json")
    );
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0, "nothing is made");
}

#[test]
fn update_never_moves_a_workspace_to_another_runtime() {
    let mut list = WorkspaceList::local_only();
    let studio = list.add_local("Studio".into());
    let ssh = SshRuntime::new(build_example());
    let far = list.add("build box".into(), None, Place::Ssh(ssh.clone()), None);
    let before = list.clone();
    let first = RuntimeId::of_workspace;

    // From one kind of runtime to the other: refused, nothing changes.
    assert!(!list.update_runtime(&studio, &first(&studio), None, Place::Ssh(ssh.clone())));
    assert!(!list.update_runtime(
        &WorkspaceId::local(),
        &first(&WorkspaceId::local()),
        None,
        Place::Ssh(ssh.clone())
    ));
    assert!(!list.update_runtime(&far, &first(&far), None, Place::ThisComputer));
    // Not listed.
    let gone = WorkspaceId::random();
    assert!(!list.update_runtime(&gone, &first(&gone), None, Place::ThisComputer));
    assert!(!list.rename(&gone, "x".into()));
    assert_eq!(list, before);

    // Within one kind: the name and the runtime change.
    assert!(list.rename(&studio, "Lab".into()));
    assert!(list.update_runtime(&studio, &first(&studio), None, Place::ThisComputer));
    let moved = SshRuntime {
        https_port: 8443,
        ..ssh
    };
    assert!(list.rename(&far, "Build box".into()));
    assert!(list.update_runtime(&far, &first(&far), None, Place::Ssh(moved.clone())));
    assert_eq!(list.workspace(&studio).unwrap().name, "Lab");
    let far = list.workspace(&far).unwrap();
    assert_eq!(far.name, "Build box");
    assert_eq!(far.first_usable().unwrap().place, Place::Ssh(moved));

    // An entry of a newer kind is never edited.
    let home = tempfile::tempdir().unwrap();
    write_file(
        home.path(),
        &json!({"version": 1, "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": B, "name": "far", "runtime": {"kind": "orbital"}}]}),
    );
    let mut list = WorkspacesStore::new(home.path()).load().list;
    assert!(!list.update_runtime(&id(B), &first(&id(B)), None, Place::ThisComputer));
}

#[test]
fn an_ssh_runtime_shows_only_what_is_public() {
    let ssh = SshRuntime {
        port: Some(2222),
        home: RemoteHome::parse("/path/to/secret-place").unwrap(),
        https_address: Some("inner.build.example".into()),
        ..SshRuntime::new(build_example())
    };
    let shown = format!("{ssh:?}");
    assert!(shown.contains("dev@build.example"), "{shown}");
    assert!(shown.contains("2222"), "{shown}");
    assert!(!shown.contains("secret-place"), "{shown}");
    assert!(!shown.contains("inner"), "{shown}");
}

#[test]
fn one_place_and_folder_is_the_destination_port_and_folder_as_typed() {
    let a = SshRuntime::new(Destination::parse("dev@build.example").unwrap());
    assert!(a.same_place_and_folder(&a.clone()));
    // How the daemon there is reached is not where it is.
    assert!(a.same_place_and_folder(&SshRuntime {
        https_port: 7444,
        data_path: DataPathChoice::PortForward,
        https_listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
        https_address: Some("inner.build.example".into()),
        ..a.clone()
    }));
    assert!(!a.same_place_and_folder(&SshRuntime {
        port: Some(2222),
        ..a.clone()
    }));
    assert!(!a.same_place_and_folder(&SshRuntime {
        home: RemoteHome::parse("~/other").unwrap(),
        ..a.clone()
    }));
    assert!(!a.same_place_and_folder(&SshRuntime::new(
        Destination::parse("dev@gpu.example").unwrap()
    )));
}

#[test]
fn what_may_be_the_same_daemon_is_compared_loosely() {
    let runtime = |destination: &str, port: Option<u16>, home: &str| SshRuntime {
        port,
        home: RemoteHome::parse(home).unwrap(),
        ..SshRuntime::new(Destination::parse(destination).unwrap())
    };
    let a = runtime("dev@build.example", None, "~/.smithagents");
    let same = [
        // As typed.
        ("dev@build.example", None, "~/.smithagents"),
        // The host in another case, and with a dot after it.
        ("dev@Build.Example", None, "~/.smithagents"),
        ("dev@build.example.", None, "~/.smithagents"),
        // No user on one side: the one SSH takes by itself is not known.
        ("build.example", None, "~/.smithagents"),
        ("BUILD.example.", Some(22), "~/.smithagents/"),
        // No SSH port is 22.
        ("dev@build.example", Some(22), "~/.smithagents"),
        // A `/` after the folder, or several.
        ("dev@build.example", None, "~/.smithagents/"),
        ("dev@build.example", None, "~/.smithagents//"),
    ];
    for (destination, port, home) in same {
        let b = runtime(destination, port, home);
        assert!(
            a.may_be_the_same_daemon(&b) && b.may_be_the_same_daemon(&a),
            "{destination} {port:?} {home}"
        );
    }
    let other = [
        // Another host.
        ("dev@gpu.example", None, "~/.smithagents"),
        // Another port.
        ("dev@build.example", Some(2222), "~/.smithagents"),
        // Another folder.
        ("dev@build.example", None, "~/other"),
        // Another user: both are named.
        ("ops@build.example", None, "~/.smithagents"),
        // A user name's case counts.
        ("Dev@build.example", None, "~/.smithagents"),
        // A folder's case counts, and `~/x` is not `/x`.
        ("dev@build.example", None, "~/.SmithAgents"),
        ("dev@build.example", None, "/.smithagents"),
    ];
    for (destination, port, home) in other {
        let b = runtime(destination, port, home);
        assert!(
            !a.may_be_the_same_daemon(&b) && !b.may_be_the_same_daemon(&a),
            "{destination} {port:?} {home}"
        );
    }

    // How the daemon there is reached is not where it is.
    assert!(a.may_be_the_same_daemon(&SshRuntime {
        https_port: 7444,
        data_path: DataPathChoice::PortForward,
        https_address: Some("inner.build.example".into()),
        ..a.clone()
    }));
    // The folder is never trimmed down to nothing, and a user with an `@`
    // of its own is split at the last one.
    let root = runtime("dev@build.example", None, "/");
    assert!(root.may_be_the_same_daemon(&runtime("dev@build.example", None, "//")));
    assert!(!root.may_be_the_same_daemon(&runtime("dev@build.example", None, "/srv")));
    let two = runtime("a@b@build.example", None, "~/.smithagents");
    assert!(two.may_be_the_same_daemon(&runtime("a@b@BUILD.example", None, "~/.smithagents")));
    assert!(!two.may_be_the_same_daemon(&runtime("b@build.example", None, "~/.smithagents")));
    // What was typed stays its own comparison: these two are one daemon's
    // place here, and two places as typed.
    let typed = runtime("dev@Build.example.", Some(22), "~/.smithagents/");
    assert!(a.may_be_the_same_daemon(&typed));
    assert!(!a.same_place_and_folder(&typed));
}

/// Every file under `dir`, with its path.
fn every_file(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(every_file(&path));
        } else {
            let bytes = fs::read(&path).unwrap();
            files.push((path, bytes));
        }
    }
    files
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

#[tokio::test]
async fn the_token_and_the_fingerprint_are_never_in_the_list() {
    // The fake remote's daemon, put there by hand, over fake-ssh, with HTTPS
    // on 127.0.0.1 at a port its system picks.
    let fake = FakeRemote::new();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let app = AppConfig {
        ssh_program: fake.ssh().program().to_owned(),
        ..app_config(&home)
    };
    let ssh = SshRuntime {
        https_port: 0,
        https_listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
        https_address: Some("127.0.0.1".into()),
        ..SshRuntime::new(build_example())
    };
    let store = WorkspacesStore::new(&home);
    let mut list = WorkspaceList::local_only();

    // Added, edited, then opened, as the app does each.
    let id = list.add("build box".into(), None, Place::Ssh(ssh.clone()), None);
    make_workspace_folder(&home, &id).unwrap();
    store.save(&list).unwrap();
    assert!(list.rename(&id, "Build box".into()));
    assert!(list.update_runtime(&id, &RuntimeId::of_workspace(&id), None, Place::Ssh(ssh)));
    store.save(&list).unwrap();
    list.set_last_opened(&id);
    assert_eq!(save_for_switch(&store, &list, None), None);
    let workspace = list.workspace(&id).unwrap().clone();
    let folder = workspace_folder(&home, &id);
    let options = shell_options(&app, &workspace, workspace.first_usable().unwrap(), &folder);
    let (link, mut rx) =
        DaemonLink::start(options.link.expect("a link")).expect("daemon link started");
    tokio::time::timeout(READY_PATIENCE, async {
        while let Some(action) = rx.recv().await {
            if action == Action::ConnectionChanged(Connection::Connected) {
                return;
            }
        }
        panic!("the link ended before it connected");
    })
    .await
    .expect("connected within the patience");

    // What the daemon on the other machine must never see written here.
    let (_, token) = link.connection_info().expect("connected");
    let info = read_lockfile(&fake.daemon_home()).unwrap().unwrap();
    assert_eq!(info.token.expose(), token.expose());
    let tls = info.tls.as_ref().expect("the daemon serves HTTPS");
    let digits = tls.fingerprint.as_str()["sha256:".len()..].to_owned();
    assert_eq!(digits.len(), 64);
    let secrets = [token.expose().to_owned(), digits];

    // The list as saved at each step, and every file in the app home.
    let saved = fs::read(store.path()).unwrap();
    assert!(holds(&saved, "dev@build.example"), "the list was read");
    store.save(&list).unwrap();
    let files = every_file(&home);
    assert!(files.iter().any(|(path, _)| *path == store.path()));
    for secret in &secrets {
        assert!(!holds(&saved, secret), "a secret in the list");
        for (path, bytes) in &files {
            assert!(!holds(bytes, secret), "a secret in {}", path.display());
        }
        assert!(!format!("{list:?}").contains(secret.as_str()));
    }

    tokio::task::spawn_blocking(move || drop(link))
        .await
        .unwrap();
}

/// A runtime added to Studio, in its `more_runtimes`.
const ITEM: &str = "5f0c6b7a-1d2e-4f3a-9b8c-7d6e5f4a3b2c";

fn gpu_box() -> Place {
    Place::Ssh(SshRuntime::new(
        Destination::parse("dev@gpu.example").unwrap_or_else(|e| panic!("a destination: {e}")),
    ))
}

#[test]
fn a_runtime_s_kept_isolation_is_written_read_back_and_removed() {
    let home = tempfile::tempdir().unwrap();
    let mut store = WorkspacesStore::new(home.path());
    let mut list = WorkspaceList::local_only();
    let container = Some(Isolation::Container);
    let studio = list.add("Studio".into(), None, Place::ThisComputer, container);
    list.add("Annex".into(), None, Place::ThisComputer, None);
    let far = list.add(
        "build box".into(),
        None,
        Place::Ssh(SshRuntime::new(build_example())),
        container,
    );
    let added = list
        .add_runtime(&studio, Some("gpu box".into()), gpu_box(), container)
        .unwrap();
    store.save(&list).unwrap();
    let file = read_json(&store.path());
    assert_eq!(
        file["workspaces"][1]["runtime"],
        json!({"kind": "local", "isolation": "container"})
    );
    assert_eq!(
        file["workspaces"][1]["more_runtimes"][0]["isolation"], "container",
        "an added runtime's"
    );
    assert_eq!(
        file["workspaces"][2]["runtime"],
        json!({"kind": "local"}),
        "None writes no key"
    );
    assert_eq!(
        file["workspaces"][3]["runtime"]["isolation"], "container",
        "another machine's"
    );
    let mut loaded = store.load().list;
    assert_eq!(loaded, list);
    let kept = [
        (studio.clone(), RuntimeId::of_workspace(&studio)),
        (studio.clone(), added),
        (far.clone(), RuntimeId::of_workspace(&far)),
    ];
    for (workspace, runtime) in &kept {
        let isolation = loaded
            .get(workspace)
            .and_then(|w| w.find(runtime))
            .and_then(|r| r.isolation);
        assert_eq!(isolation, container, "{runtime:?}");
        assert!(loaded.set_runtime_isolation(workspace, runtime, None));
    }
    store.save(&loaded).unwrap();
    let file = read_json(&store.path());
    assert_eq!(file["workspaces"][1]["runtime"], json!({"kind": "local"}));
    assert!(
        file["workspaces"][1]["more_runtimes"][0]
            .get("isolation")
            .is_none(),
        "{file}"
    );
    assert_eq!(file["workspaces"][3]["runtime"], ssh_runtime_json());
}

/// Only Container is ever pushed at a runtime's first connect, so only
/// Container is written: any other value a caller stores writes no key.
#[test]
fn only_container_is_written_as_a_runtime_s_kept_isolation() {
    let home = tempfile::tempdir().unwrap();
    let store = WorkspacesStore::new(home.path());
    let mut list = WorkspaceList::local_only();
    let studio = list.add("Studio".into(), None, Place::ThisComputer, None);
    let runtime = RuntimeId::of_workspace(&studio);
    for other in [Isolation::Worktree, Isolation::Folder] {
        assert!(list.set_runtime_isolation(&studio, &runtime, Some(other)));
        store.save(&list).unwrap();
        let file = read_json(&store.path());
        assert_eq!(
            file["workspaces"][1]["runtime"],
            json!({"kind": "local"}),
            "{other:?}"
        );
    }
}

#[test]
fn an_isolation_this_version_never_sends_is_kept_as_it_came() {
    for value in ["worktree", "somewhere-new"] {
        let home = tempfile::tempdir().unwrap();
        let mut far = ssh_runtime_json();
        far["isolation"] = json!(value);
        let mut item = ssh_runtime_json();
        item["id"] = json!(ITEM);
        item["destination"] = json!("dev@gpu.example");
        item["isolation"] = json!(value);
        write_file(
            home.path(),
            &json!({"version": 1, "last_opened": A, "workspaces": [
                {"id": A, "name": "Studio", "runtime": {"kind": "local", "isolation": value},
                    "more_runtimes": [item]},
                {"id": B, "name": "build box", "runtime": far}]}),
        );
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load();
        assert_eq!(loaded.notice, None);
        for workspace in [id(A), id(B)] {
            let found = loaded
                .list
                .get(&workspace)
                .unwrap_or_else(|| panic!("{workspace:?} is listed"));
            assert_eq!(
                found.usable().count(),
                if workspace == id(A) { 2 } else { 1 }
            );
            assert!(
                found.usable().all(|runtime| runtime.isolation.is_none()),
                "{value} is never sent"
            );
        }
        store.save(&loaded.list).unwrap();
        let file = read_json(&store.path());
        assert_eq!(
            file["workspaces"][1]["runtime"]["isolation"], value,
            "this computer's, as it came"
        );
        assert_eq!(
            file["workspaces"][1]["more_runtimes"][0]["isolation"], value,
            "an added runtime's"
        );
        assert_eq!(
            file["workspaces"][2]["runtime"]["isolation"], value,
            "another machine's"
        );
    }
}
