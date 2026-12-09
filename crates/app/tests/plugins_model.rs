//! The plugins and tools in the shell's model (`PluginsModel`): what a load,
//! a failed load and the daemon's plugin events do to them, and when a
//! resource's records count as changed.

mod common;

use chrono::{DateTime, Utc};
use common::tools::{github_status, github_tools, right_tool_status};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::plugin::{PluginState, PluginStatus, ResourceStatus};

/// The GitHub plugin's resources: repositories, then the three kinds of
/// record under a repository.
const KINDS: [&str; 4] = ["repository", "branch", "issue", "pull_request"];

fn at() -> DateTime<Utc> {
    "2026-11-29T10:00:00Z".parse().unwrap()
}

fn ev(seq: u64, kind: EventKind) -> Action {
    Action::Event(Event {
        seq,
        at: at(),
        kind,
    })
}

/// A run of the GitHub plugin's `resource` that stored records.
fn synced(resource: &str, upserted: u32, deleted: u32) -> EventKind {
    EventKind::ResourceSynced {
        plugin_id: "github".into(),
        resource: resource.into(),
        upserted,
        deleted,
        at: at(),
    }
}

fn kind<'a>(status: &'a PluginStatus, kind: &str) -> &'a ResourceStatus {
    status
        .resources
        .iter()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no resource {kind}"))
}

fn kind_mut<'a>(status: &'a mut PluginStatus, kind: &str) -> &'a mut ResourceStatus {
    status
        .resources
        .iter_mut()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no resource {kind}"))
}

/// `status` with `count` records of `resource`.
fn with_count(mut status: PluginStatus, resource: &str, count: u64) -> PluginStatus {
    kind_mut(&mut status, resource).item_count = count;
    status
}

/// A snapshot at seq 1, then `Connected`.
fn connected() -> ShellModel {
    let mut m = ShellModel::new();
    m.apply(Action::Snapshot {
        agents: Vec::new(),
        repos: Vec::new(),
        latest_seq: 1,
    });
    m.apply(Action::ConnectionChanged(Connection::Connected));
    m
}

/// [`connected`], then the GitHub plugin and its tools loaded.
fn loaded() -> ShellModel {
    let mut m = connected();
    m.apply(Action::PluginsLoaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    m
}

#[test]
fn an_event_is_merged_into_the_held_status_and_keeps_its_declarations() {
    let mut m = connected();
    m.apply(Action::PluginsLoaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    let held = m.plugins().plugin("github").unwrap().clone();
    let mut event = held.clone().for_event();
    event.state = PluginState::NeedsAuth {
        missing: vec!["token".into()],
        message: "GitHub CLI is not signed in. Run: gh auth login".into(),
    };
    kind_mut(&mut event, "issue").item_count = 9;
    m.apply(ev(2, EventKind::PluginUpdated(event)));
    let now = m.plugins().plugin("github").unwrap();
    assert_eq!(
        kind(now, "issue").fields,
        kind(&held, "issue").fields,
        "declarations kept"
    );
    assert_eq!(kind(now, "issue").item_count, 9);
    assert_eq!(now.views, held.views);
    assert!(matches!(
        m.plugins().tool("github:issues").unwrap().state,
        PluginState::NeedsAuth { .. }
    ));
    // An event of a plugin the model does not hold changes nothing.
    let r = m.revision();
    m.apply(ev(
        3,
        EventKind::PluginUpdated(right_tool_status().for_event()),
    ));
    assert_eq!((m.revision(), m.plugins().plugin("notes")), (r, None));
}

#[test]
fn counts_and_syncs_move_a_resources_data_revision() {
    let mut m = loaded();
    let rev = |m: &ShellModel, k: &str| m.plugins().data_revision("github", k);
    let base: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();
    assert!(base.iter().all(|r| *r > 0), "a load moves every resource");
    m.apply(ev(2, synced("issue", 1, 0)));
    assert_eq!(rev(&m, "issue"), base[2] + 1);
    assert_eq!(rev(&m, "branch"), base[1]);
    // The same counts.
    m.apply(ev(3, EventKind::PluginUpdated(github_status().for_event())));
    assert_eq!(rev(&m, "pull_request"), base[3]);
    m.apply(ev(
        4,
        EventKind::PluginUpdated(with_count(github_status(), "pull_request", 7).for_event()),
    ));
    assert_eq!(rev(&m, "pull_request"), base[3] + 1);
    // A repository removed takes its children, though no event names them.
    m.apply(ev(5, synced("repository", 0, 1)));
    for (i, k) in KINDS.iter().enumerate().skip(1) {
        assert!(rev(&m, k) > base[i], "{k}");
    }
    // No deletion: only the resource itself.
    let issue = rev(&m, "issue");
    m.apply(ev(6, synced("repository", 1, 0)));
    assert_eq!(rev(&m, "issue"), issue);
    // A deletion raises only what descends from the resource: nothing is
    // under a branch, and the issues and pull requests are its siblings.
    let before: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();
    m.apply(ev(7, synced("branch", 0, 1)));
    let after: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();
    assert_eq!(
        after,
        [before[0], before[1] + 1, before[2], before[3]],
        "{KINDS:?}"
    );
}

#[test]
fn nothing_is_known_before_a_load_or_after_a_failed_one() {
    let mut m = connected();
    assert!(!m.plugins().known() && m.plugins().tools().is_empty());
    m.apply(Action::ToolsLoaded(github_tools()));
    assert!(
        m.plugins().tools().is_empty(),
        "tools alone are not taken while unknown"
    );
    m.apply(Action::PluginsLoaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    m.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert!(m.plugins().known(), "kept across a reconnect");
    m.apply(Action::ToolsLoaded(vec![]));
    assert!(m.plugins().tools().is_empty() && m.plugins().plugin("github").is_some());
    m.apply(Action::PluginsUnknown);
    assert!(!m.plugins().known() && m.plugins().plugin("github").is_none());
}

#[test]
fn only_what_changes_the_plugins_held_counts_as_a_change() {
    let mut m = connected();
    let r = m.revision();
    m.apply(Action::PluginsUnknown);
    m.apply(Action::ToolsLoaded(github_tools()));
    m.apply(ev(2, synced("issue", 1, 0)));
    assert_eq!(m.revision(), r, "nothing was held");

    m.apply(Action::PluginsLoaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    assert!(m.revision() > r, "a load");
    let r = m.revision();
    m.apply(Action::ToolsLoaded(github_tools()));
    m.apply(ev(3, EventKind::PluginUpdated(github_status().for_event())));
    assert_eq!(
        m.revision(),
        r,
        "the same tools, and an event of what is held"
    );

    let mut moved = github_status();
    moved.resources[0].syncing = true;
    m.apply(ev(4, EventKind::PluginUpdated(moved.for_event())));
    assert!(m.revision() > r, "a merged event that changes the status");
    let r = m.revision();
    m.apply(ev(5, synced("issue", 1, 0)));
    assert!(m.revision() > r, "records that changed");
    let r = m.revision();
    m.apply(Action::ToolsLoaded(Vec::new()));
    assert!(m.revision() > r, "other tools");
    let r = m.revision();
    m.apply(Action::PluginsUnknown);
    assert!(m.revision() > r, "what was held is dropped");
    let r = m.revision();
    m.apply(Action::PluginsUnknown);
    assert_eq!(m.revision(), r, "nothing left to drop");
}

#[test]
fn a_fields_read_takes_the_fields_and_nothing_else() {
    let mut m = loaded();
    let revision = m.plugins().data_revision("github", "issue");
    let held_before = m.plugins().resource("github", "issue").unwrap().clone();
    let mut read = github_status();
    let issue = kind_mut(&mut read, "issue");
    issue
        .fields
        .iter_mut()
        .find(|f| f.key == "author")
        .unwrap_or_else(|| panic!("no author field"))
        .role = Some("assignee".into());
    issue.item_count = held_before.item_count + 87;
    issue.syncing = true;
    read.state = PluginState::Disabled;
    let before = m.revision();
    m.apply(Action::PluginFieldsRead(vec![read.clone()]));
    assert!(m.revision() > before, "the fields changed what is drawn");
    let held = m.plugins().resource("github", "issue").unwrap();
    assert_eq!(held.fields, kind(&read, "issue").fields);
    assert_ne!(held.fields, held_before.fields);
    assert_eq!(
        (held.item_count, held.syncing),
        (held_before.item_count, false)
    );
    assert_eq!(
        m.plugins().plugin("github").unwrap().state,
        PluginState::Ready
    );
    assert_eq!(m.plugins().data_revision("github", "issue"), revision);
}

#[test]
fn an_unchanged_fields_read_changes_nothing() {
    let mut m = loaded();
    let before = m.revision();
    m.apply(Action::PluginFieldsRead(vec![github_status()]));
    assert_eq!(m.revision(), before, "nothing the shell draws changed");
    let mut other = github_status();
    other.id = "elsewhere".into();
    kind_mut(&mut other, "issue").fields.clear();
    m.apply(Action::PluginFieldsRead(vec![other]));
    assert_eq!(m.revision(), before, "a plugin not held is skipped");
}

#[test]
fn a_fields_read_naming_a_resource_the_model_does_not_hold_changes_nothing() {
    let mut m = loaded();
    let before = m.revision();
    let held_kinds = m.plugins().plugin("github").unwrap().resources.len();
    let mut read = github_status();
    let mut stranger = kind(&read, "issue").clone();
    stranger.kind = "discussion".into();
    read.resources.push(stranger);
    m.apply(Action::PluginFieldsRead(vec![read]));
    assert_eq!(m.revision(), before, "nothing the shell draws changed");
    assert!(m.plugins().resource("github", "discussion").is_none());
    assert_eq!(
        m.plugins().plugin("github").unwrap().resources.len(),
        held_kinds
    );
}
