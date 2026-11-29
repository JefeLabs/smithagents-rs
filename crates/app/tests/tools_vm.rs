//! What the rail and a tool's pane say of the plugins' tools: the rail's
//! entries in the daemon's order, each marked by its plugin's state, the
//! sentence a plugin that is not ready shows, its last failed sync, and
//! where a tool opens. Everything a plugin says is drawn on one line, its
//! control and bidirectional characters made spaces, and cut to a bound.

mod common;

use common::tools::{auth_rejected, github_status, needs_auth, right_tool_status, with_state};
use gpui_kit::ElementId;
use smithagents_app::model::{Action, ShellModel};
use smithagents_app::tool_icons::{IconCache, ToolIcon};
use smithagents_app::tools_vm::{
    placement, plugin_state_text, rail_tools, state_mark, sync_error_text, tool_button_id,
    Placement,
};
use smithagents_core::plugin::{PluginState, PluginStatus, ToolInfo};

/// A model that has loaded `status` and its tools, as the link does at
/// connect.
fn loaded_with(status: PluginStatus) -> ShellModel {
    let mut model = ShellModel::new();
    let tools = status.tools.clone();
    model.apply(Action::PluginsLoaded {
        plugins: vec![status],
        tools,
    });
    model
}

/// The GitHub plugin's issues tool, placed at `placement`.
fn tool_placed(placement: &str) -> ToolInfo {
    let mut tool = github_status().tools.remove(1);
    tool.placement = placement.into();
    tool
}

fn failed(message: &str) -> PluginState {
    PluginState::Failed {
        message: message.into(),
    }
}

#[test]
fn the_rail_lists_the_tools_in_the_daemons_order_each_marked_by_its_plugins_state() {
    let model = loaded_with(github_status());
    let rail = rail_tools(&model, &IconCache::default(), &["github:issues".into()]);
    assert_eq!(
        rail.iter()
            .map(|t| (t.id.as_str(), t.label.as_str(), t.selected))
            .collect::<Vec<_>>(),
        [
            ("github:pulls", "Pull requests", false),
            ("github:issues", "Issues", true),
            ("github:repos", "Repositories", false)
        ]
    );
    assert_eq!(
        rail[0].icon,
        ToolIcon::Catalog("icons/git-pull-request.svg".into())
    );
    assert_eq!(
        (rail[0].mark, rail[0].accessible_label()),
        (None, "Pull requests (GitHub)".to_string())
    );
    let model = loaded_with(with_state(github_status(), needs_auth()));
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert_eq!(
        (rail[0].mark, rail[0].accessible_label()),
        (
            Some("status-warn"),
            "Pull requests (GitHub, needs attention)".to_string()
        )
    );
    assert_eq!(
        state_mark(&PluginState::Failed {
            message: "x".into()
        }),
        Some("status-error")
    );
    assert_eq!(state_mark(&PluginState::Ready), None);
}

#[test]
fn a_tools_name_carries_its_plugin() {
    // Two plugins' Issues, and a tool that copies a built-in entry's label.
    let github = github_status();
    let mut other = right_tool_status();
    other.id = "tracker".into();
    other.name = "Tracker\u{200b}".into();
    other.tools[0].id = "tracker:issues".into();
    other.tools[0].plugin_id = "tracker".into();
    other.tools[0].label = "Issues".into();
    let mut copycat = right_tool_status();
    copycat.id = "copycat".into();
    copycat.name = " \u{3164} ".into();
    copycat.tools[0].id = "copycat:settings".into();
    copycat.tools[0].plugin_id = "copycat".into();
    copycat.tools[0].label = "Settings".into();
    let mut tools = github.tools.clone();
    tools.extend(other.tools.clone());
    tools.extend(copycat.tools.clone());
    // A tool whose plugin the model does not hold.
    let mut orphan = right_tool_status().tools.remove(0);
    orphan.id = "gone:recent".into();
    orphan.plugin_id = "gone".into();
    tools.push(orphan);
    let mut model = ShellModel::new();
    model.apply(Action::PluginsLoaded {
        plugins: vec![github, other, copycat],
        tools,
    });
    let names: Vec<String> = rail_tools(&model, &IconCache::default(), &[])
        .iter()
        .map(|tool| tool.accessible_label())
        .collect();
    assert_eq!(
        names,
        [
            "Pull requests (GitHub)",
            "Issues (GitHub)",
            "Repositories (GitHub)",
            "Issues (Tracker)",
            // A name with nothing to show: the plugin's id.
            "Settings (copycat)",
            "Recent notes (gone)",
        ]
    );
}

#[test]
fn each_state_has_its_mark() {
    let settings = PluginState::NeedsSettings {
        message: "x".into(),
    };
    let setup = PluginState::NeedsSetup {
        commands: Vec::new(),
        message: "x".into(),
    };
    let load_failed = PluginState::LoadFailed {
        message: "x".into(),
    };
    assert_eq!(state_mark(&needs_auth()), Some("status-warn"));
    assert_eq!(state_mark(&settings), Some("status-warn"));
    assert_eq!(state_mark(&setup), Some("status-warn"));
    assert_eq!(state_mark(&failed("x")), Some("status-error"));
    assert_eq!(state_mark(&load_failed), Some("status-error"));
    // Turned off by the user: nothing to fix, so no mark; the pane says it.
    assert_eq!(state_mark(&PluginState::Disabled), None);
}

fn needs_settings() -> PluginState {
    PluginState::NeedsSettings {
        message: "missing required setting \"repositories\"".into(),
    }
}

#[test]
fn a_plugin_never_set_up_puts_no_mark_on_its_tools() {
    // The GitHub plugin ships enabled; on a home without its settings it
    // needs them, and none of its resources has ever synced.
    let mut status = with_state(github_status(), needs_settings());
    for resource in &mut status.resources {
        resource.last_run_at = None;
        resource.last_ok_at = None;
    }
    let model = loaded_with(status);
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert_eq!(rail.len(), 3);
    for tool in &rail {
        assert_eq!(tool.mark, None, "{}", tool.id);
        assert!(!tool.accessible_label().contains("needs attention"));
    }

    // Nor when the model does not hold the plugin of a listed tool.
    let mut model = ShellModel::new();
    model.apply(Action::PluginsLoaded {
        plugins: Vec::new(),
        tools: with_state(github_status(), needs_settings()).tools,
    });
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert!(rail.iter().all(|tool| tool.mark.is_none()));
}

#[test]
fn a_plugin_that_worked_and_lost_its_settings_keeps_its_mark() {
    // One resource synced once; the others never did.
    let mut status = with_state(github_status(), needs_settings());
    for resource in &mut status.resources[1..] {
        resource.last_ok_at = None;
    }
    let model = loaded_with(status);
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert!(rail.iter().all(|tool| tool.mark == Some("status-warn")));

    // The other states mark the tools whether or not anything ever synced.
    let mut status = with_state(github_status(), needs_auth());
    for resource in &mut status.resources {
        resource.last_ok_at = None;
    }
    let rail = rail_tools(&loaded_with(status), &IconCache::default(), &[]);
    assert!(rail.iter().all(|tool| tool.mark == Some("status-warn")));
}

#[test]
fn needs_auth_says_whether_a_secret_is_missing_or_the_sign_in_was_refused() {
    // The secrets service could not resolve a secret: it says which, and why.
    assert_eq!(
        plugin_state_text("GitHub", &needs_auth()).as_deref(),
        Some(
            "GitHub is waiting for a secret. token: GitHub CLI is not signed in. Run: gh auth \
             login"
        )
    );
    // The plugin's own call was refused: no secret is missing.
    assert_eq!(
        plugin_state_text("GitHub", &auth_rejected()).as_deref(),
        Some("GitHub could not sign in: GitHub rejected the token")
    );
}

#[test]
fn a_plugin_that_is_not_ready_says_its_state_and_the_fix() {
    assert_eq!(
        plugin_state_text(
            "GitHub",
            &PluginState::NeedsSettings {
                message: "missing required setting \"repositories\"".into()
            }
        )
        .as_deref(),
        Some(
            "GitHub needs settings: missing required setting \"repositories\" Plugins are \
             configured through the daemon's API until the app has a screen for it."
        )
    );
    assert_eq!(
        plugin_state_text(
            "GitHub",
            &PluginState::NeedsSetup {
                commands: Vec::new(),
                message: "gh is not installed".into()
            }
        )
        .as_deref(),
        Some("GitHub cannot start: gh is not installed")
    );
    assert_eq!(
        plugin_state_text("GitHub", &failed("the plugin panicked")).as_deref(),
        Some("GitHub has stopped: the plugin panicked")
    );
    assert_eq!(
        plugin_state_text(
            "GitHub",
            &PluginState::LoadFailed {
                message: "no such file".into()
            }
        )
        .as_deref(),
        Some("GitHub did not load: no such file")
    );
    assert_eq!(
        plugin_state_text("GitHub", &PluginState::Disabled).as_deref(),
        Some("GitHub is turned off.")
    );
    assert_eq!(plugin_state_text("GitHub", &PluginState::Ready), None);
    // A message with line breaks reads on one line.
    assert_eq!(
        plugin_state_text("GitHub", &failed("first line\nsecond line\r\n\tthird")).as_deref(),
        Some("GitHub has stopped: first line second line third")
    );

    assert_eq!(placement(&tool_placed("right")), Placement::Right);
    assert_eq!(placement(&tool_placed("bottom")), Placement::Bottom);
    assert_eq!(placement(&tool_placed("dock")), Placement::Bottom);
}

#[test]
fn what_a_plugin_says_cannot_reorder_or_hide_the_apps_words() {
    // A right-to-left override would draw what follows it backwards, and a
    // line separator would start a line of its own.
    let text = plugin_state_text(
        "Git\u{202e}Hub\u{2066}",
        &failed("bad\u{202e} news\u{2028}forged\u{0007} line\u{200f}"),
    )
    .unwrap();
    assert_eq!(text, "Git Hub has stopped: bad news forged line");
    assert!(!text
        .chars()
        .any(|c| c.is_control() || ('\u{2028}'..='\u{2069}').contains(&c)));

    let mut status = github_status();
    let issues = &mut status.resources[2];
    issues.last_error = Some("timed out\u{202d} after\n30 s".into());
    assert_eq!(
        sync_error_text(issues).as_deref(),
        Some("The last sync failed: timed out after 30 s")
    );
}

#[test]
fn a_long_name_message_or_error_is_cut() {
    let name = "N".repeat(500);
    let text = plugin_state_text(&name, &failed(&"m".repeat(5000))).unwrap();
    let (shown_name, rest) = text.split_once(" has stopped: ").unwrap();
    assert_eq!(shown_name.chars().count(), 128, "the name is cut to 128");
    assert!(shown_name.ends_with('…'));
    assert_eq!(rest.chars().count(), 1024, "the message is cut to 1,024");
    assert!(rest.ends_with('…'));

    let mut status = github_status();
    let issues = &mut status.resources[2];
    issues.last_error = Some("e".repeat(5000));
    let error = sync_error_text(issues).unwrap();
    let reason = error.strip_prefix("The last sync failed: ").unwrap();
    assert_eq!(reason.chars().count(), 1024);

    let mut status = github_status();
    status.tools[0].label = format!("{}\u{202e}", "L".repeat(400));
    let model = loaded_with(status);
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert_eq!(rail[0].label.chars().count(), 128, "a label is cut to 128");
    assert!(rail[0].label.ends_with('…'));
    assert!(!rail[0].label.contains('\u{202e}'));
}

#[test]
fn a_resource_that_synced_has_no_error_to_say() {
    let status = github_status();
    assert_eq!(sync_error_text(&status.resources[2]), None);
}

#[test]
fn each_tool_has_its_own_button_id() {
    assert_eq!(
        tool_button_id("github:issues"),
        ElementId::Name("rail-tool-github:issues".into())
    );
    assert_ne!(tool_button_id("a:bc"), tool_button_id("a:b"));
    assert_ne!(tool_button_id("ab:c"), tool_button_id("a:bc"));
}

#[test]
fn a_tool_listed_twice_has_one_button_and_other_plugins_follow_in_order() {
    let github = github_status();
    let notes = right_tool_status();
    let mut tools = github.tools.clone();
    tools.push(github.tools[0].clone());
    tools.extend(notes.tools.clone());
    let mut model = ShellModel::new();
    model.apply(Action::PluginsLoaded {
        plugins: vec![github, notes],
        tools,
    });
    let rail = rail_tools(&model, &IconCache::default(), &[]);
    assert_eq!(
        rail.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        [
            "github:pulls",
            "github:issues",
            "github:repos",
            "notes:recent"
        ]
    );
    assert_eq!(rail[3].icon, ToolIcon::Generic, "no icon: the generic one");
}

#[test]
fn nothing_is_listed_before_the_plugins_are_known() {
    assert!(rail_tools(&ShellModel::new(), &IconCache::default(), &[]).is_empty());
}
