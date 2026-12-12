//! Headless checks of the plugins' tools on the icon rail and the panes
//! that show them: a bottom tool opens in the bottom pane, under the center
//! and the right pane and between the left pane and the rail; a right tool
//! opens in the right dock in place of the built-in pane; a tool's pane says
//! its plugin's state and its last failed sync; the bottom pane's height,
//! whether it is open and its tool are remembered; a tool that went away
//! opens nothing, one the daemon places elsewhere while it is shown opens
//! there on its next click, and one that leaves and comes back shows again.
//! The table in a tool's pane has its own tests
//! (`tool_table`).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::tools::{
    auth_rejected, github_status, item, needs_auth, page, right_tool_status, with_state, FakeTools,
    ToolCall, AUTH_REJECTED_ERROR,
};
use common::ui::{
    applied_selected_tile, dark_native, open_shell_options, painted_at, painted_at_centre_of,
    token_background,
};
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, ElementId, Entity, EntityId, MouseButton, Pixels, Point, Role,
    TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::app_state::AppStateStore;
use smithagents_app::layout_store::{
    saved_bottom_pane, BottomPaneLayout, LayoutStore, DEFAULT_BOTTOM_PANE_HEIGHT,
    MIN_BOTTOM_PANE_HEIGHT, MIN_CENTER_HEIGHT,
};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::OPEN_SECRETS_LABEL;
use smithagents_app::shell::{Shell, ShellOptions, LEFT_PANE_ID, SETTINGS_PANEL, TOOL_PANEL};
use smithagents_app::shell_state::{RightView, ShellState};
use smithagents_app::tools_vm::{plugin_state_text, tool_button_id, waits_for_a_secret};
use smithagents_app::view_models::SettingsSection;
use smithagents_app::views::bottom_pane::{BOTTOM_PANE_ID, BOTTOM_PANE_RESIZE_ID};
use smithagents_app::views::rail::{RailEntry, RAIL_ID};
use smithagents_app::views::settings::SETTINGS_TITLE_ID;
use smithagents_app::views::tool_view::{
    TOOL_CLOSE_ID, TOOL_SECRETS_ID, TOOL_STATE_ID, TOOL_SYNC_ERROR_ID, TOOL_TITLE_ID, TOOL_VIEW_ID,
};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::plugin::{PluginState, PluginStatus, ToolInfo};

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

/// Runs `f` on the window after a fresh frame.
fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap();
    out.unwrap()
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// A shell in a test window, and its state.
struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
}

/// Opens an offline shell from `options` (its tool commands a
/// [`FakeTools`]) in a 1200x800 window.
fn open_with(cx: &mut TestAppContext, options: ShellOptions) -> Opened {
    open_sized(cx, options, (1200., 800.))
}

/// [`open_with`] in a window of `size`.
fn open_sized(cx: &mut TestAppContext, mut options: ShellOptions, size: (f32, f32)) -> Opened {
    options.tool_commands = Some(Rc::new(FakeTools::default()));
    let (window, shell) = open_shell_options(cx, options, size);
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
    }
}

fn open(cx: &mut TestAppContext) -> Opened {
    open_with(cx, ShellOptions::default())
}

/// The daemon lists `plugins` and their tools, in that order.
fn load(cx: &mut TestAppContext, opened: &Opened, plugins: Vec<PluginStatus>) {
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::PluginsLoaded { plugins, tools }, cx)
    });
    frame(cx, opened.window);
}

fn bottom_shown(cx: &mut TestAppContext, shell: &Entity<Shell>) -> bool {
    shell.read_with(cx, |shell, cx| shell.bottom_pane_shown(cx))
}

fn shown_tools(cx: &mut TestAppContext, shell: &Entity<Shell>) -> Vec<String> {
    shell.read_with(cx, |shell, cx| shell.shown_tools(cx))
}

fn rail_active(cx: &mut TestAppContext, shell: &Entity<Shell>) -> Option<RailEntry> {
    shell.read_with(cx, |shell, cx| shell.rail_active(cx))
}

fn right_dock_open(cx: &mut TestAppContext, shell: &Entity<Shell>) -> bool {
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
}

/// The heading of the tool's pane drawn, if one is.
fn tool_title(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    with_window(cx, window, |window, _| {
        window
            .try_find(TOOL_TITLE_ID)
            .and_then(|title| title.label().map(str::to_owned))
    })
}

fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.label().map(str::to_owned))
    })
}

fn bottom_pane_height(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Pixels {
    with_window(cx, window, |window, _| {
        window.find(BOTTOM_PANE_ID).bounds().size.height
    })
}

#[gpui_kit::test]
fn a_tool_button_shown_paints_the_selected_tile(cx: &mut TestAppContext) {
    let opened = open(cx);
    load(cx, &opened, vec![github_status()]);
    let tile = applied_selected_tile(cx, &opened.shell);
    let issues = tool_button_id("github:issues");
    assert_ne!(
        painted_at_centre_of(cx, opened.window, issues.clone()),
        tile
    );
    click(cx, opened.window, issues.clone());
    assert_eq!(shown_tools(cx, &opened.shell), ["github:issues"]);
    assert_eq!(painted_at_centre_of(cx, opened.window, issues), tile);
}

#[gpui_kit::test]
fn a_bottom_tool_opens_under_the_center_and_the_right_pane(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, shell, state) = (opened.window, opened.shell.clone(), opened.state.clone());
    load(cx, &opened, vec![github_status()]);

    // Three tool buttons below Intents, in the daemon's order.
    with_window(cx, window, |window, _| {
        let intents = window.find(RailEntry::Intents.element_id()).bounds();
        let mut above = intents.bottom();
        for (id, label) in [
            ("github:pulls", "Pull requests (GitHub)"),
            ("github:issues", "Issues (GitHub)"),
            ("github:repos", "Repositories (GitHub)"),
        ] {
            let button = window.find(tool_button_id(id));
            assert_eq!(button.label(), Some(label));
            assert_eq!(button.role(), Some(Role::Button));
            assert!(button.bounds().top() >= above, "{id} sits below");
            above = button.bounds().bottom();
        }
    });
    assert!(!bottom_shown(cx, &shell), "nothing is open yet");
    assert!(right_dock_open(cx, &shell), "the right dock shows Settings");

    click(cx, window, tool_button_id("github:issues"));
    assert!(bottom_shown(cx, &shell));
    assert_eq!(shown_tools(cx, &shell), ["github:issues"]);
    let pane = with_window(cx, window, |window, _| {
        let pane = window.find(BOTTOM_PANE_ID).bounds();
        assert_eq!(pane.left(), window.find(LEFT_PANE_ID).bounds().right());
        assert_eq!(pane.right(), window.find(RAIL_ID).bounds().left());
        assert_eq!(window.find(TOOL_TITLE_ID).label(), Some("Issues"));
        assert_eq!(window.find(TOOL_TITLE_ID).role(), Some(Role::Heading));
        assert_eq!(window.find(TOOL_CLOSE_ID).label(), Some("Close"));
        // Under the right pane too: Settings ends where the pane starts.
        let settings = window.find(SETTINGS_TITLE_ID).bounds();
        assert!(settings.bottom() <= pane.top());
        pane
    });
    assert_eq!(pane.size.height, DEFAULT_BOTTOM_PANE_HEIGHT);
    // The center rectangle the web tabs get ends above the pane.
    let mut scale = 1.0;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        scale = f64::from(window.scale_factor());
    })
    .unwrap();
    let center = state.read_with(cx, |state, _| state.center_rect()).unwrap();
    let center_bottom = (center.y + center.h) / scale;
    assert!(
        center_bottom <= f64::from(f32::from(pane.top())) + 0.5,
        "{center:?} ends above {pane:?}"
    );
    assert!(center.h > 0.0);

    click(cx, window, tool_button_id("github:issues"));
    assert!(!bottom_shown(cx, &shell), "the same tool closes it");
    assert!(
        with_window(cx, window, |window, _| window.try_find(BOTTOM_PANE_ID)).is_none(),
        "no pane is drawn"
    );
    let reopened = state.read_with(cx, |state, _| state.center_rect()).unwrap();
    assert!(reopened.h > center.h, "the center takes the room back");

    click(cx, window, tool_button_id("github:pulls"));
    assert_eq!(tool_title(cx, window).as_deref(), Some("Pull requests"));
    click(cx, window, tool_button_id("github:issues"));
    assert!(bottom_shown(cx, &shell), "another tool switches it");
    assert_eq!(tool_title(cx, window).as_deref(), Some("Issues"));
    assert_eq!(
        state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        Some("github:issues".to_owned())
    );

    click(cx, window, TOOL_CLOSE_ID);
    assert!(!bottom_shown(cx, &shell), "Close closes it");
    assert!(shown_tools(cx, &shell).is_empty());
    assert_eq!(
        state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        Some("github:issues".to_owned()),
        "its tool is kept"
    );
    assert_eq!(
        rail_active(cx, &shell),
        Some(RailEntry::Settings),
        "the right dock is untouched"
    );
}

#[gpui_kit::test]
fn the_bottom_pane_draws_no_line_on_its_top_edge(cx: &mut TestAppContext) {
    let opened = open(cx);
    load(cx, &opened, vec![github_status()]);
    click(cx, opened.window, tool_button_id("github:issues"));
    let native = dark_native();
    with_window(cx, opened.window, |window, _| {
        let pane = window.find(BOTTOM_PANE_ID).bounds();
        // A border is a quad masked to its edge, filled with the border
        // color: the top row shows the pane's own surface when there is none.
        let at = point(pane.left() + pane.size.width / 2., pane.top() + px(0.5));
        assert_eq!(
            painted_at(window, at),
            token_background(&native, "card"),
            "a line on the bottom pane's top edge"
        );
    });
}

#[gpui_kit::test]
fn a_tool_whose_plugin_is_not_ready_is_marked_and_says_why(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, shell) = (opened.window, opened.shell.clone());
    let mut status = with_state(github_status(), needs_auth());
    status.resources[2].last_error = Some("timed out".into());
    load(cx, &opened, vec![status]);

    assert_eq!(
        label_of(cx, window, tool_button_id("github:issues")).as_deref(),
        Some("Issues (GitHub, needs attention)")
    );
    // The dot at the button's top right, in the mark's token.
    with_window(cx, window, |window, _| {
        let button = window.find(tool_button_id("github:issues")).bounds();
        let dot = point(button.right() - px(6.), button.top() + px(6.));
        assert_eq!(
            painted_at(window, dot),
            token_background(&dark_native(), "status-warn")
        );
    });

    click(cx, window, tool_button_id("github:issues"));
    assert!(bottom_shown(cx, &shell));
    let said = plugin_state_text("GitHub", &needs_auth()).unwrap();
    with_window(cx, window, |window, _| {
        let state = window.find(TOOL_STATE_ID);
        assert_eq!(state.label(), Some(said.as_str()));
        assert_eq!(state.role(), Some(Role::Status));
        assert!(
            window.try_find(TOOL_SYNC_ERROR_ID).is_none(),
            "with a state line, the last error is not said too"
        );
        assert!(
            state.bounds().top() >= window.find(TOOL_TITLE_ID).bounds().bottom(),
            "under the heading"
        );
    });

    // The plugin is signed in now: the pane reads the model again.
    let at: DateTime<Utc> = "2026-11-29T10:00:00Z".parse().unwrap();
    let ready = github_status().for_event();
    opened.state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at,
                kind: EventKind::PluginUpdated(ready),
            }),
            cx,
        )
    });
    frame(cx, window);
    assert_eq!(label_of(cx, window, TOOL_STATE_ID), None);
    assert_eq!(label_of(cx, window, TOOL_SYNC_ERROR_ID), None);
    assert_eq!(
        label_of(cx, window, tool_button_id("github:issues")).as_deref(),
        Some("Issues (GitHub)")
    );
}

/// Whether the right dock shows Settings with the Secrets section expanded.
fn on_settings_secrets(cx: &mut TestAppContext, opened: &Opened) -> bool {
    opened.state.read_with(cx, |state, _| {
        state.right_view() == RightView::Entry(RailEntry::Settings)
            && state.right_dock_open()
            && state.settings_section_expanded(SettingsSection::Secrets)
    })
}

#[gpui_kit::test]
fn a_tool_waiting_for_a_secret_opens_settings_secrets(cx: &mut TestAppContext) {
    assert!(waits_for_a_secret(&needs_auth()));
    for state in [
        auth_rejected(),
        PluginState::Ready,
        PluginState::Disabled,
        PluginState::NeedsSettings {
            message: "token: missing".into(),
        },
        PluginState::Failed {
            message: "token: missing".into(),
        },
    ] {
        assert!(!waits_for_a_secret(&state), "{state:?}");
    }

    let opened = open(cx);
    let (window, shell) = (opened.window, opened.shell.clone());
    load(cx, &opened, vec![with_state(github_status(), needs_auth())]);
    click(cx, window, RailEntry::Intents.element_id());
    click(cx, window, tool_button_id("github:issues"));
    assert!(bottom_shown(cx, &shell));
    with_window(cx, window, |window, _| {
        let state = window.find(TOOL_STATE_ID).bounds();
        let button = window.find(TOOL_SECRETS_ID);
        assert_eq!(button.role(), Some(Role::Button));
        assert_eq!(button.label(), Some(OPEN_SECRETS_LABEL));
        assert!(
            button.bounds().top() >= state.bottom(),
            "{:?} is under the state line {state:?}",
            button.bounds()
        );
    });
    assert!(!on_settings_secrets(cx, &opened));

    // A click routes; the bottom pane stays.
    click(cx, window, TOOL_SECRETS_ID);
    assert!(on_settings_secrets(cx, &opened));
    assert!(bottom_shown(cx, &shell));
    // The keyboard reaches it, and the focus lands in Settings.
    click(cx, window, RailEntry::Intents.element_id());
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);
    tab_to(cx, window, TOOL_SECRETS_ID.into());
    press(cx, window, "enter");
    assert!(on_settings_secrets(cx, &opened));
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(SETTINGS_PANEL)
            .focused()),
        Some(true)
    );

    // In the right dock too (the bottom pane closed, so one view is
    // drawn): it gives the dock to Settings.
    click(cx, window, TOOL_CLOSE_ID);
    load(
        cx,
        &opened,
        vec![
            with_state(github_status(), needs_auth()),
            with_state(right_tool_status(), needs_auth()),
        ],
    );
    click(cx, window, tool_button_id("notes:recent"));
    assert_eq!(
        opened.state.read_with(cx, |state, _| state.right_view()),
        RightView::Tool("notes:recent".into())
    );
    click(cx, window, TOOL_SECRETS_ID);
    assert!(on_settings_secrets(cx, &opened));

    // The plugin's own sign-in refused, or ready: no button.
    click(cx, window, tool_button_id("github:issues"));
    for state in [auth_rejected(), PluginState::Ready] {
        load(
            cx,
            &opened,
            vec![with_state(github_status(), state.clone())],
        );
        assert!(bottom_shown(cx, &shell));
        assert!(!with_window(cx, window, |window, _| window
            .try_find(TOOL_SECRETS_ID)
            .is_some()));
        if state == PluginState::Ready {
            assert_eq!(label_of(cx, window, TOOL_STATE_ID), None);
        } else {
            assert!(label_of(cx, window, TOOL_STATE_ID).is_some(), "{state:?}");
        }
    }
}

/// The GitHub plugin and the notes plugin needing settings, with `message`,
/// and something synced, so their tools are marked.
fn needing_settings(message: &str) -> Vec<PluginStatus> {
    let state = PluginState::NeedsSettings {
        message: message.into(),
    };
    vec![
        with_state(github_status(), state.clone()),
        with_state(right_tool_status(), state),
    ]
}

fn state_line_height(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Pixels {
    with_window(cx, window, |window, _| {
        window.find(TOOL_STATE_ID).bounds().size.height
    })
}

#[gpui_kit::test]
fn in_the_bottom_pane_a_state_line_is_one_line_and_its_tooltip_says_all(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    load(cx, &opened, needing_settings("short"));
    click(cx, window, tool_button_id("github:issues"));
    let one_line = state_line_height(cx, window);

    // A message long enough to wrap many times at this width.
    let long = "a setting is missing ".repeat(40);
    load(cx, &opened, needing_settings(&long));
    let said = plugin_state_text(
        "GitHub",
        &PluginState::NeedsSettings {
            message: long.clone(),
        },
    )
    .unwrap();
    assert_eq!(state_line_height(cx, window), one_line, "one line");
    assert_eq!(
        label_of(cx, window, TOOL_STATE_ID).as_deref(),
        Some(said.as_str())
    );
    let shown = |cx: &mut TestAppContext| {
        with_window(cx, window, |window, _| {
            test_support::texts(window)
                .iter()
                .any(|text| text.text() == said)
        })
    };
    assert!(!shown(cx), "no tooltip before hovering");
    cx.update_window(window.into(), |_, window, cx| {
        window.hover(TOOL_STATE_ID, cx)
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(shown(cx), "the tooltip says all of it");

    // In the right pane, with more room for its table, it takes up to three.
    click(cx, window, TOOL_CLOSE_ID);
    click(cx, window, tool_button_id("notes:recent"));
    assert!(state_line_height(cx, window) > one_line);
}

#[gpui_kit::test]
fn a_failure_is_said_once(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    // GitHub refused the token: the plugin needs auth, and the same failure
    // is the resource's last error.
    let mut status = with_state(github_status(), auth_rejected());
    status.resources[2].last_error = Some(AUTH_REJECTED_ERROR.into());
    load(cx, &opened, vec![status]);
    click(cx, window, tool_button_id("github:issues"));
    assert_eq!(
        label_of(cx, window, TOOL_STATE_ID).as_deref(),
        Some("GitHub could not sign in: GitHub rejected the token")
    );
    assert_eq!(
        label_of(cx, window, TOOL_SYNC_ERROR_ID),
        None,
        "the state line says it; the error line does not say it again"
    );

    // Ready again, with a sync that failed since: no state line, so the
    // error line says it.
    let at: DateTime<Utc> = "2026-11-29T10:00:00Z".parse().unwrap();
    let mut ready = github_status().for_event();
    ready.resources[2].last_error = Some("timed out".into());
    opened.state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at,
                kind: EventKind::PluginUpdated(ready),
            }),
            cx,
        )
    });
    frame(cx, window);
    assert_eq!(label_of(cx, window, TOOL_STATE_ID), None);
    with_window(cx, window, |window, _| {
        let error = window.find(TOOL_SYNC_ERROR_ID);
        assert_eq!(error.label(), Some("The last sync failed: timed out"));
        assert_eq!(error.role(), Some(Role::Status));
    });
}

#[gpui_kit::test]
fn a_right_placed_tool_opens_in_the_right_pane(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(home.path());
    let opened = open_with(
        cx,
        ShellOptions {
            app_state: Some(store.clone()),
            ..Default::default()
        },
    );
    let (window, shell, state) = (opened.window, opened.shell.clone(), opened.state.clone());
    load(cx, &opened, vec![right_tool_status()]);

    click(cx, window, tool_button_id("notes:recent"));
    assert!(right_dock_open(cx, &shell));
    assert_eq!(tool_title(cx, window).as_deref(), Some("Recent notes"));
    assert_eq!(
        rail_active(cx, &shell),
        None,
        "no built-in entry is on screen"
    );
    assert_eq!(shown_tools(cx, &shell), ["notes:recent"]);
    assert!(!bottom_shown(cx, &shell));
    with_window(cx, window, |window, _| {
        assert!(window.try_find(SETTINGS_TITLE_ID).is_none());
        assert!(window.try_find(TOOL_CLOSE_ID).is_none(), "bottom pane only");
        assert!(window.find_all_by_role(Role::Tab).is_empty(), "no tab bar");
    });
    assert_eq!(
        state.read_with(cx, |state, _| state.right_view()),
        RightView::Tool("notes:recent".into())
    );
    assert_eq!(
        store.load().right_pane,
        None,
        "a right tool is not remembered"
    );

    click(cx, window, RailEntry::Settings.element_id());
    assert_eq!(rail_active(cx, &shell), Some(RailEntry::Settings));
    assert_eq!(tool_title(cx, window), None);
    assert!(with_window(cx, window, |window, _| window
        .try_find(SETTINGS_TITLE_ID)
        .is_some()));
    assert!(shown_tools(cx, &shell).is_empty());

    click(cx, window, tool_button_id("notes:recent"));
    assert_eq!(tool_title(cx, window).as_deref(), Some("Recent notes"));
    click(cx, window, tool_button_id("notes:recent"));
    assert!(
        !right_dock_open(cx, &shell),
        "the tool again closes the dock"
    );
    assert!(shown_tools(cx, &shell).is_empty());
    assert_eq!(tool_title(cx, window), None);
}

#[gpui_kit::test]
fn the_bottom_pane_and_its_tool_are_remembered(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let layout = LayoutStore::new(home.path());
    let app_state = AppStateStore::new(home.path());
    let options = || ShellOptions {
        layout: Some(layout.clone()),
        app_state: Some(app_state.clone()),
        ..Default::default()
    };
    let opened = open_with(cx, options());
    let (window, shell) = (opened.window, opened.shell.clone());
    load(cx, &opened, vec![github_status()]);
    click(cx, window, tool_button_id("github:issues"));

    // The pane's edge, dragged as the left pane's is.
    let (from, bottom) = with_window(cx, window, |window, _| {
        (
            window.find(BOTTOM_PANE_RESIZE_ID).bounds().center(),
            window.find(BOTTOM_PANE_ID).bounds().bottom(),
        )
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.drag(from, point(from.x, bottom - px(320.)), cx)
    })
    .unwrap();
    frame(cx, window);
    assert_eq!(bottom_pane_height(cx, window), px(320.));
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.bottom_layout()),
        BottomPaneLayout {
            open: true,
            height: px(320.)
        }
    );

    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    let saved = layout.load().expect("the layout was written");
    assert_eq!(
        saved_bottom_pane(&saved),
        Some(BottomPaneLayout {
            open: true,
            height: px(320.)
        })
    );
    assert_eq!(
        app_state.load().bottom_tool.as_deref(),
        Some("github:issues")
    );
    // The two panel names are in the file, so they never change.
    assert_eq!(TOOL_PANEL, "Tool");
    let text = std::fs::read_to_string(layout.path()).unwrap();
    assert!(text.contains(r#""panel_name": "Tool""#), "{text}");
    assert!(text.contains(r#""panel_name": "Tools""#), "{text}");
    drop(shell);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // A new shell on those files: no pane until the tools are known.
    let opened = open_with(cx, options());
    let (window, shell) = (opened.window, opened.shell.clone());
    assert!(!bottom_shown(cx, &shell));
    assert!(with_window(cx, window, |window, _| window.try_find(BOTTOM_PANE_ID)).is_none());
    assert_eq!(
        shell.read_with(cx, |shell, _| shell.bottom_layout()),
        BottomPaneLayout {
            open: true,
            height: px(320.)
        }
    );
    load(cx, &opened, vec![github_status()]);
    assert!(bottom_shown(cx, &shell));
    assert_eq!(tool_title(cx, window).as_deref(), Some("Issues"));
    assert_eq!(bottom_pane_height(cx, window), px(320.));
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    drop(shell);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    // A new shell whose daemon lists no GitHub tool: no pane, the tool kept.
    let opened = open_with(cx, options());
    let (window, shell, state) = (opened.window, opened.shell.clone(), opened.state.clone());
    load(cx, &opened, vec![right_tool_status()]);
    assert!(!bottom_shown(cx, &shell));
    assert!(with_window(cx, window, |window, _| window.try_find(BOTTOM_PANE_ID)).is_none());
    assert_eq!(
        state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        Some("github:issues".to_owned())
    );
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    assert_eq!(
        app_state.load().bottom_tool.as_deref(),
        Some("github:issues"),
        "the file keeps it"
    );
    assert_eq!(
        saved_bottom_pane(&layout.load().unwrap()),
        Some(BottomPaneLayout {
            open: true,
            height: px(320.)
        })
    );
}

/// Where the bottom pane's edge is, and the main row's bottom.
fn handle_and_bottom(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
) -> (Point<Pixels>, Pixels) {
    with_window(cx, window, |window, _| {
        (
            window.find(BOTTOM_PANE_RESIZE_ID).bounds().center(),
            window.find(BOTTOM_PANE_ID).bounds().bottom(),
        )
    })
}

#[gpui_kit::test]
fn dragging_the_bottom_panes_edge_stops_at_both_limits(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let layout = LayoutStore::new(home.path());
    let opened = open_with(
        cx,
        ShellOptions {
            layout: Some(layout.clone()),
            ..Default::default()
        },
    );
    let (window, shell) = (opened.window, opened.shell.clone());
    load(cx, &opened, vec![github_status()]);
    click(cx, window, tool_button_id("github:issues"));
    let main_row = with_window(cx, window, |window, _| {
        window.find(LEFT_PANE_ID).bounds().size.height
    });

    // To the top of the window: the dock area above keeps its share.
    let (from, _) = handle_and_bottom(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.drag(from, point(from.x, px(0.)), cx)
    })
    .unwrap();
    frame(cx, window);
    let tallest = main_row - MIN_CENTER_HEIGHT;
    assert_eq!(bottom_pane_height(cx, window), tallest);
    assert_eq!(
        shell.read_with(cx, |s, _| s.bottom_layout().height),
        tallest
    );

    // To the bottom: the pane stops at its minimum, never at nothing.
    let (from, bottom) = handle_and_bottom(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.drag(from, point(from.x, bottom + px(200.)), cx)
    })
    .unwrap();
    frame(cx, window);
    assert_eq!(bottom_pane_height(cx, window), MIN_BOTTOM_PANE_HEIGHT);

    // Once the drag settles and the debounce elapses, the file has it.
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        saved_bottom_pane(&layout.load().expect("the layout was written")),
        Some(BottomPaneLayout {
            open: true,
            height: MIN_BOTTOM_PANE_HEIGHT
        })
    );
}

#[gpui_kit::test]
fn a_released_button_stops_the_bottom_panes_resize(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, shell) = (opened.window, opened.shell.clone());
    load(cx, &opened, vec![github_status()]);
    click(cx, window, tool_button_id("github:issues"));
    let height = |cx: &mut TestAppContext| shell.read_with(cx, |s, _| s.bottom_layout().height);
    let (from, _) = handle_and_bottom(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        // As `drag` does: hover, press, then moves with the button held (the
        // first one starts the drag).
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        for dy in [10., 20., 40.] {
            window.pointer_move(point(from.x, from.y - px(dy)), Some(MouseButton::Left), cx);
        }
    })
    .unwrap();
    let dragged = height(cx);
    assert!(
        dragged > DEFAULT_BOTTOM_PANE_HEIGHT + px(30.),
        "{dragged:?}"
    );

    // The mouse-up was missed: the next move reports no pressed button.
    cx.update_window(window.into(), |_, window, cx| {
        window.pointer_move(point(from.x, from.y - px(120.)), None, cx);
        window.pointer_move(
            point(from.x, from.y - px(160.)),
            Some(MouseButton::Left),
            cx,
        );
    })
    .unwrap();
    assert_eq!(
        height(cx),
        dragged,
        "the pane no longer follows the pointer"
    );
}

#[gpui_kit::test]
fn a_tool_that_went_away_opens_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, shell, state) = (opened.window, opened.shell.clone(), opened.state.clone());
    load(cx, &opened, vec![github_status(), right_tool_status()]);

    // The plugins went away between the click and its handler.
    load(cx, &opened, vec![]);
    for id in ["github:issues", "notes:recent", "nobody:nothing"] {
        cx.update_window(window.into(), |_, window, cx| {
            shell.update(cx, |shell, cx| shell.select_tool(id, window, cx))
        })
        .unwrap();
        frame(cx, window);
        assert!(!bottom_shown(cx, &shell), "{id}");
        assert!(shown_tools(cx, &shell).is_empty(), "{id}");
        assert_eq!(rail_active(cx, &shell), Some(RailEntry::Settings), "{id}");
        assert_eq!(tool_title(cx, window), None, "{id}");
    }
    assert_eq!(
        state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        None
    );
    assert!(!shell.read_with(cx, |shell, _| shell.bottom_layout().open));
    assert!(with_window(cx, window, |window, _| window
        .try_find(tool_button_id("github:issues"))
        .is_none()));

    // A tool on screen whose plugin goes away leaves no empty pane: the
    // bottom pane is no longer drawn, and the right dock shows the pane it
    // showed before.
    load(cx, &opened, vec![github_status(), right_tool_status()]);
    click(cx, window, tool_button_id("github:issues"));
    click(cx, window, tool_button_id("notes:recent"));
    assert_eq!(shown_tools(cx, &shell), ["github:issues", "notes:recent"]);
    load(cx, &opened, vec![]);
    assert!(!bottom_shown(cx, &shell));
    assert!(with_window(cx, window, |window, _| window.try_find(BOTTOM_PANE_ID)).is_none());
    assert_eq!(tool_title(cx, window), None);
    assert_eq!(rail_active(cx, &shell), Some(RailEntry::Settings));
    assert!(with_window(cx, window, |window, _| window
        .try_find(SETTINGS_TITLE_ID)
        .is_some()));
}

/// The daemon lists `tools` again (after a plugin event).
fn relist(cx: &mut TestAppContext, opened: &Opened, tools: Vec<ToolInfo>) {
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ToolsLoaded(tools), cx)
    });
    frame(cx, opened.window);
}

fn kept_view(cx: &mut TestAppContext, shell: &Entity<Shell>, id: &str) -> Option<EntityId> {
    shell.read_with(cx, |shell, cx| {
        shell.tool_view(id, cx).map(|view| view.entity_id())
    })
}

#[gpui_kit::test]
fn a_tool_whose_placement_changes_while_shown_moves_on_its_next_click(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, shell) = (opened.window, opened.shell.clone());
    load(cx, &opened, vec![github_status()]);
    click(cx, window, tool_button_id("github:issues"));
    assert_eq!(shown_tools(cx, &shell), ["github:issues"]);
    let at_the_bottom = kept_view(cx, &shell, "github:issues").expect("its view");

    // The daemon places it on the right now: the bottom pane is no longer
    // drawn and drops its view, and nothing opens on the right by itself.
    let mut tools = github_status().tools;
    tools[1].placement = "right".into();
    relist(cx, &opened, tools);
    assert!(!bottom_shown(cx, &shell));
    assert!(with_window(cx, window, |window, _| window.try_find(BOTTOM_PANE_ID)).is_none());
    assert!(shown_tools(cx, &shell).is_empty());
    assert_eq!(kept_view(cx, &shell, "github:issues"), None);
    assert_eq!(rail_active(cx, &shell), Some(RailEntry::Settings));

    // Its button opens it on the right, in a view of its own.
    click(cx, window, tool_button_id("github:issues"));
    assert!(right_dock_open(cx, &shell));
    assert_eq!(shown_tools(cx, &shell), ["github:issues"]);
    assert_eq!(tool_title(cx, window).as_deref(), Some("Issues"));
    let on_the_right = kept_view(cx, &shell, "github:issues").expect("its view");
    assert_ne!(on_the_right, at_the_bottom);

    // Back at the bottom: the right dock shows its entry again, and the
    // bottom pane, still open on the tool, shows it.
    relist(cx, &opened, github_status().tools);
    assert_eq!(rail_active(cx, &shell), Some(RailEntry::Settings));
    assert!(bottom_shown(cx, &shell));
    assert_eq!(shown_tools(cx, &shell), ["github:issues"]);
    assert_eq!(tool_title(cx, window).as_deref(), Some("Issues"));
}

#[gpui_kit::test]
fn a_shown_bottom_tool_that_leaves_and_comes_back_shows_again(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeTools::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            tool_commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let opened = Opened {
        window,
        shell: shell.clone(),
        state: state.clone(),
    };
    load(cx, &opened, vec![github_status()]);
    click(cx, window, tool_button_id("github:issues"));
    let first = kept_view(cx, &shell, "github:issues").expect("its view");
    assert_eq!(fake.items_params().len(), 1, "its first page");

    // The daemon no longer lists it: no empty pane, no button, no view, and
    // the bottom pane keeps its tool and stays open for it.
    let mut tools = github_status().tools;
    tools.remove(1);
    relist(cx, &opened, tools);
    assert!(!bottom_shown(cx, &shell));
    assert!(with_window(cx, window, |window, _| window.try_find(BOTTOM_PANE_ID)).is_none());
    assert!(with_window(cx, window, |window, _| window
        .try_find(tool_button_id("github:issues"))
        .is_none()));
    assert_eq!(kept_view(cx, &shell, "github:issues"), None);
    assert_eq!(
        state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)),
        Some("github:issues".to_owned())
    );
    assert!(shell.read_with(cx, |shell, _| shell.bottom_layout().open));

    // Listed again: it shows in a new view, which reads its first page.
    relist(cx, &opened, github_status().tools);
    assert!(bottom_shown(cx, &shell));
    assert_eq!(shown_tools(cx, &shell), ["github:issues"]);
    assert_eq!(tool_title(cx, window).as_deref(), Some("Issues"));
    let again = kept_view(cx, &shell, "github:issues").expect("a new view");
    assert_ne!(again, first);
    assert_eq!(fake.items_params().len(), 2);
}

/// Tab until `id` has the keyboard focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    for _ in 0..80 {
        let focused = with_window(cx, window, |window, _| {
            window.try_find(id.clone()).and_then(|e| e.focused())
        });
        if focused == Some(true) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id:?}");
}

#[gpui_kit::test]
fn a_tool_and_its_close_button_work_from_the_keyboard(cx: &mut TestAppContext) {
    let opened = open(cx);
    let (window, shell) = (opened.window, opened.shell.clone());
    load(cx, &opened, vec![github_status()]);
    with_window(cx, window, |window, _| window.activate_window());
    frame(cx, window);

    tab_to(cx, window, tool_button_id("github:issues"));
    press(cx, window, "enter");
    assert!(bottom_shown(cx, &shell), "Enter opens the tool");
    assert_eq!(
        with_window(cx, window, |window, _| window.find(TOOL_VIEW_ID).focused()),
        Some(true),
        "its view takes the focus"
    );

    tab_to(cx, window, TOOL_CLOSE_ID.into());
    press(cx, window, "enter");
    assert!(!bottom_shown(cx, &shell), "Enter on Close closes it");
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(tool_button_id("github:issues"))
            .focused()),
        Some(true),
        "the focus is back on the tool's button"
    );

    // Space on the button opens it again, and a click on the button closes
    // it with the focus inside: the focus goes back, not nowhere.
    press(cx, window, "space");
    assert!(bottom_shown(cx, &shell));
    click(cx, window, tool_button_id("github:issues"));
    assert!(!bottom_shown(cx, &shell));
    assert_eq!(
        with_window(cx, window, |window, _| window
            .find(tool_button_id("github:issues"))
            .focused()),
        Some(true)
    );
}

#[gpui_kit::test]
fn the_rails_tools_scroll_when_they_do_not_fit(cx: &mut TestAppContext) {
    let opened = open_sized(cx, ShellOptions::default(), (1200., 400.));
    let window = opened.window;
    // Twenty tools of one plugin, more than the rail has room for.
    let mut status = github_status();
    let template = status.tools[0].clone();
    status.tools = (0..20)
        .map(|n| {
            let mut tool = template.clone();
            tool.tool_id = format!("t{n}");
            tool.id = format!("github:t{n}");
            tool.label = format!("Tool {n}");
            tool
        })
        .collect();
    load(cx, &opened, vec![status]);
    with_window(cx, window, |window, _| {
        let rail = window.find(RAIL_ID).bounds();
        let first = window.find(tool_button_id("github:t0")).bounds();
        let last = window.find(tool_button_id("github:t19")).bounds();
        assert!(
            first.top()
                >= window
                    .find(RailEntry::Intents.element_id())
                    .bounds()
                    .bottom()
        );
        assert!(
            last.bottom() > rail.bottom(),
            "the last one is out of sight"
        );
        assert!(!window.find(tool_button_id("github:t19")).visible());
        assert!(window.find(RailEntry::Settings.element_id()).visible());
    });
}

#[gpui_kit::test]
fn opening_a_tool_reads_its_first_page_and_nothing_else(cx: &mut TestAppContext) {
    // The pane reads its tool from the model; its table reads one page of
    // records (the table's own tests say the rest). Closing and opening
    // the pane again keeps the view, and reads nothing more.
    let fake = Rc::new(FakeTools::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            tool_commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![github_status()],
                tools: github_status().tools,
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id("github:issues"));
    assert!(bottom_shown(cx, &shell));
    let read = |fake: &FakeTools| -> Vec<String> {
        fake.calls
            .borrow()
            .iter()
            .map(|call| match call {
                ToolCall::Items {
                    plugin, resource, ..
                } => format!("items {plugin} {resource}"),
                other => format!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(read(&fake), ["items github issue"]);
    click(cx, window, TOOL_CLOSE_ID);
    click(cx, window, tool_button_id("github:issues"));
    assert!(bottom_shown(cx, &shell));
    assert_eq!(read(&fake), ["items github issue"]);
}

#[gpui_kit::test]
fn a_fields_read_keeps_the_view_and_reads_only_when_the_fields_differ(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeTools::default());
    let mut model = ShellModel::default();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            tool_commands: Some(fake.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let dispatch = |cx: &mut TestAppContext, action: Action| {
        state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };
    dispatch(
        cx,
        Action::PluginsLoaded {
            plugins: vec![github_status()],
            tools: github_status().tools,
        },
    );
    click(cx, window, tool_button_id("github:issues"));
    let first = kept_view(cx, &shell, "github:issues").expect("its view");
    fake.answer_items(Ok(page(
        vec![item("i-7", "Crash on save", json!({}))],
        None,
    )));
    frame(cx, window);
    assert_eq!(fake.items_params().len(), 1);
    let woken = Rc::new(Cell::new(0usize));
    let _watch = cx.update(|cx| {
        let woken = woken.clone();
        let plugins = shell.read(cx).services().plugins.clone();
        cx.observe(&plugins, move |_, _| woken.set(woken.get() + 1))
    });
    dispatch(cx, Action::PluginFieldsRead(vec![github_status()]));
    assert_eq!(kept_view(cx, &shell, "github:issues"), Some(first));
    assert_eq!(
        fake.items_params().len(),
        1,
        "fields that do not differ read no page"
    );
    assert_eq!(
        woken.get(),
        0,
        "and wake no view: the plugins domain is not notified"
    );
    let mut read = github_status();
    let issue = read
        .resources
        .iter_mut()
        .find(|r| r.kind == "issue")
        .unwrap();
    issue
        .fields
        .iter_mut()
        .find(|f| f.key == "author")
        .unwrap()
        .role = Some("assignee".into());
    dispatch(cx, Action::PluginFieldsRead(vec![read]));
    assert_eq!(
        kept_view(cx, &shell, "github:issues"),
        Some(first),
        "the same view"
    );
    assert_eq!(fake.items_params().len(), 2, "its rows read again");
    assert!(
        woken.get() > 0,
        "fields that differ wake the plugins domain"
    );
}
