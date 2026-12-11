//! The text size from the keyboard: ⌘+ (also ⌘=), ⌘− and ⌘0 (Ctrl elsewhere)
//! step the text size in 5% steps, save it as a Settings preset does, show
//! in the Settings presets' value, act from a text field and the start page
//! too, and show in the View menu. Headless (`#[gpui_kit::test]`): the
//! settings go to a temporary home and the chat to a fake.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::Path;

use common::chat::FakeChat;
use common::root::{no_remote, offline_shells, open_root, recording_engine};
use common::steps::{choose_by_label, frame, type_into, with_window};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, OwnedMenuItem, Role, TestAppContext, WindowHandle};
use smithagents_app::app_root::AppRootOptions;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::settings::AppSettingsStore;
use smithagents_app::shell::{
    app_menus, ActualTextSize, LargerText, ShellOptions, SmallerText, ToggleAgentsPane,
};
use smithagents_app::shell_state::ShellState;
use smithagents_app::tabs::SharedHost;
use smithagents_app::views::chat::COMPOSER_INPUT_ID;
use smithagents_app::views::settings::{TEXT_SIZE_ID, TEXT_SIZE_VALUE_ID};
use smithagents_center_host::{CenterTabHost, RecordingHost};
use smithagents_core::agent::Agent;
use smithagents_theme::state::AppearanceSettings;
use smithagents_theme::tokens::ThemeSet;

/// The keys as `shell::init` binds them on this platform.
const LARGER: &str = if cfg!(target_os = "macos") {
    "cmd-+"
} else {
    "ctrl-+"
};
/// The larger key without Shift.
const LARGER_UNSHIFTED: &str = if cfg!(target_os = "macos") {
    "cmd-="
} else {
    "ctrl-="
};
const SMALLER: &str = if cfg!(target_os = "macos") {
    "cmd--"
} else {
    "ctrl--"
};
const ACTUAL_SIZE: &str = if cfg!(target_os = "macos") {
    "cmd-0"
} else {
    "ctrl-0"
};
/// The start page's key, as `app_root::init` binds it.
const SHOW_WORKSPACES: &str = if cfg!(target_os = "macos") {
    "cmd-shift-o"
} else {
    "ctrl-shift-o"
};

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    home: tempfile::TempDir,
}

/// Opens the shell on a temporary home whose saved text size is `scale`
/// (nothing saved for `None`), connected with `agents`, and draws a frame.
fn open(cx: &mut TestAppContext, scale: Option<f64>, agents: &[Agent]) -> Opened {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a temporary home: {e}"));
    let store = AppSettingsStore::new(home.path());
    if let Some(text_scale) = scale {
        let settings = AppearanceSettings {
            text_scale,
            ..AppearanceSettings::default()
        };
        store
            .save(&settings)
            .unwrap_or_else(|e| panic!("save the starting settings: {e}"));
    }
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let host = SharedHost::new(RecordingHost::default());
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            settings: Some(store),
            tab_host: Some(Box::new(move |_: &mut App| {
                Box::new(host) as Box<dyn CenterTabHost>
            })),
            connection_info: Some(fake_connection()),
            chat_commands: Some(FakeChat::new()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        home,
    }
}

impl Opened {
    fn press(&self, cx: &mut TestAppContext, key: &str) {
        with_window(cx, self.window, |window, cx| window.press(key, cx));
        frame(cx, self.window);
    }

    /// The text size in effect.
    fn scale(&self, cx: &mut TestAppContext) -> f64 {
        self.state
            .read_with(cx, |state, _| state.theme_state().text_scale)
    }

    fn store(&self) -> AppSettingsStore {
        AppSettingsStore::new(self.home.path())
    }

    /// The text size saved, when anything is.
    fn saved(&self) -> Option<f64> {
        let store = self.store();
        store.path().exists().then(|| store.load().text_scale)
    }

    /// Removes the saved settings, so a later save shows as a new file.
    fn forget_the_save(&self) {
        std::fs::remove_file(self.store().path())
            .unwrap_or_else(|e| panic!("remove the saved settings: {e}"));
    }

    /// The text size the Settings presets' value shows.
    fn shown_size(&self, cx: &mut TestAppContext) -> Option<String> {
        with_window(cx, self.window, |window, _| {
            window.find(TEXT_SIZE_VALUE_ID).value().map(str::to_owned)
        })
    }

    /// The Settings presets' names, in reading order, with the one checked.
    fn presets(&self, cx: &mut TestAppContext) -> Vec<(String, bool)> {
        with_window(cx, self.window, |window, _| {
            window
                .within(TEXT_SIZE_ID)
                .find_all_by_role(Role::RadioButton)
                .into_iter()
                .map(|radio| {
                    (
                        radio.label().unwrap_or_default().to_owned(),
                        radio.checked() == Some(true),
                    )
                })
                .collect()
        })
    }
}

/// The four presets with only `label` checked (none for `None`).
fn only(label: Option<&str>) -> Vec<(String, bool)> {
    ["Small", "Default", "Large", "Larger"]
        .map(|preset| (preset.to_owned(), Some(preset) == label))
        .into()
}

#[gpui_kit::test]
fn cmd_plus_and_cmd_equals_step_the_text_size_up(cx: &mut TestAppContext) {
    let opened = open(cx, None, &[]);
    assert_eq!(opened.scale(cx), 1.0);

    opened.press(cx, LARGER_UNSHIFTED);
    assert_eq!(opened.scale(cx), 1.05);
    assert_eq!(opened.saved(), Some(1.05));

    opened.press(cx, LARGER);
    assert_eq!(opened.scale(cx), 1.1);
    assert_eq!(opened.saved(), Some(1.1));
}

#[gpui_kit::test]
fn cmd_minus_steps_the_text_size_down(cx: &mut TestAppContext) {
    let opened = open(cx, None, &[]);
    opened.press(cx, SMALLER);
    assert_eq!(opened.scale(cx), 0.95);
    assert_eq!(opened.saved(), Some(0.95));
}

#[gpui_kit::test]
fn the_keys_do_nothing_at_either_end(cx: &mut TestAppContext) {
    let opened = open(cx, Some(1.45), &[]);
    opened.press(cx, LARGER);
    assert_eq!(opened.scale(cx), 1.5, "one step up to the largest");
    assert_eq!(opened.saved(), Some(1.5));
    assert_eq!(opened.shown_size(cx).as_deref(), Some("150%"));
    assert_eq!(opened.presets(cx), only(None), "no preset is 150%");
    opened.forget_the_save();
    opened.press(cx, LARGER);
    opened.press(cx, LARGER_UNSHIFTED);
    assert_eq!(opened.scale(cx), 1.5, "no larger than the largest");
    assert_eq!(opened.saved(), None, "nothing was saved");

    let opened = open(cx, Some(0.9), &[]);
    opened.press(cx, SMALLER);
    assert_eq!(opened.scale(cx), 0.85, "one step down to the smallest");
    assert_eq!(opened.saved(), Some(0.85));
    assert_eq!(opened.shown_size(cx).as_deref(), Some("85%"));
    assert_eq!(opened.presets(cx), only(None), "no preset is 85%");
    opened.forget_the_save();
    opened.press(cx, SMALLER);
    assert_eq!(opened.scale(cx), 0.85, "no smaller than the smallest");
    assert_eq!(opened.saved(), None, "nothing was saved");
}

#[gpui_kit::test]
fn a_step_at_either_end_and_a_reset_at_the_default_return_none(cx: &mut TestAppContext) {
    let opened = open(cx, Some(1.45), &[]);
    let appearance = opened
        .state
        .read_with(cx, |state, _| state.services().appearance.clone());
    let step = |cx: &mut TestAppContext, up: bool| {
        appearance.update(cx, |appearance, cx| appearance.step_text_scale(up, cx))
    };
    let reset = |cx: &mut TestAppContext| {
        appearance.update(cx, |appearance, cx| appearance.reset_text_scale(cx))
    };

    assert_eq!(step(cx, true), Some(1.5));
    assert_eq!(step(cx, true), None, "at the largest");
    assert_eq!(reset(cx), Some(1.0));
    assert_eq!(reset(cx), None, "at the default");
    let down: Vec<Option<f64>> = (0..4).map(|_| step(cx, false)).collect();
    assert_eq!(
        down,
        [Some(0.95), Some(0.9), Some(0.85), None],
        "down to the smallest, then nothing"
    );
    assert_eq!(opened.scale(cx), 0.85);
}

#[gpui_kit::test]
fn cmd_zero_returns_to_the_default(cx: &mut TestAppContext) {
    let default = ThemeSet::embedded().base.text_scale.default;
    assert_eq!(default, 1.0);
    let opened = open(cx, Some(1.25), &[]);
    assert_eq!(opened.scale(cx), 1.25);

    opened.press(cx, ACTUAL_SIZE);
    assert_eq!(opened.scale(cx), default);
    assert_eq!(opened.saved(), Some(default));

    opened.forget_the_save();
    opened.press(cx, ACTUAL_SIZE);
    assert_eq!(opened.scale(cx), default);
    assert_eq!(opened.saved(), None, "at the default nothing is saved");
}

#[gpui_kit::test]
fn the_keys_work_from_the_composer(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let opened = open(cx, None, std::slice::from_ref(&earth));
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(earth.id), cx)
    });
    frame(cx, opened.window);
    type_into(cx, opened.window, COMPOSER_INPUT_ID, "hello");
    assert_eq!(
        with_window(cx, opened.window, composer_box),
        (Some(true), Some("hello".to_owned())),
        "the focus is in the composer's box"
    );

    opened.press(cx, LARGER_UNSHIFTED);
    assert_eq!(opened.scale(cx), 1.05);
    // The other keys get through the box too.
    opened.press(cx, LARGER);
    assert_eq!(opened.scale(cx), 1.1);
    opened.press(cx, SMALLER);
    assert_eq!(opened.scale(cx), 1.05);
    opened.press(cx, ACTUAL_SIZE);
    assert_eq!(opened.scale(cx), 1.0);
    assert_eq!(
        with_window(cx, opened.window, composer_box),
        (Some(true), Some("hello".to_owned())),
        "the box keeps the focus and its text"
    );
}

/// Whether the composer's box (the one multi-line text field in its frame)
/// has the focus, and what it holds.
fn composer_box(window: &mut gpui_kit::Window, _: &mut App) -> (Option<bool>, Option<String>) {
    let mut fields = window
        .within(COMPOSER_INPUT_ID)
        .find_all_by_role(Role::MultilineTextInput);
    assert_eq!(fields.len(), 1, "the composer has one text field");
    let field = fields
        .pop()
        .unwrap_or_else(|| panic!("the composer has no text field"));
    (field.focused(), field.value().map(str::to_owned))
}

#[gpui_kit::test]
fn the_presets_and_the_keys_share_one_size(cx: &mut TestAppContext) {
    let opened = open(cx, None, &[]);
    assert_eq!(opened.presets(cx), only(Some("Default")));
    assert_eq!(opened.shown_size(cx).as_deref(), Some("100%"));

    opened.press(cx, LARGER_UNSHIFTED);
    assert_eq!(opened.shown_size(cx).as_deref(), Some("105%"));
    assert_eq!(opened.presets(cx), only(None), "between two presets");

    choose_by_label(cx, opened.window, TEXT_SIZE_ID, "Large");
    assert_eq!(opened.scale(cx), 1.15);
    assert_eq!(opened.saved(), Some(1.15));
    assert_eq!(opened.presets(cx), only(Some("Large")));

    // The keys move on from a preset in their own steps.
    opened.press(cx, LARGER_UNSHIFTED);
    assert_eq!(opened.scale(cx), 1.2);
    assert_eq!(opened.saved(), Some(1.2));
    assert_eq!(opened.shown_size(cx).as_deref(), Some("120%"));
    assert_eq!(opened.presets(cx), only(None));

    opened.press(cx, ACTUAL_SIZE);
    assert_eq!(opened.scale(cx), 1.0);
    assert_eq!(opened.presets(cx), only(Some("Default")));
}

#[gpui_kit::test]
fn the_view_menu_lists_the_text_size_items(cx: &mut TestAppContext) {
    let menus = cx.update(|cx| {
        cx.set_menus(app_menus());
        cx.get_menus().expect("the test platform keeps the menus")
    });
    let view = menus
        .iter()
        .find(|menu| menu.name == "View")
        .expect("a View menu");
    let items: Vec<String> = view
        .items
        .iter()
        .map(|item| match item {
            OwnedMenuItem::Separator => "---".to_owned(),
            OwnedMenuItem::Action { name, action, .. } => format!("{name}: {}", action.name()),
            OwnedMenuItem::Submenu(_) | OwnedMenuItem::SystemMenu(_) => "a submenu".to_owned(),
        })
        .collect();
    let item = |name: &str, action: &dyn gpui_kit::Action| format!("{name}: {}", action.name());
    let tail = items
        .len()
        .checked_sub(4)
        .map(|start| items[start..].to_vec());
    assert_eq!(
        tail,
        Some(vec![
            "---".to_owned(),
            item("Larger Text", &LargerText),
            item("Smaller Text", &SmallerText),
            item("Actual Size", &ActualTextSize),
        ]),
        "{items:?}"
    );
}

#[gpui_kit::test]
fn the_keys_work_on_the_start_page(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (tab_host, _, _) = recording_engine();
    let (shells, _) = offline_shells(home.path(), |_: &Path| Vec::new());
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.path().to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home.path()),
        },
    );
    // Active, as the app's window is.
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    frame(cx, window);
    let state = root.read_with(cx, |root, cx| root.shell().read(cx).state().clone());
    let scale =
        |cx: &mut TestAppContext| state.read_with(cx, |state, _| state.theme_state().text_scale);
    let press = |cx: &mut TestAppContext, key: &str| {
        with_window(cx, window, |window, cx| window.press(key, cx));
        frame(cx, window);
    };
    let available = |cx: &mut TestAppContext, action: &dyn gpui_kit::Action| {
        with_window(cx, window, |window, cx| {
            window.is_action_available(action, cx)
        })
    };
    // In the shell a press is one step, not one there and one at the root.
    assert!(
        available(cx, &ToggleAgentsPane),
        "the focus is in the shell"
    );
    press(cx, LARGER_UNSHIFTED);
    assert_eq!(scale(cx), 1.05);

    press(cx, SHOW_WORKSPACES);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    assert!(
        !available(cx, &ToggleAgentsPane),
        "the focus is on the page, out of the shell"
    );
    press(cx, LARGER_UNSHIFTED);
    assert_eq!(scale(cx), 1.1);
    press(cx, SMALLER);
    assert_eq!(scale(cx), 1.05);
    press(cx, ACTUAL_SIZE);
    assert_eq!(scale(cx), 1.0);
    for action in [
        &LargerText as &dyn gpui_kit::Action,
        &SmallerText,
        &ActualTextSize,
    ] {
        assert!(available(cx, action), "the menu's {} is on", action.name());
    }
    assert!(
        root.read_with(cx, |root, _| root.page_shown()),
        "still on the page"
    );
}
