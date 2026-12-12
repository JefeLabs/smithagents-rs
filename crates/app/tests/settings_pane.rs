//! Headless checks of the Settings view in the right dock: Appearance (live
//! theme, text size, font and side pane text changes, saved to
//! `app-settings.json`) and
//! Source repositories (the list and the add flow). Commands go to a fake and
//! the OS appearance is a fake, so no daemon runs and the test flips "dark
//! mode" itself.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::hosts::ready_host;
use common::ui::{
    dark_native, only, open_shell_options, painted_at, presets, quad_at, theme_state,
    todays_surface, token_background, FakeAppearance,
};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, Background, Bounds, Entity, Hsla, Keystroke, Pixels, Point, Quad,
    Role, TestAppContext, WindowHandle,
};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::link::{AgentCommands, LinkError};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::settings::AppSettingsStore;
use smithagents_app::shell::{Shell, ShellOptions, LEFT_PANE_ID, SETTINGS_PANEL};
use smithagents_app::shell_state::{ShellEvent, ShellState};
use smithagents_app::theme_adapter::{part_color, region_colors, srgb_to_hsla, Region};
use smithagents_app::view_models::{
    SettingsSection, StatusKind, ABSOLUTE_PATH_TEXT, CLONE_UNSUPPORTED_TEXT, DAEMON_SILENT_TEXT,
    NO_REPOS_TEXT,
};
use smithagents_app::views::agents::NEW_AGENT_ID;
use smithagents_app::views::rail::{RailEntry, RAIL_ID};
use smithagents_app::views::settings::REPO_PATH_LABEL_ID;
use smithagents_app::views::settings::{
    picture_half_id, picture_part_id, repo_host_id, repo_row_id, repo_source_control_id,
    repo_switch_error_id, repo_switch_id, section_header_id, section_id, theme_card_id,
    PicturePart, ADD_CHOICES_ID, ADD_CHOICES_LABEL, ADD_REPO_ID, BROWSE_REPO_ID, FONT_LABEL,
    FONT_OPTIONS_ID, REPOS_EMPTY_ID, REPO_LIST_ID, REPO_PATH_ERROR_ID, REPO_PATH_INPUT_ID,
    REPO_PATH_LABEL, SETTINGS_SCROLL_ID, SIDE_PANE_TEXT_ID, SIDE_PANE_TEXT_LABEL, SYSTEM_LINE,
    TEXT_SIZE_CAPTION_ID, TEXT_SIZE_ID, TEXT_SIZE_LABEL, TEXT_SIZE_VALUE_ID, THEME_LABEL,
    THEME_OPTIONS_ID, THEME_SYSTEM_LINE_ID, TURN_OFF_CANCEL_ID, TURN_OFF_CONFIRM_ID,
    TURN_OFF_DESCRIPTION_ID, TURN_OFF_TITLE_ID,
};
use smithagents_client::ClientError;
use smithagents_core::agent::{
    AddSourceControl, Agent, DeliverAnswer, Isolation, Repo, SourceControl,
};
use smithagents_core::daemon::HostInfo;
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_theme::native::NativeTheme;
use smithagents_theme::regions::{soften, Part, RegionColors};
use smithagents_theme::state::{AppearanceSettings, SidePaneText, ThemeChoice};
use smithagents_theme::tokens::{Appearance, ThemeSet};

/// Commands that record each add. An add answers with the next queued
/// result, or waits until the test answers it (or forever).
#[derive(Default)]
struct FakeRepos {
    adds: RefCell<Vec<PathBuf>>,
    /// The source control each add asked for.
    choices: RefCell<Vec<AddSourceControl>>,
    results: RefCell<VecDeque<Result<Repo, LinkError>>>,
    pending: RefCell<Vec<oneshot::Sender<Result<Repo, LinkError>>>>,
    /// Each switch of source control: the repository, and on or off. A
    /// switch waits until the test answers it.
    switches: RefCell<Vec<(RepoId, bool)>>,
    switch_pending: RefCell<Vec<oneshot::Sender<Result<Repo, LinkError>>>>,
}

impl FakeRepos {
    fn answer(&self, result: Result<Repo, LinkError>) {
        let sender = self.pending.borrow_mut().remove(0);
        let _ = sender.send(result);
    }

    fn answer_switch(&self, result: Result<Repo, LinkError>) {
        let sender = self.switch_pending.borrow_mut().remove(0);
        let _ = sender.send(result);
    }
}

impl AgentCommands for FakeRepos {
    fn create_agent(
        &self,
        _: RepoId,
        _: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        panic!("the settings pane created an agent")
    }

    fn close_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        panic!("the settings pane closed an agent")
    }

    fn close_agent_discarding(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        panic!("the settings pane never delivers or discards")
    }

    fn deliver_agent(
        &self,
        _: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        panic!("the settings pane never delivers or discards")
    }

    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        self.adds.borrow_mut().push(path.to_owned());
        self.choices.borrow_mut().push(choice);
        if let Some(result) = self.results.borrow_mut().pop_front() {
            return async move { result }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push(tx);
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }

    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        self.switches.borrow_mut().push((id, on));
        let (tx, rx) = oneshot::channel();
        self.switch_pending.borrow_mut().push(tx);
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }
}

fn repo(path: &str) -> Repo {
    let at: DateTime<Utc> = "2026-11-20T09:00:00Z".parse().unwrap();
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: at,
    }
}

/// A connected model with these repositories.
fn connected(repos: Vec<Repo>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos,
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// What a test opens the shell with.
struct Setup {
    /// The repositories of the connected model each open starts with.
    repos: Vec<Repo>,
    home: Option<PathBuf>,
    system: Rc<FakeAppearance>,
    commands: Rc<FakeRepos>,
    command_timeout: Option<Duration>,
    /// The window's size; by default tall enough for every section, Limits,
    /// the last and tallest, included.
    size: (f32, f32),
    /// The open Workspace, named `build box`, has its runtime on another
    /// machine.
    remote: bool,
}

impl Setup {
    fn new() -> Self {
        Self {
            repos: vec![],
            home: None,
            system: FakeAppearance::new(Appearance::Dark),
            commands: Rc::new(FakeRepos::default()),
            command_timeout: None,
            size: (1200., 2600.),
            remote: false,
        }
    }

    fn home(mut self, home: &Path) -> Self {
        self.home = Some(home.to_owned());
        self
    }

    /// Opens the shell and draws a frame.
    fn open(
        &self,
        cx: &mut TestAppContext,
    ) -> (WindowHandle<Root>, Entity<Shell>, Entity<ShellState>) {
        let (window, shell) = open_shell_options(
            cx,
            ShellOptions {
                model: connected(self.repos.clone()),
                settings: self.home.as_deref().map(AppSettingsStore::new),
                app_state: self.home.as_deref().map(AppStateStore::new),
                system_appearance: Some(self.system.clone()),
                commands: Some(self.commands.clone()),
                command_timeout: self.command_timeout,
                workspace_is_remote: self.remote,
                runtime_name: self.remote.then(|| "build box".to_owned()),
                ..Default::default()
            },
            self.size,
        );
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        frame(cx, window);
        (window, shell, state)
    }
}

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

/// Clicks the radio labeled `label` in the radio group `group`.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, group: &'static str, label: &str) {
    with_window(cx, window, |window, cx| {
        let target = window.within(group).find_by_label(label);
        window
            .within(group)
            .click(target.path().last().unwrap().clone(), cx);
    });
    frame(cx, window);
}

fn checked(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) -> bool {
    with_window(cx, window, |window, _| {
        window.within(group).find_by_label(label).checked() == Some(true)
    })
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn near_bottom_left(bounds: Bounds<Pixels>, inset: f32) -> Point<Pixels> {
    point(
        bounds.origin.x + px(inset),
        bounds.origin.y + bounds.size.height - px(inset),
    )
}

/// The painted surfaces of the left pane, the rail and the right pane.
fn painted(cx: &mut TestAppContext, window: WindowHandle<Root>) -> [Background; 3] {
    with_window(cx, window, |window, cx| {
        window.render_frame(cx);
        let left = window.find(LEFT_PANE_ID).bounds();
        let rail = window.find(RAIL_ID).bounds();
        let right = window.find(SETTINGS_PANEL).bounds();
        [
            painted_at(window, near_bottom_left(left, 20.)),
            painted_at(window, near_bottom_left(rail, 10.)),
            painted_at(window, near_bottom_left(right, 20.)),
        ]
    })
}

/// What the three regions paint in `native`.
fn expected(native: &NativeTheme) -> [Background; 3] {
    [Region::LeftPane, Region::Rail, Region::RightPane].map(|region| todays_surface(native, region))
}

fn light_native() -> NativeTheme {
    ThemeSet::embedded()
        .native(&theme_state(Appearance::Light).theme)
        .unwrap()
        .unwrap()
}

fn theme(cx: &mut TestAppContext, state: &Entity<ShellState>) -> String {
    state.read_with(cx, |state, _| state.theme_state().theme.clone())
}

fn saved(home: &Path) -> AppearanceSettings {
    AppSettingsStore::new(home).load()
}

/// Counts `ShellEvent::ThemeChanged`.
fn count_theme_changes(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
) -> (Rc<Cell<usize>>, gpui_kit::Subscription) {
    let count = Rc::new(Cell::new(0));
    let seen = count.clone();
    let subscription = cx.update(|cx| {
        cx.subscribe(state, move |_, event: &ShellEvent, _| {
            if *event == ShellEvent::ThemeChanged {
                seen.set(seen.get() + 1);
            }
        })
    });
    (count, subscription)
}

// ---- The pane --------------------------------------------------------------

#[gpui_kit::test]
fn the_pane_paints_card_and_shows_both_sections_expanded_with_labeled_controls(
    cx: &mut TestAppContext,
) {
    let (window, _, _) = Setup::new().open(cx);
    assert_eq!(painted(cx, window)[2], expected(&dark_native())[2], "card");
    with_window(cx, window, |window, _| {
        for section in SettingsSection::ALL {
            let group = window.find(section_id(section));
            assert_eq!(group.role(), Some(Role::Group));
            assert_eq!(group.label(), Some(section.title()));
            let header = window.find(section_header_id(section));
            assert_eq!(header.expanded(), Some(true), "{section:?} starts expanded");
            assert_eq!(header.label(), Some(section.title()));
        }
        for label in [THEME_LABEL, TEXT_SIZE_LABEL, FONT_LABEL, REPO_PATH_LABEL] {
            assert!(window.try_find_by_label(label).is_some(), "{label}");
        }
        for (group, label, count) in [
            (THEME_OPTIONS_ID, THEME_LABEL, 3),
            (TEXT_SIZE_ID, TEXT_SIZE_LABEL, 4),
            (FONT_OPTIONS_ID, FONT_LABEL, 2),
        ] {
            let radio_group = window.find(group);
            assert_eq!(radio_group.role(), Some(Role::RadioGroup));
            assert_eq!(radio_group.label(), Some(label));
            let radios = window.within(group).find_all_by_role(Role::RadioButton);
            assert_eq!(radios.len(), count, "{label}");
        }
        assert_eq!(window.find(TEXT_SIZE_VALUE_ID).value(), Some("100%"));
        // The order of the sections.
        let appearance = window
            .find(section_id(SettingsSection::Appearance))
            .bounds();
        let repositories = window
            .find(section_id(SettingsSection::Repositories))
            .bounds();
        assert!(appearance.origin.y < repositories.origin.y);
    });
    assert!(checked(cx, window, THEME_OPTIONS_ID, "System"));
    assert!(checked(cx, window, FONT_OPTIONS_ID, "System"));
}

// ---- Appearance ------------------------------------------------------------

#[gpui_kit::test]
fn choosing_the_light_theme_repaints_the_native_panes_and_saves_the_choice(
    cx: &mut TestAppContext,
) {
    let home = tempfile::tempdir().unwrap();
    let (window, _, state) = Setup::new().home(home.path()).open(cx);
    let dark = painted(cx, window);
    assert_eq!(dark, expected(&dark_native()));
    let (changes, _subscription) = count_theme_changes(cx, &state);

    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    assert_eq!(theme(cx, &state), "smith-light");
    assert_eq!(changes.get(), 1, "the theme applies once");
    let light = painted(cx, window);
    assert_eq!(
        light,
        expected(&light_native()),
        "left pane, rail, right pane"
    );
    assert_ne!(light[0], dark[0]);
    assert_ne!(light[1], dark[1]);
    // gpui-component's own theme switched too (its controls paint from it).
    let framework_background = cx.update(|cx| cx.theme().background);
    assert_eq!(
        Background::from(framework_background),
        token_background(&light_native(), "background")
    );
    assert!(checked(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert!(!checked(cx, window, THEME_OPTIONS_ID, "System"));

    assert_eq!(
        saved(home.path()).theme,
        ThemeChoice::Id("smith-light".into())
    );
    let text = std::fs::read_to_string(home.path().join("app-settings.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["theme"], "smith-light");

    // From System, the arrow chooses Smith Light, the card in effect:
    // nothing applies and nothing is saved.
    let file = home.path().join("app-settings.json");
    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("the settings file: {e}"));
    focus_radio(cx, window, THEME_OPTIONS_ID, "Smith Light");
    press(cx, window, "shift-tab");
    assert!(radio_focused(cx, window, THEME_OPTIONS_ID, "System"));
    press(cx, window, "right");
    assert!(radio_focused(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert!(checked(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert!(!file.exists(), "nothing saved");
    assert_eq!(changes.get(), 1, "nothing applied");
}

#[gpui_kit::test]
fn system_follows_the_os_appearance_live_and_an_explicit_theme_does_not(cx: &mut TestAppContext) {
    let setup = Setup {
        system: FakeAppearance::new(Appearance::Light),
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    assert_eq!(
        theme(cx, &state),
        "smith-light",
        "System starts from the OS"
    );
    assert_eq!(painted(cx, window), expected(&light_native()));

    cx.update(|cx| setup.system.set(Appearance::Dark, cx));
    frame(cx, window);
    assert_eq!(theme(cx, &state), "smith-dark", "flipped with the OS");
    assert_eq!(painted(cx, window), expected(&dark_native()));
    assert!(checked(cx, window, THEME_OPTIONS_ID, "System"));

    // An explicit choice stays put when the OS flips.
    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    cx.update(|cx| setup.system.set(Appearance::Dark, cx));
    cx.update(|cx| setup.system.set(Appearance::Light, cx));
    cx.update(|cx| setup.system.set(Appearance::Dark, cx));
    frame(cx, window);
    assert_eq!(theme(cx, &state), "smith-light");
    assert_eq!(painted(cx, window), expected(&light_native()));
    // Back to System: the OS (dark now) decides again.
    choose(cx, window, THEME_OPTIONS_ID, "System");
    assert_eq!(theme(cx, &state), "smith-dark");
}

#[gpui_kit::test]
fn the_os_listener_goes_away_with_the_window(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, _) = setup.open(cx);
    assert_eq!(setup.system.listener_count(), 1);
    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(setup.system.listener_count(), 0);
}

/// The text size shown on the caption's line, above the presets.
fn shown_size(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    with_window(cx, window, |window, _| {
        window.find(TEXT_SIZE_VALUE_ID).value().map(str::to_owned)
    })
}

/// Sets the text size through the settings, as the keys do.
fn set_text_scale(cx: &mut TestAppContext, state: &Entity<ShellState>, text_scale: f64) {
    state.update(cx, |state, cx| {
        let settings = AppearanceSettings {
            text_scale,
            ..state.appearance_settings().clone()
        };
        state.set_appearance(settings, cx)
    });
}

#[gpui_kit::test]
fn the_text_size_presets_set_the_size_and_show_it(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (window, _, state) = Setup::new().home(home.path()).open(cx);
    let scale = |cx: &mut TestAppContext| state.read_with(cx, |s, _| s.theme_state().text_scale);
    with_window(cx, window, |window, _| {
        let group = window.find(TEXT_SIZE_ID);
        assert_eq!(group.role(), Some(Role::RadioGroup));
        assert_eq!(group.label(), Some(TEXT_SIZE_LABEL));
        assert!(window.try_find("text-size-up").is_none(), "no stepper");
        assert!(window.try_find("text-size-down").is_none(), "no stepper");
    });
    assert_eq!(presets(cx, window), only(Some("Default")));
    assert_eq!(shown_size(cx, window).as_deref(), Some("100%"));

    choose(cx, window, TEXT_SIZE_ID, "Large");
    assert_eq!(scale(cx), 1.15);
    assert_eq!(saved(home.path()).text_scale, 1.15);
    assert_eq!(shown_size(cx, window).as_deref(), Some("115%"));
    assert_eq!(presets(cx, window), only(Some("Large")));
    // gpui-component's base size follows the scale.
    let font_size = cx.update(|cx| f32::from(cx.theme().font_size));
    assert!((font_size - 16.0 * 1.15).abs() < 0.01, "{font_size}");

    choose(cx, window, TEXT_SIZE_ID, "Small");
    assert_eq!(scale(cx), 0.9);
    assert_eq!(saved(home.path()).text_scale, 0.9);
    assert_eq!(shown_size(cx, window).as_deref(), Some("90%"));
    assert_eq!(presets(cx, window), only(Some("Small")));
}

#[gpui_kit::test]
fn the_preset_in_effect_is_outlined_in_the_accent(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    let accent = state.read_with(cx, |s, _| {
        s.native_theme()
            .and_then(|native| native.regions.get(Part::Accent))
    });
    let Some(accent) = accent.map(srgb_to_hsla) else {
        panic!("the applied theme has an Accent");
    };
    assert_eq!(presets(cx, window), only(Some("Default")));
    let edge = |window: &mut gpui_kit::Window, label: &str| {
        let bounds = window.within(TEXT_SIZE_ID).find_by_label(label).bounds();
        quad_inside(window, bounds, OUTLINE_INSET)
    };
    with_window(cx, window, |window, _| {
        let chosen = edge(window, "Default");
        assert_eq!(chosen.border_color, accent, "the preset in effect");
        assert!(chosen.border_widths.left.0 > 0.0, "an outline");
        for other in ["Small", "Large", "Larger"] {
            assert_ne!(edge(window, other).border_color, accent, "{other}");
        }
    });

    // Between two presets none is checked, and the size shows.
    set_text_scale(cx, &state, 1.05);
    frame(cx, window);
    assert_eq!(presets(cx, window), only(None));
    assert_eq!(shown_size(cx, window).as_deref(), Some("105%"));
}

/// How far inside a chosen control's left edge its focus ring is sampled.
const RING_INSET: f32 = 0.5;
/// How far inside a chosen control's left edge its outline is sampled, past
/// the ring.
const OUTLINE_INSET: f32 = 2.;

/// The topmost quad `inset` px inside the left edge of `bounds`, at its mid
/// height.
fn quad_inside(window: &gpui_kit::Window, bounds: Bounds<Pixels>, inset: f32) -> Quad {
    quad_at(window, point(bounds.left() + px(inset), bounds.center().y))
}

/// Whether `quad` paints `color`, as its fill or as its border.
fn paints(quad: &Quad, color: Hsla) -> bool {
    quad.background == Background::from(color)
        || (quad.border_color == color && quad.border_widths.left.0 > 0.0)
}

/// The applied theme's Accent and focus ring.
fn accent_and_ring(cx: &mut TestAppContext, state: &Entity<ShellState>) -> (Hsla, Hsla) {
    let native = applied(cx, state);
    let (Some(accent), Some(ring)) = (
        native.regions.get(Part::Accent),
        native.colors.get("ring").copied(),
    ) else {
        panic!("the applied theme has an Accent and a focus ring");
    };
    (srgb_to_hsla(accent), srgb_to_hsla(ring))
}

/// In the segments of `group`, from `first` (in effect) the Right arrow
/// chooses `second`; the keyboard focus ring then moves between the two
/// and never hides the chosen segment's outline.
fn assert_focus_keeps_the_chosen_outline(
    cx: &mut TestAppContext,
    group: &'static str,
    (first, second): (&str, &str),
) {
    let (window, _, state) = Setup::new().open(cx);
    let (accent, ring) = accent_and_ring(cx, &state);
    // What a segment paints where its focus ring and its outline are.
    let edges = |cx: &mut TestAppContext, label: &str| {
        with_window(cx, window, |window, _| {
            let bounds = window.within(group).find_by_label(label).bounds();
            (
                quad_inside(window, bounds, RING_INSET),
                quad_inside(window, bounds, OUTLINE_INSET),
            )
        })
    };
    // An arrow chooses the second and gives it the keyboard focus.
    focus_radio(cx, window, group, first);
    press(cx, window, "right");
    assert!(checked(cx, window, group, second));
    assert!(radio_focused(cx, window, group, second));
    let (focus, outline) = edges(cx, second);
    assert!(paints(&focus, ring), "the focus ring shows: {focus:?}");
    assert_eq!(outline.border_color, accent, "the chosen outline stays");

    // Shift-Tab moves the ring to the first; the outline stays.
    press(cx, window, "shift-tab");
    assert!(radio_focused(cx, window, group, first));
    let (focus, outline) = edges(cx, first);
    assert!(paints(&focus, ring), "{first}'s focus ring: {focus:?}");
    assert_ne!(outline.border_color, accent, "{first} is not chosen");
    let (focus, outline) = edges(cx, second);
    assert!(!paints(&focus, ring), "no ring on {second}: {focus:?}");
    assert_eq!(outline.border_color, accent, "{second} stays outlined");

    // Tab back onto the chosen segment: both show.
    press(cx, window, "tab");
    assert!(radio_focused(cx, window, group, second));
    let (focus, outline) = edges(cx, second);
    assert!(paints(&focus, ring), "the ring again: {focus:?}");
    assert_eq!(outline.border_color, accent, "and the outline");
}

#[gpui_kit::test]
fn keyboard_focus_keeps_the_chosen_presets_outline(cx: &mut TestAppContext) {
    assert_focus_keeps_the_chosen_outline(cx, TEXT_SIZE_ID, ("Default", "Large"));
}

#[gpui_kit::test]
fn keyboard_focus_keeps_the_chosen_side_pane_levels_outline(cx: &mut TestAppContext) {
    assert_focus_keeps_the_chosen_outline(cx, SIDE_PANE_TEXT_ID, ("Same as main", "Soft"));
}

#[gpui_kit::test]
fn the_size_sits_on_the_captions_line_over_one_row_of_presets(cx: &mut TestAppContext) {
    let (window, _, _) = Setup::new().open(cx);
    with_window(cx, window, |window, _| {
        let value = window.find(TEXT_SIZE_VALUE_ID).bounds();
        let caption = window.find(TEXT_SIZE_CAPTION_ID).bounds();
        assert!(
            value.top() < caption.bottom() && caption.top() < value.bottom(),
            "the size shares the caption's line: {value:?} and {caption:?}"
        );
        let presets: Vec<Bounds<Pixels>> = window
            .within(TEXT_SIZE_ID)
            .find_all_by_role(Role::RadioButton)
            .into_iter()
            .map(|preset| preset.bounds())
            .collect();
        let [first, .., last] = presets.as_slice() else {
            panic!("four presets: {presets:?}");
        };
        assert!(
            presets.iter().all(|preset| preset.top() == first.top()),
            "the presets keep one row in the right dock: {presets:?}"
        );
        assert!(
            value.bottom() <= first.top(),
            "the size is on the caption's line, above the presets: {value:?}"
        );
        assert!(
            value.right() >= last.right(),
            "at the line's end: {value:?}"
        );
    });
}

#[gpui_kit::test]
fn the_appearance_groups_wrap_cleanly_in_the_dock(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    for scale in [1.0, 1.5] {
        set_text_scale(cx, &state, scale);
        frame(cx, window);
        with_window(cx, window, |window, _| {
            let pane = window.find(SETTINGS_PANEL).bounds();
            for (group, count) in [
                (TEXT_SIZE_ID, 4),
                (SIDE_PANE_TEXT_ID, 4),
                (THEME_OPTIONS_ID, 3),
            ] {
                let items: Vec<Bounds<Pixels>> = window
                    .within(group)
                    .find_all_by_role(Role::RadioButton)
                    .into_iter()
                    .map(|item| item.bounds())
                    .collect();
                assert_eq!(items.len(), count, "{group} at {scale}");
                assert_wrapped_cleanly(&items, pane, &format!("{group} at {scale}"));
            }
            // The presets keep one row at 100%, and two at most beyond it.
            let presets: Vec<Bounds<Pixels>> = window
                .within(TEXT_SIZE_ID)
                .find_all_by_role(Role::RadioButton)
                .into_iter()
                .map(|preset| preset.bounds())
                .collect();
            let mut rows: Vec<Pixels> = presets.iter().map(|preset| preset.top()).collect();
            rows.dedup();
            let most = if scale == 1.0 { 1 } else { 2 };
            assert!(rows.len() <= most, "presets at {scale}: {presets:?}");
        });
    }
}

/// No two of `items` overlap, and each lies inside `pane`.
fn assert_wrapped_cleanly(items: &[Bounds<Pixels>], pane: Bounds<Pixels>, what: &str) {
    for (ix, item) in items.iter().enumerate() {
        let inside = item.left() >= pane.left()
            && item.right() <= pane.right()
            && item.top() >= pane.top()
            && item.bottom() <= pane.bottom();
        assert!(inside, "{what}: {item:?} inside the pane {pane:?}");
        for other in &items[ix + 1..] {
            assert!(
                !item.intersects(other),
                "{what}: {item:?} overlaps {other:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn choosing_the_preset_in_effect_saves_nothing(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let store = AppSettingsStore::new(home.path());
    store.save(&AppearanceSettings::default()).unwrap();
    let (window, _, state) = Setup::new().home(home.path()).open(cx);
    assert_eq!(presets(cx, window), only(Some("Default")));
    std::fs::remove_file(store.path()).unwrap();
    let file = store.path().to_owned();
    let (changes, _subscription) = count_theme_changes(cx, &state);

    // From Small, the arrow chooses Default, the preset in effect.
    focus_radio(cx, window, TEXT_SIZE_ID, "Default");
    press(cx, window, "shift-tab");
    assert!(radio_focused(cx, window, TEXT_SIZE_ID, "Small"));
    press(cx, window, "right");
    assert!(radio_focused(cx, window, TEXT_SIZE_ID, "Default"));
    assert!(!file.exists(), "nothing saved");
    assert_eq!(changes.get(), 0);
    assert_eq!(presets(cx, window), only(Some("Default")));
    // Asked directly, the size in effect is no change.
    let appearance = state.read_with(cx, |s, _| s.services().appearance.clone());
    let chosen = appearance.update(cx, |appearance, cx| appearance.choose_text_scale(1.0, cx));
    assert_eq!(chosen, None);
    frame(cx, window);
    assert!(!file.exists(), "nothing saved");
    assert_eq!(changes.get(), 0);
    assert_eq!(presets(cx, window), only(Some("Default")));
}

#[gpui_kit::test]
fn choosing_a_font_changes_the_theme_state_and_the_saved_settings(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (window, _, state) = Setup::new().home(home.path()).open(cx);
    choose(cx, window, FONT_OPTIONS_ID, "Monospace");
    assert_eq!(
        state.read_with(cx, |s, _| s.theme_state().font.clone()),
        "mono"
    );
    assert_eq!(saved(home.path()).font, "mono");
    let family = cx.update(|cx| cx.theme().font_family.to_string());
    assert_eq!(family, "Menlo", "gpui-component paints with the font");
    assert!(checked(cx, window, FONT_OPTIONS_ID, "Monospace"));
    assert!(!checked(cx, window, FONT_OPTIONS_ID, "System"));
}

#[gpui_kit::test]
fn reopening_with_the_same_home_restores_every_choice(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    // Tall enough that, at the larger monospace text, where the theme cards
    // take two rows, the pane still has empty card below its sections where
    // `painted` looks.
    let setup = Setup {
        size: (1200., 2800.),
        ..Setup::new().home(home.path())
    };
    let (window, _, state) = setup.open(cx);
    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    choose(cx, window, FONT_OPTIONS_ID, "Monospace");
    choose(cx, window, TEXT_SIZE_ID, "Large");
    let before = state.read_with(cx, |s, _| s.theme_state().clone());

    let (reopened, _, reopened_state) = setup.open(cx);
    assert_eq!(
        reopened_state.read_with(cx, |s, _| s.theme_state().clone()),
        before
    );
    assert!(checked(cx, reopened, THEME_OPTIONS_ID, "Smith Light"));
    assert!(checked(cx, reopened, FONT_OPTIONS_ID, "Monospace"));
    assert!(checked(cx, reopened, TEXT_SIZE_ID, "Large"));
    with_window(cx, reopened, |window, _| {
        assert_eq!(window.find(TEXT_SIZE_VALUE_ID).value(), Some("115%"));
    });
    assert_eq!(painted(cx, reopened), expected(&light_native()));
}

#[gpui_kit::test]
fn a_corrupt_settings_file_opens_with_the_defaults(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("app-settings.json"), "{not json").unwrap();
    let (window, _, state) = Setup::new().home(home.path()).open(cx);
    assert_eq!(
        state.read_with(cx, |s, _| s.theme_state().clone()),
        theme_state(Appearance::Dark)
    );
    assert_eq!(
        state.read_with(cx, |s, _| s.appearance_settings().clone()),
        AppearanceSettings::default()
    );
    assert!(checked(cx, window, THEME_OPTIONS_ID, "System"));
    assert_eq!(painted(cx, window), expected(&dark_native()));
    // The next change writes a good file over it.
    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    assert_eq!(
        saved(home.path()).theme,
        ThemeChoice::Id("smith-light".into())
    );
}

#[gpui_kit::test]
fn a_failed_save_says_so_and_the_change_still_applies(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // A file where the home directory should be: every write fails.
    let home = dir.path().join("home");
    std::fs::write(&home, "not a directory").unwrap();
    let setup = Setup {
        home: Some(home),
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    assert_eq!(theme(cx, &state), "smith-light");
    assert_eq!(painted(cx, window), expected(&light_native()));
    let status = state.read_with(cx, |s, _| s.status_message()).unwrap();
    assert_eq!(status.kind, StatusKind::Error);
    assert!(
        status.text.starts_with("Could not save settings: "),
        "{}",
        status.text
    );
}

#[gpui_kit::test]
fn the_theme_state_follows_every_change_with_one_notification_each(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, state) = setup.open(cx);
    let (changes, _subscription) = count_theme_changes(cx, &state);

    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    assert_eq!(changes.get(), 1);
    assert_eq!(theme(cx, &state), "smith-light");
    // The chosen theme again: nothing changes.
    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    assert_eq!(changes.get(), 1);

    choose(cx, window, THEME_OPTIONS_ID, "Smith Dark");
    assert_eq!(changes.get(), 2);
    // System resolves to Smith Dark too (the OS is dark): saved, no change.
    choose(cx, window, THEME_OPTIONS_ID, "System");
    assert_eq!(changes.get(), 2);
    assert!(checked(cx, window, THEME_OPTIONS_ID, "System"));

    choose(cx, window, TEXT_SIZE_ID, "Large");
    assert_eq!(changes.get(), 3);
    choose(cx, window, FONT_OPTIONS_ID, "Monospace");
    assert_eq!(changes.get(), 4);
    cx.update(|cx| setup.system.set(Appearance::Light, cx));
    cx.run_until_parked();
    assert_eq!(changes.get(), 5, "an OS flip under System");
    let latest = state.read_with(cx, |s, _| s.theme_state().clone());
    assert_eq!(latest.theme, "smith-light");
    assert_eq!(latest.text_scale, 1.15);
    assert_eq!(latest.font, "mono");
    assert_eq!(latest.appearance, Appearance::Light);
}

/// The native theme the views paint with now.
fn applied(cx: &mut TestAppContext, state: &Entity<ShellState>) -> NativeTheme {
    let native = state.read_with(cx, |state, _| state.native_theme().cloned());
    let Some(native) = native else {
        panic!("a theme is applied");
    };
    native
}

/// The `(surface, text)` `region` paints with in `native`.
fn region_of(native: &NativeTheme, region: Region) -> (Hsla, Hsla) {
    let Some(colors) = region_colors(native, region) else {
        panic!("{region:?} has its colors");
    };
    colors
}

/// The `(card, card-foreground)` tokens of `native`, the Settings pane's.
fn card_of(native: &NativeTheme) -> (Hsla, Hsla) {
    let token = |name: &str| {
        let Some(color) = native.colors.get(name) else {
            panic!("the theme has {name}");
        };
        srgb_to_hsla(*color)
    };
    (token("card"), token("card-foreground"))
}

/// The radio group of the side pane text: its role, its name and its radios'
/// names, or `None` while it is not drawn.
fn side_pane_text_group(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
) -> Option<(Option<Role>, Option<String>, Vec<String>)> {
    with_window(cx, window, |window, _| {
        let group = window.try_find(SIDE_PANE_TEXT_ID)?;
        let radios = window
            .within(SIDE_PANE_TEXT_ID)
            .find_all_by_role(Role::RadioButton)
            .iter()
            .filter_map(|radio| radio.label().map(str::to_owned))
            .collect();
        Some((group.role(), group.label().map(str::to_owned), radios))
    })
}

#[gpui_kit::test]
fn side_pane_text_quiets_the_side_panes_and_never_settings(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (window, _, state) = Setup::new().home(home.path()).open(cx);
    assert_eq!(
        side_pane_text_group(cx, window),
        Some((
            Some(Role::RadioGroup),
            Some(SIDE_PANE_TEXT_LABEL.to_owned()),
            ["Same as main", "Soft", "Muted", "Faint"]
                .map(str::to_owned)
                .to_vec(),
        ))
    );
    assert!(checked(cx, window, SIDE_PANE_TEXT_ID, "Same as main"));
    let before = state.read_with(cx, |s, _| s.theme_state().clone());
    let (changes, _subscription) = count_theme_changes(cx, &state);

    choose(cx, window, SIDE_PANE_TEXT_ID, "Faint");
    assert!(checked(cx, window, SIDE_PANE_TEXT_ID, "Faint"));
    let dark = dark_native();
    let Some((card, card_text)) = dark
        .colors
        .get("card")
        .zip(dark.colors.get("card-foreground"))
    else {
        panic!("the dark theme has card and card-foreground");
    };
    let quiet_text = srgb_to_hsla(soften(*card_text, *card, &[(*card, 4.5)]));
    let Some(quiet_muted) = dark
        .regions
        .with_side_pane_text(SidePaneText::Faint)
        .get(Part::SidebarMutedText)
    else {
        panic!("the dark theme has Muted text");
    };
    let now = applied(cx, &state);
    assert_eq!(
        region_of(&now, Region::LeftPane).1,
        quiet_text,
        "the left pane's text"
    );
    assert_eq!(
        region_of(&now, Region::RightPane).1,
        quiet_text,
        "the right pane's text"
    );
    assert_eq!(
        part_color(&now, Part::SidebarMutedText),
        Some(srgb_to_hsla(quiet_muted))
    );
    assert_ne!(
        part_color(&now, Part::SidebarMutedText),
        part_color(&dark, Part::SidebarMutedText),
        "Muted text quieted too"
    );
    assert_eq!(
        region_of(&now, Region::Settings),
        card_of(&dark),
        "Settings"
    );
    for region in [
        Region::Center,
        Region::TitleBar,
        Region::Rail,
        Region::TabStrip,
        Region::BottomBar,
    ] {
        assert_eq!(
            region_of(&now, region),
            region_of(&dark, region),
            "{region:?}"
        );
    }
    assert_eq!(state.read_with(cx, |s, _| s.theme_state().clone()), before);
    let text = std::fs::read_to_string(home.path().join("app-settings.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["side_pane_text"], "faint");
    assert_eq!(changes.get(), 1, "one theme change");
    // The level in effect again, through the shell state: nothing changes.
    let file = home.path().join("app-settings.json");
    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("the settings file: {e}"));
    state.update(cx, |state, cx| {
        let same = state.appearance_settings().clone();
        state.set_appearance(same, cx)
    });
    frame(cx, window);
    assert_eq!(changes.get(), 1, "Faint again changes nothing");
    assert!(!file.exists(), "and saves nothing");
    // A new level through the shell state: one change.
    state.update(cx, |state, cx| {
        let settings = AppearanceSettings {
            side_pane_text: SidePaneText::Soft,
            ..state.appearance_settings().clone()
        };
        state.set_appearance(settings, cx)
    });
    frame(cx, window);
    assert_eq!(changes.get(), 2, "one more through the shell state");
    assert!(checked(cx, window, SIDE_PANE_TEXT_ID, "Soft"));
}

#[gpui_kit::test]
fn side_pane_text_holds_across_themes_os_flips_and_restarts(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let setup = Setup::new().home(home.path());
    let (window, _, state) = setup.open(cx);
    choose(cx, window, SIDE_PANE_TEXT_ID, "Faint");
    let faint = |native: NativeTheme| native.with_side_pane_text(SidePaneText::Faint);

    // The OS turns light under System.
    cx.update(|cx| setup.system.set(Appearance::Light, cx));
    frame(cx, window);
    assert_eq!(theme(cx, &state), "smith-light");
    let light = faint(light_native());
    let now = applied(cx, &state);
    assert_eq!(
        part_color(&now, Part::SidebarText),
        part_color(&light, Part::SidebarText),
        "the light theme's Faint text"
    );
    assert_ne!(
        part_color(&now, Part::SidebarText),
        part_color(&light_native(), Part::SidebarText)
    );
    assert_eq!(region_of(&now, Region::Settings), card_of(&light_native()));
    assert_eq!(now, light);

    choose(cx, window, THEME_OPTIONS_ID, "Smith Dark");
    assert_eq!(applied(cx, &state), faint(dark_native()), "the dark Faint");

    let (reopened, _, reopened_state) = setup.open(cx);
    assert!(checked(cx, reopened, SIDE_PANE_TEXT_ID, "Faint"));
    assert_eq!(
        applied(cx, &reopened_state),
        faint(dark_native()),
        "reopened"
    );
}

// ---- The theme gallery -------------------------------------------------------

/// The names of the gallery's cards, in reading order.
fn card_names(window: &mut gpui_kit::Window) -> Vec<String> {
    window
        .within(THEME_OPTIONS_ID)
        .find_all_by_role(Role::RadioButton)
        .iter()
        .map(|card| card.label().unwrap_or_default().to_owned())
        .collect()
}

/// The element id of the gallery's card named `name`.
fn theme_card(window: &mut gpui_kit::Window, name: &str) -> gpui_kit::ElementId {
    let card = window.within(THEME_OPTIONS_ID).find_by_label(name);
    let Some(id) = card.path().last().cloned() else {
        panic!("the card {name} has an id");
    };
    id
}

/// The colour of the window's part `part` pictures, as a fill.
fn fill_of(regions: &RegionColors, part: PicturePart) -> Background {
    let Some(color) = regions.get(part.part()) else {
        panic!("the theme has a colour for {part:?}");
    };
    srgb_to_hsla(color).into()
}

/// Of `parts` (a picture's parts and their bounds), those that show inside
/// `clip`, each with what is painted 2 px inside the top-left of where it
/// shows.
fn painted_parts(
    window: &gpui_kit::Window,
    parts: Vec<(PicturePart, Bounds<Pixels>)>,
    clip: Bounds<Pixels>,
) -> Vec<(PicturePart, Background)> {
    parts
        .into_iter()
        .filter_map(|(part, bounds)| {
            let shown = bounds.intersect(&clip);
            (!shown.is_empty()).then(|| {
                let at = shown.origin + point(px(2.), px(2.));
                (part, painted_at(window, at))
            })
        })
        .collect()
}

/// Each part of the picture drawn inside `card` (inside its `half` too, for
/// the System card), with its bounds.
fn picture_parts(
    window: &mut gpui_kit::Window,
    card_id: &gpui_kit::ElementId,
    half: Option<Appearance>,
) -> Vec<(PicturePart, Bounds<Pixels>)> {
    PicturePart::ALL
        .into_iter()
        .filter_map(|part| {
            let id = picture_part_id(part);
            let mut gallery = window.within(THEME_OPTIONS_ID);
            let mut card = gallery.within(card_id.clone());
            let found = match half {
                Some(half) => card.within(picture_half_id(half)).try_find(id),
                None => card.try_find(id),
            };
            found.map(|found| (part, found.bounds()))
        })
        .collect()
}

#[gpui_kit::test]
fn the_gallery_shows_system_and_the_two_themes_with_their_pictures(cx: &mut TestAppContext) {
    let (window, _, _) = Setup::new().open(cx);
    with_window(cx, window, |window, _| {
        let group = window.find(THEME_OPTIONS_ID);
        assert_eq!(group.role(), Some(Role::RadioGroup));
        assert_eq!(group.label(), Some(THEME_LABEL));
        assert_eq!(card_names(window), ["System", "Smith Light", "Smith Dark"]);
        for (ix, name) in ["System", "Smith Light", "Smith Dark"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(theme_card(window, name), theme_card_id(ix), "{name}");
        }
        // System pictures both halves; the others one window each.
        for half in [Appearance::Light, Appearance::Dark] {
            let found = window
                .within(theme_card_id(0))
                .try_find(picture_half_id(half));
            assert!(found.is_some(), "System's {half:?} half");
        }
        for ix in [1, 2] {
            let parts = picture_parts(window, &theme_card_id(ix), None);
            assert_eq!(parts.len(), PicturePart::ALL.len(), "card {ix}");
        }
        let Some(line) = window.try_find(THEME_SYSTEM_LINE_ID) else {
            panic!("the System line shows");
        };
        assert_eq!(line.value(), Some(SYSTEM_LINE));
        assert!(
            line.bounds().top() >= group.bounds().bottom(),
            "under the gallery: {:?}",
            line.bounds()
        );
    });
    assert!(checked(cx, window, THEME_OPTIONS_ID, "System"));
    let expected = if cfg!(target_os = "macos") {
        "System follows macOS between Light and Dark."
    } else {
        "System follows your computer between Light and Dark."
    };
    assert_eq!(SYSTEM_LINE, expected);
}

#[gpui_kit::test]
fn each_picture_paints_its_themes_parts(cx: &mut TestAppContext) {
    // Each part of the picture paints the window's own part, in so many
    // words, so a slip in the mapping the expected colours share fails here.
    assert_eq!(
        PicturePart::ALL.map(PicturePart::part),
        [
            Part::TitleBarBackground,
            Part::SidebarBackground,
            Part::ChatBackground,
            Part::RailBackground,
            Part::Accent,
            Part::MessageBackground,
        ]
    );
    // The window is dark: Smith Light's card is not the applied theme.
    let (window, _, _) = Setup::new().open(cx);
    let (light, dark) = (light_native().regions, dark_native().regions);
    with_window(cx, window, |window, _| {
        for (name, regions) in [("Smith Light", &light), ("Smith Dark", &dark)] {
            let card = theme_card(window, name);
            let clip = window.within(THEME_OPTIONS_ID).find(card.clone()).bounds();
            let parts = picture_parts(window, &card, None);
            let expected: Vec<(PicturePart, Background)> = PicturePart::ALL
                .into_iter()
                .map(|part| (part, fill_of(regions, part)))
                .collect();
            assert_eq!(painted_parts(window, parts, clip), expected, "{name}");
        }
        // System: the light window's left half, then the dark one's right
        // half, each part sampled where it shows in its half.
        let system = theme_card(window, "System");
        for (half, regions, shown) in [
            (
                Appearance::Light,
                &light,
                [
                    PicturePart::TitleBar,
                    PicturePart::SidePane,
                    PicturePart::Chat,
                    PicturePart::Accent,
                ],
            ),
            (
                Appearance::Dark,
                &dark,
                [
                    PicturePart::TitleBar,
                    PicturePart::Chat,
                    PicturePart::Rail,
                    PicturePart::Bubble,
                ],
            ),
        ] {
            let clip = window
                .within(system.clone())
                .find(picture_half_id(half))
                .bounds();
            let parts = picture_parts(window, &system, Some(half));
            let expected: Vec<(PicturePart, Background)> = shown
                .into_iter()
                .map(|part| (part, fill_of(regions, part)))
                .collect();
            assert_eq!(painted_parts(window, parts, clip), expected, "{half:?}");
        }
    });
}

#[gpui_kit::test]
fn the_chosen_card_is_outlined_in_the_accent(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    // What a card paints where its outline is, and the window's scale.
    let outline = |cx: &mut TestAppContext, name: &str| {
        with_window(cx, window, |window, _| {
            let card = window.within(THEME_OPTIONS_ID).find_by_label(name).bounds();
            (
                quad_inside(window, card, OUTLINE_INSET),
                window.scale_factor(),
            )
        })
    };
    let (dark_accent, _) = accent_and_ring(cx, &state);
    let (system, scale) = outline(cx, "System");
    assert_eq!(system.border_color, dark_accent, "the chosen card");
    assert_eq!(system.border_widths.left.0, 2. * scale, "2 px wide");
    for other in ["Smith Light", "Smith Dark"] {
        assert_ne!(outline(cx, other).0.border_color, dark_accent, "{other}");
    }

    choose(cx, window, THEME_OPTIONS_ID, "Smith Light");
    let (light_accent, _) = accent_and_ring(cx, &state);
    assert_ne!(light_accent, dark_accent);
    assert_eq!(outline(cx, "Smith Light").0.border_color, light_accent);
    assert_ne!(outline(cx, "System").0.border_color, light_accent);
}

#[gpui_kit::test]
fn arrow_keys_move_between_the_cards_and_choose(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    focus_radio(cx, window, THEME_OPTIONS_ID, "System");
    press(cx, window, "right");
    assert!(checked(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert!(radio_focused(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert_eq!(theme(cx, &state), "smith-light");
    // The focused card keeps its outline inside the focus ring.
    let (accent, ring) = accent_and_ring(cx, &state);
    let (focus, outline) = with_window(cx, window, |window, _| {
        let card = window
            .within(THEME_OPTIONS_ID)
            .find_by_label("Smith Light")
            .bounds();
        (
            quad_inside(window, card, RING_INSET),
            quad_inside(window, card, OUTLINE_INSET),
        )
    });
    assert!(paints(&focus, ring), "the focus ring: {focus:?}");
    assert_eq!(outline.border_color, accent, "the chosen outline");

    press(cx, window, "right");
    assert!(checked(cx, window, THEME_OPTIONS_ID, "Smith Dark"));
    assert_eq!(theme(cx, &state), "smith-dark");
    press(cx, window, "left");
    assert!(checked(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert_eq!(theme(cx, &state), "smith-light");
}

// ---- Source repositories -----------------------------------------------------

/// Types `text` into the path field (focusing it first).
fn type_path(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| {
        window.click(REPO_PATH_INPUT_ID, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    });
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

fn path_value(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    with_window(cx, window, |window, _| {
        window
            .find(REPO_PATH_INPUT_ID)
            .value()
            .unwrap_or_default()
            .to_owned()
    })
}

/// The line under the path field, if any.
fn path_error(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    with_window(cx, window, |window, _| {
        window.try_find(REPO_PATH_ERROR_ID).map(|line| {
            assert_eq!(line.role(), Some(Role::Status));
            line.label().unwrap().to_owned()
        })
    })
}

fn add_disabled(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, _| {
        window.find(ADD_REPO_ID).disabled() == Some(true)
    })
}

#[gpui_kit::test]
fn no_repository_shows_the_hint(cx: &mut TestAppContext) {
    let (window, _, _) = Setup::new().open(cx);
    with_window(cx, window, |window, _| {
        let hint = window.find(REPOS_EMPTY_ID);
        assert!(hint.visible());
        assert_eq!(hint.value(), Some(NO_REPOS_TEXT));
        assert_eq!(
            NO_REPOS_TEXT,
            "No repositories yet. Add a folder or a git repository to create agents."
        );
        assert!(window.try_find(REPO_LIST_ID).is_none());
        // The path field's placeholder speaks of a folder, the first choice.
        assert_eq!(
            window.find(REPO_PATH_INPUT_ID).placeholder(),
            Some("/path/to/a/folder")
        );
    });
}

#[gpui_kit::test]
fn the_repositories_are_listed_by_name_with_path_and_branch(cx: &mut TestAppContext) {
    let zeta = repo("/src/zeta");
    let spaced = Repo {
        source_control: Some(SourceControl::Git {
            default_branch: "trunk".into(),
        }),
        ..repo("/Users/me/My Projects/ünïcode app")
    };
    let setup = Setup {
        repos: vec![zeta.clone(), spaced.clone()],
        ..Setup::new()
    };
    let (window, _, _) = setup.open(cx);
    with_window(cx, window, |window, _| {
        assert!(window.try_find(REPOS_EMPTY_ID).is_none());
        assert_eq!(window.find(REPO_LIST_ID).role(), Some(Role::List));
        let rows = window.within(REPO_LIST_ID).find_all_by_role(Role::ListItem);
        let labels: Vec<_> = rows
            .iter()
            .map(|row| row.label().unwrap().to_owned())
            .collect();
        // By name: "zeta" sorts before "ünïcode app" (code point order).
        assert_eq!(
            labels,
            [
                "zeta, /src/zeta, Source control: Git, default branch main",
                "ünïcode app, /Users/me/My Projects/ünïcode app, Source control: Git, default branch trunk",
            ]
        );
        assert!(window.find(repo_row_id(zeta.id)).visible());
        assert!(window.find(repo_row_id(spaced.id)).visible());
    });
}

#[gpui_kit::test]
fn adding_a_path_sends_one_add_disables_the_controls_and_clears_on_success(
    cx: &mut TestAppContext,
) {
    let setup = Setup::new();
    let (window, _, state) = setup.open(cx);
    type_path(cx, window, "  /src/my app ");
    press(cx, window, "enter");
    press(cx, window, "enter");
    click(cx, window, ADD_REPO_ID);
    assert_eq!(
        *setup.commands.adds.borrow(),
        [PathBuf::from("/src/my app")],
        "exactly one add, with the trimmed path"
    );
    assert_eq!(
        *setup.commands.choices.borrow(),
        [AddSourceControl::None],
        "the first choice, a folder with no source control"
    );
    assert!(add_disabled(cx, window), "disabled while the add runs");
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(BROWSE_REPO_ID).disabled(), Some(true));
        for radio in window
            .within(ADD_CHOICES_ID)
            .find_all_by_role(Role::RadioButton)
        {
            assert_eq!(radio.disabled(), Some(true), "{:?}", radio.label());
        }
    });
    // Typing while it runs changes nothing.
    with_window(cx, window, |window, cx| window.input("xyz", cx));
    assert_eq!(path_value(cx, window), "  /src/my app ");

    // The daemon answers; the repository itself arrives through the model.
    let added = repo("/src/my app");
    setup.commands.answer(Ok(added.clone()));
    frame(cx, window);
    assert!(!add_disabled(cx, window));
    assert_eq!(path_value(cx, window), "", "the field clears");
    assert_eq!(path_error(cx, window), None);
    with_window(cx, window, |window, _| {
        assert!(
            window.try_find(repo_row_id(added.id)).is_none(),
            "not inserted locally"
        );
    });
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoAdded(added.clone()), cx)
    });
    frame(cx, window);
    with_window(cx, window, |window, _| {
        assert!(window.find(repo_row_id(added.id)).visible());
        assert!(window.try_find(REPOS_EMPTY_ID).is_none());
    });
    let status = state.read_with(cx, |s, _| s.status_message()).unwrap();
    assert_eq!(status.kind, StatusKind::Info);
    assert_eq!(status.text, "Repository added: my app");

    // A second add works once the first is done.
    type_path(cx, window, "/src/other");
    press(cx, window, "enter");
    assert_eq!(setup.commands.adds.borrow().len(), 2);
}

#[gpui_kit::test]
fn two_enters_before_the_next_frame_still_send_one_add(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, _) = setup.open(cx);
    type_path(cx, window, "/src/app");
    // No frame between them: the field is not disabled yet for the second.
    with_window(cx, window, |window, cx| {
        let enter = Keystroke::parse("enter").unwrap();
        window.dispatch_keystroke(enter.clone(), cx);
        window.dispatch_keystroke(enter, cx);
    });
    frame(cx, window);
    assert_eq!(*setup.commands.adds.borrow(), [PathBuf::from("/src/app")]);
}

#[gpui_kit::test]
fn a_daemon_error_shows_its_message_under_the_field_and_keeps_the_text(cx: &mut TestAppContext) {
    let setup = Setup::new();
    setup
        .commands
        .results
        .borrow_mut()
        .push_back(Err(LinkError::Client(ClientError::Api {
            status: 400,
            code: "not_a_git_repo".into(),
            // The daemon's real message (`ServiceError` prefix included).
            message: "git: not a git repository".into(),
        })));
    let (window, _, state) = setup.open(cx);
    type_path(cx, window, "/tmp/plain dir");
    press(cx, window, "enter");
    assert_eq!(
        path_error(cx, window).as_deref(),
        Some("That directory is not a git repository.")
    );
    assert_eq!(path_value(cx, window), "/tmp/plain dir", "the text stays");
    assert!(!add_disabled(cx, window));
    assert_eq!(
        state.read_with(cx, |s, _| s.status_message()),
        None,
        "shown inline, not in the status bar"
    );
    // Editing the path clears the stale message.
    with_window(cx, window, |window, cx| window.input("x", cx));
    frame(cx, window);
    assert_eq!(path_error(cx, window), None);
}

#[gpui_kit::test]
fn a_tilde_path_is_expanded_to_the_home_directory(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, _) = setup.open(cx);
    type_path(cx, window, "~/code/my app");
    press(cx, window, "enter");
    let home = std::env::home_dir().expect("the test runs with a home directory");
    assert_eq!(*setup.commands.adds.borrow(), [home.join("code/my app")]);
}

#[gpui_kit::test]
fn relative_paths_and_urls_are_refused_without_an_add(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, _) = setup.open(cx);
    for (text, want) in [
        ("src/app", ABSOLUTE_PATH_TEXT),
        ("https://github.com/acme/app.git", CLONE_UNSUPPORTED_TEXT),
        ("git@github.com:acme/app.git", CLONE_UNSUPPORTED_TEXT),
    ] {
        type_path(cx, window, text);
        click(cx, window, ADD_REPO_ID);
        assert_eq!(path_error(cx, window).as_deref(), Some(want), "{text}");
        assert_eq!(path_value(cx, window), text, "the text stays");
    }
    // An empty field says what to do.
    type_path(cx, window, "");
    press(cx, window, "enter");
    assert_eq!(path_error(cx, window).as_deref(), Some("Enter a path"));
    assert!(setup.commands.adds.borrow().is_empty());
}

#[gpui_kit::test]
fn an_add_the_daemon_never_answers_is_given_up_after_the_timeout(cx: &mut TestAppContext) {
    let setup = Setup {
        command_timeout: Some(Duration::from_secs(5)),
        ..Setup::new()
    };
    let (window, _, _) = setup.open(cx);
    type_path(cx, window, "/src/slow");
    press(cx, window, "enter");
    assert!(add_disabled(cx, window));
    cx.executor().advance_clock(Duration::from_secs(4));
    frame(cx, window);
    assert!(add_disabled(cx, window), "still waiting before the timeout");
    cx.executor().advance_clock(Duration::from_secs(2));
    frame(cx, window);
    assert!(!add_disabled(cx, window), "given up after the timeout");
    assert_eq!(path_error(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(path_value(cx, window), "/src/slow");
    // The fake still holds the first add; a new one can start.
    press(cx, window, "enter");
    assert_eq!(setup.commands.adds.borrow().len(), 2);
}

#[gpui_kit::test]
fn an_add_waiting_when_the_connection_drops_is_given_up(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, state) = setup.open(cx);
    type_path(cx, window, "/src/app");
    press(cx, window, "enter");
    assert!(add_disabled(cx, window));
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    assert!(!add_disabled(cx, window));
    assert_eq!(path_error(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

#[gpui_kit::test]
fn an_offline_shell_says_it_is_not_connected(cx: &mut TestAppContext) {
    let (window, _) = open_shell_options(
        cx,
        ShellOptions {
            system_appearance: Some(FakeAppearance::new(Appearance::Dark)),
            ..Default::default()
        },
        // Tall enough for Source repositories' path field below the theme
        // gallery, the Agent defaults, Sign-ins and Secrets.
        (1200., 2300.),
    );
    frame(cx, window);
    type_path(cx, window, "/src/app");
    press(cx, window, "enter");
    assert_eq!(
        path_error(cx, window).as_deref(),
        Some("Not connected to the daemon")
    );
}

#[gpui_kit::test]
fn browse_fills_the_field_with_the_chosen_folder(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, _) = setup.open(cx);
    click(cx, window, BROWSE_REPO_ID);
    assert!(cx.did_prompt_for_paths(), "the native folder picker opened");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![PathBuf::from("/Users/me/My Projects/ünïcode app")])
    });
    frame(cx, window);
    assert_eq!(path_value(cx, window), "/Users/me/My Projects/ünïcode app");
    assert!(
        setup.commands.adds.borrow().is_empty(),
        "not added until Add"
    );
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(REPO_PATH_INPUT_ID).focused(), Some(true));
    });
    press(cx, window, "enter");
    assert_eq!(
        *setup.commands.adds.borrow(),
        [PathBuf::from("/Users/me/My Projects/ünïcode app")]
    );

    // A cancelled picker leaves the field alone.
    setup.commands.answer(Err(LinkError::NotConnected));
    frame(cx, window);
    click(cx, window, BROWSE_REPO_ID);
    cx.simulate_path_prompt_response(|_| None);
    frame(cx, window);
    assert_eq!(path_value(cx, window), "/Users/me/My Projects/ünïcode app");
}

// ---- Source control ------------------------------------------------------------

/// The add form's choices, in the order offered.
const ADD_CHOICES: [&str; 4] = [
    "A folder, no source control",
    "An existing git repository",
    "A new git repository",
    "A clone of a hosted repository",
];

/// The add form's choices as drawn: label, checked, disabled.
fn add_choices(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool, bool)> {
    with_window(cx, window, |window, _| {
        window
            .within(ADD_CHOICES_ID)
            .find_all_by_role(Role::RadioButton)
            .iter()
            .map(|radio| {
                (
                    radio.label().unwrap_or_default().to_owned(),
                    radio.checked() == Some(true),
                    radio.disabled() == Some(true),
                )
            })
            .collect()
    })
}

fn api(status: u16, code: &str, message: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status,
        code: code.into(),
        message: message.into(),
    })
}

#[gpui_kit::test]
fn adding_a_repository_asks_which_of_the_four_it_is(cx: &mut TestAppContext) {
    let setup = Setup::new();
    {
        let mut results = setup.commands.results.borrow_mut();
        results.push_back(Ok(repo("/src/folder")));
        results.push_back(Ok(repo("/src/existing")));
        results.push_back(Err(api(
            400,
            "git_not_installed",
            "git: git is not installed",
        )));
    }
    let (window, _, _) = setup.open(cx);
    with_window(cx, window, |window, _| {
        let group = window.find(ADD_CHOICES_ID);
        assert_eq!(group.role(), Some(Role::RadioGroup));
        assert_eq!(group.label(), Some(ADD_CHOICES_LABEL));
        let field = window.find(REPO_PATH_INPUT_ID).bounds();
        assert!(
            group.bounds().bottom() <= field.origin.y,
            "the choice is above the path field"
        );
    });
    assert_eq!(
        add_choices(cx, window),
        [
            (ADD_CHOICES[0].to_owned(), true, false),
            (ADD_CHOICES[1].to_owned(), false, false),
            (ADD_CHOICES[2].to_owned(), false, false),
            (ADD_CHOICES[3].to_owned(), false, false),
        ],
        "the four, the first selected"
    );

    for (label, path, sent) in [
        (ADD_CHOICES[0], "/src/folder", AddSourceControl::None),
        (ADD_CHOICES[1], "/src/existing", AddSourceControl::Git),
        (ADD_CHOICES[2], "/src/new", AddSourceControl::NewGit),
    ] {
        choose(cx, window, ADD_CHOICES_ID, label);
        assert!(checked(cx, window, ADD_CHOICES_ID, label), "{label}");
        type_path(cx, window, path);
        press(cx, window, "enter");
        assert_eq!(
            setup.commands.choices.borrow().last(),
            Some(&sent),
            "{label}"
        );
    }
    assert_eq!(
        *setup.commands.adds.borrow(),
        [
            PathBuf::from("/src/folder"),
            PathBuf::from("/src/existing"),
            PathBuf::from("/src/new"),
        ]
    );

    // Where git cannot run the daemon says so; the git choices are still
    // offered, and the one chosen stays chosen.
    assert_eq!(
        path_error(cx, window).as_deref(),
        Some("git is not installed.")
    );
    assert_eq!(path_value(cx, window), "/src/new", "the text stays");
    assert_eq!(
        add_choices(cx, window),
        [
            (ADD_CHOICES[0].to_owned(), false, false),
            (ADD_CHOICES[1].to_owned(), false, false),
            (ADD_CHOICES[2].to_owned(), true, false),
            (ADD_CHOICES[3].to_owned(), false, false),
        ]
    );
}

#[gpui_kit::test]
fn a_repository_row_shows_its_host(cx: &mut TestAppContext) {
    let alpha = repo("/src/alpha");
    let plain = Repo {
        source_control: None,
        ..repo("/src/notes")
    };
    let setup = Setup {
        repos: vec![alpha.clone(), plain.clone()],
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::RepoHostsLoaded(vec![ready_host(alpha.id, "git.example.com/octo/alpha")]),
            cx,
        )
    });
    frame(cx, window);
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(repo_host_id(alpha.id)).value(),
            Some("Host Plug · git.example.com/octo/alpha")
        );
        assert!(window.try_find(repo_host_id(plain.id)).is_none());
    });
}

/// The row's source control line.
fn source_control_line(cx: &mut TestAppContext, window: WindowHandle<Root>, id: RepoId) -> String {
    with_window(cx, window, |window, _| {
        window
            .find(repo_source_control_id(id))
            .value()
            .unwrap_or_default()
            .to_owned()
    })
}

/// What an element reads as: a label's text, else its name.
fn text_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
}

fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).disabled() == Some(true)
    })
}

fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, cx| window.has_active_dialog(cx))
}

fn with_git(repo: &Repo) -> Repo {
    Repo {
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        ..repo.clone()
    }
}

#[gpui_kit::test]
fn a_row_turns_source_control_on_and_off(cx: &mut TestAppContext) {
    let folder = Repo {
        source_control: None,
        ..repo("/src/folder")
    };
    let app = repo("/src/app");
    let setup = Setup {
        repos: vec![folder.clone(), app.clone()],
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    let switches = || setup.commands.switches.borrow().clone();
    assert_eq!(
        source_control_line(cx, window, folder.id),
        "Source control: None"
    );
    assert_eq!(
        text_of(cx, window, repo_switch_id(folder.id)).as_deref(),
        Some("Turn on source control")
    );
    assert_eq!(
        source_control_line(cx, window, app.id),
        "Source control: Git, default branch main"
    );
    assert_eq!(
        text_of(cx, window, repo_switch_id(app.id)).as_deref(),
        Some("Turn off source control")
    );

    // app, the only repository with source control, is the one intents and
    // feedback use: turning it off asks first. Enter, Escape and Cancel turn
    // nothing off.
    click(cx, window, repo_switch_id(app.id));
    assert!(dialog_open(cx, window));
    assert_eq!(
        text_of(cx, window, TURN_OFF_TITLE_ID).as_deref(),
        Some("Turn off source control?")
    );
    assert_eq!(
        text_of(cx, window, TURN_OFF_DESCRIPTION_ID).as_deref(),
        Some(
            "Intents and feedback use this repository. With source control off they can \
             no longer use it. Turn it off?"
        )
    );
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(TURN_OFF_CANCEL_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
    });
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window), "Enter dismissed it, like Cancel");
    click(cx, window, repo_switch_id(app.id));
    press(cx, window, "escape");
    assert!(!dialog_open(cx, window));
    click(cx, window, repo_switch_id(app.id));
    click(cx, window, TURN_OFF_CANCEL_ID);
    assert!(!dialog_open(cx, window));
    assert!(switches().is_empty(), "nothing was turned off");

    // Confirmed: sent. One switch at a time; a refusal shows its sentence and
    // the row stays as it was.
    click(cx, window, repo_switch_id(app.id));
    click(cx, window, TURN_OFF_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(switches(), [(app.id, false)]);
    assert!(disabled(cx, window, repo_switch_id(app.id)));
    assert!(disabled(cx, window, repo_switch_id(folder.id)));
    setup.commands.answer_switch(Err(api(
        409,
        "repo_in_use",
        "this repository has an agent that is not closed",
    )));
    frame(cx, window);
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(repo_switch_error_id(app.id)).role(),
            Some(Role::Status)
        );
    });
    assert_eq!(
        text_of(cx, window, repo_switch_error_id(app.id)).as_deref(),
        Some("Close this repository's agents first.")
    );
    assert_eq!(
        source_control_line(cx, window, app.id),
        "Source control: Git, default branch main"
    );
    assert!(!disabled(cx, window, repo_switch_id(app.id)));

    // The folder is turned on without a question; the row follows the
    // daemon's answer, which the link hands to the model.
    click(cx, window, repo_switch_id(folder.id));
    assert!(!dialog_open(cx, window));
    assert_eq!(switches(), [(app.id, false), (folder.id, true)]);
    assert_eq!(
        text_of(cx, window, repo_switch_error_id(app.id)),
        None,
        "the last sentence goes with the next switch"
    );
    let turned_on = with_git(&folder);
    setup.commands.answer_switch(Ok(turned_on.clone()));
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoUpdated(turned_on), cx)
    });
    frame(cx, window);
    assert_eq!(
        source_control_line(cx, window, folder.id),
        "Source control: Git, default branch main"
    );
    assert_eq!(
        text_of(cx, window, repo_switch_id(folder.id)).as_deref(),
        Some("Turn off source control")
    );

    // Two repositories with source control and none chosen: neither is the
    // one intents and feedback use, so turning one off asks nothing.
    click(cx, window, repo_switch_id(folder.id));
    assert!(!dialog_open(cx, window));
    assert_eq!(switches().last(), Some(&(folder.id, false)));
}

#[gpui_kit::test]
fn a_switch_the_daemon_never_answers_is_given_up(cx: &mut TestAppContext) {
    let folder = Repo {
        source_control: None,
        ..repo("/src/folder")
    };
    let setup = Setup {
        repos: vec![folder.clone()],
        command_timeout: Some(Duration::from_secs(5)),
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    click(cx, window, repo_switch_id(folder.id));
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(
        text_of(cx, window, repo_switch_error_id(folder.id)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!disabled(cx, window, repo_switch_id(folder.id)));

    // Nor when the connection drops while it waits.
    click(cx, window, repo_switch_id(folder.id));
    assert!(disabled(cx, window, repo_switch_id(folder.id)));
    state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
    });
    frame(cx, window);
    assert!(!disabled(cx, window, repo_switch_id(folder.id)));
    assert_eq!(
        text_of(cx, window, repo_switch_error_id(folder.id)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
}

// ---- Sections and the focus request ------------------------------------------

#[gpui_kit::test]
fn a_collapsed_section_stays_collapsed_after_a_reopen(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let setup = Setup::new().home(home.path());
    let (window, _, _) = setup.open(cx);
    let header = section_header_id(SettingsSection::Appearance);
    with_window(cx, window, |window, cx| window.click(header.clone(), cx));
    frame(cx, window);
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(header.clone()).expanded(), Some(false));
        assert!(
            window.try_find(THEME_OPTIONS_ID).is_none(),
            "content hidden"
        );
        assert!(
            window.try_find(REPO_PATH_INPUT_ID).is_some(),
            "the other stays"
        );
    });
    let text = std::fs::read_to_string(home.path().join("app-state.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        json["collapsed_settings_sections"],
        serde_json::json!(["appearance"])
    );

    let (reopened, _, _) = setup.open(cx);
    with_window(cx, reopened, |window, _| {
        assert_eq!(window.find(header.clone()).expanded(), Some(false));
        assert!(window.try_find(THEME_OPTIONS_ID).is_none());
    });
    // Expanding again is remembered too.
    with_window(cx, reopened, |window, cx| window.click(header.clone(), cx));
    frame(cx, reopened);
    with_window(cx, reopened, |window, _| {
        assert_eq!(window.find(header.clone()).expanded(), Some(true));
        assert!(window.try_find(THEME_OPTIONS_ID).is_some());
    });
    assert!(AppStateStore::new(home.path())
        .load()
        .collapsed_sections
        .is_empty());
}

#[gpui_kit::test]
fn new_agent_without_a_repository_opens_settings_on_the_path_field(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    // A short window, so the sections do not fit and must scroll.
    let setup = Setup {
        size: (1200., 540.),
        ..Setup::new().home(home.path())
    };
    let (window, shell, state) = setup.open(cx);
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    // Collapse Source repositories (its header is below the fold, under
    // Secrets), then hide the dock.
    let header = section_header_id(SettingsSection::Repositories);
    state.update(cx, |state, cx| {
        state.set_settings_section_expanded(SettingsSection::Repositories, false, cx)
    });
    frame(cx, window);
    with_window(cx, window, |window, cx| {
        assert_eq!(window.find(header.clone()).expanded(), Some(false));
        // Not scrolled yet: Appearance starts at the top.
        let scroll = window.find(SETTINGS_SCROLL_ID).bounds();
        let appearance = window
            .find(section_id(SettingsSection::Appearance))
            .bounds();
        assert!((appearance.origin.y - scroll.origin.y).abs() < px(0.5));
        window.click(RailEntry::Settings.element_id(), cx);
    });
    frame(cx, window);
    assert!(!open(cx));

    with_window(cx, window, |window, cx| window.click(NEW_AGENT_ID, cx));
    frame(cx, window);
    frame(cx, window);
    assert!(open(cx), "the Settings dock is shown");
    assert!(state.read_with(cx, |s, _| s
        .settings_section_expanded(SettingsSection::Repositories)));
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(header.clone()).expanded(), Some(true));
        let input = window.find(REPO_PATH_INPUT_ID);
        assert_eq!(input.focused(), Some(true), "the path field has the focus");
        assert!(input.visible());
        // Scrolled toward the section's top, as far as the content allows:
        // the whole section is in view and Appearance moved up out of it.
        let scroll = window.find(SETTINGS_SCROLL_ID).bounds();
        let section = window
            .find(section_id(SettingsSection::Repositories))
            .bounds();
        assert!(
            section.origin.y >= scroll.origin.y - px(0.5)
                && section.bottom() <= scroll.bottom() + px(0.5),
            "section {section:?} in scroll area {scroll:?}"
        );
        let appearance = window
            .find(section_id(SettingsSection::Appearance))
            .bounds();
        assert!(
            appearance.origin.y < scroll.origin.y - px(20.),
            "Appearance scrolled up: {appearance:?} vs {scroll:?}"
        );
    });
    // Typing goes to the field.
    with_window(cx, window, |window, cx| window.input("/src/app", cx));
    assert_eq!(path_value(cx, window), "/src/app");
}

// ---- Keyboard ------------------------------------------------------------------

/// Whether the radio labeled `label` in `group` has the keyboard focus.
fn radio_focused(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) -> bool {
    with_window(cx, window, |window, _| {
        window.within(group).find_by_label(label).focused() == Some(true)
    })
}

/// Clicks the radio labeled `label` (it takes the focus; a checked one stays
/// as it is).
fn focus_radio(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) {
    choose(cx, window, group, label);
    assert!(radio_focused(cx, window, group, label), "{label} focused");
}

#[gpui_kit::test]
fn tab_and_space_or_enter_choose_a_theme_and_a_text_size(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    let scale = |cx: &mut TestAppContext| state.read_with(cx, |s, _| s.theme_state().text_scale);
    focus_radio(cx, window, THEME_OPTIONS_ID, "System");

    press(cx, window, "tab");
    assert!(radio_focused(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    assert_eq!(theme(cx, &state), "smith-dark", "Tab only moves the focus");
    press(cx, window, "space");
    assert_eq!(theme(cx, &state), "smith-light");
    assert!(checked(cx, window, THEME_OPTIONS_ID, "Smith Light"));
    press(cx, window, "tab");
    assert!(radio_focused(cx, window, THEME_OPTIONS_ID, "Smith Dark"));

    // On to the text size presets, one stop each: Small with Space, Large
    // with Enter.
    press(cx, window, "tab");
    assert!(radio_focused(cx, window, TEXT_SIZE_ID, "Small"));
    press(cx, window, "space");
    assert_eq!(scale(cx), 0.9);
    press(cx, window, "tab");
    press(cx, window, "tab");
    assert!(radio_focused(cx, window, TEXT_SIZE_ID, "Large"));
    assert_eq!(scale(cx), 0.9, "Tab only moves the focus");
    press(cx, window, "enter");
    assert_eq!(scale(cx), 1.15);
    assert!(checked(cx, window, TEXT_SIZE_ID, "Large"));
}

#[gpui_kit::test]
fn arrow_keys_move_to_and_select_the_adjacent_option_wrapping(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    focus_radio(cx, window, THEME_OPTIONS_ID, "System");
    for (key, label, id) in [
        ("down", "Smith Light", "smith-light"),
        ("down", "Smith Dark", "smith-dark"),
        ("down", "System", "smith-dark"),
        ("up", "Smith Dark", "smith-dark"),
        ("left", "Smith Light", "smith-light"),
        ("right", "Smith Dark", "smith-dark"),
        ("left", "Smith Light", "smith-light"),
    ] {
        press(cx, window, key);
        assert!(
            radio_focused(cx, window, THEME_OPTIONS_ID, label),
            "{key}: {label} focused"
        );
        assert!(
            checked(cx, window, THEME_OPTIONS_ID, label),
            "{key}: {label} checked"
        );
        assert_eq!(theme(cx, &state), id, "{key}");
    }
    assert_eq!(
        state.read_with(cx, |s, _| s.appearance_settings().theme.clone()),
        ThemeChoice::Id("smith-light".into())
    );

    let font = |cx: &mut TestAppContext| state.read_with(cx, |s, _| s.theme_state().font.clone());
    focus_radio(cx, window, FONT_OPTIONS_ID, "System");
    press(cx, window, "down");
    assert!(radio_focused(cx, window, FONT_OPTIONS_ID, "Monospace"));
    assert_eq!(font(cx), "mono");
    press(cx, window, "down");
    assert!(
        radio_focused(cx, window, FONT_OPTIONS_ID, "System"),
        "wraps"
    );
    assert_eq!(font(cx), "system");
    // The arrows stay inside their group: the theme did not move.
    assert_eq!(theme(cx, &state), "smith-light");
}

#[gpui_kit::test]
fn cmd_alt_b_still_toggles_the_dock_while_the_path_field_has_focus(cx: &mut TestAppContext) {
    let (window, shell, _) = Setup::new().open(cx);
    let dock = shell.read_with(cx, |shell, _| shell.dock().clone());
    let open = |cx: &mut TestAppContext| {
        dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
    };
    with_window(cx, window, |window, cx| {
        window.click(REPO_PATH_INPUT_ID, cx)
    });
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(REPO_PATH_INPUT_ID).focused(), Some(true));
    });
    press(cx, window, "cmd-alt-b");
    assert!(!open(cx), "hidden from inside the path field");
    press(cx, window, "cmd-alt-b");
    assert!(open(cx), "and shown again");
}

#[gpui_kit::test]
fn the_text_size_value_fits_its_box_at_the_largest_scale(cx: &mut TestAppContext) {
    let (window, _, state) = Setup::new().open(cx);
    state.update(cx, |state, cx| {
        let settings = AppearanceSettings {
            text_scale: 1.5,
            ..state.appearance_settings().clone()
        };
        state.set_appearance(settings, cx)
    });
    frame(cx, window);
    with_window(cx, window, |window, cx| {
        let value = window.find(TEXT_SIZE_VALUE_ID);
        assert_eq!(value.value(), Some("150%"));
        // The recorded text bounds are the label's own box, so shape the line
        // the label draws: `text_sm` (0.875 rem) at the window's rem size.
        let font_size = window.rem_size() * 0.875;
        let font = cx.theme().font_family.clone();
        let mut style = window.text_style();
        style.font_family = font;
        let line = window.text_system().shape_line(
            "150%".into(),
            font_size,
            &[style.to_run("150%".len())],
            None,
        );
        let frame = value.bounds();
        assert!(
            line.width <= frame.size.width,
            "\"150%\" is {:?} wide, its box {:?}",
            line.width,
            frame.size.width
        );
    });
}

// ---- A late add ------------------------------------------------------------------

#[gpui_kit::test]
fn an_add_given_up_on_that_arrives_later_clears_the_stale_line_and_the_field(
    cx: &mut TestAppContext,
) {
    let setup = Setup {
        command_timeout: Some(Duration::from_secs(5)),
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    type_path(cx, window, "/src/late repo");
    press(cx, window, "enter");
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(path_error(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));

    // Another client's repository changes nothing.
    let other = repo("/src/other");
    state.update(cx, |state, cx| state.dispatch(Action::RepoAdded(other), cx));
    frame(cx, window);
    assert_eq!(path_error(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert_eq!(path_value(cx, window), "/src/late repo");

    // The daemon finished the add after all.
    let late = repo("/src/late repo");
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoAdded(late.clone()), cx)
    });
    frame(cx, window);
    assert_eq!(path_error(cx, window), None, "the stale line is gone");
    assert_eq!(path_value(cx, window), "", "the field clears");
    with_window(cx, window, |window, _| {
        assert!(window.find(repo_row_id(late.id)).visible());
    });
}

#[gpui_kit::test]
fn a_late_add_leaves_a_path_typed_since_alone(cx: &mut TestAppContext) {
    let setup = Setup {
        command_timeout: Some(Duration::from_secs(5)),
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    type_path(cx, window, "/src/late repo");
    press(cx, window, "enter");
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    type_path(cx, window, "/src/next one");
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoAdded(repo("/src/late repo")), cx)
    });
    frame(cx, window);
    assert_eq!(path_value(cx, window), "/src/next one");
    assert_eq!(path_error(cx, window), None);
}

// ---- Repositories of a runtime on another machine ----------------------------------

/// The machine of a daemon whose user's home is `user_home`, as its health
/// says it.
fn host(user_home: Option<&str>) -> HostInfo {
    HostInfo {
        os: "linux".into(),
        arch: "x86_64".into(),
        user_home: user_home.map(str::to_owned),
    }
}

/// The link says the machine its daemon runs on.
fn load_host(cx: &mut TestAppContext, state: &Entity<ShellState>, host: Option<HostInfo>) {
    state.update(cx, |state, cx| {
        state.dispatch(Action::DaemonHostLoaded(host), cx)
    });
}

fn repo_path_home(cx: &mut TestAppContext, state: &Entity<ShellState>) -> Option<PathBuf> {
    state.read_with(cx, |state, _| state.repo_path_home())
}

/// Every text the window draws, and every element's name and value, on a
/// fresh frame.
fn everything_drawn(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    with_window(cx, window, |window, _| {
        let mut all: Vec<String> = test_support::texts(window)
            .iter()
            .map(|text| text.text().to_owned())
            .collect();
        for element in window.find_all_by_role(Role::TextInput) {
            all.extend(element.value().map(str::to_owned));
        }
        all
    })
}

/// Adds what the field holds with Enter, then answers it with `answer`.
fn add_and_answer(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    commands: &FakeRepos,
    answer: Result<Repo, LinkError>,
) {
    press(cx, window, "enter");
    commands.answer(answer);
    frame(cx, window);
}

#[gpui_kit::test]
fn a_runtime_on_another_machine_expands_tilde_there_and_offers_no_browse(cx: &mut TestAppContext) {
    let setup = Setup {
        remote: true,
        ..Setup::new()
    };
    let (window, _, state) = setup.open(cx);
    assert!(state.read_with(cx, |state, _| state.workspace_is_remote()));
    with_window(cx, window, |window, _| {
        assert!(
            window.try_find(BROWSE_REPO_ID).is_none(),
            "no picker of this computer's folders"
        );
        assert_eq!(
            window.find(REPO_PATH_INPUT_ID).label(),
            Some("Repository path on build box")
        );
        assert_eq!(
            window.find(REPO_PATH_LABEL_ID).value(),
            Some("Repository path on build box"),
            "the label drawn over the field"
        );
        assert!(window.find(ADD_REPO_ID).visible());
    });

    // No host loaded yet: `~` is that machine's home, which is not known.
    assert_eq!(repo_path_home(cx, &state), None);
    for text in ["~/src/app", "~"] {
        type_path(cx, window, text);
        click(cx, window, ADD_REPO_ID);
        assert_eq!(
            path_error(cx, window).as_deref(),
            Some(ABSOLUTE_PATH_TEXT),
            "{text}"
        );
        assert_eq!(path_value(cx, window), text, "the text stays");
    }
    assert!(setup.commands.adds.borrow().is_empty(), "nothing is sent");

    load_host(cx, &state, Some(host(Some("/path/to/home"))));
    assert_eq!(
        repo_path_home(cx, &state),
        Some(PathBuf::from("/path/to/home"))
    );
    type_path(cx, window, "~/src/app");
    click(cx, window, ADD_REPO_ID);
    assert_eq!(
        *setup.commands.adds.borrow(),
        [PathBuf::from("/path/to/home/src/app")]
    );
    setup.commands.answer(Ok(repo("/path/to/home/src/app")));
    frame(cx, window);
    assert_eq!(path_value(cx, window), "", "the field clears");
    type_path(cx, window, "~");
    add_and_answer(cx, window, &setup.commands, Err(LinkError::NotConnected));
    // A URL is still refused; an absolute path goes as it is typed.
    type_path(cx, window, "https://github.com/octo/alpha.git");
    click(cx, window, ADD_REPO_ID);
    assert_eq!(
        path_error(cx, window).as_deref(),
        Some(CLONE_UNSUPPORTED_TEXT)
    );
    type_path(cx, window, "/srv/octo/alpha");
    add_and_answer(cx, window, &setup.commands, Err(LinkError::NotConnected));
    assert_eq!(
        *setup.commands.adds.borrow(),
        [
            PathBuf::from("/path/to/home/src/app"),
            PathBuf::from("/path/to/home"),
            PathBuf::from("/srv/octo/alpha"),
        ]
    );

    // A daemon that says no home, or nothing of its machine: `~` is not
    // known again, and never this computer's home.
    for said in [Some(host(None)), None] {
        load_host(cx, &state, said.clone());
        assert_eq!(repo_path_home(cx, &state), None, "{said:?}");
        type_path(cx, window, "~/src/app");
        press(cx, window, "enter");
        assert_eq!(
            path_error(cx, window).as_deref(),
            Some(ABSOLUTE_PATH_TEXT),
            "{said:?}"
        );
    }
    assert_eq!(
        setup.commands.adds.borrow().len(),
        3,
        "nothing more is sent"
    );
    let local = std::env::home_dir().expect("the test runs with a home directory");
    let local = local.display().to_string();
    let drawn = everything_drawn(cx, window);
    assert!(!drawn.is_empty());
    assert!(
        drawn.iter().all(|text| !text.contains(&local)),
        "this computer's home is never shown: {drawn:?}"
    );
}

#[gpui_kit::test]
fn a_runtime_on_this_computer_uses_the_daemons_home_or_this_computers(cx: &mut TestAppContext) {
    let setup = Setup::new();
    let (window, _, state) = setup.open(cx);
    let local = std::env::home_dir().expect("the test runs with a home directory");
    assert!(!state.read_with(cx, |state, _| state.workspace_is_remote()));
    with_window(cx, window, |window, _| {
        assert!(window.find(BROWSE_REPO_ID).visible());
        assert_eq!(
            window.find(REPO_PATH_INPUT_ID).label(),
            Some(REPO_PATH_LABEL)
        );
        assert_eq!(
            window.find(REPO_PATH_LABEL_ID).value(),
            Some("Repository path")
        );
    });

    // A daemon from before it said its machine: this computer's home.
    assert_eq!(repo_path_home(cx, &state), Some(local.clone()));
    type_path(cx, window, "~/src/app");
    add_and_answer(cx, window, &setup.commands, Err(LinkError::NotConnected));

    // The daemon's own home, when it says one.
    load_host(cx, &state, Some(host(Some("/path/to/home"))));
    assert_eq!(
        repo_path_home(cx, &state),
        Some(PathBuf::from("/path/to/home"))
    );
    type_path(cx, window, "~/src/app");
    add_and_answer(cx, window, &setup.commands, Err(LinkError::NotConnected));

    // It says none, or nothing: this computer's home again.
    for said in [Some(host(None)), None] {
        load_host(cx, &state, said.clone());
        assert_eq!(repo_path_home(cx, &state), Some(local.clone()), "{said:?}");
    }
    type_path(cx, window, "~/src/app");
    add_and_answer(cx, window, &setup.commands, Err(LinkError::NotConnected));
    assert_eq!(
        *setup.commands.adds.borrow(),
        [
            local.join("src/app"),
            PathBuf::from("/path/to/home/src/app"),
            local.join("src/app"),
        ]
    );
}

/// Types `typed`, adds it, and lets the add go unanswered past the
/// timeout: the field says the daemon did not answer.
fn give_up_an_add(cx: &mut TestAppContext, window: WindowHandle<Root>, typed: &str) {
    type_path(cx, window, typed);
    press(cx, window, "enter");
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(path_error(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
}

#[gpui_kit::test]
fn a_late_add_on_a_runtime_on_another_machine_is_matched_there(cx: &mut TestAppContext) {
    let remote = Setup {
        remote: true,
        command_timeout: Some(Duration::from_secs(5)),
        ..Setup::new()
    };
    let (window, _, state) = remote.open(cx);
    load_host(cx, &state, Some(host(Some("/path/to/home"))));
    give_up_an_add(cx, window, "~/src/late");
    // The daemon finished it after all: `~` is read as that machine's home
    // to see that the field still holds what was sent.
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoAdded(repo("/path/to/home/src/late")), cx)
    });
    frame(cx, window);
    assert_eq!(path_error(cx, window), None, "the stale line is gone");
    assert_eq!(path_value(cx, window), "", "the field clears");

    // A path that is a link on this computer: the daemon's machine has its
    // own folders, so the path is not resolved here.
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir_all(real.join("sub")).unwrap();
    std::os::unix::fs::symlink(&real, dir.path().join("link")).unwrap();
    let typed = dir.path().join("link").join("sub").display().to_string();
    let resolved_here = repo(&std::fs::canonicalize(&real).unwrap().display().to_string());
    give_up_an_add(cx, window, &typed);
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoAdded(resolved_here.clone()), cx)
    });
    frame(cx, window);
    assert_eq!(
        path_error(cx, window).as_deref(),
        Some(DAEMON_SILENT_TEXT),
        "not taken for the add"
    );
    assert_eq!(path_value(cx, window), typed);

    // On this computer, the same link is resolved: the daemon there records
    // the folder the link leads to.
    let here = Setup {
        command_timeout: Some(Duration::from_secs(5)),
        ..Setup::new()
    };
    let (window, _, state) = here.open(cx);
    give_up_an_add(cx, window, &typed);
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoAdded(resolved_here), cx)
    });
    frame(cx, window);
    assert_eq!(path_error(cx, window), None);
    assert_eq!(path_value(cx, window), "");
}
