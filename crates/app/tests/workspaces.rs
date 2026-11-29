//! The list of Workspaces and `workspaces.json`. Every test passes a scratch
//! app home; none touches the real one.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use smithagents_app::workspaces::{
    save_for_switch, workspace_folder, Entry, LoadedList, Workspace, WorkspaceId, WorkspaceList,
    WorkspacesStore, LIST_SET_ASIDE_TEXT, SET_ASIDE_FILE, WORKSPACES_FILE,
};
use smithagents_app::{shell_options, AppConfig};

const A: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const B: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d";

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
    list.entries().iter().map(Entry::name).collect()
}

fn id(text: &str) -> WorkspaceId {
    WorkspaceId::parse(text).unwrap()
}

#[test]
fn a_missing_file_is_local_alone_and_nothing_is_written() {
    let home = tempfile::tempdir().unwrap();
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None);
    assert_eq!(loaded.list.at_launch(), &Workspace::local());
    assert_eq!(loaded.list.entries().len(), 1);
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
            "workspaces": [{"id": "local", "name": "Local", "runtime": {"kind": "local"}},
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
    assert_eq!(names(&list), ["Local", "Studio"]);
    assert_eq!(list.entries()[0], Entry::Known(Workspace::local()));
    assert_eq!(list.at_launch().name, "Studio");
    assert_eq!(list.at_launch().id, id(A));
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
            &Workspace::local(),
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
                       "runtime": {"kind": "ssh", "destination": "dev@build.example", "port": null}});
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
    assert!(matches!(&list.entries()[1], Entry::Newer { name, .. } if name == "build box"));
    assert_eq!(list.entries()[1].id(), &id_b);
    assert_eq!(list.workspace(&id_b), None);
    assert_eq!(
        list.at_launch().id,
        WorkspaceId::local(),
        "a newer kind is never opened"
    );
    assert!(!list.rename(&id_b, "x".into()));
    list.add_local("Studio".into());
    store.save(&list).unwrap();
    let written = read_json(&store.path());
    assert_eq!(written["workspaces"][1], newer);
    assert_eq!(written["last_opened"], B, "last_opened is written back");
    assert_eq!(names(&store.load().list), ["Local", "build box", "Studio"]);
}

#[test]
fn an_unreadable_file_is_set_aside_and_the_list_starts_over() {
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
        home.join("workspaces").join(id.as_str())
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
    let app = AppConfig {
        app_home: home.clone(),
        daemon_bin: "/path/to/smithagentsd".into(),
        version: "0.1.0".into(),
    };
    let folder = workspace_folder(&home, &WorkspaceId::random());
    let options = shell_options(&app, &folder);
    let link = options.link.as_ref().unwrap();
    assert_eq!(link.home, folder);
    assert_eq!(link.daemon_bin, Path::new("/path/to/smithagentsd"));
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
    let app = AppConfig {
        app_home: home.clone(),
        daemon_bin: "/path/to/smithagentsd".into(),
        version: "0.1.0".into(),
    };
    let options = shell_options(&app, &workspace_folder(&home, &WorkspaceId::local()));
    assert_eq!(options.link.as_ref().unwrap().home, home);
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
                           {"id": B, "name": "build box", "runtime": {"kind": "ssh"}}]}),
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
    }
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
