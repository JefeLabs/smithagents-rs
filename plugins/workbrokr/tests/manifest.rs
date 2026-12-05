//! The manifest against the contract and against the example pages that
//! `work plugin sync` is asked to print (the fixtures: made-up values, never
//! the output of a real `work`).

use smithagents_plugin_protocol::semver::Version;
use smithagents_plugin_protocol::serde_json::json;
use smithagents_plugin_protocol::{
    ArgError, Effect, HostMode, Item, Manifest, Role, SyncPage, SyncPageCommandExt,
};
use smithagents_plugin_workbrokr::{COMMAND, MANIFEST, PLUGIN_ID};

fn effort_item() -> Item {
    let page = SyncPage::from_command_output(include_bytes!("fixtures/effort-page.json")).unwrap();
    page.upserts.into_iter().next().unwrap()
}

#[test]
fn the_manifest_parses_as_a_built_in_command_plugin_with_one_tool() {
    let m = Manifest::parse(MANIFEST).unwrap();
    assert_eq!(
        (m.id().as_ref(), m.host(), m.entry()),
        (PLUGIN_ID, HostMode::Command, None)
    );
    assert!(m.hosts().is_empty() && m.secrets().is_empty() && m.settings().is_empty());
    assert_eq!(m.commands()[0].name, COMMAND);
    assert_eq!(m.commands()[0].min_version, Some(Version::new(0, 5, 0)));
    assert_eq!(
        m.tools().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["work"]
    );
    assert_eq!(m.views()[0].children.as_ref().unwrap().resource, "lease");
    assert_eq!(
        m.resource("lease")
            .unwrap()
            .parent_field()
            .unwrap()
            .to
            .as_deref(),
        Some("effort")
    );
    let effort = m.resource("effort").unwrap();
    assert!(
        effort.role_field(Role::Branch).is_some() && effort.role_field(Role::Worktree).is_some()
    );
    // Every role, shape and category is one the host knows.
    assert!(m.notes().is_empty(), "{:?}", m.notes());
}

#[test]
fn each_resource_is_listed_by_work_plugin_sync_with_the_cursor_in_a_group() {
    let m = Manifest::parse(MANIFEST).unwrap();
    for kind in ["effort", "lease"] {
        let c = m.resource(kind).unwrap().command.as_ref().unwrap();
        assert_eq!(c.name, COMMAND);
        assert_eq!(c.args_for(None, "{}").unwrap(), ["plugin", "sync", kind]);
        assert_eq!(
            c.args_for(Some("c9"), "{}").unwrap(),
            ["plugin", "sync", kind, "--cursor", "c9"]
        );
        assert_eq!(c.timeout_secs, 60);
    }
}

#[test]
fn the_example_pages_are_pages_and_their_records_fit_the_declared_fields() {
    let m = Manifest::parse(MANIFEST).unwrap();
    for (kind, json) in [
        ("effort", include_str!("fixtures/effort-page.json")),
        ("lease", include_str!("fixtures/lease-page.json")),
    ] {
        let page = SyncPage::from_command_output(json.as_bytes()).unwrap();
        assert_eq!(page.upserts.len(), 1);
        assert!(page.done && page.snapshot_complete && page.next_cursor.is_none());
        for item in &page.upserts {
            m.resource(kind).unwrap().check_item(item).unwrap();
        }
    }
}

#[test]
fn finish_and_retire_are_local_command_lines_in_the_effort_s_project_folder() {
    let m = Manifest::parse(MANIFEST).unwrap();
    let ids: Vec<&str> = m.actions().iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["finish", "retire"]);
    let effort = effort_item();
    let mut no_task = effort.clone();
    no_task.fields.as_object_mut().unwrap().remove("task");
    let mut no_folder = effort.clone();
    no_folder
        .fields
        .as_object_mut()
        .unwrap()
        .remove("project_root");
    for action in m.actions() {
        assert_eq!(action.effect, Effect::Local, "{}", action.id);
        let c = action.command.as_ref().unwrap();
        assert_eq!(c.name, COMMAND);
        assert_eq!(c.refused_exit, [2]);
        assert_eq!(
            c.args_for(Some(&effort), &json!({})).unwrap(),
            [&action.id, "--area", "checkout", "--task", "t-12", "--json"]
        );
        // With no task the group is left out.
        assert_eq!(
            c.args_for(Some(&no_task), &json!({})).unwrap(),
            [&action.id, "--area", "checkout", "--json"]
        );
        assert_eq!(
            c.cwd_for(Some(&effort), &json!({})).unwrap().as_deref(),
            Some("/path/to/alpha")
        );
        // A record with no project folder is refused, never run in the
        // daemon's home.
        assert!(matches!(
            c.cwd_for(Some(&no_folder), &json!({})),
            Err(ArgError::NoValue(_))
        ));
    }
}
