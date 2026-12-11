//! Backward-compatible [`ShellState`] facade over [`ShellServices`].
//!
//! No production view observes `Entity<ShellState>`; views observe only the
//! narrow domain entities in [`ShellServices`]. Existing integration tests that
//! read `shell.state()` or subscribe to `ShellEvent` continue to work
//! transparently through this mirror.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use gpui_kit::{App, AppContext as _, Context, EventEmitter, Pixels};
use raw_window_handle::HasWindowHandle;
use smithagents_center_host::{CenterTabHost, PixelRect, TabId};
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::plugin::{PluginState, ResourceItem};
use smithagents_theme::native::NativeTheme;
use smithagents_theme::state::{AppearanceSettings, ThemeState};
use smithagents_theme::tokens::{Appearance, ThemeSet};
use tokio::sync::mpsc;

use crate::app_state::{AppState, AppStateKey, AppStateStore};
use crate::appearance::AppearanceRuntime;
use crate::layout_store::{LeftPaneLayout, MAX_LEFT_PANE_WIDTH, MIN_LEFT_PANE_WIDTH};
use crate::limits_vm::{runtime_info, LocalZone, RuntimeInfoVm};
use crate::link::{
    AgentCommands, DaemonLink, FeedbackCommands, HostCommands, IntentCommands, LinkFailure,
    MonitorCommands, ProgramCommands, SecretCommands, SignInCommands, ToolCommands,
    VocabularyCommands,
};
use crate::model::{Action, Connection, ShellModel};
use crate::persistence::PersistenceWorker;
use crate::tool_icons::IconCache;
use crate::tools_vm::{placement, Placement};
use crate::update::{UpdateState, Updater};
use crate::view_models::{
    connection_banner, status_to_show, BannerVm, LeftPaneMode, SettingsSection, StatusMessage,
};
use crate::views::command_slot::ShellCommandHost;
use crate::views::rail::RailEntry;
use crate::workspace_vm::THIS_COMPUTER_IN_SENTENCE;
use crate::workspaces::BUILT_IN_NAME;

use super::chats::ChatsState;
use super::domains::{
    AppStateHolder, AppearanceState, ChromeState, ConnectionState, FacadeGuard, HostsState,
    IntentsState, PluginsState, SecretsState, SharedHooks, ShellDispatcher, ShellServices,
    SignInsState, WorkspaceAgentsState, WorkspaceMeta,
};
use super::{Clock, LinkFailureSource, RightView, SelectedRecord};

/// What `ShellState` tells the shell (legacy event surface preserved for tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    LeftPaneChanged,
    Reveal(RailEntry),
    FocusSettings(SettingsSection),
    ThemeChanged,
    TabOpenFailed(String),
    OpenIntent(IntentId),
    ShowRecord,
}

pub struct ShellState {
    services: ShellServices,
    model: ShellModel,
    workspace_name: String,
    workspace_is_remote: bool,
    left_pane: LeftPaneLayout,
    tab_ids: HashMap<AgentId, TabId>,
    link: Option<Arc<DaemonLink>>,
    commands: Option<Rc<dyn AgentCommands>>,
    intent_commands: Option<Rc<dyn IntentCommands>>,
    feedback_commands: Option<Rc<dyn FeedbackCommands>>,
    tool_commands: Option<Rc<dyn ToolCommands>>,
    secret_commands: Option<Rc<dyn SecretCommands>>,
    sign_in_commands: Option<Rc<dyn SignInCommands>>,
    program_commands: Option<Rc<dyn ProgramCommands>>,
    monitor_commands: Option<Rc<dyn MonitorCommands>>,
    vocabulary_commands: Option<Rc<dyn VocabularyCommands>>,
    host_commands: Option<Rc<dyn HostCommands>>,
    tool_icons: IconCache,
    right_tool: Option<String>,
    selected_record: Option<SelectedRecord>,
    right_record: bool,
    clock: Option<Clock>,
    app_state_holder: Rc<RefCell<AppStateHolder>>,
    app_state: AppState,
    link_error: Option<LinkFailure>,
    theme_set: &'static ThemeSet,
    appearance_settings: AppearanceSettings,
    theme_state: ThemeState,
    native_theme: Option<Rc<NativeTheme>>,
    center_rect: Option<PixelRect>,
    error_watch_active: bool,
    status: Option<StatusMessage>,
    update: UpdateState,
    right_dock_open: bool,
    runtime_name: String,
    held: Option<String>,
}

impl EventEmitter<ShellEvent> for ShellState {}

#[allow(dead_code)]
impl ShellState {
    #[allow(dead_code)]
    pub(crate) fn new(
        model: ShellModel,
        appearance: AppearanceRuntime,
        link: Option<(DaemonLink, mpsc::Receiver<Action>)>,
        left_pane: LeftPaneLayout,
        commands: Option<Rc<dyn AgentCommands>>,
        app_state_store: Option<AppStateStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_persistence(
            model,
            appearance,
            link,
            left_pane,
            commands,
            app_state_store,
            None,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_with_persistence(
        model: ShellModel,
        appearance: AppearanceRuntime,
        link: Option<(DaemonLink, mpsc::Receiver<Action>)>,
        left_pane: LeftPaneLayout,
        commands: Option<Rc<dyn AgentCommands>>,
        app_state_store: Option<AppStateStore>,
        persistence: Option<Arc<PersistenceWorker>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let compat = cx.weak_entity();
        let hooks = Rc::new(SharedHooks::new());
        let app_state_holder = Rc::new(RefCell::new(AppStateHolder::new(
            app_state_store,
            persistence,
        )));
        let app_state = app_state_holder.borrow().state.clone();
        let theme_set = appearance.set();
        let appearance_settings = appearance.settings().clone();
        let (arc_link, actions_rx) = match link {
            Some((l, rx)) => (Some(Arc::new(l)), Some(rx)),
            None => (None, None),
        };

        let meta = cx.new(|_| WorkspaceMeta::new(hooks.clone(), Some(compat.clone())));
        let connection = cx.new(|_| {
            ConnectionState::new(
                arc_link.clone(),
                commands.clone(),
                hooks.clone(),
                meta.clone(),
                Some(compat.clone()),
            )
        });
        let appearance_entity = cx.new(|cx| AppearanceState::new(appearance, hooks.clone(), cx));
        let theme_state = appearance_entity.read(cx).theme_state().clone();
        let native_theme = appearance_entity.read(cx).shared_native_theme();
        let agents = cx.new(|_| {
            WorkspaceAgentsState::new(theme_state.clone(), app_state_holder.clone(), hooks.clone())
        });
        let intents = cx.new(|_| IntentsState::new());
        let plugins = cx.new(|_| PluginsState::new(hooks.clone()));
        let secrets = cx.new(|_| SecretsState::new());
        let sign_ins = cx.new(|_| SignInsState::new());
        let hosts = cx.new(|_| HostsState::new());
        let chrome =
            cx.new(|_| ChromeState::new(left_pane, app_state_holder.clone(), hooks.clone()));
        let command_host = cx.new(|_| ShellCommandHost::new());

        appearance_entity.update(cx, |a, _| {
            a.wire(chrome.downgrade(), agents.downgrade(), compat.clone());
        });
        agents.update(cx, |a, _| {
            a.wire(connection.downgrade(), chrome.downgrade(), compat.clone());
        });
        plugins.update(cx, |p, _| {
            p.wire(chrome.downgrade(), compat.clone());
        });
        chrome.update(cx, |c, _| {
            c.wire(connection.downgrade(), plugins.downgrade(), compat.clone());
        });

        connection.update(cx, |conn, _| conn.seed_from_model(&model));
        agents.update(cx, |a, _| a.seed_from_model(&model));
        intents.update(cx, |i, _| i.seed_from_model(&model));
        plugins.update(cx, |p, _| p.seed_from_model(&model));
        secrets.update(cx, |s, _| s.seed_from_model(&model));
        sign_ins.update(cx, |s, _| s.seed_from_model(&model));
        hosts.update(cx, |h, _| h.seed_from_model(&model));
        let chats = cx.new(|cx| ChatsState::new(&connection, &agents, cx));

        let services = ShellServices {
            meta,
            connection: connection.clone(),
            appearance: appearance_entity,
            agents,
            intents,
            plugins,
            secrets,
            sign_ins,
            hosts,
            chats,
            chrome,
            command_host,
            hooks: hooks.clone(),
        };

        let _guard = FacadeGuard::enter(&hooks);
        connection.update(cx, |conn, cx| {
            conn.start_background(actions_rx, services.clone(), cx);
        });
        drop(_guard);
        let link_error = connection.read(cx).link_error().cloned();
        let error_watch_active = connection.read(cx).is_polling_link_error();

        Self {
            services,
            model,
            workspace_name: BUILT_IN_NAME.to_owned(),
            workspace_is_remote: false,
            left_pane,
            tab_ids: HashMap::new(),
            link: arc_link,
            commands,
            intent_commands: None,
            feedback_commands: None,
            tool_commands: None,
            secret_commands: None,
            sign_in_commands: None,
            program_commands: None,
            monitor_commands: None,
            vocabulary_commands: None,
            host_commands: None,
            tool_icons: IconCache::default(),
            right_tool: None,
            selected_record: None,
            right_record: false,
            clock: None,
            app_state_holder,
            app_state,
            link_error,
            theme_set,
            appearance_settings,
            theme_state,
            native_theme,
            center_rect: None,
            error_watch_active,
            status: None,
            update: UpdateState::UpToDate,
            right_dock_open: true,
            runtime_name: THIS_COMPUTER_IN_SENTENCE.to_owned(),
            held: None,
        }
    }

    pub fn services(&self) -> &ShellServices {
        &self.services
    }

    pub fn model(&self) -> &ShellModel {
        &self.model
    }

    pub fn workspace_name(&self) -> &str {
        &self.workspace_name
    }

    #[allow(dead_code)]
    pub(crate) fn set_workspace_name(&mut self, name: String) {
        self.workspace_name = name;
    }

    pub fn workspace_is_remote(&self) -> bool {
        self.workspace_is_remote
    }

    #[allow(dead_code)]
    pub(crate) fn set_workspace_is_remote(&mut self, remote: bool) {
        self.workspace_is_remote = remote;
    }

    pub fn runtime_name(&self) -> &str {
        &self.runtime_name
    }

    pub(crate) fn set_runtime_name(&mut self, name: String) {
        self.runtime_name = name;
    }

    pub fn repo_path_home(&self) -> Option<PathBuf> {
        let said = self
            .model
            .daemon_host()
            .and_then(|host| host.user_home.as_ref());
        match said {
            Some(home) => Some(PathBuf::from(home)),
            None if self.workspace_is_remote => None,
            None => std::env::home_dir(),
        }
    }

    pub fn left_pane_layout(&self) -> LeftPaneLayout {
        self.left_pane
    }

    pub fn left_pane_mode(&self) -> LeftPaneMode {
        self.left_pane.mode
    }

    pub fn toggle_left_pane(&mut self, cx: &mut Context<Self>) {
        self.set_left_pane_mode(self.left_pane.mode.toggled(), cx);
    }

    pub fn set_left_pane_mode(&mut self, mode: LeftPaneMode, cx: &mut Context<Self>) {
        if self.left_pane.mode == mode {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.left_pane.mode = mode;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_left_pane_mode(mode, cx));
        cx.emit(ShellEvent::LeftPaneChanged);
        cx.notify();
    }

    pub fn set_left_expanded_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if !f32::from(width).is_finite() {
            return;
        }
        let width = width.clamp(MIN_LEFT_PANE_WIDTH, MAX_LEFT_PANE_WIDTH);
        if self.left_pane.expanded_width == width {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.left_pane.expanded_width = width;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_left_expanded_width(width, cx));
        cx.emit(ShellEvent::LeftPaneChanged);
        cx.notify();
    }

    pub fn link(&self) -> Option<&DaemonLink> {
        self.link.as_deref()
    }

    pub fn tab_id(&self, agent: AgentId) -> Option<TabId> {
        self.tab_ids.get(&agent).copied()
    }

    pub fn agent_commands(&self) -> Option<&dyn AgentCommands> {
        match &self.commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn AgentCommands),
        }
    }

    pub fn intent_commands(&self) -> Option<&dyn IntentCommands> {
        match &self.intent_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn IntentCommands),
        }
    }

    pub fn feedback_commands(&self) -> Option<&dyn FeedbackCommands> {
        match &self.feedback_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .link
                .as_deref()
                .map(|link| link as &dyn FeedbackCommands),
        }
    }

    pub(crate) fn set_feedback_commands(&mut self, commands: Rc<dyn FeedbackCommands>) {
        self.feedback_commands = Some(commands);
    }

    pub(crate) fn set_intent_commands(&mut self, commands: Rc<dyn IntentCommands>) {
        self.intent_commands = Some(commands);
    }

    pub fn tool_commands(&self) -> Option<&dyn ToolCommands> {
        match &self.tool_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn ToolCommands),
        }
    }

    pub(crate) fn set_tool_commands(&mut self, commands: Rc<dyn ToolCommands>) {
        self.tool_commands = Some(commands);
    }

    pub fn secret_commands(&self) -> Option<&dyn SecretCommands> {
        match &self.secret_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn SecretCommands),
        }
    }

    pub(crate) fn set_secret_commands(&mut self, commands: Rc<dyn SecretCommands>) {
        self.secret_commands = Some(commands);
    }

    /// The Sign-ins popover's and section's commands: the injected ones, else
    /// the link's; `None` while there is neither.
    pub fn sign_in_commands(&self) -> Option<&dyn SignInCommands> {
        match &self.sign_in_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn SignInCommands),
        }
    }

    pub(crate) fn set_sign_in_commands(&mut self, commands: Rc<dyn SignInCommands>) {
        self.sign_in_commands = Some(commands);
    }

    /// What Settings asks of the daemon's programs (a check, the image's
    /// build): the injected commands, else the link's; `None` while there is
    /// neither.
    pub fn program_commands(&self) -> Option<&dyn ProgramCommands> {
        match &self.program_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .link
                .as_deref()
                .map(|link| link as &dyn ProgramCommands),
        }
    }

    pub(crate) fn set_program_commands(&mut self, commands: Rc<dyn ProgramCommands>) {
        self.program_commands = Some(commands);
    }

    /// The Alerts entry's commands: the injected ones, else the link's; `None`
    /// while there is neither (a view says it is not connected).
    pub fn monitor_commands(&self) -> Option<&dyn MonitorCommands> {
        match &self.monitor_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .link
                .as_deref()
                .map(|link| link as &dyn MonitorCommands),
        }
    }

    pub(crate) fn set_monitor_commands(&mut self, commands: Rc<dyn MonitorCommands>) {
        self.monitor_commands = Some(commands);
    }

    /// The fields sheet's commands: the injected ones, else the link's;
    /// `None` while there is neither (the sheet says it is not connected).
    pub fn vocabulary_commands(&self) -> Option<&dyn VocabularyCommands> {
        match &self.vocabulary_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .link
                .as_deref()
                .map(|link| link as &dyn VocabularyCommands),
        }
    }

    pub(crate) fn set_vocabulary_commands(&mut self, commands: Rc<dyn VocabularyCommands>) {
        self.vocabulary_commands = Some(commands);
    }

    /// The commands of a repository's host: the injected ones, else the link's; `None`
    /// while there is neither (a view says it is not connected).
    pub fn host_commands(&self) -> Option<&dyn HostCommands> {
        match &self.host_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn HostCommands),
        }
    }

    pub(crate) fn set_host_commands(&mut self, commands: Rc<dyn HostCommands>) {
        self.host_commands = Some(commands);
    }

    pub fn tool_icons(&self) -> &IconCache {
        &self.tool_icons
    }

    pub fn now(&self) -> DateTime<FixedOffset> {
        match &self.clock {
            Some(clock) => clock(),
            None => chrono::Local::now().fixed_offset(),
        }
    }

    pub fn zone(&self) -> Box<dyn LocalZone> {
        match &self.clock {
            Some(clock) => Box::new(*clock().offset()),
            None => Box::new(chrono::Local),
        }
    }

    pub(crate) fn set_clock(&mut self, clock: Clock) {
        self.clock = Some(clock);
    }

    pub fn command_timeout(&self) -> Duration {
        self.services.hooks.command_timeout.get()
    }

    pub fn set_command_timeout(&mut self, timeout: Duration) {
        self.services.hooks.command_timeout.set(timeout);
    }

    pub fn last_repo_id(&self) -> Option<RepoId> {
        self.app_state_holder.borrow().state.last_repo_id
    }

    pub fn set_last_repo_id(&mut self, id: RepoId) {
        let mut holder = self.app_state_holder.borrow_mut();
        if holder.state.last_repo_id == Some(id) {
            return;
        }
        holder.state.last_repo_id = Some(id);
        holder.save(AppStateKey::LastRepoId);
        self.app_state.last_repo_id = Some(id);
    }

    pub fn settings_section_expanded(&self, section: SettingsSection) -> bool {
        !self
            .app_state_holder
            .borrow()
            .state
            .collapsed_sections
            .contains(&section)
    }

    pub fn set_settings_section_expanded(
        &mut self,
        section: SettingsSection,
        expanded: bool,
        cx: &mut Context<Self>,
    ) {
        if self.settings_section_expanded(section) == expanded {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_settings_section_expanded(section, expanded, cx)
        });
        self.app_state = self.app_state_holder.borrow().state.clone();
        cx.notify();
    }

    pub fn request_settings_focus(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.request_settings_focus(section, cx));
        self.app_state = self.app_state_holder.borrow().state.clone();
        cx.emit(ShellEvent::Reveal(RailEntry::Settings));
        cx.emit(ShellEvent::FocusSettings(section));
    }

    pub fn right_entry(&self) -> RailEntry {
        self.app_state_holder
            .borrow()
            .state
            .right_pane
            .unwrap_or(RailEntry::Settings)
    }

    pub fn set_right_entry(&mut self, entry: RailEntry, cx: &mut Context<Self>) {
        if self.app_state_holder.borrow().state.right_pane == Some(entry) {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_right_entry(entry, cx));
        self.app_state = self.app_state_holder.borrow().state.clone();
        cx.notify();
    }

    pub fn right_view(&self) -> RightView {
        if self.right_record
            && self
                .selected_record
                .as_ref()
                .is_some_and(|record| self.record_tool_listed(record))
        {
            return RightView::Record;
        }
        match &self.right_tool {
            Some(id)
                if self
                    .model
                    .plugins()
                    .tool(id)
                    .is_some_and(|tool| placement(tool) == Placement::Right) =>
            {
                RightView::Tool(id.clone())
            }
            _ => RightView::Entry(self.right_entry()),
        }
    }

    pub fn set_right_view(&mut self, view: RightView, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_right_view(view.clone(), cx));
        match view {
            RightView::Entry(_) => {
                let record = std::mem::take(&mut self.right_record);
                if self.right_tool.take().is_some() || record {
                    cx.notify();
                }
                self.app_state = self.app_state_holder.borrow().state.clone();
                cx.notify();
            }
            RightView::Tool(id) => {
                let record = std::mem::take(&mut self.right_record);
                if self.right_tool.as_deref() != Some(id.as_str()) || record {
                    self.right_tool = Some(id);
                    cx.notify();
                }
            }
            RightView::Record => {
                if self.right_tool.take().is_some() || !self.right_record {
                    self.right_record = true;
                    cx.notify();
                }
            }
        }
    }

    pub fn selected_record(&self) -> Option<&SelectedRecord> {
        self.selected_record.as_ref()
    }

    pub fn select_record(&mut self, record: SelectedRecord, cx: &mut Context<Self>) {
        if !self.record_tool_listed(&record) {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.selected_record = Some(record.clone());
        self.services
            .plugins
            .update(cx, |plugins, cx| plugins.select_record(record, cx));
        cx.emit(ShellEvent::ShowRecord);
        cx.notify();
    }

    pub fn refresh_selected(
        &mut self,
        plugin_id: &str,
        resource: &str,
        item: &ResourceItem,
        cx: &mut Context<Self>,
    ) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services.plugins.update(cx, |plugins, cx| {
            plugins.refresh_selected(plugin_id, resource, item, cx);
        });
        if let Some(held) = self.selected_record.as_mut() {
            let same =
                held.plugin_id == plugin_id && held.resource == resource && held.item.id == item.id;
            if same && item.synced_at >= held.item.synced_at && held.item != *item {
                held.item = item.clone();
                cx.notify();
            }
        }
    }

    fn record_tool_listed(&self, record: &SelectedRecord) -> bool {
        self.model
            .plugins()
            .tool(&record.tool_id)
            .is_some_and(|tool| {
                tool.plugin_id == record.plugin_id && !matches!(tool.state, PluginState::Disabled)
            })
    }

    pub fn bottom_tool(&self) -> Option<&str> {
        self.app_state.bottom_tool.as_deref()
    }

    pub fn set_bottom_tool(&mut self, id: String, cx: &mut Context<Self>) {
        if self.app_state.bottom_tool.as_deref() == Some(id.as_str()) {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_bottom_tool(id, cx));
        self.app_state = self.app_state_holder.borrow().state.clone();
        cx.notify();
    }

    pub fn reveal(&mut self, entry: RailEntry, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.reveal(entry, cx));
        cx.emit(ShellEvent::Reveal(entry));
    }

    pub fn open_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.open_intent(id, cx));
        cx.emit(ShellEvent::OpenIntent(id));
    }

    pub fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        self.dispatch_all(vec![action], cx);
    }

    /// Several actions at once, as the link's pump sends them: the domains
    /// are told once for the lot, and the facade's own copy is kept up to date.
    pub fn dispatch_all(&mut self, actions: Vec<Action>, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        let copies = actions.clone();
        ShellDispatcher::dispatch_all(&self.services, actions, None, cx);
        let tab_ids: HashMap<AgentId, TabId> = {
            let agents = self.services.agents.read(cx);
            agents
                .tabs()
                .iter()
                .filter_map(|id| agents.tab_id(*id).map(|t| (*id, t)))
                .collect()
        };
        let conn = self.services.connection.read(cx);
        let link_error = conn.link_error().cloned();
        let polling = conn.is_polling_link_error();
        let status = self.services.chrome.read(cx).status().cloned();
        let plugins = self.services.plugins.read(cx);
        let record_cleared = self.selected_record.is_some() && plugins.selected_record().is_none();
        let revision = self.model.revision();
        for copy in copies {
            self.model.apply(copy);
        }
        for extra in self
            .services
            .agents
            .update(cx, |a, _| a.take_compat_actions())
        {
            self.model.apply(extra);
        }
        let link_changed = link_error != self.link_error;
        self.link_error = link_error;
        self.error_watch_active = polling;
        self.tab_ids = tab_ids;
        self.status = status;
        if record_cleared {
            self.selected_record = None;
            self.right_record = false;
        }
        if link_changed || self.model.revision() != revision || record_cleared {
            cx.notify();
        }
    }

    pub(crate) fn set_link_failure_source(
        &mut self,
        source: LinkFailureSource,
        cx: &mut Context<Self>,
    ) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        let services = self.services.clone();
        services.connection.update(cx, |conn, cx| {
            conn.set_link_failure_source(source, &services, cx);
        });
        let conn = self.services.connection.read(cx);
        self.link_error = conn.link_error().cloned();
        self.error_watch_active = conn.is_polling_link_error();
        cx.notify();
    }

    pub(crate) fn set_tab_host(
        &mut self,
        host: Box<dyn CenterTabHost>,
        page_origin: String,
        cx: &mut Context<Self>,
    ) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        let theme_state = self.theme_state.clone();
        self.services.agents.update(cx, |agents, cx| {
            agents.set_tab_host(host, page_origin, theme_state, cx);
        });
        self.status = self.services.chrome.read(cx).status().cloned();
    }

    pub(crate) fn attach_tab_host(&mut self, window: &dyn HasWindowHandle, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .agents
            .update(cx, |agents, cx| agents.attach_tab_host(window, cx));
        self.status = self.services.chrome.read(cx).status().cloned();
    }

    pub(crate) fn shut_down_tabs(&mut self) {
        // Callers with `cx` use `services.agents.update(cx, |a, _| a.shut_down_tabs())`.
    }

    pub(crate) fn stop_link(&mut self) {
        if let Some(link) = self.link.take() {
            let _ = link.begin_shutdown();
        }
    }

    #[allow(dead_code)]
    pub(crate) fn hold_link_off(&mut self, note: String, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        let services = self.services.clone();
        let _ = self.services.connection.update(cx, |conn, cx| {
            conn.hold_link_off(note.clone(), &services, cx)
        });
        self.stop_link();
        self.held = Some(note);
        self.model
            .apply(Action::ConnectionChanged(Connection::Reconnecting));
        self.error_watch_active = self.services.connection.read(cx).is_polling_link_error();
        cx.notify();
    }

    pub fn banner(&self) -> Option<BannerVm> {
        if let Some(note) = &self.held {
            return Some(BannerVm {
                text: note.clone(),
                severity: crate::view_models::BannerSeverity::Warning,
                hint: None,
            });
        }
        connection_banner(
            &self.runtime_name,
            &self.model.connection(),
            self.link_error.as_ref(),
        )
    }

    pub fn runtime_info(&self) -> Option<RuntimeInfoVm> {
        runtime_info(
            &self.model,
            self.now().with_timezone(&chrono::Utc),
            &*self.zone(),
        )
    }

    pub fn status_message(&self) -> Option<StatusMessage> {
        if let Some(note) = &self.held {
            return Some(StatusMessage::info(note));
        }
        status_to_show(
            &self.runtime_name,
            &self.model.connection(),
            self.link_error.as_ref(),
            self.status.as_ref(),
        )
    }

    pub fn set_status(&mut self, message: StatusMessage, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        let offline = self.model.connection() != Connection::Connected;
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_status(message.clone(), offline, cx)
        });
        self.status = Some(message);
        cx.notify();
    }

    pub fn set_lasting_status(&mut self, message: StatusMessage, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_lasting_status(message.clone(), cx)
        });
        self.status = Some(message);
        cx.notify();
    }

    pub fn clear_status(&mut self, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.clear_status(cx));
        if self.status.take().is_some() {
            cx.notify();
        }
    }

    pub fn set_info_status_duration(&mut self, duration: Duration) {
        self.services.hooks.info_status_duration.set(duration);
    }

    pub fn set_updater(&mut self, updater: Rc<dyn Updater>, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_updater(updater, cx));
        self.update = self.services.chrome.read(cx).update_state().clone();
    }

    pub fn update_state(&self) -> &UpdateState {
        &self.update
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.check_for_updates(cx));
        self.update = self.services.chrome.read(cx).update_state().clone();
    }

    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.install_update(cx));
        self.update = self.services.chrome.read(cx).update_state().clone();
        cx.notify();
    }

    pub fn native_theme(&self) -> Option<&NativeTheme> {
        self.native_theme.as_deref()
    }

    pub fn shared_native_theme(&self) -> Option<Rc<NativeTheme>> {
        self.native_theme.clone()
    }

    pub fn theme_state(&self) -> &ThemeState {
        &self.theme_state
    }

    pub fn theme_set(&self) -> &'static ThemeSet {
        self.theme_set
    }

    pub fn appearance_settings(&self) -> &AppearanceSettings {
        &self.appearance_settings
    }

    pub fn set_appearance(&mut self, settings: AppearanceSettings, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .appearance
            .update(cx, |a, cx| a.set_appearance(settings, cx));
        let app = self.services.appearance.read(cx);
        // The side pane text changes the native theme alone.
        let native_theme = app.shared_native_theme();
        let native_changed = match (&native_theme, &self.native_theme) {
            (Some(new), Some(old)) => !Rc::ptr_eq(new, old),
            (new, old) => new.is_some() != old.is_some(),
        };
        let theme_changed = *app.theme_state() != self.theme_state || native_changed;
        self.appearance_settings = app.appearance_settings().clone();
        self.theme_state = app.theme_state().clone();
        self.native_theme = native_theme;
        self.status = self.services.chrome.read(cx).status().cloned();
        if theme_changed {
            cx.emit(ShellEvent::ThemeChanged);
        }
        cx.notify();
    }

    pub fn set_system_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.services
            .appearance
            .update(cx, |a, cx| a.set_system_appearance(appearance, cx));
        let app = self.services.appearance.read(cx);
        if *app.theme_state() != self.theme_state {
            self.theme_state = app.theme_state().clone();
            self.native_theme = app.shared_native_theme();
            cx.emit(ShellEvent::ThemeChanged);
            cx.notify();
        }
    }

    pub fn center_rect(&self) -> Option<PixelRect> {
        self.center_rect
    }

    pub fn set_center_bounds_listener(
        &mut self,
        listener: impl Fn(PixelRect, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.services.agents.update(cx, |agents, cx| {
            agents.set_center_bounds_listener(listener, cx);
        });
    }

    pub fn is_polling_link_error(&self) -> bool {
        self.error_watch_active
    }

    pub fn right_dock_open(&self) -> bool {
        self.right_dock_open
    }

    pub(crate) fn set_right_dock_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.right_dock_open == open {
            return;
        }
        let _guard = FacadeGuard::enter(&self.services.hooks);
        self.right_dock_open = open;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_right_dock_open(open, cx));
        cx.notify();
    }

    pub(crate) fn sync_meta_from_domain(
        &mut self,
        name: String,
        is_remote: bool,
        runtime_name: String,
    ) {
        self.workspace_name = name;
        self.workspace_is_remote = is_remote;
        self.runtime_name = runtime_name;
    }

    pub(crate) fn sync_link_error_from_domain(
        &mut self,
        link_error: Option<LinkFailure>,
        polling: bool,
    ) {
        self.link_error = link_error;
        self.error_watch_active = polling;
    }

    pub(crate) fn sync_error_watch_flag(&mut self, polling: bool) {
        self.error_watch_active = polling;
    }

    pub(crate) fn clear_link_compat(&mut self) {
        self.link = None;
    }

    pub(crate) fn sync_hold_link_off_from_domain(&mut self, note: String, cx: &mut Context<Self>) {
        self.link = None;
        self.held = Some(note);
        self.model
            .apply(Action::ConnectionChanged(Connection::Reconnecting));
        cx.notify();
    }

    pub(crate) fn sync_appearance_from_domain(
        &mut self,
        settings: AppearanceSettings,
        state: ThemeState,
        native_theme: Option<Rc<NativeTheme>>,
        emit: bool,
        cx: &mut Context<Self>,
    ) {
        self.appearance_settings = settings;
        self.theme_state = state;
        self.native_theme = native_theme;
        if emit {
            cx.emit(ShellEvent::ThemeChanged);
        }
        cx.notify();
    }

    pub(crate) fn sync_center_rect_from_domain(&mut self, rect: Option<PixelRect>) {
        self.center_rect = rect;
    }

    pub(crate) fn sync_selected_record_from_domain(
        &mut self,
        record: Option<SelectedRecord>,
        emit: bool,
        cx: &mut Context<Self>,
    ) {
        self.selected_record = record;
        if emit {
            cx.emit(ShellEvent::ShowRecord);
        }
        cx.notify();
    }

    pub(crate) fn sync_left_pane_from_domain(
        &mut self,
        layout: LeftPaneLayout,
        cx: &mut Context<Self>,
    ) {
        self.left_pane = layout;
        cx.emit(ShellEvent::LeftPaneChanged);
        cx.notify();
    }

    pub(crate) fn sync_right_from_domain(
        &mut self,
        app_state: AppState,
        right_tool: Option<String>,
        right_record: bool,
        right_dock_open: bool,
        cx: &mut Context<Self>,
    ) {
        self.app_state = app_state;
        self.right_tool = right_tool;
        self.right_record = right_record;
        self.right_dock_open = right_dock_open;
        cx.notify();
    }

    pub(crate) fn sync_app_state_from_domain(
        &mut self,
        app_state: AppState,
        cx: &mut Context<Self>,
    ) {
        self.app_state = app_state;
        cx.notify();
    }

    pub(crate) fn sync_status_from_domain(
        &mut self,
        status: Option<StatusMessage>,
        cx: &mut Context<Self>,
    ) {
        self.status = status;
        cx.notify();
    }

    pub(crate) fn sync_update_from_domain(&mut self, update: UpdateState, cx: &mut Context<Self>) {
        self.update = update;
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_dispatch_from_domain(
        &mut self,
        actions: Vec<Action>,
        tab_ids: HashMap<AgentId, TabId>,
        link_error: Option<LinkFailure>,
        polling: bool,
        record_cleared: bool,
        any_changed: bool,
        cx: &mut Context<Self>,
    ) {
        let was_connected = self.model.connection() == Connection::Connected;
        for action in actions {
            self.model.apply(action);
        }
        if !was_connected && self.model.connection() == Connection::Connected {
            // Mirror offline status clearing already performed on ChromeState.
        }
        self.tab_ids = tab_ids;
        self.link_error = link_error;
        self.error_watch_active = polling;
        if record_cleared {
            self.selected_record = None;
            self.right_record = false;
        }
        if any_changed {
            cx.notify();
        }
    }
}
