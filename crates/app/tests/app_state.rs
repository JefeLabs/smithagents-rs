use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{json, Value};
use smithagents_app::app_state::{AppState, AppStateKey, AppStateStore};
use smithagents_app::view_models::SettingsSection;
use smithagents_app::views::rail::RailEntry;
use smithagents_app::workspaces::{RuntimeId, WorkspaceId};
use smithagents_core::ids::RepoId;

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const GPU: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
const LAB: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";
const REPO: &str = "0d1e2f30-4a5b-4c6d-8e7f-a0b1c2d3e4f5";

fn studio() -> WorkspaceId {
    WorkspaceId::parse(STUDIO).unwrap_or_else(|| panic!("STUDIO is a Workspace id"))
}

fn runtime(text: &str) -> RuntimeId {
    RuntimeId::parse(text).unwrap_or_else(|| panic!("{text} is not a runtime id"))
}

fn first() -> RuntimeId {
    RuntimeId::of_workspace(&studio())
}

fn file(home: &Path) -> Value {
    let text = fs::read_to_string(home.join("app-state.json"))
        .unwrap_or_else(|e| panic!("cannot read the app state: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("the app state is not JSON: {e}"))
}

/// What an older app's save writes: its four keys, pretty, and nothing else.
fn older_save(home: &Path, last_repo_id: Value, bottom_tool: Value) {
    let older = json!({"last_repo_id": last_repo_id, "collapsed_settings_sections": [], "right_pane": null, "bottom_tool": bottom_tool});
    let bytes = serde_json::to_vec_pretty(&older).unwrap_or_else(|e| panic!("not JSON: {e}"));
    fs::write(home.join("app-state.json"), bytes)
        .unwrap_or_else(|e| panic!("cannot write the app state: {e}"));
}

#[test]
fn the_last_repo_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    let id = RepoId::new();
    store
        .save(&AppState {
            last_repo_id: Some(id),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(store.load().last_repo_id, Some(id));

    let text = std::fs::read_to_string(dir.path().join("app-state.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["last_repo_id"], id.to_string());
}

#[test]
fn missing_empty_and_corrupt_files_load_as_nothing_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    assert_eq!(store.load(), AppState::default());
    let file = dir.path().join("app-state.json");
    for text in [
        "",
        "   ",
        "{not json",
        "[]",
        "null",
        r#"{"last_repo_id": 7}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(store.load(), AppState::default(), "{text:?}");
    }
}

#[test]
fn an_invalid_id_is_forgotten_and_unknown_fields_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    let file = dir.path().join("app-state.json");
    std::fs::write(&file, r#"{"last_repo_id": "not-a-uuid"}"#).unwrap();
    assert_eq!(store.load().last_repo_id, None);

    let id = RepoId::new();
    std::fs::write(
        &file,
        format!(r#"{{"last_repo_id": "{id}", "from_a_newer_app": true}}"#),
    )
    .unwrap();
    assert_eq!(store.load().last_repo_id, Some(id));

    std::fs::write(&file, r#"{"last_repo_id": null}"#).unwrap();
    assert_eq!(store.load().last_repo_id, None);
}

#[test]
fn the_file_is_private_and_a_missing_home_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let store = AppStateStore::new(&home);
    store.save(&AppState::default()).unwrap();
    let mode = std::fs::metadata(home.join("app-state.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let names: Vec<String> = std::fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["app-state.json"], "no temp file left behind");
}

#[test]
fn collapsed_settings_sections_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    assert!(store.load().collapsed_sections.is_empty(), "all expanded");
    let id = RepoId::new();
    store
        .save(&AppState {
            last_repo_id: Some(id),
            collapsed_sections: vec![SettingsSection::Repositories],
            ..Default::default()
        })
        .unwrap();
    let loaded = store.load();
    assert_eq!(loaded.collapsed_sections, [SettingsSection::Repositories]);
    assert_eq!(loaded.last_repo_id, Some(id), "the other field survives");
    let text = std::fs::read_to_string(dir.path().join("app-state.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        json["collapsed_settings_sections"],
        serde_json::json!(["repositories"])
    );
}

#[test]
fn collapsed_sections_load_leniently() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    let file = dir.path().join("app-state.json");
    let id = RepoId::new();
    for (text, want) in [
        (
            r#"{"collapsed_settings_sections": ["appearance", "agent-defaults", 3, "appearance"]}"#,
            vec![SettingsSection::Appearance],
        ),
        (r#"{"collapsed_settings_sections": "appearance"}"#, vec![]),
        (r#"{"collapsed_settings_sections": null}"#, vec![]),
    ] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(store.load().collapsed_sections, want, "{text}");
    }
    // A bad sections value does not lose the repository.
    std::fs::write(
        &file,
        format!(r#"{{"last_repo_id": "{id}", "collapsed_settings_sections": {{}}}}"#),
    )
    .unwrap();
    let loaded = store.load();
    assert_eq!(loaded.last_repo_id, Some(id));
    assert!(loaded.collapsed_sections.is_empty());
}

#[test]
fn the_right_pane_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    assert_eq!(store.load().right_pane, None);
    let id = RepoId::new();
    store
        .save(&AppState {
            last_repo_id: Some(id),
            right_pane: Some(RailEntry::Intents),
            ..Default::default()
        })
        .unwrap();
    let loaded = store.load();
    assert_eq!(loaded.right_pane, Some(RailEntry::Intents));
    assert_eq!(loaded.last_repo_id, Some(id), "the other field survives");
    let text = std::fs::read_to_string(dir.path().join("app-state.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["right_pane"], "intents");

    store
        .save(&AppState {
            right_pane: Some(RailEntry::Settings),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(store.load().right_pane, Some(RailEntry::Settings));

    store
        .save(&AppState {
            right_pane: Some(RailEntry::Feedback),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(store.load().right_pane, Some(RailEntry::Feedback));
    let text = std::fs::read_to_string(dir.path().join("app-state.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["right_pane"], "feedback");
}

#[test]
fn an_unknown_or_missing_right_pane_loads_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    let file = dir.path().join("app-state.json");
    let id = RepoId::new();
    for text in [
        format!(r#"{{"last_repo_id": "{id}", "right_pane": "nope"}}"#),
        format!(r#"{{"last_repo_id": "{id}", "right_pane": 3}}"#),
        format!(r#"{{"last_repo_id": "{id}", "right_pane": null}}"#),
        format!(r#"{{"last_repo_id": "{id}"}}"#),
    ] {
        std::fs::write(&file, &text).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.right_pane, None, "{text}");
        assert_eq!(loaded.last_repo_id, Some(id), "{text}");
    }
}

#[test]
fn the_bottom_tool_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    assert_eq!(store.load().bottom_tool, None);
    let id = RepoId::new();
    store
        .save(&AppState {
            last_repo_id: Some(id),
            bottom_tool: Some("github:issues".into()),
            ..Default::default()
        })
        .unwrap();
    let loaded = store.load();
    assert_eq!(loaded.bottom_tool.as_deref(), Some("github:issues"));
    assert_eq!(loaded.last_repo_id, Some(id), "the other field survives");
    let text = std::fs::read_to_string(dir.path().join("app-state.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["bottom_tool"], "github:issues");
}

#[test]
fn a_bottom_tool_not_of_the_form_plugin_colon_tool_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(dir.path());
    let file = dir.path().join("app-state.json");
    let id = RepoId::new();
    for value in [
        "7",
        r#""no-colon""#,
        r#""""#,
        "null",
        r#"":issues""#,
        r#""github:""#,
        r#""github:issues:more""#,
        r#""../../etc:passwd""#,
        r#""GitHub:Issues""#,
        r#"["github:issues"]"#,
    ] {
        std::fs::write(
            &file,
            format!(r#"{{"last_repo_id": "{id}", "bottom_tool": {value}}}"#),
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.bottom_tool, None, "{value}");
        assert_eq!(loaded.last_repo_id, Some(id), "{value}");
    }
    std::fs::write(&file, r#"{"bottom_tool": "notes-2:recent-list"}"#).unwrap();
    assert_eq!(
        store.load().bottom_tool.as_deref(),
        Some("notes-2:recent-list")
    );
}

#[test]
fn an_older_apps_file_saved_with_nothing_changed_is_written_as_that_app_writes_it() {
    let home = tempfile::tempdir().unwrap();
    older_save(home.path(), json!(REPO), json!("github:issues"));
    let before = fs::read(home.path().join("app-state.json")).unwrap();
    for store in [
        AppStateStore::new(home.path()),
        AppStateStore::for_runtime(home.path(), &studio(), &first()),
    ] {
        let state = store.load();
        assert_eq!(state.bottom_tool.as_deref(), Some("github:issues"));
        store.save(&state).unwrap();
        assert_eq!(
            fs::read(home.path().join("app-state.json")).unwrap(),
            before,
            "byte for byte"
        );
    }
}

#[test]
fn each_runtime_has_its_own_repository_and_tool() {
    let home = tempfile::tempdir().unwrap();
    older_save(home.path(), json!(REPO), json!("github:issues"));
    let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
    let mut state = gpu.load();
    assert_eq!(
        (state.last_repo_id, state.bottom_tool.clone()),
        (None, None),
        "nothing of the first runtime's"
    );
    state.bottom_tool = Some("linear:issues".into());
    state.right_pane = Some(RailEntry::Intents);
    gpu.save(&state).unwrap();
    let written = file(home.path());
    assert_eq!(
        written["bottom_tool"], "github:issues",
        "the top is the first runtime's, untouched"
    );
    assert_eq!(written["last_repo_id"], REPO);
    assert_eq!(
        written["right_pane"], "intents",
        "the right pane is the Workspace's"
    );
    assert_eq!(
        written["runtimes"],
        json!({GPU: {"last_repo_id": null, "bottom_tool": "linear:issues"}})
    );
    // The first runtime's store reads the top, and the right pane the other shell chose:
    let state = AppStateStore::for_runtime(home.path(), &studio(), &first()).load();
    assert_eq!(
        (state.bottom_tool.as_deref(), state.right_pane),
        (Some("github:issues"), Some(RailEntry::Intents))
    );
    // A third runtime's save keeps the second's object.
    let lab = AppStateStore::for_runtime(home.path(), &studio(), &runtime(LAB));
    lab.save(&AppState {
        bottom_tool: Some("jira:issues".into()),
        ..lab.load()
    })
    .unwrap();
    assert_eq!(
        file(home.path())["runtimes"][GPU]["bottom_tool"],
        "linear:issues"
    );
    assert_eq!(
        file(home.path())["runtimes"][LAB]["bottom_tool"],
        "jira:issues"
    );
}

#[test]
fn the_runtime_that_takes_the_first_place_inherits_nothing() {
    // The first runtime (the Workspace's id) was removed; GPU now stands first. Its store is keyed by its own id:
    let home = tempfile::tempdir().unwrap();
    older_save(home.path(), json!(REPO), json!("github:issues"));
    let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
    assert_eq!(gpu.load(), AppState::default());
    gpu.save(&AppState {
        bottom_tool: Some("linear:issues".into()),
        ..AppState::default()
    })
    .unwrap();
    let written = file(home.path());
    assert_eq!(
        (&written["last_repo_id"], &written["bottom_tool"]),
        (&json!(REPO), &json!("github:issues")),
        "read for nobody, and written back as they are"
    );
}

#[test]
fn keys_this_version_does_not_know_are_written_back_in_their_places() {
    let home = tempfile::tempdir().unwrap();
    fs::write(
        home.path().join("app-state.json"),
        r#"{"zoom": 2, "last_repo_id": null, "pane": {"a": 1},
          "runtimes": {"other": 5, "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e": {"pinned": true, "bottom_tool": "github:issues"}},
          "shown_runtime": "all"}"#,
    )
    .unwrap();
    let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
    assert_eq!(gpu.load().bottom_tool.as_deref(), Some("github:issues"));
    assert_eq!(gpu.shown_runtime().as_deref(), Some("all"));
    gpu.save(&gpu.load()).unwrap();
    let written = file(home.path());
    let keys: Vec<&str> = written
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "zoom",
            "last_repo_id",
            "pane",
            "runtimes",
            "shown_runtime",
            "collapsed_settings_sections",
            "right_pane"
        ]
    );
    assert_eq!(
        (
            &written["zoom"],
            &written["pane"],
            &written["shown_runtime"]
        ),
        (&json!(2), &json!({"a": 1}), &json!("all"))
    );
    assert_eq!(written["runtimes"]["other"], 5);
    assert_eq!(
        written["runtimes"][GPU],
        json!({"pinned": true, "bottom_tool": "github:issues", "last_repo_id": null})
    );
    assert!(
        written.get("bottom_tool").is_none(),
        "a store of another runtime adds no key of the first runtime's"
    );
}

#[test]
fn the_shown_runtime_is_set_alone_and_read_as_text() {
    let home = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(home.path());
    assert_eq!(store.shown_runtime(), None, "no file");
    older_save(home.path(), json!(null), json!("github:issues"));
    store.set_shown_runtime(&runtime(GPU)).unwrap();
    let written = file(home.path());
    assert_eq!(written["shown_runtime"], GPU);
    assert_eq!(written["bottom_tool"], "github:issues");
    assert_eq!(store.shown_runtime().as_deref(), Some(GPU));
    // A save by a shell's store keeps it:
    store.save(&store.load()).unwrap();
    assert_eq!(store.shown_runtime().as_deref(), Some(GPU));
    // Not a text, or longer than 64 characters: None.
    for value in [json!(7), json!(["x"]), json!("x".repeat(65))] {
        fs::write(
            home.path().join("app-state.json"),
            serde_json::to_vec(&json!({ "shown_runtime": value })).unwrap(),
        )
        .unwrap();
        assert_eq!(store.shown_runtime(), None, "{value}");
    }
    // Exactly 64 characters is still a text.
    let long = "y".repeat(64);
    fs::write(
        home.path().join("app-state.json"),
        serde_json::to_vec(&json!({ "shown_runtime": long })).unwrap(),
    )
    .unwrap();
    assert_eq!(store.shown_runtime(), Some(long));
    // Written by a store, the file is private.
    store.set_shown_runtime(&runtime(LAB)).unwrap();
    assert_eq!(
        fs::metadata(home.path().join("app-state.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    // No file at all: set_shown_runtime writes one that holds that key alone.
    let fresh = tempfile::tempdir().unwrap();
    AppStateStore::new(fresh.path())
        .set_shown_runtime(&runtime(GPU))
        .unwrap();
    assert_eq!(file(fresh.path()), json!({"shown_runtime": GPU}));
    assert_eq!(AppStateStore::new(fresh.path()).load(), AppState::default());
}

#[test]
fn a_runtimes_value_that_is_not_an_object_reads_as_nothing_and_is_written_over() {
    let home = tempfile::tempdir().unwrap();
    for runtimes in [json!(7), json!({GPU: "junk"}), json!({GPU: ["x"]})] {
        fs::write(
            home.path().join("app-state.json"),
            serde_json::to_vec(&json!({"runtimes": runtimes})).unwrap(),
        )
        .unwrap();
        let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
        assert_eq!(gpu.load(), AppState::default(), "{runtimes}");
        gpu.save(&AppState {
            bottom_tool: Some("linear:issues".into()),
            ..AppState::default()
        })
        .unwrap();
        assert_eq!(
            file(home.path())["runtimes"],
            json!({GPU: {"last_repo_id": null, "bottom_tool": "linear:issues"}}),
            "{runtimes}"
        );
        assert_eq!(gpu.load().bottom_tool.as_deref(), Some("linear:issues"));
    }
}

#[test]
fn a_file_that_is_not_an_object_is_written_anew() {
    let home = tempfile::tempdir().unwrap();
    for text in ["", "{not json", "[1, 2]", "null"] {
        fs::write(home.path().join("app-state.json"), text).unwrap();
        let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
        gpu.save(&AppState::default()).unwrap();
        let written = file(home.path());
        let keys: Vec<&str> = written
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["collapsed_settings_sections", "right_pane", "runtimes"],
            "{text:?}"
        );
    }
}

#[test]
fn a_file_that_cannot_be_read_is_never_written_over() {
    let home = tempfile::tempdir().unwrap();
    // Not text: reading it fails with something other than "not found".
    let bytes = [0xff_u8, 0xfe, 0x00, 0x7b];
    fs::write(home.path().join("app-state.json"), bytes).unwrap();
    let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
    assert!(gpu.save(&AppState::default()).is_err());
    assert!(gpu.set_shown_runtime(&runtime(GPU)).is_err());
    assert!(AppStateStore::new(home.path())
        .save(&AppState::default())
        .is_err());
    assert_eq!(
        fs::read(home.path().join("app-state.json")).unwrap(),
        bytes,
        "another app's keys are never lost to a passing error"
    );
}

#[test]
fn a_sibling_runtimes_object_survives_when_another_runtimes_value_is_junk() {
    let home = tempfile::tempdir().unwrap();
    let sibling = json!({"last_repo_id": REPO, "bottom_tool": "github:issues", "extra": 1});
    fs::write(
        home.path().join("app-state.json"),
        serde_json::to_vec(&json!({"runtimes": {GPU: "junk", LAB: sibling}})).unwrap(),
    )
    .unwrap();
    let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
    gpu.save(&AppState {
        bottom_tool: Some("linear:issues".into()),
        ..AppState::default()
    })
    .unwrap();
    let runtimes = &file(home.path())["runtimes"];
    assert_eq!(runtimes[LAB], sibling);
    assert_eq!(runtimes[GPU]["bottom_tool"], "linear:issues");
}

// The older app's save is the literal of `older_save`: it proves that this version reads that shape, and cannot
// fail if the older writer were to change. That writer is frozen in the builds people run (four fields, pretty).
#[test]
fn an_older_apps_save_loses_the_shown_runtime_and_nothing_else() {
    let home = tempfile::tempdir().unwrap();
    let (first_store, gpu) = (
        AppStateStore::for_runtime(home.path(), &studio(), &first()),
        AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU)),
    );
    first_store
        .save(&AppState {
            bottom_tool: Some("github:issues".into()),
            ..AppState::default()
        })
        .unwrap();
    gpu.save(&AppState {
        bottom_tool: Some("linear:issues".into()),
        ..gpu.load()
    })
    .unwrap();
    gpu.set_shown_runtime(&runtime(GPU)).unwrap();
    // The older app loads (it reads the four keys at the top) and saves them:
    older_save(home.path(), json!(null), json!("github:issues"));
    assert_eq!(gpu.shown_runtime(), None);
    assert_eq!(
        gpu.load().bottom_tool,
        None,
        "what was remembered for the other runtime is forgotten"
    );
    assert_eq!(
        first_store.load().bottom_tool.as_deref(),
        Some("github:issues"),
        "the first runtime's values are where both apps keep them"
    );
}

#[test]
fn a_change_saves_its_one_key_over_values_read_before_another_landed() {
    let home = tempfile::tempdir().unwrap();
    let (first_store, gpu) = (
        AppStateStore::for_runtime(home.path(), &studio(), &first()),
        AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU)),
    );
    // The GPU runtime's shell read the file before the first's change landed.
    let stale = gpu.load();
    first_store
        .save_key(
            &AppState {
                right_pane: Some(RailEntry::Intents),
                ..AppState::default()
            },
            AppStateKey::RightPane,
        )
        .unwrap();

    // Its own change writes its own key, in its place, and nothing it read.
    gpu.save_key(
        &AppState {
            bottom_tool: Some("linear:issues".into()),
            ..stale
        },
        AppStateKey::BottomTool,
    )
    .unwrap();
    assert_eq!(
        file(home.path()),
        json!({"right_pane": "intents",
               "runtimes": {GPU: {"bottom_tool": "linear:issues"}}})
    );
    assert_eq!(
        gpu.key_bytes(&gpu.load(), AppStateKey::BottomTool).unwrap(),
        fs::read(home.path().join("app-state.json")).unwrap(),
        "the bytes are what save_key writes"
    );
}
