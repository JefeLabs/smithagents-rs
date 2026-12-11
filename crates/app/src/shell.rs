//! The main window's shell, under its root view
//! ([`AppRoot`](crate::app_root::AppRoot)).
//!
//! Layout, top to bottom: the title bar, the main row, and the status bar
//! ([`status_bar`](crate::views::status_bar)) across the full width. The main
//! row, left to right: the left pane, a gpui-component
//! [`DockArea`] (the center and the right dock; no left or bottom dock) over
//! the bottom pane, and the icon rail at the far right edge. The center panel
//! ([`CenterPanel`]) stacks the connection banner, the tab strip and the
//! content area the web engine will cover.
//!
//! The left pane is never hidden. It is expanded (resizable from its trailing
//! edge) or compact (a fixed
//! [`COMPACT_LEFT_PANE_WIDTH`](crate::layout_store::COMPACT_LEFT_PANE_WIDTH) strip). It is the
//! shell's own flex child rather than a dock: gpui-base floors every dock at
//! 100 px (`Dock::set_size`), its skin always draws a resize handle, and a
//! dock can be closed, so a dock cannot express a fixed narrow strip that
//! never hides. The right pane is a dock and hides as before.
//!
//! The rail's entries share the right dock: each entry's pane is a panel of
//! the dock's one tab group, and only the entry the state holds
//! ([`ShellState::right_entry`]) answers `visible`, so one pane is drawn and
//! the group draws no tab bar. [`Shell::show_rail_entry`] switches it.
//!
//! A plugin's tools follow the entries on the rail ([`Shell::select_tool`]).
//! A right-placed tool shows in the same group, in the `Tool` panel, which
//! answers `visible` in the entries' place while the state's
//! [`ShellState::right_view`] is that tool. A bottom-placed tool shows in
//! the bottom pane ([`bottom_pane`](crate::views::bottom_pane)), the shell's
//! own flex child below the dock area, so it runs under the center and the
//! right dock between the left pane and the rail: gpui-base draws a dock
//! area's bottom dock inside the center's column instead. Its open state and
//! height go in the layout file, as the left pane's do; its tool goes in the
//! Workspace's `app-state.json`. A row selected in a tool's table shows its
//! record in the same group too, in the `Record` panel
//! ([`ShellEvent::ShowRecord`]), while the right view is the record.
//!
//! State lives in a separate [`ShellState`] entity, which the panes observe,
//! so no view holds a handle back to its owner.
//!
//! While a screenshot is annotated, the [`Annotator`] covers the whole
//! window (title bar, panes, dock and rail) as the root's last child. When
//! it closes, the Feedback pane is shown.
//!
//! The center tabs go to a [`CenterTabHost`] ([`ShellOptions::tab_host`],
//! [`PlaceholderHost`] by default). In the app the root view owns the web
//! engine ([`Engine`](crate::engine::Engine)), which outlives the shell: the
//! shell's host is its [`ShellTabs`](crate::engine::ShellTabs) on that
//! engine, whose attach answers the engine's one attach and whose shutdown
//! ([`Shell::shut_down`]) closes only this shell's tabs. A shell built alone
//! (the tests) owns its host and shuts it down. The state feeds the host the
//! center's rectangle and every theme change itself; the shell shows a
//! notification when a tab does not open ([`ShellEvent::TabOpenFailed`]).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::HandleEdge;
use gpui_kit::component::dock::{
    panel_handle, DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement, DockSkin,
    DockToggleEvent, PanelId,
};
use gpui_kit::component::{h_flex, resize_handle, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyView, App, AppContext as _, Axis, Context, DragMoveEvent, Empty, Entity,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, KeyBinding, Menu, MenuItem,
    MouseButton, ParentElement as _, Pixels, Render, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, WeakFocusHandle, Window,
};
use smithagents_center_host::CenterTabHost;
use smithagents_theme::tokens::ThemeSet;

use crate::alerts_vm::open_not_muted;
use crate::app_state::AppStateStore;
use crate::appearance::AppearanceRuntime;
use crate::engine::{Engine, OcclusionGuard, OverlayLayer};
use crate::feedback::draft::AttachmentId;
use crate::feedback::state::{Feedback, FeedbackEvent, FeedbackOptions};
use crate::layout_store::{
    bottom_pane_extent, fitted_right_width, left_pane_extent, saved_bottom_pane, saved_dock,
    saved_left_pane, saved_window, status_bar_height, title_bar_height, with_bottom_pane,
    with_left_pane, with_right_preferred, BottomPaneLayout, LayoutStore, LeftPaneLayout,
    SavedWindow, DEFAULT_RIGHT_DOCK_SIZE, LAYOUT_FILE_NAME, LAYOUT_VERSION, MIN_BOTTOM_PANE_HEIGHT,
    MIN_DOCK_SIZE, WINDOW_FILE_NAME,
};
use crate::link::{
    AgentCommands, ChatCommands, DaemonLink, FeedbackCommands, HostCommands, IntentCommands,
    LinkConfig, MonitorCommands, ProgramCommands, SecretCommands, SignInCommands, ToolCommands,
    VocabularyCommands,
};
use crate::model::{Action, ShellModel};
use crate::notifier::Notifier;
use crate::persistence::PersistenceWorker;
use crate::settings::AppSettingsStore;
use crate::shell_state::{
    ChromeEvent, Clock, ConnectionInfoSource, IsolationChosen, LinkFailureSource, PluginsEvent,
    RightView, ShellDispatcher, ShellServices, ShellState, WorkspaceAgentsEvent,
};
use crate::tabs::{PlaceholderHost, DEFAULT_PAGE_ORIGIN};
use crate::theme_adapter::{region_paint, OsAppearance, Region, SystemAppearanceSource};
use crate::tools_vm::{placement, rail_tools_from_plugins, Placement};
use crate::update::{NoUpdater, Updater};
use crate::view_models::{update_button, LeftPaneMode};
use crate::views::action_runs_watch::ActionRunsWatch;
use crate::views::agents::AgentsPane;
use crate::views::alerts::AlertsView;
use crate::views::alerts_watch::AlertsWatch;
use crate::views::bottom_pane::{bottom_pane, BottomPane, BottomPaneResize};
use crate::views::center::{notify_tab_failure, CenterPanel};
use crate::views::changes::ChangesView;
use crate::views::dock_skin::{unpainted_handle, ShellDockSkin, SurfaceOf};
use crate::views::feedback::{Annotator, FeedbackPane, HoldButton, HoldEvent};
use crate::views::hosts_watch::HostsWatch;
use crate::views::intents::{IntentsPane, Screen as IntentScreen};
use crate::views::rail::{rail, AlertsButton, ChangesButton, RailEntry, RAIL_WIDTH};
use crate::views::record_pane::RecordPanel;
use crate::views::settings::SettingsPane;
use crate::views::status_bar::status_bar;
use crate::views::title_bar::title_bar;
use crate::views::tool_view::{ToolPanel, ToolView, ToolViewEvent};

gpui_kit::actions!(
    smithagents_shell,
    [
        /// Switch the left (agents) pane between expanded and compact.
        ToggleAgentsPane,
        /// Show the Settings view in the right dock (opening the dock, or
        /// switching it from the pane it shows), or close the dock when
        /// Settings is on screen.
        ToggleSettingsPane,
        /// Show the Feedback view in the right dock (opening the dock, or
        /// switching it from the pane it shows), or close the dock when
        /// Feedback is on screen.
        ToggleFeedbackPane,
        /// Show the Intents view in the right dock (opening the dock, or
        /// switching it from the pane it shows), or close the dock when
        /// Intents is on screen.
        ToggleIntentsPane,
        /// Close the active center tab (nothing without one; the window
        /// stays open).
        CloseActiveTab,
        /// Activate the center tab after the active one (the first after
        /// the last).
        NextTab,
        /// Activate the center tab before the active one (the last before
        /// the first).
        PreviousTab,
        /// Quit the app the way closing its window does: the layout is
        /// saved and the tab host shut down; the daemon keeps running.
        Quit,
        /// Make the text one step of the Settings stepper larger (nothing
        /// at the largest size).
        LargerText,
        /// Make the text one step of the Settings stepper smaller (nothing
        /// at the smallest size).
        SmallerText,
        /// Return the text to the theme set's default size (nothing when it
        /// is at that size).
        ActualTextSize,
    ]
);

/// Key context of the shell, for its key bindings.
pub const KEY_CONTEXT: &str = "SmithAgentsShell";
/// The Settings pane's persisted panel name. Never change it once shipped.
pub const SETTINGS_PANEL: &str = "Settings";
/// The Feedback pane's persisted panel name. Never change it once shipped.
pub const FEEDBACK_PANEL: &str = "Feedback";
/// The Intents pane's persisted panel name. Never change it once shipped.
pub const INTENTS_PANEL: &str = "Intents";
/// The persisted name of the right dock's panel of right-placed tools.
/// Never change it once shipped.
pub const TOOL_PANEL: &str = "Tool";
/// The persisted name of the right dock's panel of the selected record's
/// detail. Never change it once shipped.
pub const RECORD_PANEL: &str = "Record";
/// Element id of the left pane's frame.
pub const LEFT_PANE_ID: &str = "left-pane";
/// Element id of the left pane's resize handle (expanded only).
pub const LEFT_PANE_RESIZE_ID: &str = "left-pane-resize";

const DOCK_AREA_ID: &str = "smithagents-shell";
/// Layout changes (a resize drag fires many) are written this long after the
/// last one.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// Registers the shell's key bindings and the app-wide [`Quit`]:
/// - `cmd-q` quits (anywhere, also with no window focused);
/// - `cmd-b` switches the agents pane between expanded and compact,
///   `cmd-alt-b`, `cmd-alt-f` and `cmd-alt-i` show the Settings, the Feedback
///   and the Intents pane, or hide the right dock when that pane is already
///   on screen (as the rail does);
/// - `cmd-w` closes the active tab, `ctrl-tab` and `ctrl-shift-tab` cycle
///   the tabs;
/// - `cmd-+` (also `cmd-=`, the same key without Shift), `cmd--` and
///   `cmd-0` make the text larger, smaller and its default size, bound
///   without a context so they act wherever the focus is in the window, a
///   text field and the start page too (the root view takes them there),
///   except over a sheet or a dialog (`cmd-+` first: the menu shows an
///   action's first binding);
///
/// plus the agents pane's, the settings view's, the intents pane's and the
/// feedback pane's own ([`crate::views::agents::init`],
/// [`crate::views::settings::init`], [`crate::views::intents::init`],
/// [`crate::views::feedback::init`]). (v1 is
/// macOS only. `KeyBinding::new` does not resolve the portable `secondary-`
/// modifier and panics on it.) The menu bar ([`app_menus`]) shows these
/// keys as its items' key equivalents.
///
/// Call it after `gpui_kit::init`. In debug builds gpui-component binds
/// `cmd-alt-i` without a context to its inspector. GPUI ranks a binding
/// without a context as deep as the focus goes, above the shell's context
/// whenever a view with its own context (the agents pane, a text field) has
/// the focus, and between equal ranks the later binding wins. So
/// `cmd-alt-i` is bound without a context too, after the inspector's; its
/// handler is on the shell, so it acts only while the focus is in the shell.
pub fn init(cx: &mut App) {
    let quit_key = if cfg!(target_os = "macos") {
        "cmd-q"
    } else if cfg!(target_os = "windows") {
        "alt-f4"
    } else {
        "ctrl-q"
    };
    let toggle_agents_key = if cfg!(target_os = "macos") {
        "cmd-b"
    } else {
        "ctrl-b"
    };
    let toggle_settings_key = if cfg!(target_os = "macos") {
        "cmd-alt-b"
    } else {
        "ctrl-alt-b"
    };
    let toggle_feedback_key = if cfg!(target_os = "macos") {
        "cmd-alt-f"
    } else {
        "ctrl-alt-f"
    };
    let toggle_intents_key = if cfg!(target_os = "macos") {
        "cmd-alt-i"
    } else {
        "ctrl-alt-i"
    };
    let close_tab_key = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    let [larger_key, larger_unshifted_key, smaller_key, actual_size_key] =
        if cfg!(target_os = "macos") {
            ["cmd-+", "cmd-=", "cmd--", "cmd-0"]
        } else {
            ["ctrl-+", "ctrl-=", "ctrl--", "ctrl-0"]
        };
    cx.bind_keys([
        KeyBinding::new(quit_key, Quit, None),
        KeyBinding::new(toggle_agents_key, ToggleAgentsPane, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_settings_key, ToggleSettingsPane, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_feedback_key, ToggleFeedbackPane, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_intents_key, ToggleIntentsPane, None),
        KeyBinding::new(close_tab_key, CloseActiveTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-tab", NextTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some(KEY_CONTEXT)),
        KeyBinding::new(larger_key, LargerText, None),
        KeyBinding::new(larger_unshifted_key, LargerText, None),
        KeyBinding::new(smaller_key, SmallerText, None),
        KeyBinding::new(actual_size_key, ActualTextSize, None),
    ]);
    cx.on_action(quit);
    crate::views::agents::init(cx);
    crate::views::settings::init(cx);
    crate::views::intents::init(cx);
    crate::views::feedback::init(cx);
}

/// The macOS menu bar: the app menu ("Workspaces…", the start page, which
/// the root view handles; then "Quit SmithAgents"), View (the pane toggles,
/// then, after a separator, the text size) and Window (Close Tab, enabled
/// only while a tab is active: the shell handles [`CloseActiveTab`] only
/// then). Set once with `App::set_menus`; each item shows its key binding.
pub fn app_menus() -> Vec<Menu> {
    vec![
        Menu::new(crate::WINDOW_TITLE).items([
            MenuItem::action("Workspaces…", crate::app_root::ShowWorkspaces),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {}", crate::WINDOW_TITLE), Quit),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Agents Pane", ToggleAgentsPane),
            MenuItem::action("Toggle Settings", ToggleSettingsPane),
            MenuItem::action("Toggle Feedback", ToggleFeedbackPane),
            MenuItem::action("Toggle Intents", ToggleIntentsPane),
            MenuItem::separator(),
            MenuItem::action("Larger Text", LargerText),
            MenuItem::action("Smaller Text", SmallerText),
            MenuItem::action("Actual Size", ActualTextSize),
        ]),
        Menu::new("Window").items([MenuItem::action("Close Tab", CloseActiveTab)]),
    ]
}

/// [`Quit`]: closes every window first, after the action that asked (which
/// may run inside a window), so each shell takes the same path as a closed
/// window (saves its layout, shuts its tab host down), then quits. The
/// daemon link is dropped with the shell, which never stops the daemon.
fn quit(_: &Quit, cx: &mut App) {
    tracing::info!("quit requested");
    quit_app(cx);
}

/// What [`Quit`] does; the termination signals take the same path.
pub(crate) fn quit_app(cx: &mut App) {
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        cx.quit();
    });
}

/// Builds the center tabs' web engine. It runs once, in [`Shell::new`] or,
/// for the app's engine, in [`AppRoot::new`](crate::app_root::AppRoot::new),
/// after the GPUI app exists (an engine such as CEF must be created then).
pub type TabHostFactory = Box<dyn FnOnce(&mut App) -> Box<dyn CenterTabHost>>;

/// How to build a [`Shell`]. The default is an empty, offline shell.
#[derive(Default)]
pub struct ShellOptions {
    /// The starting model (empty in the app; tests pre-fill it).
    pub model: ShellModel,
    /// Starts a [`DaemonLink`] with this configuration; `None` runs offline.
    pub link: Option<LinkConfig>,
    /// Where the dock layout and window bounds persist; `None` keeps them
    /// in memory only.
    pub layout: Option<LayoutStore>,
    /// Where the appearance settings persist (`app-settings.json`); `None`
    /// starts from the defaults and keeps changes in memory only.
    pub settings: Option<AppSettingsStore>,
    /// Where the OS light/dark appearance comes from; `None` is the real one
    /// ([`OsAppearance`]). Headless tests inject a fake they can flip.
    pub system_appearance: Option<Rc<dyn SystemAppearanceSource>>,
    /// The design tokens the themes come from; `None` is the embedded set
    /// ([`ThemeSet::embedded`]). Tests pass a set with distinct tokens.
    pub theme_set: Option<&'static ThemeSet>,
    /// Replaces the daemon link for the views' commands (create and close an
    /// agent, add a repository), so headless tests need no daemon; `None`
    /// sends them through the link.
    pub commands: Option<Rc<dyn AgentCommands>>,
    /// Where the app remembers small state such as the last repository
    /// chosen (`app-state.json`); `None` keeps it in memory only.
    pub app_state: Option<AppStateStore>,
    /// How long a command may go unanswered; `None` is
    /// [`DEFAULT_COMMAND_TIMEOUT`](crate::shell_state::DEFAULT_COMMAND_TIMEOUT).
    pub command_timeout: Option<Duration>,
    /// Detects and installs updates; `None` is [`NoUpdater`](crate::update::NoUpdater),
    /// which never finds one.
    pub updater: Option<Rc<dyn Updater>>,
    /// How long an `Info` status message stays; `None` is
    /// [`DEFAULT_INFO_STATUS_DURATION`](crate::shell_state::DEFAULT_INFO_STATUS_DURATION).
    pub info_status_duration: Option<Duration>,
    /// Builds the web engine that draws the center tabs (once, while the
    /// shell is built); `None` is [`PlaceholderHost`], which draws nothing
    /// and logs. Tests inject a recording host (through
    /// [`SharedHost`](crate::tabs::SharedHost) to keep a handle on it).
    /// Under the root view it is the shell's host on the window's engine
    /// ([`Engine::shell_host`](crate::engine::Engine::shell_host)).
    pub tab_host: Option<TabHostFactory>,
    /// Where chat pages load from; `None` is [`DEFAULT_PAGE_ORIGIN`]. The app
    /// passes `SMITHAGENTS_WEB_ORIGIN` when set, in debug builds only (see
    /// [`page_origin_from`](crate::tabs::page_origin_from)). An invalid one
    /// is an Error status at startup and fails every open.
    pub page_origin: Option<String>,
    /// Answers the daemon's port and token for new tabs; `None` asks the
    /// daemon link (and, offline, there is none). Headless tests inject a
    /// fake.
    pub connection_info: Option<ConnectionInfoSource>,
    /// Answers the link's last connect error (the banner's and the status
    /// bar's wording); `None` asks the daemon link. Headless tests inject a
    /// fake.
    pub link_failure: Option<LinkFailureSource>,
    /// Replaces the daemon link for the intent commands (the Intents pane,
    /// Settings → Agent defaults), so headless tests need no daemon; `None`
    /// sends them through the link.
    pub intent_commands: Option<Rc<dyn IntentCommands>>,
    /// Replaces the daemon link for the feedback commands (the Feedback
    /// pane's Submit, Settings → Source repositories); `None` sends them
    /// through the link.
    pub feedback_commands: Option<Rc<dyn FeedbackCommands>>,
    /// Replaces the daemon link for the tools' commands (a page of records,
    /// a filter's values, an icon file); `None` sends them through the link.
    pub tool_commands: Option<Rc<dyn ToolCommands>>,
    /// Replaces the daemon link for the Secrets section's commands (the
    /// overview read again, Check now, a pointer set or removed); `None`
    /// sends them through the link.
    pub secret_commands: Option<Rc<dyn SecretCommands>>,
    /// Replaces the daemon link for the Sign-ins popover's and section's
    /// commands (the overview read again, a check, the interval, a sign-out,
    /// Try again, an assignment); `None` sends them through the link.
    pub sign_in_commands: Option<Rc<dyn SignInCommands>>,
    /// Replaces the daemon link for what Settings asks of the daemon's
    /// programs (a check, the agent image's build); `None` sends them through
    /// the link.
    pub program_commands: Option<Rc<dyn ProgramCommands>>,
    /// Replaces the daemon link for the Alerts entry's commands (the monitors
    /// and alerts read, a monitor made, edited, deleted, turned on or off, a
    /// mute); `None` sends them through the link.
    pub monitor_commands: Option<Rc<dyn MonitorCommands>>,
    /// Replaces the daemon link for what the fields sheet asks of a plugin's
    /// vocabulary (its overrides read, saved, and the daemon's words); `None`
    /// sends them through the link.
    pub vocabulary_commands: Option<Rc<dyn VocabularyCommands>>,
    /// Replaces the daemon link for a chat's commands (an agent's messages
    /// read, a message sent and its reply streamed); `None` sends them
    /// through the link.
    pub chat_commands: Option<Rc<dyn ChatCommands>>,
    /// Replaces the daemon link for the commands of a repository's host (the hosts read, a
    /// clone, and a pull request's draft and start); `None` sends them through the link.
    pub host_commands: Option<Rc<dyn HostCommands>>,
    /// Where a raised alert is also told outside the app; `None` tells no
    /// one (the status bar still says it). Only the production notifier of
    /// the shell factory reaches the operating system; tests bring a fake.
    pub notifier: Option<Rc<dyn Notifier>>,
    /// The clock the views read ([`ShellState::now`]); `None` is the local
    /// clock. Headless tests inject a fixed one.
    pub clock: Option<Clock>,
    /// The feedback draft's directory, capturer, file picker and frame hop;
    /// `None` is [`FeedbackOptions::default`], which reaches none of them.
    pub feedback: Option<FeedbackOptions>,
    /// The open Workspace's name; `None` is
    /// [`BUILT_IN_NAME`](crate::workspaces::BUILT_IN_NAME).
    pub workspace_name: Option<String>,
    /// The open Workspace's runtime is on another machine: Settings reads a
    /// repository's path as one on that machine
    /// ([`ShellState::repo_path_home`]).
    pub workspace_is_remote: bool,
    /// The open runtime's name in a sentence, as its link starts with it
    /// ([`runtime_in_sentence`](crate::workspace_vm::runtime_in_sentence)):
    /// the banner and the status bar say it. `None` is
    /// [`THIS_COMPUTER_IN_SENTENCE`](crate::workspace_vm::THIS_COMPUTER_IN_SENTENCE).
    pub runtime_name: Option<String>,
    /// Shared background coalescing writer; `None` uses synchronous atomic file
    /// writes (standalone test mode).
    pub persistence: Option<Arc<PersistenceWorker>>,
    /// The window's shared web engine, used for annotator occlusion guards.
    pub engine: Option<Engine>,
    /// Called when this shell's Settings sends an Isolation choice; the app
    /// root hands it in so that the isolation kept with this shell's runtime
    /// is forgotten ([`IsolationChosen`]). `None`: nothing is told.
    pub isolation_chosen: Option<IsolationChosen>,
}

/// The drag payload of the left pane's resize handle; draws nothing.
#[derive(Clone)]
struct LeftPaneResize;

impl Render for LeftPaneResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The main window's shell, under its root view.
pub struct Shell {
    state: Entity<ShellState>,
    services: ShellServices,
    persistence: Option<Arc<PersistenceWorker>>,
    dock: Entity<DockArea>,
    /// Each right-dock rail entry's pane, as a panel of the dock's one tab
    /// group.
    right_panels: Vec<(RailEntry, PanelId)>,
    /// The left pane's content: the agents pane, in either mode.
    left_pane: Entity<AgentsPane>,
    /// The center panel: the tab strip and the shown tab's chat.
    center: Entity<CenterPanel>,
    /// The Settings pane in the right dock.
    settings: Entity<SettingsPane>,
    /// Drawn above the agents pane: the Workspace card the root gives the
    /// shell ([`Shell::set_workspace_card`]).
    workspace_card: Option<AnyView>,
    /// The Intents pane, which [`ChromeEvent::OpenIntent`] opens on a detail.
    intents: Entity<IntentsPane>,
    /// The right dock's Tool panel, and its panel in the dock's group.
    tool_panel: Entity<ToolPanel>,
    tool_panel_id: PanelId,
    /// The right dock's Record panel, and its panel in the dock's group.
    record_panel: Entity<RecordPanel>,
    record_panel_id: PanelId,
    /// The bottom pane's tool views.
    bottom_pane: Entity<BottomPane>,
    /// Reads the runs of plugins' actions when the model connects; the
    /// Changes view reads what it has read, and the shell tells its news.
    runs_watch: Entity<ActionRunsWatch>,
    /// Reads the daemon's monitors and open alerts for the model.
    alerts_watch: Entity<AlertsWatch>,
    /// Reads each repository's host for the model.
    hosts_watch: Entity<HostsWatch>,
    /// The Changes view, which the bottom pane draws in a tool's place.
    changes: Entity<ChangesView>,
    /// The Alerts view, which the bottom pane draws in a tool's place too.
    alerts: Entity<AlertsView>,
    /// This shell, for the saves a click asks for.
    this: WeakEntity<Shell>,
    feedback: Entity<Feedback>,
    /// The rail's Feedback button: a click toggles the pane, a hold
    /// captures.
    hold_button: Entity<HoldButton>,
    /// The overlay on the screenshot being annotated.
    annotator: Option<Entity<Annotator>>,
    engine: Option<Engine>,
    annotator_occlusion: Option<OcclusionGuard>,
    layout: Option<LayoutStore>,
    /// The right dock's width the user chose (a drag of its handle, or the
    /// saved layout).
    preferred_right: Pixels,
    /// Guard set around programmatic `DockArea::set_dock_size` calls so
    /// `on_dock_notified` distinguishes user drags cleanly.
    applying_layout: bool,
    /// The window's place and size as last observed (not updated while
    /// fullscreen).
    window_place: Option<SavedWindow>,
    /// What this shell last wrote, so an unchanged layout is not rewritten.
    last_saved_layout: Option<DockAreaState>,
    last_saved_window: Option<SavedWindow>,
    pending_save: Option<Task<()>>,
    focus: FocusHandle,
    focus_before_right: Option<WeakFocusHandle>,
    focus_before_bottom: Option<WeakFocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(options: ShellOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ShellOptions {
            model,
            link,
            layout,
            settings,
            system_appearance,
            theme_set,
            commands,
            app_state,
            command_timeout,
            updater,
            info_status_duration,
            tab_host,
            page_origin,
            connection_info,
            link_failure,
            intent_commands,
            feedback_commands,
            tool_commands,
            secret_commands,
            sign_in_commands,
            program_commands,
            monitor_commands,
            vocabulary_commands,
            chat_commands,
            host_commands,
            notifier,
            clock,
            feedback,
            workspace_name,
            workspace_is_remote,
            runtime_name,
            persistence,
            engine,
            isolation_chosen,
        } = options;
        let link = link.and_then(|cfg| {
            DaemonLink::start(cfg)
                .inspect_err(|err| tracing::warn!(kind = ?err.kind(), "cannot start daemon link"))
                .ok()
        });
        let tab_host = match tab_host {
            Some(factory) => factory(cx),
            None => Box::new(PlaceholderHost),
        };

        let saved = layout.as_ref().and_then(LayoutStore::load);
        let saved_right = saved
            .as_ref()
            .and_then(|saved| saved_dock(saved, DockPlacement::Right));
        let left = saved.as_ref().and_then(saved_left_pane).unwrap_or_default();
        let bottom = saved
            .as_ref()
            .and_then(saved_bottom_pane)
            .unwrap_or_default();
        let preferred_right = saved_right.map_or(DEFAULT_RIGHT_DOCK_SIZE, |right| right.size);
        let right_size = fit_right(left, preferred_right, window);
        if saved.is_some() {
            tracing::debug!(
                mode = ?left.mode,
                expanded_width = ?left.expanded_width,
                right = ?saved_right,
                ?right_size,
                ?bottom,
                "restoring the layout"
            );
        }
        let system_appearance = system_appearance.unwrap_or_else(|| Rc::new(OsAppearance));
        let appearance = AppearanceRuntime::new(
            theme_set.unwrap_or_else(ThemeSet::embedded),
            settings,
            system_appearance.current(cx),
        )
        .with_persistence(persistence.clone());
        let state = cx.new(|cx| {
            ShellState::new_with_persistence(
                model,
                appearance,
                link,
                left,
                commands,
                app_state,
                persistence.clone(),
                cx,
            )
        });
        let services = state.read(cx).services().clone();
        services.meta.update(cx, |meta, cx| {
            if let Some(name) = workspace_name {
                meta.set_workspace_name(name, cx);
            }
            meta.set_workspace_is_remote(workspace_is_remote, cx);
            if let Some(name) = runtime_name {
                meta.set_runtime_name(name, cx);
            }
        });
        let clock_compat = clock.clone();
        let intent_compat = intent_commands.clone();
        let feedback_compat = feedback_commands.clone();
        let tool_compat = tool_commands.clone();
        let secret_compat = secret_commands.clone();
        let sign_in_compat = sign_in_commands.clone();
        let program_compat = program_commands.clone();
        let monitor_compat = monitor_commands.clone();
        let vocabulary_compat = vocabulary_commands.clone();
        let host_compat = host_commands.clone();
        services.connection.update(cx, |conn, cx| {
            if let Some(timeout) = command_timeout {
                conn.set_command_timeout(timeout);
            }
            if let Some(source) = connection_info {
                conn.set_connection_info(source);
            }
            if let Some(source) = link_failure {
                conn.set_link_failure_source(source, &services, cx);
            }
            if let Some(commands) = intent_commands {
                conn.set_intent_commands(commands);
            }
            if let Some(commands) = feedback_commands {
                conn.set_feedback_commands(commands);
            }
            if let Some(commands) = tool_commands {
                conn.set_tool_commands(commands);
            }
            if let Some(commands) = secret_commands {
                conn.set_secret_commands(commands);
            }
            if let Some(commands) = sign_in_commands {
                conn.set_sign_in_commands(commands);
            }
            if let Some(commands) = program_commands {
                conn.set_program_commands(commands);
            }
            if let Some(commands) = monitor_commands {
                conn.set_monitor_commands(commands);
            }
            if let Some(commands) = vocabulary_commands {
                conn.set_vocabulary_commands(commands);
            }
            if let Some(commands) = chat_commands {
                conn.set_chat_commands(commands);
            }
            if let Some(commands) = host_commands {
                conn.set_host_commands(commands);
            }
            if let Some(hook) = isolation_chosen {
                conn.set_isolation_chosen(hook);
            }
            if let Some(clock) = clock {
                conn.set_clock(clock);
            }
        });
        state.update(cx, |compat, _| {
            if let Some(timeout) = command_timeout {
                compat.set_command_timeout(timeout);
            }
            if let Some(commands) = intent_compat {
                compat.set_intent_commands(commands);
            }
            if let Some(commands) = feedback_compat {
                compat.set_feedback_commands(commands);
            }
            if let Some(commands) = tool_compat {
                compat.set_tool_commands(commands);
            }
            if let Some(commands) = secret_compat {
                compat.set_secret_commands(commands);
            }
            if let Some(commands) = sign_in_compat {
                compat.set_sign_in_commands(commands);
            }
            if let Some(commands) = program_compat {
                compat.set_program_commands(commands);
            }
            if let Some(commands) = monitor_compat {
                compat.set_monitor_commands(commands);
            }
            if let Some(commands) = vocabulary_compat {
                compat.set_vocabulary_commands(commands);
            }
            if let Some(commands) = host_compat {
                compat.set_host_commands(commands);
            }
            if let Some(clock) = clock_compat {
                compat.set_clock(clock);
            }
        });
        services.chrome.update(cx, |chrome, cx| {
            chrome.set_updater(updater.unwrap_or_else(|| Rc::new(NoUpdater)), cx);
            if let Some(duration) = info_status_duration {
                chrome.set_info_status_duration(duration);
            }
            chrome.set_bottom_layout(bottom, cx);
        });
        let theme_state = services.appearance.read(cx).theme_state().clone();
        services.agents.update(cx, |agents, cx| {
            agents.set_tab_host(
                tab_host,
                page_origin.unwrap_or_else(|| DEFAULT_PAGE_ORIGIN.to_owned()),
                theme_state,
                cx,
            );
            agents.attach_tab_host(&*window, cx);
        });

        let appearance = services.appearance.clone();
        let right_surface: SurfaceOf = Rc::new(move |cx| {
            let native = appearance.read(cx).shared_native_theme();
            region_paint(native.as_deref(), Region::RightPane, cx).0
        });
        let mut skin = None;
        let dock = cx.new(|cx| {
            let own = DockSkin::new(cx);
            skin = Some(own.clone());
            DockArea::new(DOCK_AREA_ID, Some(LAYOUT_VERSION), window, cx)
                .with_renderer(Rc::new(ShellDockSkin::new(own, right_surface)))
        });
        if let Some(skin) = skin {
            skin.set_toggle_button_visible(false, cx);
        }
        let center = cx.new(|cx| CenterPanel::new(services.clone(), window, cx));
        let settings = cx.new(|cx| SettingsPane::new(services.clone(), window, cx));
        let intents = cx.new(|cx| IntentsPane::new(services.clone(), window, cx));
        let left_pane = cx.new(|cx| AgentsPane::new(services.clone(), window, cx));
        let feedback = cx.new(|cx| Feedback::new(feedback.unwrap_or_default(), cx));
        let feedback_pane =
            cx.new(|cx| FeedbackPane::new(services.clone(), feedback.clone(), window, cx));
        let hold_button = cx.new(|cx| {
            HoldButton::new(
                services.chrome.clone(),
                services.appearance.clone(),
                window,
                cx,
            )
        });
        let tool_panel = cx.new(|cx| ToolPanel::new(services.clone(), cx));
        let tool_panel_id = PanelId::from(tool_panel.entity_id());
        let record_panel = cx.new(|cx| RecordPanel::new(services.clone(), window, cx));
        let record_panel_id = PanelId::from(record_panel.entity_id());
        let bottom_pane = cx.new(|cx| BottomPane::new(services.clone(), cx));
        let runs_watch = cx.new(|cx| ActionRunsWatch::new(services.clone(), cx));
        let alerts_watch = cx.new(|cx| AlertsWatch::new(services.clone(), notifier, cx));
        let hosts_watch = cx.new(|cx| HostsWatch::new(services.clone(), cx));
        let changes = cx.new(|cx| ChangesView::new(services.clone(), runs_watch.clone(), cx));
        let alerts = cx.new(|cx| AlertsView::new(services.clone(), alerts_watch.clone(), cx));
        let right_panels = vec![
            (RailEntry::Settings, PanelId::from(settings.entity_id())),
            (
                RailEntry::Feedback,
                PanelId::from(feedback_pane.entity_id()),
            ),
            (RailEntry::Intents, PanelId::from(intents.entity_id())),
        ];
        let shown = panel_of(&right_panels, services.chrome.read(cx).right_entry());
        dock.update(cx, |area, cx| {
            let center = DockLayout::tabs().panel_view(panel_handle(center.clone()), cx);
            let right = DockLayout::tabs()
                .panel_view(panel_handle(settings.clone()), cx)
                .panel_view(panel_handle(feedback_pane), cx)
                .panel_view(panel_handle(intents.clone()), cx)
                .panel_view(panel_handle(tool_panel.clone()), cx)
                .panel_view(panel_handle(record_panel.clone()), cx);
            area.set_center(center, window, cx);
            area.set_dock(DockPlacement::Right, right, window, cx);
            area.set_dock_size(DockPlacement::Right, right_size, window, cx);
            area.set_locked(true, window, cx);
            if let Some(shown) = shown {
                area.select_panel(shown, window, cx);
            }
            if saved_right.is_some_and(|right| !right.open) {
                area.toggle_dock(DockPlacement::Right, window, cx);
            }
            let open = area.is_dock_open(DockPlacement::Right);
            services
                .chrome
                .update(cx, |chrome, cx| chrome.set_right_dock_open(open, cx));
        });

        let weak_appearance = services.appearance.downgrade();
        let follow_os = system_appearance.observe(
            window,
            Box::new(move |appearance, cx| {
                let _ = weak_appearance.update(cx, |state, cx| {
                    state.set_system_appearance(appearance, cx);
                });
            }),
        );
        let subscriptions = vec![
            follow_os,
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.agents, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe_in(&services.plugins, window, |this, _, window, cx| {
                this.runs_watch
                    .update(cx, |watch, cx| watch.tell_news(window, cx));
                this.materialize_bottom_tool(window, cx);
                this.materialize_right_tool(window, cx);
                cx.notify();
            }),
            cx.observe_in(&services.chrome, window, |this, _, window, cx| {
                this.materialize_bottom_tool(window, cx);
                this.materialize_right_tool(window, cx);
                cx.notify();
            }),
            cx.subscribe(&dock, |this, _, event: &DockEvent, cx| {
                if matches!(event, DockEvent::LayoutChanged) {
                    tracing::trace!("dock layout changed");
                    this.schedule_layout_save(cx);
                    cx.notify();
                }
            }),
            cx.observe_in(&dock, window, |this, _, window, cx| {
                this.on_dock_notified(window, cx);
            }),
            cx.subscribe_in(
                &services.chrome,
                window,
                |this, _, event: &ChromeEvent, window, cx| match event {
                    ChromeEvent::LeftPaneChanged => {
                        this.refit_right_dock(window, cx);
                        this.schedule_layout_save(cx);
                        cx.notify();
                    }
                    ChromeEvent::Reveal(entry) => {
                        tracing::debug!(source = "reveal", ?entry, "rail show");
                        this.show_rail_entry(*entry, window, cx);
                        cx.notify();
                    }
                    ChromeEvent::OpenIntent(id) => {
                        tracing::debug!(source = "open intent", intent = %id, "rail show");
                        this.show_rail_entry(RailEntry::Intents, window, cx);
                        let id = *id;
                        this.intents.update(cx, |pane, cx| {
                            pane.open_screen(IntentScreen::Detail(id), window, cx)
                        });
                        cx.notify();
                    }
                    ChromeEvent::FocusSettings(_) => {}
                    ChromeEvent::RightDockChanged | ChromeEvent::BottomPaneChanged => {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &services.agents,
                window,
                |_, _, event: &WorkspaceAgentsEvent, window, cx| match event {
                    WorkspaceAgentsEvent::TabOpenFailed(text) => {
                        notify_tab_failure(text.clone(), window, cx);
                    }
                    _ => {
                        // A stored message is the chats domain's.
                    }
                },
            ),
            cx.subscribe_in(
                &services.plugins,
                window,
                |this, _, event: &PluginsEvent, window, cx| match event {
                    PluginsEvent::ShowRecord => {
                        this.show_record(window, cx);
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(&hold_button, window, |this, _, event: &HoldEvent, window, cx| {
                match event {
                    HoldEvent::Clicked => {
                        tracing::debug!(source = "rail", entry = ?RailEntry::Feedback, "rail select");
                        this.select_rail_entry(RailEntry::Feedback, window, cx);
                    }
                    HoldEvent::Completed => {
                        tracing::debug!(source = "rail", "feedback capture");
                        this.feedback
                            .update(cx, |feedback, cx| feedback.capture(window, cx));
                    }
                }
            }),
            cx.subscribe_in(&feedback, window, |this, _, event: &FeedbackEvent, window, cx| {
                match event {
                    FeedbackEvent::RevealPane => {
                        tracing::debug!(source = "feedback", "rail show");
                        this.show_rail_entry(RailEntry::Feedback, window, cx);
                        cx.notify();
                    }
                    FeedbackEvent::OpenAnnotator(id) => {
                        this.open_annotator(id.clone(), window, cx)
                    }
                    FeedbackEvent::CloseAnnotator => {
                        // What the pane gives the focus back to is where it
                        // was before the annotator, not the shell, which only
                        // holds it on the way.
                        let before = this.focus_before_right.take();
                        this.close_annotator(window, cx);
                        // Back to the pane, where the screenshot's card is.
                        tracing::debug!(source = "feedback", "rail show");
                        this.show_rail_entry(RailEntry::Feedback, window, cx);
                        this.focus_before_right = before;
                        cx.notify();
                    }
                }
            }),
            // A bottom tool's Close.
            cx.subscribe_in(
                &bottom_pane,
                window,
                |this, _, event: &ToolViewEvent, window, cx| match event {
                    ToolViewEvent::Close => this.close_bottom_pane(window, cx),
                },
            ),
            // Changes' Close.
            cx.subscribe_in(
                &changes,
                window,
                |this, _, event: &ToolViewEvent, window, cx| match event {
                    ToolViewEvent::Close => this.close_bottom_pane(window, cx),
                },
            ),
            // Alerts' Close.
            cx.subscribe_in(
                &alerts,
                window,
                |this, _, event: &ToolViewEvent, window, cx| match event {
                    ToolViewEvent::Close => this.close_bottom_pane(window, cx),
                },
            ),
            // Toggles made by the dock skin itself; the shell's own entry
            // points log theirs.
            cx.subscribe(&dock, |this, _, event: &DockToggleEvent, cx| {
                tracing::debug!(
                    source = "dock",
                    placement = ?event.placement(),
                    open = event.is_open(),
                    "dock toggled"
                );
                this.tell_right_dock_open(cx);
                cx.notify();
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                // The dock's room changed with the window.
                this.refit_right_dock(window, cx);
                let place = window_place(window, cx);
                if place.is_some() && place != this.window_place {
                    this.window_place = place;
                    this.schedule_layout_save(cx);
                }
            }),
            // A hidden right dock is no longer drawn (and a compact left pane
            // may drop a focused child), so if it held focus the window has
            // none and keys dispatch from the Kit's `Root`, above the shell's
            // key context: the shortcuts would stop working. Take focus back.
            // While the annotator covers the window, the focus goes back
            // to it: the shell under it handles none of its keys then.
            cx.on_focus_lost(window, |this, window, cx| {
                if let Some(annotator) = &this.annotator {
                    tracing::debug!("focus lost; returning it to the annotator");
                    annotator.read(cx).focus_handle(cx).focus(window, cx);
                    return;
                }
                tracing::debug!("focus lost; returning it to the shell");
                this.focus.focus(window, cx);
            }),
            // The app quits (a signal, or the system's own Quit) with the
            // window still open.
            cx.on_app_quit(|this, cx| {
                this.shut_down(None, cx);
                let persistence = this.persistence.clone();
                async move {
                    if let Some(persistence) = persistence {
                        let _ = persistence.flush_async(Duration::from_secs(2)).await;
                    }
                }
            }),
            // Closing the window (and Quit, which closes it first) releases
            // the shell before the app quits.
            cx.on_release(|this, cx| this.shut_down(None, cx)),
            // Every opening and closing of the right dock (the rail, a
            // shortcut, a reveal, a drag of its edge) ends with a layout
            // event: the state hears whether it is open.
            cx.subscribe(&dock, |this, _, _: &DockEvent, cx| {
                this.tell_right_dock_open(cx)
            }),
        ];

        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut shell = Self {
            state,
            services,
            persistence,
            dock,
            right_panels,
            left_pane,
            center,
            settings,
            workspace_card: None,
            intents,
            tool_panel,
            tool_panel_id,
            record_panel,
            record_panel_id,
            bottom_pane,
            runs_watch,
            alerts_watch,
            hosts_watch,
            changes,
            alerts,
            this: cx.weak_entity(),
            feedback,
            hold_button,
            annotator: None,
            engine,
            annotator_occlusion: None,
            layout,
            preferred_right,
            applying_layout: false,
            window_place: window_place(window, cx),
            last_saved_layout: None,
            last_saved_window: None,
            pending_save: None,
            focus,
            focus_before_right: None,
            focus_before_bottom: None,
            _subscriptions: subscriptions,
        };
        shell.materialize_bottom_tool(window, cx);
        shell.materialize_right_tool(window, cx);
        shell
    }

    pub fn state(&self) -> &Entity<ShellState> {
        &self.state
    }

    pub fn services(&self) -> &ShellServices {
        &self.services
    }

    /// The watch that reads the daemon's monitors and open alerts.
    pub fn alerts_watch(&self) -> &Entity<AlertsWatch> {
        &self.alerts_watch
    }

    /// The watch that reads each repository's host.
    pub fn hosts_watch(&self) -> &Entity<HostsWatch> {
        &self.hosts_watch
    }

    pub fn agents_pane(&self) -> &Entity<AgentsPane> {
        &self.left_pane
    }

    pub fn center_panel(&self) -> &Entity<CenterPanel> {
        &self.center
    }

    pub fn intents_pane(&self) -> &Entity<IntentsPane> {
        &self.intents
    }

    pub fn settings_pane(&self) -> &Entity<SettingsPane> {
        &self.settings
    }

    /// Attaches observers to child entities (`HoldButton`, `RecordPanel`,
    /// `BottomPane`, and all `SettingsPane` child sections) to verify pure
    /// `render()` emits zero child `cx.notify()` calls.
    pub fn observe_render_children(
        &self,
        on_notify: impl Fn() + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subs = self
            .settings
            .update(cx, |s, cx| s.observe_child_sections(on_notify.clone(), cx));
        let f1 = on_notify.clone();
        subs.push(cx.observe(&self.hold_button, move |_, _, _| f1()));
        let f2 = on_notify.clone();
        subs.push(cx.observe(&self.record_panel, move |_, _, _| f2()));
        let f3 = on_notify;
        subs.push(cx.observe(&self.bottom_pane, move |_, _, _| f3()));
        subs
    }

    /// Draws `card` at the top of the left pane, above the agents, in both modes.
    pub fn set_workspace_card(&mut self, card: AnyView, cx: &mut Context<Self>) {
        self.workspace_card = Some(card);
        cx.notify();
    }

    /// Gives the shell the focus, as it takes it when built: its keys act
    /// again (the start page closed over it).
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// The feedback draft and its capture sequence.
    pub fn feedback(&self) -> &Entity<Feedback> {
        &self.feedback
    }

    /// The rail's Feedback button.
    pub fn hold_button(&self) -> &Entity<HoldButton> {
        &self.hold_button
    }

    /// The annotator, while a screenshot is annotated.
    pub fn annotator(&self) -> Option<&Entity<Annotator>> {
        self.annotator.as_ref()
    }

    /// Covers the window with the annotator on screenshot `id`, focused. It
    /// ends on the Feedback pane, so where the focus was, when that is
    /// outside the right panes, is remembered as [`Shell::show_rail_entry`]
    /// does: closing the pane afterwards gives it back.
    fn open_annotator(&mut self, id: AttachmentId, window: &mut Window, cx: &mut Context<Self>) {
        if self.annotator.is_none() && !self.right_pane_has_focus(window, cx) {
            self.focus_before_right = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.close_annotator(window, cx);
        let feedback = self.feedback.clone();
        let appearance = self.services.appearance.clone();
        let annotator = cx.new(|cx| Annotator::new(feedback, appearance, id, window, cx));
        annotator.read(cx).focus_handle(cx).focus(window, cx);
        self.annotator = Some(annotator);
        self.annotator_occlusion = self
            .engine
            .as_ref()
            .map(|engine| engine.occlude(OverlayLayer::Annotator));
        cx.notify();
    }

    /// Takes the annotator away, its picture out of the window's atlas, and
    /// gives the focus back to the shell.
    fn close_annotator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.annotator_occlusion = None;
        let Some(annotator) = self.annotator.take() else {
            return;
        };
        annotator.update(cx, |annotator, cx| annotator.release(window, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Ends this shell's work; harmless to call again. Saves the layout now
    /// (a debounced save is dropped), shuts its tabs down (on
    /// [`ShellTabs`](crate::engine::ShellTabs): closes them on the engine)
    /// and stops its daemon link (the daemon keeps running).
    ///
    /// `window` is the window the shell leaves while it stays open (a switch
    /// of Workspaces): this shell's pictures leave its atlas, the annotator's
    /// and the feedback draft's thumbnails. A window that closes takes them
    /// with it, so quitting and closing pass `None`.
    pub fn shut_down(&mut self, window: Option<&mut Window>, cx: &mut App) {
        self.annotator_occlusion = None;
        self.pending_save = None;
        self.save_layout(cx);
        self.services
            .command_host
            .update(cx, |host, _| host.clear());
        if let Some(window) = window {
            if let Some(annotator) = self.annotator.take() {
                annotator.update(cx, |annotator, cx| annotator.release(window, cx));
            }
            let images = self
                .feedback
                .update(cx, |feedback, _| feedback.take_images());
            for image in images {
                // `Some(window)`: the window being updated is skipped otherwise.
                cx.drop_image(image, Some(window));
            }
        }
        self.shut_down_tabs(cx);
        self.services
            .connection
            .update(cx, |conn, cx| conn.stop_link(cx));
    }

    /// Shuts the tab host down (once, whichever of quit and close comes
    /// first).
    fn shut_down_tabs(&self, cx: &mut App) {
        self.services
            .agents
            .update(cx, |agents, _| agents.shut_down_tabs());
    }

    pub fn dock(&self) -> &Entity<DockArea> {
        &self.dock
    }

    /// The rail entry whose view is on screen: the state's right entry while
    /// the right dock is open and shows it, else `None` (the dock is closed,
    /// or shows a right tool).
    pub fn rail_active(&self, cx: &App) -> Option<RailEntry> {
        let RightView::Entry(entry) = self.services.chrome.read(cx).right_view(cx) else {
            return None;
        };
        self.dock
            .read(cx)
            .is_dock_open(entry.placement())
            .then_some(entry)
    }

    /// The rail's click: selecting the entry on screen closes its dock;
    /// selecting another shows it ([`Shell::show_rail_entry`]). A closed
    /// pane that held the focus gives it back to where it was before the
    /// pane took it, or to the shell when that is no longer drawn.
    pub fn select_rail_entry(&mut self, entry: RailEntry, window: &mut Window, cx: &mut App) {
        if self.rail_active(cx) == Some(entry) {
            let had_focus = self.right_pane_has_focus(window, cx);
            self.dock.update(cx, |area, cx| {
                area.toggle_dock(entry.placement(), window, cx)
            });
            if had_focus {
                self.restore_focus_after_right_pane(window, cx);
            }
        } else {
            self.show_rail_entry(entry, window, cx);
        }
    }

    /// Whether the focus is inside one of the right panes, the Tool and the
    /// Record panel among them.
    fn right_pane_has_focus(&self, window: &Window, cx: &App) -> bool {
        let dock = self.dock.read(cx);
        let panels = self.right_panels.iter().map(|(_, panel)| *panel);
        let others = [self.tool_panel_id, self.record_panel_id];
        panels.chain(others).any(|panel| {
            dock.panel(panel)
                .is_some_and(|pane| pane.focus_handle(cx).contains_focused(window, cx))
        })
    }

    /// Puts the focus back where it was before a right pane took it; on the
    /// shell when that element is gone or no longer drawn.
    fn restore_focus_after_right_pane(&mut self, window: &mut Window, cx: &mut App) {
        let before = self
            .focus_before_right
            .take()
            .and_then(|weak| weak.upgrade())
            .filter(|focus| focus.is_rendered(window));
        tracing::debug!(
            restored = before.is_some(),
            "the right pane closed with the focus"
        );
        before
            .unwrap_or_else(|| self.focus.clone())
            .focus(window, cx);
    }

    /// Shows `entry`'s pane: makes it the state's right entry, displays its
    /// panel in the dock's group, opens the dock if it is closed, fits the
    /// dock to the window and focuses the pane (remembering where the focus
    /// was, when that is outside the right panes). Never closes the dock.
    pub fn show_rail_entry(&mut self, entry: RailEntry, window: &mut Window, cx: &mut App) {
        let Some(panel) = panel_of(&self.right_panels, entry) else {
            tracing::error!(?entry, "no pane for this rail entry");
            return;
        };
        // Switching from one right pane to another keeps what was
        // remembered when the first took the focus.
        if !self.right_pane_has_focus(window, cx) {
            self.focus_before_right = window.focused(cx).map(|focus| focus.downgrade());
        }
        let placement = entry.placement();
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_right_view(RightView::Entry(entry), cx)
        });
        self.dock.update(cx, |area, cx| {
            // The panel's `visible` follows the state; selecting it also
            // redraws the group, which the state change alone does not.
            area.select_panel(panel, window, cx);
            if !area.is_dock_open(placement) {
                area.toggle_dock(placement, window, cx);
            }
        });
        self.refit_right_dock(window, cx);
        let focus = self
            .dock
            .read(cx)
            .panel(panel)
            .map(|pane| pane.focus_handle(cx));
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    /// The rail's click on a plugin tool. A tool the model does not list
    /// (its plugin went away since the rail was drawn) does nothing. A bottom
    /// tool shown in the bottom pane already closes the pane (not while
    /// Changes is drawn over it: the tool is shown then); another becomes
    /// the bottom tool, the pane opens on it and its view takes the focus. A
    /// right tool shown in the right dock already closes the dock; another
    /// is shown there as [`Shell::show_rail_entry`] shows an entry. Closing
    /// either with the focus inside gives the focus back to where it was
    /// before, or to the shell.
    pub fn select_tool(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        let Some(tool) = self.services.plugins.read(cx).plugins().tool(id) else {
            tracing::debug!("the tool is not listed; nothing to show");
            return;
        };
        match placement(tool) {
            Placement::Bottom => {
                let chrome = self.services.chrome.read(cx);
                let shown = !chrome.changes_shown()
                    && !chrome.alerts_shown()
                    && self.bottom_pane_shown(cx)
                    && chrome.bottom_tool().as_deref() == Some(id);
                if shown {
                    self.close_bottom_pane(window, cx);
                } else {
                    self.show_bottom_tool(id, window, cx);
                }
            }
            Placement::Right => {
                let shown = self.services.chrome.read(cx).right_view(cx)
                    == RightView::Tool(id.to_owned())
                    && self.dock.read(cx).is_dock_open(DockPlacement::Right);
                if shown {
                    let had_focus = self.right_pane_has_focus(window, cx);
                    self.dock.update(cx, |area, cx| {
                        area.toggle_dock(DockPlacement::Right, window, cx)
                    });
                    if had_focus {
                        self.restore_focus_after_right_pane(window, cx);
                    }
                } else {
                    self.show_right_tool(id, window, cx);
                }
            }
        }
    }

    pub fn bottom_pane_shown(&self, cx: &App) -> bool {
        let chrome = self.services.chrome.read(cx);
        let bottom = chrome.bottom_layout();
        bottom.open
            && (chrome.changes_shown()
                || chrome.alerts_shown()
                || self.shown_bottom_tool(cx).is_some())
    }

    pub fn changes_shown(&self) -> bool {
        self.services.hooks.bottom.get().open && self.services.hooks.changes_shown.get()
    }

    /// The bottom pane is open on the Alerts entry.
    pub fn alerts_shown(&self) -> bool {
        self.services.hooks.bottom.get().open && self.services.hooks.alerts_shown.get()
    }

    /// Whether the focus is inside the bottom pane: a tool's view, Changes
    /// or Alerts.
    fn bottom_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.bottom_pane.read(cx).contains_focus(window, cx)
            || self
                .changes
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
            || self
                .alerts
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
    }

    pub fn select_changes(&mut self, window: &mut Window, cx: &mut App) {
        if self.changes_shown() {
            self.close_bottom_pane(window, cx);
            return;
        }
        if !self.bottom_has_focus(window, cx) {
            self.focus_before_bottom = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_changes_shown(true, cx);
            let mut bottom = chrome.bottom_layout();
            if !bottom.open {
                bottom.open = true;
                chrome.set_bottom_layout(bottom, cx);
            }
        });
        self.request_layout_save(cx);
        self.changes.read(cx).focus_handle(cx).focus(window, cx);
        self.notify(cx);
    }

    /// The rail's click on Alerts: it closes the pane while Alerts is shown;
    /// otherwise Alerts takes the bottom pane (from Changes or a tool), opens
    /// it and its view takes the focus.
    pub fn select_alerts(&mut self, window: &mut Window, cx: &mut App) {
        if self.alerts_shown() {
            self.close_bottom_pane(window, cx);
            return;
        }
        if !self.bottom_has_focus(window, cx) {
            self.focus_before_bottom = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_alerts_shown(true, cx);
            let mut bottom = chrome.bottom_layout();
            if !bottom.open {
                bottom.open = true;
                chrome.set_bottom_layout(bottom, cx);
            }
        });
        self.request_layout_save(cx);
        self.alerts.read(cx).focus_handle(cx).focus(window, cx);
        self.notify(cx);
    }

    fn shown_bottom_tool(&self, cx: &App) -> Option<String> {
        let id = self.services.chrome.read(cx).bottom_tool()?;
        let tool = self.services.plugins.read(cx).plugins().tool(&id)?;
        (placement(tool) == Placement::Bottom).then_some(id)
    }

    fn materialize_bottom_tool(&mut self, window: &mut Window, cx: &mut App) {
        let chrome = self.services.chrome.read(cx);
        let open = chrome.bottom_layout().open && !chrome.changes_shown() && !chrome.alerts_shown();
        if !open {
            return;
        }
        let Some(id) = self.shown_bottom_tool(cx) else {
            return;
        };
        if self.bottom_pane.read(cx).existing(&id).is_none() {
            let _ = self
                .bottom_pane
                .update(cx, |pane, cx| pane.view(&id, window, cx));
        }
    }

    fn materialize_right_tool(&mut self, window: &mut Window, cx: &mut App) {
        let RightView::Tool(id) = self.services.chrome.read(cx).right_view(cx) else {
            return;
        };
        if self.tool_panel.read(cx).existing(&id).is_none() {
            let _ = self
                .tool_panel
                .update(cx, |panel, cx| panel.view(&id, window, cx));
        }
    }

    pub fn bottom_layout(&self) -> BottomPaneLayout {
        self.services.hooks.bottom.get()
    }

    pub fn shown_tools(&self, cx: &App) -> Vec<String> {
        let mut shown = Vec::new();
        let chrome = self.services.chrome.read(cx);
        if chrome.bottom_layout().open && !chrome.changes_shown() && !chrome.alerts_shown() {
            shown.extend(self.shown_bottom_tool(cx));
        }
        if let RightView::Tool(id) = chrome.right_view(cx) {
            if self.dock.read(cx).is_dock_open(DockPlacement::Right) {
                shown.push(id);
            }
        }
        shown
    }

    pub fn tool_view(&self, id: &str, cx: &App) -> Option<Entity<ToolView>> {
        self.bottom_pane
            .read(cx)
            .existing(id)
            .or_else(|| self.tool_panel.read(cx).existing(id))
    }

    fn show_bottom_tool(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        if !self.bottom_has_focus(window, cx) {
            self.focus_before_bottom = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_changes_shown(false, cx);
            chrome.set_alerts_shown(false, cx);
            chrome.set_bottom_tool(id.to_owned(), cx);
            let mut bottom = chrome.bottom_layout();
            if !bottom.open {
                bottom.open = true;
                chrome.set_bottom_layout(bottom, cx);
            }
        });
        self.request_layout_save(cx);
        let view = self
            .bottom_pane
            .update(cx, |pane, cx| pane.view(id, window, cx));
        view.read(cx).focus_handle(cx).focus(window, cx);
        self.notify(cx);
    }

    fn close_bottom_pane(&mut self, window: &mut Window, cx: &mut App) {
        let mut bottom = self.services.chrome.read(cx).bottom_layout();
        if !bottom.open {
            return;
        }
        let had_focus = self.bottom_has_focus(window, cx);
        bottom.open = false;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_bottom_layout(bottom, cx));
        self.request_layout_save(cx);
        if had_focus {
            let before = self
                .focus_before_bottom
                .take()
                .and_then(|weak| weak.upgrade())
                .filter(|focus| focus.is_rendered(window));
            tracing::debug!(
                restored = before.is_some(),
                "the bottom pane closed with the focus"
            );
            before
                .unwrap_or_else(|| self.focus.clone())
                .focus(window, cx);
        }
        self.notify(cx);
    }

    /// Shows the right tool `id` in the right dock's Tool panel, as
    /// [`Shell::show_rail_entry`] shows an entry's pane.
    fn show_right_tool(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        if !self.right_pane_has_focus(window, cx) {
            self.focus_before_right = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_right_view(RightView::Tool(id.to_owned()), cx)
        });
        self.tool_panel
            .update(cx, |panel, cx| panel.view(id, window, cx));
        let panel = self.tool_panel_id;
        self.dock.update(cx, |area, cx| {
            area.select_panel(panel, window, cx);
            if !area.is_dock_open(DockPlacement::Right) {
                area.toggle_dock(DockPlacement::Right, window, cx);
            }
        });
        self.refit_right_dock(window, cx);
        self.tool_panel.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn show_record(&mut self, window: &mut Window, cx: &mut App) {
        let had_focus = self.right_pane_has_focus(window, cx);
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_right_view(RightView::Record, cx)
        });
        let panel = self.record_panel_id;
        self.dock.update(cx, |area, cx| {
            area.select_panel(panel, window, cx);
            if !area.is_dock_open(DockPlacement::Right) {
                area.toggle_dock(DockPlacement::Right, window, cx);
            }
        });
        self.refit_right_dock(window, cx);
        if had_focus {
            self.record_panel
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
    }

    /// Redraws this shell, from a call that has only the app (and may run
    /// inside this shell's own update).
    fn notify(&self, cx: &mut App) {
        cx.notify(self.this.entity_id());
    }

    /// Asks for [`Shell::schedule_layout_save`] from a call that has only
    /// the app: after the current update, which holds this shell.
    fn request_layout_save(&self, cx: &mut App) {
        let this = self.this.clone();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.schedule_layout_save(cx));
        });
    }

    /// Follows a drag of the bottom pane's top edge. `event.bounds` is the
    /// column of the dock area and the pane, whose bottom is the pane's. A
    /// move without the left button held ends the drag, as the left pane's
    /// does.
    fn on_bottom_pane_drag(
        &mut self,
        event: &DragMoveEvent<BottomPaneResize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.event.pressed_button != Some(MouseButton::Left) {
            tracing::debug!("bottom pane resize ended without a mouse-up");
            cx.stop_active_drag(window);
            return;
        }
        let wanted = event.bounds.bottom() - event.event.position.y;
        // The same fit as drawing: the dock area keeps its minimum.
        let mut bottom = self.services.chrome.read(cx).bottom_layout();
        let height =
            bottom_pane_extent(wanted, event.bounds.size.height).max(MIN_BOTTOM_PANE_HEIGHT);
        if height != bottom.height {
            tracing::trace!(?height, "bottom pane height");
            bottom.height = height;
            self.services
                .chrome
                .update(cx, |chrome, cx| chrome.set_bottom_layout(bottom, cx));
            self.schedule_layout_save(cx);
            cx.notify();
        }
    }

    fn refit_right_dock(&mut self, window: &mut Window, cx: &mut App) {
        let left = self.services.chrome.read(cx).left_pane_layout();
        let fitted = fit_right(left, self.preferred_right, window);
        self.applying_layout = true;
        self.dock.update(cx, |area, cx| {
            let Some(right) = area.dock_size(DockPlacement::Right) else {
                return;
            };
            if fitted != right {
                tracing::debug!(
                    ?right,
                    ?fitted,
                    "fitting the right dock beside the left pane"
                );
                area.set_dock_size(DockPlacement::Right, fitted, window, cx);
            }
        });
        self.applying_layout = false;
    }

    fn on_dock_notified(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.applying_layout {
            return;
        }
        let dock = self.dock.read(cx);
        if !dock.is_dock_open(DockPlacement::Right) {
            return;
        }
        let Some(size) = dock.dock_size(DockPlacement::Right) else {
            return;
        };
        let left = self.services.chrome.read(cx).left_pane_layout();
        let expected = fit_right(left, self.preferred_right, window);
        if size == expected || size == self.preferred_right {
            return;
        }
        let fitted = fit_right(left, size, window);
        tracing::debug!(?size, ?fitted, "the right dock was resized by the user");
        self.preferred_right = fitted;
        if fitted != size {
            self.applying_layout = true;
            self.dock.update(cx, |area, cx| {
                area.set_dock_size(DockPlacement::Right, fitted, window, cx)
            });
            self.applying_layout = false;
        }
        self.schedule_layout_save(cx);
    }

    fn on_toggle_agents(&mut self, _: &ToggleAgentsPane, _: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(source = "shortcut", "left pane toggle");
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.toggle_left_pane(cx));
    }

    /// The width `left` is drawn at in `window`: fitted beside the right
    /// dock so the center keeps its minimum, never zero.
    fn fitted_left_width(&self, left: LeftPaneLayout, window: &Window, cx: &App) -> Pixels {
        let dock = self.dock.read(cx);
        let right_extent = if dock.is_dock_open(DockPlacement::Right) {
            dock.dock_size(DockPlacement::Right).unwrap_or(px(0.))
        } else {
            px(0.)
        };
        let available = window.viewport_size().width - px(RAIL_WIDTH);
        left_pane_extent(left, right_extent, available)
    }

    /// Follows a drag of the left pane's edge (expanded only). A move without
    /// the left button held means the mouse-up was missed: the drag ends
    /// there, so the pane never keeps following the pointer.
    fn on_left_pane_drag(
        &mut self,
        event: &DragMoveEvent<LeftPaneResize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.event.pressed_button != Some(MouseButton::Left) {
            tracing::debug!("left pane resize ended without a mouse-up");
            cx.stop_active_drag(window);
            return;
        }
        let mut layout = self.services.chrome.read(cx).left_pane_layout();
        if layout.mode != LeftPaneMode::Expanded {
            return;
        }
        layout.expanded_width = event.event.position.x - event.bounds.left();
        // The same fit as drawing: the center keeps its minimum width.
        let width = self.fitted_left_width(layout, window, cx);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_left_expanded_width(width, cx));
    }

    fn on_close_active_tab(&mut self, _: &CloseActiveTab, _: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.services.agents.read(cx).active_tab() else {
            return;
        };
        tracing::debug!(source = "shortcut", agent = %active, "close tab");
        ShellDispatcher::dispatch(&self.services, Action::CloseTab(active), cx);
    }

    fn on_next_tab(&mut self, _: &NextTab, _: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(true, cx);
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, _: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(false, cx);
    }

    /// Activates the tab after (or before) the active one, wrapping around;
    /// nothing without a tab.
    fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = {
            let agents = self.services.agents.read(cx);
            let tabs = agents.tabs();
            let at = agents
                .active_tab()
                .and_then(|active| tabs.iter().position(|tab| *tab == active));
            match (tabs.len(), at) {
                (0, _) => None,
                (len, Some(at)) if forward => Some(tabs[(at + 1) % len]),
                (len, Some(at)) => Some(tabs[(at + len - 1) % len]),
                (len, None) => Some(tabs[if forward { 0 } else { len - 1 }]),
            }
        };
        if let Some(next) = next {
            tracing::debug!(source = "shortcut", agent = %next, "switch tab");
            ShellDispatcher::dispatch(&self.services, Action::OpenTab(next), cx);
        }
    }

    fn on_toggle_settings(
        &mut self,
        _: &ToggleSettingsPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", entry = ?RailEntry::Settings, "rail select");
        self.select_rail_entry(RailEntry::Settings, window, cx);
    }

    fn on_toggle_feedback(
        &mut self,
        _: &ToggleFeedbackPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", entry = ?RailEntry::Feedback, "rail select");
        self.select_rail_entry(RailEntry::Feedback, window, cx);
    }

    fn on_toggle_intents(
        &mut self,
        _: &ToggleIntentsPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", entry = ?RailEntry::Intents, "rail select");
        self.select_rail_entry(RailEntry::Intents, window, cx);
    }

    fn on_larger_text(&mut self, _: &LargerText, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .appearance
            .update(cx, |appearance, cx| appearance.step_text_scale(true, cx));
    }

    fn on_smaller_text(&mut self, _: &SmallerText, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .appearance
            .update(cx, |appearance, cx| appearance.step_text_scale(false, cx));
    }

    fn on_actual_text_size(&mut self, _: &ActualTextSize, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .appearance
            .update(cx, |appearance, cx| appearance.reset_text_scale(cx));
    }

    fn schedule_layout_save(&mut self, cx: &mut Context<Self>) {
        if self.layout.is_none() {
            return;
        }
        // Replacing the task cancels the previous wait: a debounce.
        self.pending_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LAYOUT_SAVE_DELAY).await;
            let _ = this.update(cx, |this, cx| this.save_layout(cx));
        }));
    }

    /// Writes the dock layout and the window bounds, each unless it equals
    /// what was last written. Uses background coalesced persistence when active.
    fn save_layout(&mut self, cx: &App) {
        let Some(store) = &self.layout else {
            return;
        };
        let chrome = self.services.chrome.read(cx);
        let state = with_bottom_pane(
            with_left_pane(
                with_right_preferred(self.dock.read(cx).dump(cx), self.preferred_right),
                chrome.left_pane_layout(),
            ),
            chrome.bottom_layout(),
        );
        if self.last_saved_layout.as_ref() != Some(&state) {
            if let Some(worker) = &self.persistence {
                match store.save_bytes(&state) {
                    Ok(bytes) => {
                        worker.enqueue(
                            store.home().to_path_buf(),
                            LAYOUT_FILE_NAME.to_string(),
                            bytes,
                            Some(Box::new(move |err| {
                                tracing::warn!(kind = ?err.kind(), "cannot save the dock layout");
                            })),
                        );
                        self.last_saved_layout = Some(state);
                    }
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "cannot serialize the dock layout");
                    }
                }
            } else {
                match store.save(&state) {
                    Ok(()) => {
                        tracing::debug!("saved the dock layout");
                        self.last_saved_layout = Some(state);
                    }
                    Err(e) => tracing::warn!(kind = ?e.kind(), "cannot save the dock layout"),
                }
            }
        }
        let Some(place) = &self.window_place else {
            return;
        };
        if self.last_saved_window.as_ref() != Some(place) {
            if let Some(worker) = &self.persistence {
                match store.save_window_bytes(place) {
                    Ok(bytes) => {
                        worker.enqueue(
                            store.home().to_path_buf(),
                            WINDOW_FILE_NAME.to_string(),
                            bytes,
                            Some(Box::new(move |err| {
                                tracing::warn!(kind = ?err.kind(), "cannot save the window bounds");
                            })),
                        );
                        self.last_saved_window = Some(place.clone());
                    }
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "cannot serialize the window bounds");
                    }
                }
            } else {
                match store.save_window(place) {
                    Ok(()) => {
                        tracing::debug!("saved the window bounds");
                        self.last_saved_window = Some(place.clone());
                    }
                    Err(e) => tracing::warn!(kind = ?e.kind(), "cannot save the window bounds"),
                }
            }
        }
    }

    fn tell_right_dock_open(&self, cx: &mut App) {
        let open = self.dock.read(cx).is_dock_open(DockPlacement::Right);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_right_dock_open(open, cx));
    }
}

/// The panel of `entry`'s pane in `panels`.
fn panel_of(panels: &[(RailEntry, PanelId)], entry: RailEntry) -> Option<PanelId> {
    panels
        .iter()
        .find(|(held, _)| *held == entry)
        .map(|(_, panel)| *panel)
}

/// The right dock's width for `preferred` beside the left pane `left` in
/// `window`. The left pane counts as drawn with the right dock at its minimum,
/// which is its remembered width unless the window is too small for both.
fn fit_right(left: LeftPaneLayout, preferred: Pixels, window: &Window) -> Pixels {
    let width = window.viewport_size().width;
    let left_drawn = left_pane_extent(left, MIN_DOCK_SIZE, width - px(RAIL_WIDTH));
    fitted_right_width(preferred, width, left_drawn)
}

/// The window's place and content size on its display, as saved (`None`
/// while fullscreen).
fn window_place(window: &Window, cx: &App) -> Option<SavedWindow> {
    let display = window
        .display(cx)
        .and_then(|display| display.uuid().ok())
        .map(|uuid| uuid.to_string());
    saved_window(window.window_bounds(), window.viewport_size(), display)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = cx.entity().downgrade();
        let on_select = move |entry, window: &mut Window, cx: &mut App| {
            tracing::debug!(source = "rail", ?entry, "rail select");
            let _ = shell.update(cx, |this, cx| this.select_rail_entry(entry, window, cx));
        };
        let shell = cx.entity().downgrade();
        let on_changes = {
            let shell = cx.entity().downgrade();
            move |window: &mut Window, cx: &mut App| {
                tracing::debug!(source = "rail", "changes select");
                let _ = shell.update(cx, |this, cx| this.select_changes(window, cx));
            }
        };
        let on_alerts = {
            let shell = cx.entity().downgrade();
            move |window: &mut Window, cx: &mut App| {
                tracing::debug!(source = "rail", "alerts select");
                let _ = shell.update(cx, |this, cx| this.select_alerts(window, cx));
            }
        };
        let on_tool = move |id: &str, window: &mut Window, cx: &mut App| {
            tracing::debug!(source = "rail", "rail select");
            let _ = shell.update(cx, |this, cx| this.select_tool(id, window, cx));
        };
        let chrome_weak = self.services.chrome.downgrade();
        let on_update = move |_: &mut Window, cx: &mut App| {
            tracing::debug!(source = "title bar", "update chip");
            let _ = chrome_weak.update(cx, |chrome, cx| chrome.install_update(cx));
        };
        let (expanded, left_layout, bottom, changes_shown, alerts_shown, update_state) = {
            let chrome = self.services.chrome.read(cx);
            (
                chrome.left_pane_mode() == LeftPaneMode::Expanded,
                chrome.left_pane_layout(),
                chrome.bottom_layout(),
                chrome.changes_shown(),
                chrome.alerts_shown(),
                chrome.update_state().clone(),
            )
        };
        let has_active_tab = self.services.agents.read(cx).active_tab().is_some();
        let annotating = self.annotator.is_some();
        let left_width = self.fitted_left_width(left_layout, window, cx);
        let native = self.services.appearance.read(cx).shared_native_theme();
        let rail_active = self.rail_active(cx);
        let shown = self.shown_tools(cx);
        let (tools, awaiting, (open_alerts, alerts_tone)) = {
            let plugins = self.services.plugins.read(cx);
            let tools = rail_tools_from_plugins(
                plugins.plugins(),
                plugins.monitors(),
                plugins.tool_icons(),
                &shown,
            );
            let runs = plugins.action_runs();
            let awaiting = if runs.known() { runs.awaiting() } else { 0 };
            (tools, awaiting, open_not_muted(plugins.monitors()))
        };
        // Pure read: BottomPane views are materialized eagerly on show / plugin sync.
        let bottom_view: Option<AnyView> = if bottom.open && changes_shown {
            Some(self.changes.clone().into())
        } else if bottom.open && alerts_shown {
            Some(self.alerts.clone().into())
        } else {
            bottom
                .open
                .then(|| self.shown_bottom_tool(cx))
                .flatten()
                .and_then(|id| self.bottom_pane.read(cx).existing(&id).map(Into::into))
        };
        let rem = window.rem_size();
        let main_row =
            window.viewport_size().height - title_bar_height(rem) - status_bar_height(rem);
        let bottom_height = bottom_pane_extent(bottom.height, main_row);
        let (left_surface, _) = region_paint(native.as_deref(), Region::LeftPane, cx);
        let left_pane = div()
            .id(LEFT_PANE_ID)
            .test_support()
            .relative()
            .flex_none()
            .h_full()
            .w(left_width)
            .overflow_hidden()
            .bg(left_surface)
            // The card, when set, then the agents pane in the rest.
            .child(
                v_flex()
                    .size_full()
                    .children(self.workspace_card.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(self.left_pane.clone()),
                    ),
            )
            // Only an expanded pane resizes; a compact one is a fixed strip.
            .when(expanded, |this| {
                this.child(
                    resize_handle(LEFT_PANE_RESIZE_ID, Axis::Horizontal)
                        .inside(HandleEdge::Trailing)
                        // No hairline between the pane and the center.
                        .with_appearance(unpainted_handle())
                        .on_drag(LeftPaneResize, |drag, _, _, cx| {
                            cx.stop_propagation();
                            cx.new(|_| drag.clone())
                        }),
                )
            });
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(left_pane)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .on_drag_move(cx.listener(Self::on_bottom_pane_drag))
                    .child(div().flex_1().min_h_0().w_full().child(self.dock.clone()))
                    .when_some(bottom_view, |this, view| {
                        this.child(bottom_pane(view, bottom_height))
                    }),
            )
            .child(rail(
                rail_active,
                on_select,
                self.hold_button.clone().into_any_element(),
                ChangesButton {
                    selected: changes_shown && bottom.open,
                    awaiting,
                },
                on_changes,
                AlertsButton {
                    selected: alerts_shown && bottom.open,
                    open: open_alerts,
                    tone: alerts_tone,
                },
                on_alerts,
                tools,
                on_tool,
                native.as_deref(),
                cx,
            ));
        let status_msg = {
            let chrome = self.services.chrome.read(cx);
            self.services.connection.read(cx).status_message(chrome, cx)
        };
        crate::views::overlay::sync_dialog_occlusion(window, cx);
        v_flex()
            .id("shell")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            // Not while the annotator covers the window: its keys and menu
            // items would act on what is hidden under it (macOS greys out an
            // item whose action has no handler). Quit is the app's.
            .when(!annotating, |this| {
                this.on_action(cx.listener(Self::on_toggle_agents))
                    .on_action(cx.listener(Self::on_toggle_settings))
                    .on_action(cx.listener(Self::on_toggle_feedback))
                    .on_action(cx.listener(Self::on_toggle_intents))
                    .on_action(cx.listener(Self::on_next_tab))
                    .on_action(cx.listener(Self::on_previous_tab))
            })
            // Only with a tab to close, so the menu's Close Tab is disabled
            // otherwise (macOS asks whether the action is available).
            .when(has_active_tab && !annotating, |this| {
                this.on_action(cx.listener(Self::on_close_active_tab))
            })
            // The text size is the whole window's, the annotator's too, so
            // its keys act while it is open.
            .on_action(cx.listener(Self::on_larger_text))
            .on_action(cx.listener(Self::on_smaller_text))
            .on_action(cx.listener(Self::on_actual_text_size))
            .on_drag_move(cx.listener(Self::on_left_pane_drag))
            .relative()
            .size_full()
            .child(title_bar(
                native.as_deref(),
                update_button(&update_state),
                on_update,
                cx,
            ))
            .child(body)
            .child(status_bar(status_msg, native.as_deref(), cx))
            // Last, so it covers everything above.
            .when_some(self.annotator.clone(), |this, annotator| {
                this.child(div().absolute().inset_0().occlude().child(annotator))
            })
    }
}
