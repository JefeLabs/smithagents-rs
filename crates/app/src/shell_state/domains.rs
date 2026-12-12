//! Domain-sliced GPUI entities behind [`ShellServices`], [`WorkspaceMeta`],
//! and [`ShellDispatcher`].
//!
//! Each entity owns a single coherent slice of shell state and wakes only the
//! views observing that slice. [`ShellState`](super::ShellState) mirrors state
//! only as a backward-compatible facade for integration tests; no production
//! view observes [`ShellState`].

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use gpui_kit::{App, Context, Entity, EventEmitter, Pixels, Task, WeakEntity};
use raw_window_handle::HasWindowHandle;
use smithagents_center_host::{validated_origin, CenterTabHost, PixelRect, TabEvent, TabId};
use smithagents_client::remote::PathInUse;
use smithagents_core::agent::{Agent, AgentProgram, ChatMessage, Repo};
use smithagents_core::daemon::{DaemonToken, HostInfo};
use smithagents_core::event::EventKind;
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::hosts::RepoHost;
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::intent::{AgentDefaults, Intent};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::plugin::{PluginState, ResourceItem};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::secrets::SecretsOverview;
use smithagents_core::sign_ins::SignInsOverview;
use smithagents_theme::native::NativeTheme;
use smithagents_theme::state::{AppearanceSettings, ThemeState};
use smithagents_theme::tokens::{Appearance, ThemeSet};
use tokio::sync::mpsc;

use crate::action_runs::ActionRunsModel;
use crate::app_state::{AppState, AppStateKey, AppStateStore, APP_STATE_FILE_NAME};
use crate::appearance::AppearanceRuntime;
use crate::layout_store::{
    BottomPaneLayout, LeftPaneLayout, MAX_LEFT_PANE_WIDTH, MIN_LEFT_PANE_WIDTH,
};
use crate::limits_vm::{runtime_info, LocalZone, RuntimeInfoVm};
use crate::link::{
    AgentCommands, ChatCommands, DaemonLink, FeedbackCommands, HostCommands, IntentCommands,
    LinkFailure, MonitorCommands, ProgramCommands, SecretCommands, SignInCommands, ToolCommands,
    VocabularyCommands,
};
use crate::model::{Action, Connection, Effect, ShellModel};
use crate::monitors::MonitorsModel;
use crate::persistence::PersistenceWorker;
use crate::plugins_model::PluginsModel;
use crate::tabs::{PlaceholderHost, TabError, TabManager, DEFAULT_PAGE_ORIGIN};
use crate::theme_adapter::{apply_framework_theme, native_theme_for};
use crate::tool_icons::IconCache;
use crate::tools_vm::{placement, Placement};
use crate::update::{NoUpdater, UpdateState, Updater};
use crate::view_models::{
    connection_banner, default_text_scale, repository_added_text, status_to_show,
    stepped_text_scale, tab_error_text, text_scale_steps, BannerVm, LeftPaneMode, SettingsSection,
    StatusKind, StatusMessage, OPEN_CHAT_FAILED,
};
use crate::views::command_slot::ShellCommandHost;
use crate::views::rail::RailEntry;
use crate::workspace_vm::{shown_name_or_id, THIS_COMPUTER_IN_SENTENCE};
use crate::workspaces::{Place, Runtime, RuntimeId, Workspace, BUILT_IN_NAME};

use super::chats::ChatsState;
use super::facade::ShellState;
use super::{
    CenterBoundsListener, Clock, ConnectionInfoSource, LinkFailureSource, RightView,
    SelectedRecord, ShellEvent, DEFAULT_COMMAND_TIMEOUT, DEFAULT_INFO_STATUS_DURATION,
};

const LINK_ERROR_POLL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy)]
struct PendingOpen {
    id: AgentId,
    active: Option<AgentId>,
    selected: Option<AgentId>,
}

/// Shared UI-thread config/test timings accessible from both [`ConnectionState`],
/// [`ChromeState`], and the [`ShellState`] facade (some tests call `&mut self`
/// setters without `cx`).
pub(crate) struct SharedHooks {
    pub(crate) command_timeout: Cell<Duration>,
    pub(crate) info_status_duration: Cell<Duration>,
    in_facade_depth: Cell<usize>,
    pub(crate) bottom: Cell<BottomPaneLayout>,
    pub(crate) changes_shown: Cell<bool>,
    /// The Alerts entry is the bottom pane's view (exclusive with Changes).
    pub(crate) alerts_shown: Cell<bool>,
}

impl SharedHooks {
    pub(crate) fn new() -> Self {
        Self {
            command_timeout: Cell::new(DEFAULT_COMMAND_TIMEOUT),
            info_status_duration: Cell::new(DEFAULT_INFO_STATUS_DURATION),
            in_facade_depth: Cell::new(0),
            bottom: Cell::new(BottomPaneLayout::default()),
            changes_shown: Cell::new(false),
            alerts_shown: Cell::new(false),
        }
    }

    pub(crate) fn in_facade(&self) -> bool {
        self.in_facade_depth.get() > 0
    }
}

pub(crate) struct FacadeGuard(pub(crate) Rc<SharedHooks>);

impl FacadeGuard {
    pub(crate) fn enter(hooks: &Rc<SharedHooks>) -> Self {
        hooks.in_facade_depth.set(hooks.in_facade_depth.get() + 1);
        Self(hooks.clone())
    }
}

impl Drop for FacadeGuard {
    fn drop(&mut self) {
        self.0
            .in_facade_depth
            .set(self.0.in_facade_depth.get().saturating_sub(1));
    }
}

/// Authoritative [`AppState`] holder shared by [`ChromeState`],
/// [`WorkspaceAgentsState`], and the [`ShellState`] facade so mutations to
/// `last_repo_id`, `right_pane`, `bottom_tool`, and `collapsed_sections` never
/// overwrite each other when persisting `app-state.json`.
pub(crate) struct AppStateHolder {
    pub(crate) store: Option<AppStateStore>,
    pub(crate) state: AppState,
    pub(crate) persistence: Option<Arc<PersistenceWorker>>,
}

impl AppStateHolder {
    pub(crate) fn new(
        store: Option<AppStateStore>,
        persistence: Option<Arc<PersistenceWorker>>,
    ) -> Self {
        let state = store.as_ref().map(AppStateStore::load).unwrap_or_default();
        Self {
            store,
            state,
            persistence,
        }
    }

    /// Saves `key`, the value that just changed, and no other: a value this
    /// holder read before another shell's or an earlier change landed in
    /// the file is never written back over it.
    pub(crate) fn save(&self, key: AppStateKey) {
        let Some(store) = &self.store else {
            return;
        };
        if let Some(worker) = &self.persistence {
            // Made over what the file holds when the write's turn comes, so
            // that the keys another write left there (`shown_runtime`, the
            // other runtimes' values, a newer app's) are kept. A failure to
            // make it or to write it is the worker's to say.
            let (writer, state) = (store.clone(), self.state.clone());
            worker.enqueue_update(
                store.home().to_path_buf(),
                APP_STATE_FILE_NAME.to_string(),
                Box::new(move || writer.key_bytes(&state, key)),
                Some(Box::new(move |err| {
                    tracing::warn!(kind = ?err.kind(), "cannot save the app's state");
                })),
            );
        } else if let Err(e) = store.save_key(&self.state, key) {
            tracing::warn!(kind = ?e.kind(), "cannot save the app's state");
        }
    }
}

/// Single source of truth for the open Workspace metadata (`name`, `is_remote`,
/// full `Workspace` record, and active `runtime_name`). Observed by
/// [`WorkspaceCard`](crate::views::workspaces::WorkspaceCard) and shell header.
pub struct WorkspaceMeta {
    workspace: Option<Workspace>,
    workspace_name: String,
    workspace_is_remote: bool,
    runtime_name: String,
    /// The runtime `set_workspace` was given; `None` before it is called.
    shown: Option<RuntimeId>,
    hooks: Rc<SharedHooks>,
    compat: Option<WeakEntity<ShellState>>,
}

impl WorkspaceMeta {
    pub(crate) fn new(hooks: Rc<SharedHooks>, compat: Option<WeakEntity<ShellState>>) -> Self {
        Self {
            workspace: None,
            workspace_name: BUILT_IN_NAME.to_owned(),
            workspace_is_remote: false,
            runtime_name: THIS_COMPUTER_IN_SENTENCE.to_owned(),
            shown: None,
            hooks,
            compat,
        }
    }

    pub fn workspace(&self) -> Option<&Workspace> {
        self.workspace.as_ref()
    }

    /// The runtime `set_workspace` was given, as the Workspace holds it;
    /// `None` before then, or when the Workspace no longer has a usable
    /// runtime of that id.
    pub fn shown_runtime(&self) -> Option<&Runtime> {
        let shown = self.shown.as_ref()?;
        self.workspace.as_ref()?.find(shown)
    }

    /// The open Workspace is now `workspace`, as the list holds it, shown at
    /// its runtime `shown`: whether it is remote is that runtime's place
    /// (the first runtime's, should `shown` not be one it can use).
    pub fn set_workspace(
        &mut self,
        workspace: Workspace,
        shown: &RuntimeId,
        cx: &mut Context<Self>,
    ) {
        let name = shown_name_or_id(&workspace.name, &workspace.id);
        let is_remote = workspace.find(shown).map_or_else(
            || workspace.is_remote(),
            |runtime| matches!(runtime.place, Place::Ssh(_)),
        );
        let changed = self.workspace.as_ref() != Some(&workspace)
            || self.workspace_name != name
            || self.workspace_is_remote != is_remote
            || self.shown.as_ref() != Some(shown);
        self.workspace = Some(workspace);
        self.shown = Some(shown.clone());
        self.workspace_name = name.clone();
        self.workspace_is_remote = is_remote;
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn workspace_name(&self) -> &str {
        &self.workspace_name
    }

    pub fn set_workspace_name(&mut self, name: String, cx: &mut Context<Self>) {
        if self.workspace_name == name {
            return;
        }
        self.workspace_name = name.clone();
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn workspace_is_remote(&self) -> bool {
        self.workspace_is_remote
    }

    pub fn set_workspace_is_remote(&mut self, remote: bool, cx: &mut Context<Self>) {
        if self.workspace_is_remote == remote {
            return;
        }
        self.workspace_is_remote = remote;
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn runtime_name(&self) -> &str {
        &self.runtime_name
    }

    pub fn set_runtime_name(&mut self, name: String, cx: &mut Context<Self>) {
        if self.runtime_name == name {
            return;
        }
        self.runtime_name = name;
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        cx.notify();
    }
}

/// Connection lifecycle events emitted by [`ConnectionState`] for
/// [`CommandSlot`](crate::views::command_slot::CommandSlot)s and observers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionEvent {
    Connected,
    Dropped,
}

/// Called when this shell's Settings sends an Isolation choice: the app
/// forgets the isolation kept with the runtime that shell was built for (the
/// one runtime its saves are sent to), whatever the daemon answers, so a push
/// that failed earlier never undoes the choice.
pub type IsolationChosen = Rc<dyn Fn(&mut App)>;

pub struct ConnectionState {
    connection: Connection,
    last_seq: Option<u64>,
    link: Option<Arc<DaemonLink>>,
    link_error: Option<LinkFailure>,
    link_failure: Option<LinkFailureSource>,
    connection_info: Option<ConnectionInfoSource>,
    daemon_host: Option<HostInfo>,
    data_path: Option<PathInUse>,
    held: Option<String>,
    commands: Option<Rc<dyn AgentCommands>>,
    intent_commands: Option<Rc<dyn IntentCommands>>,
    feedback_commands: Option<Rc<dyn FeedbackCommands>>,
    tool_commands: Option<Rc<dyn ToolCommands>>,
    secret_commands: Option<Rc<dyn SecretCommands>>,
    sign_in_commands: Option<Rc<dyn SignInCommands>>,
    program_commands: Option<Rc<dyn ProgramCommands>>,
    monitor_commands: Option<Rc<dyn MonitorCommands>>,
    vocabulary_commands: Option<Rc<dyn VocabularyCommands>>,
    chat_commands: Option<Rc<dyn ChatCommands>>,
    host_commands: Option<Rc<dyn HostCommands>>,
    isolation_chosen: Option<IsolationChosen>,
    clock: Option<Clock>,
    hooks: Rc<SharedHooks>,
    _pump: Option<Task<()>>,
    error_watch: Option<Task<()>>,
    meta: Entity<WorkspaceMeta>,
    compat: Option<WeakEntity<ShellState>>,
}

impl EventEmitter<ConnectionEvent> for ConnectionState {}

impl ConnectionState {
    pub(crate) fn new(
        link: Option<Arc<DaemonLink>>,
        commands: Option<Rc<dyn AgentCommands>>,
        hooks: Rc<SharedHooks>,
        meta: Entity<WorkspaceMeta>,
        compat: Option<WeakEntity<ShellState>>,
    ) -> Self {
        let mut state = Self {
            connection: Connection::default(),
            last_seq: None,
            link,
            link_error: None,
            link_failure: None,
            connection_info: None,
            daemon_host: None,
            data_path: None,
            held: None,
            commands,
            intent_commands: None,
            feedback_commands: None,
            tool_commands: None,
            secret_commands: None,
            sign_in_commands: None,
            program_commands: None,
            monitor_commands: None,
            vocabulary_commands: None,
            chat_commands: None,
            host_commands: None,
            isolation_chosen: None,
            clock: None,
            hooks,
            _pump: None,
            error_watch: None,
            meta,
            compat,
        };
        state.link_error = state.current_link_error();
        state
    }

    pub(crate) fn compat_weak(&self) -> Option<WeakEntity<ShellState>> {
        self.compat.clone()
    }

    pub(crate) fn start_background(
        &mut self,
        actions: Option<mpsc::Receiver<Action>>,
        services: ShellServices,
        cx: &mut Context<Self>,
    ) {
        if let Some(rx) = actions {
            self._pump = Some(pump_actions(rx, services.clone(), cx));
        }
        self.sync_error_watch(services, cx);
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    pub fn link(&self) -> Option<&DaemonLink> {
        self.link.as_deref()
    }

    pub fn daemon_host(&self) -> Option<&HostInfo> {
        self.daemon_host.as_ref()
    }

    pub fn data_path(&self) -> Option<&PathInUse> {
        self.data_path.as_ref()
    }

    pub fn held(&self) -> Option<&str> {
        self.held.as_deref()
    }

    pub fn link_error(&self) -> Option<&LinkFailure> {
        self.link_error.as_ref()
    }

    pub fn is_polling_link_error(&self) -> bool {
        self.error_watch.is_some()
    }

    pub fn command_timeout(&self) -> Duration {
        self.hooks.command_timeout.get()
    }

    pub fn set_command_timeout(&mut self, timeout: Duration) {
        self.hooks.command_timeout.set(timeout);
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

    pub fn connection_info(&self) -> Option<(u16, DaemonToken)> {
        match &self.connection_info {
            Some(source) => source(),
            None => self.link.as_deref().and_then(DaemonLink::connection_info),
        }
    }

    pub(crate) fn set_connection_info(&mut self, source: ConnectionInfoSource) {
        self.connection_info = Some(source);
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

    pub fn tool_commands(&self) -> Option<&dyn ToolCommands> {
        match &self.tool_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn ToolCommands),
        }
    }

    pub fn secret_commands(&self) -> Option<&dyn SecretCommands> {
        match &self.secret_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn SecretCommands),
        }
    }

    /// The Sign-ins popover's and section's commands: the injected ones, else
    /// the link's; `None` while there is neither (a view says it is not
    /// connected).
    pub fn sign_in_commands(&self) -> Option<&dyn SignInCommands> {
        match &self.sign_in_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn SignInCommands),
        }
    }

    /// What Settings asks of the daemon's programs (a check, the image's
    /// build): the injected commands, else the link's; `None` while there is
    /// neither (a view says it is not connected).
    pub fn program_commands(&self) -> Option<&dyn ProgramCommands> {
        match &self.program_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .link
                .as_deref()
                .map(|link| link as &dyn ProgramCommands),
        }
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

    /// A chat's commands: the injected ones, else the link's; `None` while
    /// there is neither (the chat says it is not connected).
    pub fn chat_commands(&self) -> Option<&dyn ChatCommands> {
        match &self.chat_commands {
            Some(commands) => Some(commands.as_ref()),
            None => self.link.as_deref().map(|link| link as &dyn ChatCommands),
        }
    }

    pub(crate) fn set_chat_commands(&mut self, commands: Rc<dyn ChatCommands>) {
        self.chat_commands = Some(commands);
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

    pub(crate) fn set_intent_commands(&mut self, commands: Rc<dyn IntentCommands>) {
        self.intent_commands = Some(commands);
    }

    /// A clone of the hook the app gave this shell, called when its Settings
    /// sends an Isolation choice ([`IsolationChosen`]); `None` when the shell
    /// was given none.
    pub fn isolation_chosen(&self) -> Option<IsolationChosen> {
        self.isolation_chosen.clone()
    }

    pub(crate) fn set_isolation_chosen(&mut self, hook: IsolationChosen) {
        self.isolation_chosen = Some(hook);
    }

    pub(crate) fn set_feedback_commands(&mut self, commands: Rc<dyn FeedbackCommands>) {
        self.feedback_commands = Some(commands);
    }

    pub(crate) fn set_tool_commands(&mut self, commands: Rc<dyn ToolCommands>) {
        self.tool_commands = Some(commands);
    }

    /// Gives the connection tool commands after the shell was made, as a
    /// link coming up does. For tests.
    #[cfg(feature = "test-support")]
    pub fn adopt_tool_commands(&mut self, commands: Rc<dyn ToolCommands>) {
        self.tool_commands = Some(commands);
    }

    /// Takes the connection's tool commands away, as a link that is gone
    /// does: a table's reads are then held until commands come. For tests.
    #[cfg(feature = "test-support")]
    pub fn drop_tool_commands(&mut self) {
        self.tool_commands = None;
    }

    pub(crate) fn set_secret_commands(&mut self, commands: Rc<dyn SecretCommands>) {
        self.secret_commands = Some(commands);
    }

    pub(crate) fn set_sign_in_commands(&mut self, commands: Rc<dyn SignInCommands>) {
        self.sign_in_commands = Some(commands);
    }

    pub(crate) fn set_program_commands(&mut self, commands: Rc<dyn ProgramCommands>) {
        self.program_commands = Some(commands);
    }

    pub fn repo_path_home(&self, cx: &App) -> Option<PathBuf> {
        let said = self
            .daemon_host
            .as_ref()
            .and_then(|host| host.user_home.as_ref());
        let is_remote = self.meta.read(cx).workspace_is_remote();
        match said {
            Some(home) => Some(PathBuf::from(home)),
            None if is_remote => None,
            None => std::env::home_dir(),
        }
    }

    pub fn banner(&self, cx: &App) -> Option<BannerVm> {
        if let Some(note) = &self.held {
            return Some(BannerVm {
                text: note.clone(),
                severity: crate::view_models::BannerSeverity::Warning,
                hint: None,
            });
        }
        let runtime_name = self.meta.read(cx).runtime_name();
        connection_banner(runtime_name, &self.connection, self.link_error.as_ref())
    }

    pub fn status_message(&self, chrome: &ChromeState, cx: &App) -> Option<StatusMessage> {
        if let Some(note) = &self.held {
            return Some(StatusMessage::info(note));
        }
        let runtime_name = self.meta.read(cx).runtime_name();
        status_to_show(
            runtime_name,
            &self.connection,
            self.link_error.as_ref(),
            chrome.status(),
        )
    }

    pub(crate) fn current_link_error(&self) -> Option<LinkFailure> {
        match &self.link_failure {
            Some(source) => source(),
            None => self.link.as_deref().and_then(DaemonLink::last_failure),
        }
    }

    pub(crate) fn set_link_failure_source(
        &mut self,
        source: LinkFailureSource,
        services: &ShellServices,
        cx: &mut Context<Self>,
    ) {
        self.link_failure = Some(source);
        self.refresh_link_error(cx);
        self.sync_error_watch(services.clone(), cx);
    }

    fn refresh_link_error(&mut self, cx: &mut Context<Self>) {
        let latest = self.current_link_error();
        if latest != self.link_error {
            self.link_error = latest.clone();
            if !self.hooks.in_facade() {
                if let Some(compat) = &self.compat {
                    let polling = self.error_watch.is_some();
                    let _ = compat.update(cx, |s, cx| {
                        s.sync_link_error_from_domain(latest, polling);
                        cx.notify();
                    });
                }
            }
            cx.notify();
        }
    }

    fn sync_error_watch(&mut self, services: ShellServices, cx: &mut Context<Self>) {
        let has_source = self.link.is_some() || self.link_failure.is_some();
        let wanted = has_source && self.connection != Connection::Connected;
        match (wanted, self.error_watch.is_some()) {
            (true, false) => {
                tracing::debug!("polling the daemon link's error while disconnected");
                self.error_watch = Some(watch_link_error(services, cx));
            }
            (false, true) => {
                tracing::debug!("stopped polling the daemon link's error");
                self.error_watch = None;
            }
            _ => {}
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let polling = self.error_watch.is_some();
                let _ = compat.update(cx, |s, _| {
                    s.sync_error_watch_flag(polling);
                });
            }
        }
    }

    /// Stops the link without blocking the UI thread; joins the worker thread
    /// asynchronously on GPUI's background executor.
    pub fn stop_link(&mut self, cx: &mut Context<Self>) {
        if self.link.is_some() {
            tracing::debug!("stopping the daemon link");
        }
        self._pump = None;
        self.error_watch = None;
        if let Some(link) = self.link.take() {
            if let Some(thread) = link.begin_shutdown() {
                cx.background_executor()
                    .spawn(async move {
                        let _ = thread.join();
                    })
                    .detach();
            }
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, _| {
                    s.clear_link_compat();
                });
            }
        }
    }

    /// Non-blocking hold-link-off: signals stop and returns a background join
    /// task that completes once the link thread has fully exited (preserving S1
    /// before SSH checks start, without stalling the GPUI main thread).
    pub fn hold_link_off(
        &mut self,
        note: String,
        services: &ShellServices,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        tracing::debug!("holding the daemon link off while steps run");
        self._pump = None;
        self.error_watch = None;
        let join_task = self.link.take().and_then(|link| {
            link.begin_shutdown().map(|thread| {
                cx.background_executor().spawn(async move {
                    let _ = thread.join();
                })
            })
        });
        let was_connected = self.connection == Connection::Connected;
        self.held = Some(note.clone());
        let conn_changed = std::mem::replace(&mut self.connection, Connection::Reconnecting)
            != Connection::Reconnecting;
        self.sync_error_watch(services.clone(), cx);
        if was_connected {
            cx.emit(ConnectionEvent::Dropped);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_hold_link_off_from_domain(note, cx);
                });
            }
        }
        if conn_changed || self.held.is_some() {
            cx.notify();
        }
        join_task
    }

    /// Note: `DaemonLink` is always `Arc<DaemonLink>`; exposing `Arc` allows
    /// `AgentCommands` etc. without locking or lifetime issues.
    pub(crate) fn set_connection(
        &mut self,
        connection: Connection,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_connected = self.connection == Connection::Connected;
        let changed = std::mem::replace(&mut self.connection, connection) != connection;
        if changed {
            if connection == Connection::Connected {
                cx.emit(ConnectionEvent::Connected);
            } else if was_connected {
                cx.emit(ConnectionEvent::Dropped);
            }
            cx.notify();
        }
        changed
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.connection = model.connection();
        self.last_seq = model.last_seq();
        self.daemon_host = model.daemon_host().cloned();
        self.data_path = model.data_path().cloned();
        self.link_error = self.current_link_error();
    }
}

/// Appearance event emitted once after gpui-component and native theme update
/// (after the native theme alone for a side pane text change).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceEvent {
    ThemeChanged,
}

pub struct AppearanceState {
    appearance: AppearanceRuntime,
    theme_state: ThemeState,
    native_theme: Option<Rc<NativeTheme>>,
    hooks: Rc<SharedHooks>,
    chrome: WeakEntity<ChromeState>,
    agents: WeakEntity<WorkspaceAgentsState>,
    compat: Option<WeakEntity<ShellState>>,
}

impl EventEmitter<AppearanceEvent> for AppearanceState {}

impl AppearanceState {
    pub(crate) fn new(
        appearance: AppearanceRuntime,
        hooks: Rc<SharedHooks>,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme_state = appearance.state();
        let side_pane_text = appearance.settings().side_pane_text;
        let native_theme =
            apply_framework_theme(appearance.set(), &theme_state, side_pane_text, cx).map(Rc::new);
        tracing::debug!(?theme_state, "starting theme");
        Self {
            appearance,
            theme_state,
            native_theme,
            hooks,
            chrome: WeakEntity::new_invalid(),
            agents: WeakEntity::new_invalid(),
            compat: None,
        }
    }

    pub(crate) fn wire(
        &mut self,
        chrome: WeakEntity<ChromeState>,
        agents: WeakEntity<WorkspaceAgentsState>,
        compat: WeakEntity<ShellState>,
    ) {
        self.chrome = chrome;
        self.agents = agents;
        self.compat = Some(compat);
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
        self.appearance.set()
    }

    pub fn appearance_settings(&self) -> &AppearanceSettings {
        self.appearance.settings()
    }

    pub fn set_appearance(&mut self, settings: AppearanceSettings, cx: &mut Context<Self>) {
        tracing::debug!(?settings, "appearance settings");
        let side_pane_text = self.appearance.settings().side_pane_text;
        let change = self.appearance.update_settings(settings.clone());
        if let Some(e) = change.save_error {
            tracing::warn!(kind = ?e.kind(), "cannot save the app settings");
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.set_status(
                    StatusMessage::error(format!("Could not save settings: {e}")),
                    false,
                    cx,
                );
            });
        }
        if let Some(state) = change.state {
            self.apply_theme_state(state, cx);
        } else if self.appearance.settings().side_pane_text != side_pane_text {
            self.apply_side_pane_text(cx);
        } else if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_appearance_from_domain(
                        settings,
                        self.theme_state.clone(),
                        self.native_theme.clone(),
                        false,
                        cx,
                    );
                });
            }
        }
        cx.notify();
    }

    /// Makes the text one of the keys' 5% steps larger (`up`) or smaller,
    /// applied and saved as [`Self::set_appearance`] applies and saves any
    /// change. Returns the new scale, or `None` at either end, where nothing
    /// changes and nothing is saved.
    pub fn step_text_scale(&mut self, up: bool, cx: &mut Context<Self>) -> Option<f64> {
        let steps = text_scale_steps(&self.theme_set().base.text_scale);
        let next = stepped_text_scale(&steps, self.theme_state.text_scale, up)?;
        tracing::debug!(next, "text size stepped");
        self.set_text_scale(next, cx);
        Some(next)
    }

    /// Returns the text to the theme set's default size, as the keys' steps
    /// hold it ([`default_text_scale`]), applied and saved as
    /// [`Self::step_text_scale`] does. Returns the new scale, or `None` when
    /// the text is at that size already, where nothing is saved.
    pub fn reset_text_scale(&mut self, cx: &mut Context<Self>) -> Option<f64> {
        let next = default_text_scale(&self.theme_set().base.text_scale);
        if self.theme_state.text_scale == next {
            return None;
        }
        tracing::debug!(next, "text size stepped");
        self.set_text_scale(next, cx);
        Some(next)
    }

    /// Sets the text to `scale`, a Settings preset's, applied and saved as
    /// [`Self::step_text_scale`] does. Returns the new scale, or `None` when
    /// the text is at that size already, where nothing is saved.
    pub fn choose_text_scale(&mut self, scale: f64, cx: &mut Context<Self>) -> Option<f64> {
        if self.theme_state.text_scale == scale {
            return None;
        }
        tracing::debug!(scale, "text size chosen");
        self.set_text_scale(scale, cx);
        Some(scale)
    }

    fn set_text_scale(&mut self, next: f64, cx: &mut Context<Self>) {
        let settings = AppearanceSettings {
            text_scale: next,
            ..self.appearance_settings().clone()
        };
        self.set_appearance(settings, cx);
    }

    pub fn set_system_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        tracing::debug!(?appearance, "system appearance");
        if let Some(state) = self.appearance.set_system_appearance(appearance) {
            self.apply_theme_state(state, cx);
        }
    }

    fn apply_theme_state(&mut self, state: ThemeState, cx: &mut Context<Self>) {
        let side_pane_text = self.appearance.settings().side_pane_text;
        let native = apply_framework_theme(self.appearance.set(), &state, side_pane_text, cx);
        tracing::debug!(?state, "theme changed");
        if let Some(native) = native {
            self.native_theme = Some(Rc::new(native));
        }
        self.theme_state = state.clone();
        let _ = self.agents.update(cx, |agents, _| {
            agents.tabs.set_theme(state);
        });
        self.theme_changed(cx);
    }

    /// Rebuilds the native theme for the side pane text now saved. The theme
    /// state is unchanged, so gpui-component's theme and the tabs' are left
    /// as they are.
    fn apply_side_pane_text(&mut self, cx: &mut Context<Self>) {
        let side_pane_text = self.appearance.settings().side_pane_text;
        tracing::debug!(level = %side_pane_text.code(), "side pane text changed");
        if let Some(native) = native_theme_for(self.appearance.set(), &self.theme_state) {
            self.native_theme = Some(Rc::new(native.with_side_pane_text(side_pane_text)));
        }
        self.theme_changed(cx);
    }

    /// Tells the views, and the shell state unless it made the change, that
    /// the theme they paint with changed.
    fn theme_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(AppearanceEvent::ThemeChanged);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let settings = self.appearance.settings().clone();
                let state = self.theme_state.clone();
                let native_theme = self.native_theme.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_appearance_from_domain(settings, state, native_theme, true, cx);
                });
            }
        }
        cx.notify();
    }
}

/// Events emitted by [`WorkspaceAgentsState`].
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceAgentsEvent {
    TabOpenFailed(String),
    /// A message an agent stored, as its event brought it: the chats domain
    /// takes it.
    MessageAppended(ChatMessage),
}

pub struct WorkspaceAgentsState {
    agents: Vec<Agent>,
    repos: Vec<Repo>,
    selected: Option<AgentId>,
    tabs_list: Vec<AgentId>,
    active_tab: Option<AgentId>,
    effects: VecDeque<Effect>,
    tabs: TabManager<Box<dyn CenterTabHost>>,
    opening: Option<PendingOpen>,
    center_rect: Option<PixelRect>,
    center_listener: Option<CenterBoundsListener>,
    app_state: Rc<RefCell<AppStateHolder>>,
    hooks: Rc<SharedHooks>,
    connection: WeakEntity<ConnectionState>,
    chrome: WeakEntity<ChromeState>,
    compat: Option<WeakEntity<ShellState>>,
    compat_actions: Vec<Action>,
}

impl EventEmitter<WorkspaceAgentsEvent> for WorkspaceAgentsState {}

impl WorkspaceAgentsState {
    pub(crate) fn new(
        theme_state: ThemeState,
        app_state: Rc<RefCell<AppStateHolder>>,
        hooks: Rc<SharedHooks>,
    ) -> Self {
        let tabs = TabManager::new(
            Box::new(PlaceholderHost) as Box<dyn CenterTabHost>,
            DEFAULT_PAGE_ORIGIN.to_owned(),
            theme_state,
        );
        Self {
            agents: Vec::new(),
            repos: Vec::new(),
            selected: None,
            tabs_list: Vec::new(),
            active_tab: None,
            effects: VecDeque::new(),
            tabs,
            opening: None,
            center_rect: None,
            center_listener: None,
            app_state,
            hooks,
            connection: WeakEntity::new_invalid(),
            chrome: WeakEntity::new_invalid(),
            compat: None,
            compat_actions: Vec::new(),
        }
    }

    pub(crate) fn take_compat_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.compat_actions)
    }

    pub(crate) fn wire(
        &mut self,
        connection: WeakEntity<ConnectionState>,
        chrome: WeakEntity<ChromeState>,
        compat: WeakEntity<ShellState>,
    ) {
        self.connection = connection;
        self.chrome = chrome;
        self.compat = Some(compat);
    }

    pub fn agents(&self) -> Vec<&Agent> {
        let mut agents: Vec<&Agent> = self.agents.iter().collect();
        agents.sort_by_key(|a| (a.created_at, a.id.0));
        agents
    }

    pub fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn has_agent(&self, id: AgentId) -> bool {
        self.agents.iter().any(|a| a.id == id)
    }

    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    pub fn selected(&self) -> Option<AgentId> {
        self.selected
    }

    pub fn tabs(&self) -> &[AgentId] {
        &self.tabs_list
    }

    pub fn active_tab(&self) -> Option<AgentId> {
        self.active_tab
    }

    pub fn tab_id(&self, agent: AgentId) -> Option<TabId> {
        self.tabs.tab_id(agent)
    }

    pub fn center_rect(&self) -> Option<PixelRect> {
        self.center_rect
    }

    pub fn last_repo_id(&self) -> Option<RepoId> {
        self.app_state.borrow().state.last_repo_id
    }

    pub fn set_last_repo_id(&mut self, id: RepoId) {
        let mut holder = self.app_state.borrow_mut();
        if holder.state.last_repo_id == Some(id) {
            return;
        }
        holder.state.last_repo_id = Some(id);
        holder.save(AppStateKey::LastRepoId);
    }

    pub fn set_center_bounds_listener(
        &mut self,
        listener: impl Fn(PixelRect, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let listener: CenterBoundsListener = Rc::new(listener);
        if let Some(rect) = self.center_rect {
            let first = listener.clone();
            cx.defer(move |cx| first(rect, cx));
        }
        self.center_listener = Some(listener);
    }

    fn record_center_rect(&mut self, rect: PixelRect) -> Option<Option<CenterBoundsListener>> {
        if self.center_rect == Some(rect) {
            return None;
        }
        tracing::trace!(?rect, "center bounds changed");
        self.center_rect = Some(rect);
        Some(self.center_listener.clone())
    }

    fn set_tab_bounds(&mut self, rect: PixelRect, cx: &mut Context<Self>) {
        self.tabs.on_bounds(rect);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, _| {
                    s.sync_center_rect_from_domain(Some(rect));
                });
            }
        }
    }

    pub(crate) fn set_tab_host(
        &mut self,
        host: Box<dyn CenterTabHost>,
        page_origin: String,
        theme_state: ThemeState,
        cx: &mut Context<Self>,
    ) {
        debug_assert!(
            self.tabs.open_agents().is_empty(),
            "the tab host is chosen before any tab opens"
        );
        tracing::debug!("chat page origin chosen");
        if let Err(e) = validated_origin(&page_origin) {
            tracing::error!("invalid chat page origin");
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.set_lasting_status(
                    StatusMessage::error(format!(
                        "Chats cannot open: invalid page origin {page_origin:?} ({e})"
                    )),
                    cx,
                );
            });
        }
        self.tabs = TabManager::new(host, page_origin, theme_state);
        if let Some(rect) = self.center_rect {
            self.tabs.on_bounds(rect);
        }
    }

    pub(crate) fn attach_tab_host(&mut self, window: &dyn HasWindowHandle, cx: &mut Context<Self>) {
        if let Err(e) = self.tabs.attach(window) {
            tracing::error!("the chat view cannot attach to the window");
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.set_lasting_status(
                    StatusMessage::error(format!("Chats cannot show: {e}")),
                    cx,
                );
            });
        }
    }

    pub(crate) fn shut_down_tabs(&mut self) {
        self.tabs.shutdown();
    }

    fn connection_info(&self, cx: &App) -> Option<(u16, DaemonToken)> {
        self.connection
            .upgrade()
            .and_then(|conn| conn.read(cx).connection_info())
    }

    fn tab_ids_snapshot(&self) -> HashMap<AgentId, TabId> {
        self.tabs_list
            .iter()
            .filter_map(|id| self.tabs.tab_id(*id).map(|tab_id| (*id, tab_id)))
            .collect()
    }

    pub(crate) fn apply_action(&mut self, action: Action, cx: &mut Context<Self>) -> bool {
        let mut effects = Vec::new();
        let mut changed = false;
        match action {
            Action::Snapshot { agents, repos, .. } => {
                self.agents = agents
                    .into_iter()
                    .filter(|a| a.closed_at.is_none())
                    .collect();
                self.repos = repos;
                self.drop_missing_tabs(&mut effects);
                self.fix_selection();
                changed = true;
            }
            Action::SelectAgent(id) => {
                if self.has_agent(id) && self.selected != Some(id) {
                    self.selected = Some(id);
                    changed = true;
                }
            }
            Action::OpenTab(id) => {
                if self.has_agent(id) {
                    self.opening = (!self.tabs_list.contains(&id)).then_some(PendingOpen {
                        id,
                        active: self.active_tab,
                        selected: self.selected,
                    });
                    self.selected = Some(id);
                    if self.tabs_list.contains(&id) {
                        effects.push(Effect::FocusCenterTab(id));
                    } else {
                        self.tabs_list.push(id);
                        effects.push(Effect::OpenCenterTab(id));
                    }
                    self.active_tab = Some(id);
                    changed = true;
                }
            }
            Action::CloseTab(id) => {
                changed = self.close_tab(id, &mut effects);
            }
            Action::RevertOpen {
                id,
                active,
                selected,
            } => {
                self.revert_open(id, active, selected, &mut effects);
                changed = true;
            }
            Action::RepoAdded(repo) => {
                match self.repos.iter_mut().find(|r| r.id == repo.id) {
                    Some(existing) => *existing = repo,
                    None => self.repos.push(repo),
                }
                changed = true;
            }
            Action::RepoUpdated(repo) => {
                if let Some(existing) = self.repos.iter_mut().find(|r| r.id == repo.id) {
                    if *existing != repo {
                        *existing = repo;
                        changed = true;
                    }
                }
            }
            Action::Event(event) => match event.kind {
                EventKind::AgentCreated(agent) => {
                    if agent.closed_at.is_some() {
                        changed = self.remove_agent(agent.id, &mut effects);
                    } else if !self.agents.iter().any(|a| a.id == agent.id) {
                        self.agents.push(agent);
                        changed = true;
                    }
                }
                EventKind::AgentUpdated(agent) => {
                    if agent.closed_at.is_some() {
                        changed = self.remove_agent(agent.id, &mut effects);
                    } else {
                        let tab_event = TabEvent::AgentUpdated(agent.clone());
                        let id = agent.id;
                        self.tabs.push_event(id, &tab_event);
                        match self.agents.iter_mut().find(|a| a.id == id) {
                            Some(existing) if *existing == agent => {}
                            Some(existing) => {
                                let recolored = existing.color != agent.color;
                                *existing = agent;
                                if recolored && self.tabs_list.contains(&id) {
                                    effects.push(Effect::UpdateTabAccent(id));
                                }
                                changed = true;
                            }
                            None => {
                                self.agents.push(agent);
                                changed = true;
                            }
                        }
                    }
                }
                EventKind::MessageAppended(msg) => {
                    let agent_id = msg.agent_id;
                    cx.emit(WorkspaceAgentsEvent::MessageAppended(msg.clone()));
                    self.tabs
                        .push_event(agent_id, &TabEvent::MessageAppended(msg));
                }
                EventKind::AgentClosed { agent_id } => {
                    changed = self.remove_agent(agent_id, &mut effects);
                }
                _ => {}
            },
            _ => {}
        }
        self.effects.extend(effects);
        self.run_effects(cx);
        self.opening = None;
        changed
    }

    fn run_effects(&mut self, cx: &mut Context<Self>) {
        while let Some(effect) = self.effects.pop_front() {
            tracing::debug!(?effect, "shell effect");
            let opening = match effect {
                Effect::OpenCenterTab(id) => Some(id),
                _ => None,
            };
            let conn = opening.and_then(|_| self.connection_info(cx));
            let agent = opening.and_then(|id| self.agents.iter().find(|a| a.id == id));
            let conn = conn.as_ref().map(|(port, token)| (*port, token));
            if let Err(error) = self.tabs.handle(effect, agent, conn) {
                if let Some(id) = opening {
                    self.tab_failed(id, error, cx);
                }
            }
        }
    }

    pub(crate) fn refresh_tab_connections(&mut self, cx: &mut Context<Self>) {
        let conn = self.connection_info(cx);
        let agents = &self.agents;
        let failed = self
            .tabs
            .on_connection(conn.as_ref().map(|(port, token)| (*port, token)), &|id| {
                agents.iter().find(|a| a.id == id).cloned()
            });
        for (id, error) in failed {
            self.tab_failed(id, error, cx);
        }
        self.run_effects(cx);
    }

    fn tab_failed(&mut self, id: AgentId, error: TabError, cx: &mut Context<Self>) {
        // The host's error can name a path or a page address, so the log
        // says only which kind it is.
        let kind = match &error {
            TabError::NotConnected => "not connected to the daemon",
            TabError::UnknownAgent => "the agent is gone",
            TabError::Host(_) => "the host refused the tab",
        };
        tracing::warn!(agent = %id, kind, "a chat tab could not be opened");
        let offline = matches!(error, TabError::NotConnected);
        let msg = StatusMessage::error(format!("{OPEN_CHAT_FAILED}: {error}"));
        let _ = self.chrome.update(cx, |chrome, cx| {
            chrome.set_status(msg, offline, cx);
        });
        let text = tab_error_text(&error);
        cx.emit(WorkspaceAgentsEvent::TabOpenFailed(text.clone()));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::TabOpenFailed(text));
                });
            }
        }
        let mut effects = Vec::new();
        match self.opening.take() {
            Some(open) if open.id == id => {
                self.revert_open(id, open.active, open.selected, &mut effects);
                self.compat_actions.push(Action::RevertOpen {
                    id,
                    active: open.active,
                    selected: open.selected,
                });
            }
            _ => {
                self.close_tab(id, &mut effects);
                self.compat_actions.push(Action::CloseTab(id));
            }
        }
        self.effects.extend(effects);
    }

    fn drop_missing_tabs(&mut self, effects: &mut Vec<Effect>) {
        let old = std::mem::take(&mut self.tabs_list);
        let old_active = self
            .active_tab
            .and_then(|a| old.iter().position(|t| *t == a));
        let (kept, gone): (Vec<AgentId>, Vec<AgentId>) =
            old.iter().copied().partition(|id| self.has_agent(*id));
        effects.extend(gone.iter().map(|id| Effect::CloseCenterTab(*id)));
        if let Some(at) = old_active {
            if !kept.contains(&old[at]) {
                let survives = |id: &&AgentId| kept.contains(id);
                let next = old[..at]
                    .iter()
                    .rev()
                    .find(survives)
                    .or_else(|| old[at..].iter().find(survives))
                    .copied();
                self.active_tab = next;
                effects.extend(next.map(Effect::FocusCenterTab));
            }
        }
        self.tabs_list = kept;
    }

    fn remove_agent(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let had = self.has_agent(id);
        self.agents.retain(|a| a.id != id);
        self.close_tab(id, effects);
        self.fix_selection();
        had
    }

    fn fix_selection(&mut self) {
        if self.selected.is_some_and(|id| !self.has_agent(id)) {
            self.selected = None;
        }
    }

    fn close_tab(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let Some(index) = self.tabs_list.iter().position(|t| *t == id) else {
            return false;
        };
        self.tabs_list.remove(index);
        effects.push(Effect::CloseCenterTab(id));
        if self.active_tab == Some(id) {
            let next = self.neighbour(index);
            self.active_tab = next;
            if let Some(next) = next {
                effects.push(Effect::FocusCenterTab(next));
            }
        }
        true
    }

    fn neighbour(&self, index: usize) -> Option<AgentId> {
        index
            .checked_sub(1)
            .and_then(|i| self.tabs_list.get(i))
            .or_else(|| self.tabs_list.get(index))
            .copied()
    }

    fn revert_open(
        &mut self,
        id: AgentId,
        active: Option<AgentId>,
        selected: Option<AgentId>,
        effects: &mut Vec<Effect>,
    ) {
        if let Some(index) = self.tabs_list.iter().position(|t| *t == id) {
            self.tabs_list.remove(index);
            effects.push(Effect::CloseCenterTab(id));
            if self.active_tab == Some(id) {
                let back = active.filter(|tab| self.tabs_list.contains(tab));
                self.active_tab = back.or_else(|| self.neighbour(index));
                effects.extend(self.active_tab.map(Effect::FocusCenterTab));
            }
        }
        self.selected = selected.filter(|agent| self.has_agent(*agent));
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.agents = model.agents().into_iter().cloned().collect();
        self.repos = model.repos().to_vec();
        self.selected = model.selected();
        self.tabs_list = model.tabs().to_vec();
        self.active_tab = model.active_tab();
    }
}

/// Reports center bounds from prepaint directly to [`WorkspaceAgentsState`].
pub(crate) fn report_agents_center_bounds(
    state: &WeakEntity<WorkspaceAgentsState>,
    rect: PixelRect,
    cx: &mut App,
) {
    let Ok(Some(listener)) = state.update(cx, |state, _| state.record_center_rect(rect)) else {
        return;
    };
    let state = state.clone();
    cx.defer(move |cx| {
        let _ = state.update(cx, |state, cx| state.set_tab_bounds(rect, cx));
        if let Some(listener) = listener {
            listener(rect, cx);
        }
    });
}

#[derive(Default)]
pub struct IntentsState {
    intents: Vec<Intent>,
    intents_loaded: bool,
    agent_defaults: Option<AgentDefaults>,
    feedback_settings: Option<FeedbackSettings>,
    limits: Option<LimitsStatus>,
    /// The daemon's programs status, beside the agent defaults it explains
    /// (the container engine's state and the agent image's).
    programs: Option<ProgramsStatus>,
}

impl IntentsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intents(&self) -> Vec<&Intent> {
        use std::cmp::Reverse;
        let mut intents: Vec<&Intent> = self.intents.iter().collect();
        intents.sort_by_key(|i| (Reverse(i.updated_at), i.id.0));
        intents
    }

    pub fn intent(&self, id: IntentId) -> Option<&Intent> {
        self.intents.iter().find(|i| i.id == id)
    }

    pub fn intents_loaded(&self) -> bool {
        self.intents_loaded
    }

    pub fn agent_defaults(&self) -> Option<&AgentDefaults> {
        self.agent_defaults.as_ref()
    }

    /// [`ShellModel::default_program`] for this slice.
    pub fn default_program(&self) -> AgentProgram {
        self.agent_defaults()
            .map(|defaults| defaults.program)
            .unwrap_or_default()
    }

    pub fn feedback_settings(&self) -> Option<&FeedbackSettings> {
        self.feedback_settings.as_ref()
    }

    pub fn limits(&self) -> Option<&LimitsStatus> {
        self.limits.as_ref()
    }

    /// The daemon's programs status: `None` until the connect's read answers
    /// and after one that failed.
    pub fn programs(&self) -> Option<&ProgramsStatus> {
        self.programs.as_ref()
    }

    /// Computes [`RuntimeInfoVm`] from current limits, the sign-ins' overview
    /// (the other domain's, as the caller reads it) + connection's daemon
    /// host/path.
    pub fn runtime_info(
        &self,
        conn: &ConnectionState,
        sign_ins: Option<&SignInsOverview>,
    ) -> Option<RuntimeInfoVm> {
        let mut model = ShellModel::new();
        model.apply(Action::ConnectionChanged(conn.connection()));
        if let Some(overview) = sign_ins {
            model.apply(Action::SignInsLoaded(overview.clone()));
        }
        if !self.intents.is_empty() {
            model.apply(Action::IntentsLoaded(self.intents.clone()));
        }
        if let Some(defaults) = &self.agent_defaults {
            model.apply(Action::AgentDefaultsLoaded(defaults.clone()));
        }
        if let Some(limits) = &self.limits {
            model.apply(Action::LimitsLoaded(limits.clone()));
        }
        model.apply(Action::DaemonHostLoaded(conn.daemon_host().cloned()));
        model.apply(Action::DataPathChanged(conn.data_path().cloned()));
        runtime_info(&model, conn.now().with_timezone(&Utc), &*conn.zone())
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.intents = model.intents().into_iter().cloned().collect();
        self.intents_loaded = model.intents_loaded();
        self.agent_defaults = model.agent_defaults().cloned();
        self.feedback_settings = model.feedback_settings().cloned();
        self.limits = model.limits().cloned();
        self.programs = model.programs().cloned();
    }

    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::IntentsLoaded(intents) => {
                let changed = !self.intents_loaded || self.intents != intents;
                self.intents = intents;
                self.intents_loaded = true;
                changed
            }
            Action::IntentUpserted(intent) => self.upsert_intent(intent),
            Action::AgentDefaultsLoaded(defaults) => {
                let changed = self.agent_defaults.as_ref() != Some(&defaults);
                self.agent_defaults = Some(defaults);
                changed
            }
            Action::FeedbackSettingsLoaded(settings) => {
                let changed = self.feedback_settings.as_ref() != Some(&settings);
                self.feedback_settings = Some(settings);
                changed
            }
            Action::LimitsLoaded(status) => self.replace_limits(status),
            Action::LimitsUnknown => self.limits.take().is_some(),
            Action::ProgramsLoaded(status) => {
                let changed = self.programs.as_ref() != Some(&status);
                self.programs = Some(status);
                changed
            }
            Action::ProgramsUnknown => self.programs.take().is_some(),
            Action::Event(event) => match event.kind {
                EventKind::IntentCreated(intent) | EventKind::IntentUpdated(intent) => {
                    self.upsert_intent(intent)
                }
                EventKind::LimitsUpdated(status) => self.replace_limits(status),
                _ => false,
            },
            _ => false,
        }
    }

    fn upsert_intent(&mut self, intent: Intent) -> bool {
        match self.intents.iter_mut().find(|i| i.id == intent.id) {
            Some(stored) if stored.updated_at > intent.updated_at || *stored == intent => false,
            Some(stored) => {
                *stored = intent;
                true
            }
            None => {
                self.intents.push(intent);
                true
            }
        }
    }

    fn replace_limits(&mut self, status: LimitsStatus) -> bool {
        let changed = self.limits.as_ref().is_none_or(|old| {
            let LimitsStatus {
                at: _,
                machine,
                usage,
                plan,
                holds,
            } = old;
            *machine != status.machine
                || *usage != status.usage
                || *plan != status.plan
                || *holds != status.holds
        });
        self.limits = Some(status);
        changed
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsEvent {
    ShowRecord,
}

pub struct PluginsState {
    plugins: PluginsModel,
    tool_icons: IconCache,
    selected_record: Option<SelectedRecord>,
    action_runs: ActionRunsModel,
    monitors: MonitorsModel,
    hooks: Rc<SharedHooks>,
    chrome: WeakEntity<ChromeState>,
    compat: Option<WeakEntity<ShellState>>,
}

impl EventEmitter<PluginsEvent> for PluginsState {}

impl PluginsState {
    pub(crate) fn new(hooks: Rc<SharedHooks>) -> Self {
        Self {
            plugins: PluginsModel::default(),
            tool_icons: IconCache::default(),
            selected_record: None,
            action_runs: ActionRunsModel::default(),
            monitors: MonitorsModel::default(),
            hooks,
            chrome: WeakEntity::new_invalid(),
            compat: None,
        }
    }

    pub(crate) fn wire(&mut self, chrome: WeakEntity<ChromeState>, compat: WeakEntity<ShellState>) {
        self.chrome = chrome;
        self.compat = Some(compat);
    }

    pub fn plugins(&self) -> &PluginsModel {
        &self.plugins
    }

    pub fn tool_icons(&self) -> &IconCache {
        &self.tool_icons
    }

    pub fn selected_record(&self) -> Option<&SelectedRecord> {
        self.selected_record.as_ref()
    }

    pub fn action_runs(&self) -> &ActionRunsModel {
        &self.action_runs
    }

    pub fn monitors(&self) -> &MonitorsModel {
        &self.monitors
    }

    pub fn record_tool_listed(&self, record: &SelectedRecord) -> bool {
        self.plugins.tool(&record.tool_id).is_some_and(|tool| {
            tool.plugin_id == record.plugin_id && !matches!(tool.state, PluginState::Disabled)
        })
    }

    pub fn select_record(&mut self, record: SelectedRecord, cx: &mut Context<Self>) {
        if !self.record_tool_listed(&record) {
            tracing::debug!("a record of a tool not listed is not selected");
            return;
        }
        tracing::debug!("record selected");
        self.selected_record = Some(record.clone());
        cx.emit(PluginsEvent::ShowRecord);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_selected_record_from_domain(Some(record), true, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn refresh_selected(
        &mut self,
        plugin_id: &str,
        resource: &str,
        item: &ResourceItem,
        cx: &mut Context<Self>,
    ) {
        let Some(held) = self.selected_record.as_mut() else {
            return;
        };
        let same =
            held.plugin_id == plugin_id && held.resource == resource && held.item.id == item.id;
        if !same || item.synced_at < held.item.synced_at || held.item == *item {
            return;
        }
        tracing::trace!("a newer copy of the selected record");
        held.item = item.clone();
        let updated = held.clone();
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_selected_record_from_domain(Some(updated), false, cx);
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.plugins = model.plugins().clone();
        self.action_runs = model.action_runs().clone();
        self.monitors = model.monitors().clone();
    }

    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::PluginsLoaded { plugins, tools } => self.plugins.load(plugins, tools),
            Action::PluginsUnknown => self.plugins.forget(),
            Action::ToolsLoaded(tools) => self.plugins.load_tools(tools),
            Action::PluginFieldsRead(statuses) => self.plugins.take_fields(statuses),
            Action::ActionRunsLoaded { newest, awaiting } => {
                self.action_runs.load(newest, awaiting)
            }
            Action::ActionRunsOlderLoaded { epoch, page } => {
                self.action_runs.load_older(epoch, page)
            }
            Action::ActionRunsUpserted(runs) => self.action_runs.upsert(runs),
            Action::ActionRunsUnknown => self.action_runs.forget(),
            Action::MonitorsReadStarted => {
                self.monitors.read_started();
                false
            }
            // Returns what `mark_stale` did, so the watch is woken to read.
            Action::MonitorsStale => self.monitors.mark_stale(),
            Action::MonitorsLoaded {
                monitors,
                alerts,
                capped,
            } => self.monitors.load(monitors, alerts, capped),
            Action::MonitorsUnknown => self.monitors.forget(),
            Action::MonitorUpserted(monitor) => self.monitors.upsert_monitor(monitor),
            Action::MonitorRemoved(id) => self.monitors.remove_monitor(&id),
            Action::AlertUpserted(alert) => self.monitors.upsert_alert(alert),
            Action::Event(event) => match event.kind {
                kind @ (EventKind::AlertRaised(_)
                | EventKind::AlertRecovered(_)
                | EventKind::MonitorUpdated(_)) => self.monitors.apply_event(&kind),
                EventKind::PluginUpdated(status) => self.plugins.apply_update(status),
                EventKind::ResourceSynced {
                    plugin_id,
                    resource,
                    deleted,
                    ..
                } => self.plugins.apply_synced(&plugin_id, &resource, deleted),
                EventKind::ActionRunUpdated(run) => self.action_runs.upsert(vec![run]),
                _ => false,
            },
            _ => false,
        }
    }

    pub(crate) fn clear_unlisted_record(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .selected_record
            .as_ref()
            .is_some_and(|record| !self.record_tool_listed(record))
        {
            tracing::debug!("the selected record's tool is gone; its detail closes");
            self.selected_record = None;
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.clear_right_record(cx);
            });
            cx.notify();
            true
        } else {
            false
        }
    }
}

/// Owned ONLY by [`SecretsState`] and observed ONLY by
/// [`SecretsSection`](crate::views::settings::secrets::SecretsSection).
#[derive(Default)]
pub struct SecretsState {
    secrets: Option<SecretsOverview>,
}

impl SecretsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn secrets(&self) -> Option<&SecretsOverview> {
        self.secrets.as_ref()
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.secrets = model.secrets().cloned();
    }

    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::SecretsLoaded(overview) => {
                let changed = self.secrets.as_ref() != Some(&overview);
                self.secrets = Some(overview);
                changed
            }
            Action::SecretsUnknown => self.secrets.take().is_some(),
            _ => false,
        }
    }
}

/// Owned ONLY by [`SignInsState`]: the daemon's sign-ins overview, which the
/// sign-ins views of this shell's runtime observe. A twin of
/// [`SecretsState`].
#[derive(Default)]
pub struct SignInsState {
    sign_ins: Option<SignInsOverview>,
}

impl SignInsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sign_ins(&self) -> Option<&SignInsOverview> {
        self.sign_ins.as_ref()
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.sign_ins = model.sign_ins().cloned();
    }

    /// Whether `action` changed what the state holds.
    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::SignInsLoaded(overview) => {
                let changed = self.sign_ins.as_ref() != Some(&overview);
                self.sign_ins = Some(overview);
                changed
            }
            Action::SignInsUnknown => self.sign_ins.take().is_some(),
            _ => false,
        }
    }
}

/// What a repository's host depends on may have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostsEvent {
    /// What a repository's host depends on may have changed: read them again.
    ReadWanted,
}

/// Owned ONLY by [`HostsState`]: `GET /v1/repos/hosts`' answer, which
/// [`HostsWatch`](crate::views::hosts_watch::HostsWatch) keeps.
#[derive(Default)]
pub struct HostsState {
    repo_hosts: Option<Vec<RepoHost>>,
}

impl EventEmitter<HostsEvent> for HostsState {}

impl HostsState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Each repository's host, once read; gone when a read failed or was not answered in
    /// time. A dropped connection keeps them until the next read.
    pub fn repo_hosts(&self) -> Option<&[RepoHost]> {
        self.repo_hosts.as_deref()
    }

    /// The host of repository `id`, when the hosts are known and list it.
    pub fn host_of(&self, id: RepoId) -> Option<&RepoHost> {
        self.repo_hosts()?.iter().find(|host| host.repo_id == id)
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.repo_hosts = model.repo_hosts().map(<[RepoHost]>::to_vec);
    }

    /// Whether `action` (`RepoHostsLoaded`, `RepoHostsUnknown`) changed what the state holds.
    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::RepoHostsLoaded(hosts) => {
                let changed = self.repo_hosts.as_deref() != Some(hosts.as_slice());
                self.repo_hosts = Some(hosts);
                changed
            }
            Action::RepoHostsUnknown => self.repo_hosts.take().is_some(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromeEvent {
    LeftPaneChanged,
    Reveal(RailEntry),
    FocusSettings(SettingsSection),
    OpenIntent(IntentId),
    RightDockChanged,
    BottomPaneChanged,
}

pub struct ChromeState {
    left_pane: LeftPaneLayout,
    right_dock_open: bool,
    right_tool: Option<String>,
    right_record: bool,
    bottom: BottomPaneLayout,
    changes_shown: bool,
    app_state: Rc<RefCell<AppStateHolder>>,
    status: Option<StatusMessage>,
    status_timer: Option<Task<()>>,
    status_set_offline: bool,
    hooks: Rc<SharedHooks>,
    updater: Rc<dyn Updater>,
    update: UpdateState,
    update_task: Option<Task<()>>,
    connection: WeakEntity<ConnectionState>,
    plugins: WeakEntity<PluginsState>,
    compat: Option<WeakEntity<ShellState>>,
}

impl EventEmitter<ChromeEvent> for ChromeState {}

impl ChromeState {
    pub(crate) fn new(
        left_pane: LeftPaneLayout,
        app_state: Rc<RefCell<AppStateHolder>>,
        hooks: Rc<SharedHooks>,
    ) -> Self {
        Self {
            left_pane,
            right_dock_open: true,
            right_tool: None,
            right_record: false,
            bottom: BottomPaneLayout::default(),
            changes_shown: false,
            app_state,
            status: None,
            status_timer: None,
            status_set_offline: false,
            hooks,
            updater: Rc::new(NoUpdater),
            update: UpdateState::UpToDate,
            update_task: None,
            connection: WeakEntity::new_invalid(),
            plugins: WeakEntity::new_invalid(),
            compat: None,
        }
    }

    pub(crate) fn wire(
        &mut self,
        connection: WeakEntity<ConnectionState>,
        plugins: WeakEntity<PluginsState>,
        compat: WeakEntity<ShellState>,
    ) {
        self.connection = connection;
        self.plugins = plugins;
        self.compat = Some(compat);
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
        tracing::debug!(?mode, "left pane mode");
        self.left_pane.mode = mode;
        cx.emit(ChromeEvent::LeftPaneChanged);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let layout = self.left_pane;
                let _ = compat.update(cx, |s, cx| s.sync_left_pane_from_domain(layout, cx));
            }
        }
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
        tracing::trace!(?width, "left pane expanded width");
        self.left_pane.expanded_width = width;
        cx.emit(ChromeEvent::LeftPaneChanged);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let layout = self.left_pane;
                let _ = compat.update(cx, |s, cx| s.sync_left_pane_from_domain(layout, cx));
            }
        }
        cx.notify();
    }

    pub fn right_entry(&self) -> RailEntry {
        self.app_state
            .borrow()
            .state
            .right_pane
            .unwrap_or(RailEntry::Settings)
    }

    pub fn set_right_entry(&mut self, entry: RailEntry, cx: &mut Context<Self>) {
        {
            let mut holder = self.app_state.borrow_mut();
            if holder.state.right_pane == Some(entry) {
                return;
            }
            tracing::debug!(?entry, "right pane");
            holder.state.right_pane = Some(entry);
            holder.save(AppStateKey::RightPane);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let app_state = self.app_state.borrow().state.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_right_from_domain(
                        app_state,
                        self.right_tool.clone(),
                        self.right_record,
                        self.right_dock_open,
                        cx,
                    );
                });
            }
        }
        cx.emit(ChromeEvent::RightDockChanged);
        cx.notify();
    }

    pub fn right_view(&self, cx: &App) -> RightView {
        let Some(plugins_entity) = self.plugins.upgrade() else {
            return RightView::Entry(self.right_entry());
        };
        let plugins = plugins_entity.read(cx);
        if self.right_record
            && plugins
                .selected_record()
                .is_some_and(|record| plugins.record_tool_listed(record))
        {
            return RightView::Record;
        }
        match &self.right_tool {
            Some(id)
                if plugins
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
        match view {
            RightView::Entry(entry) => {
                let record = std::mem::take(&mut self.right_record);
                let tool = self.right_tool.take().is_some();
                if tool || record {
                    cx.emit(ChromeEvent::RightDockChanged);
                    cx.notify();
                }
                self.set_right_entry(entry, cx);
                self.sync_right_to_compat(cx);
            }
            RightView::Tool(id) => {
                let record = std::mem::take(&mut self.right_record);
                if self.right_tool.as_deref() != Some(id.as_str()) || record {
                    tracing::debug!("right pane: a tool");
                    self.right_tool = Some(id);
                    self.sync_right_to_compat(cx);
                    cx.emit(ChromeEvent::RightDockChanged);
                    cx.notify();
                }
            }
            RightView::Record => {
                if self.right_tool.take().is_some() || !self.right_record {
                    tracing::debug!("right pane: the selected record");
                    self.right_record = true;
                    self.sync_right_to_compat(cx);
                    cx.emit(ChromeEvent::RightDockChanged);
                    cx.notify();
                }
            }
        }
    }

    pub fn right_dock_open(&self) -> bool {
        self.right_dock_open
    }

    pub(crate) fn set_right_dock_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.right_dock_open == open {
            return;
        }
        tracing::debug!(open, "right dock");
        self.right_dock_open = open;
        self.sync_right_to_compat(cx);
        cx.emit(ChromeEvent::RightDockChanged);
        cx.notify();
    }

    fn clear_right_record(&mut self, cx: &mut Context<Self>) {
        if self.right_record {
            self.right_record = false;
            self.sync_right_to_compat(cx);
            cx.emit(ChromeEvent::RightDockChanged);
            cx.notify();
        }
    }

    fn sync_right_to_compat(&self, cx: &mut Context<Self>) {
        if self.hooks.in_facade() {
            return;
        }
        if let Some(compat) = &self.compat {
            let app_state = self.app_state.borrow().state.clone();
            let tool = self.right_tool.clone();
            let record = self.right_record;
            let open = self.right_dock_open;
            let _ = compat.update(cx, |s, cx| {
                s.sync_right_from_domain(app_state, tool, record, open, cx);
            });
        }
    }

    pub fn bottom_layout(&self) -> BottomPaneLayout {
        self.hooks.bottom.get()
    }

    pub fn set_bottom_layout(&mut self, bottom: BottomPaneLayout, cx: &mut Context<Self>) {
        if self.hooks.bottom.get() == bottom {
            return;
        }
        self.hooks.bottom.set(bottom);
        self.bottom = bottom;
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn changes_shown(&self) -> bool {
        self.hooks.changes_shown.get()
    }

    /// Shows Changes in the bottom pane (which drops Alerts) or stops showing it.
    pub fn set_changes_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        let dropped_alerts = shown && self.hooks.alerts_shown.replace(false);
        if self.hooks.changes_shown.get() == shown && !dropped_alerts {
            return;
        }
        self.hooks.changes_shown.set(shown);
        self.changes_shown = shown;
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn alerts_shown(&self) -> bool {
        self.hooks.alerts_shown.get()
    }

    /// Shows Alerts in the bottom pane (which drops Changes) or stops showing
    /// it. Not saved, as Changes is not.
    pub fn set_alerts_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        let dropped_changes = shown && self.hooks.changes_shown.replace(false);
        if self.hooks.alerts_shown.get() == shown && !dropped_changes {
            return;
        }
        if dropped_changes {
            self.changes_shown = false;
        }
        self.hooks.alerts_shown.set(shown);
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn bottom_tool(&self) -> Option<String> {
        self.app_state.borrow().state.bottom_tool.clone()
    }

    pub fn set_bottom_tool(&mut self, id: String, cx: &mut Context<Self>) {
        {
            let mut holder = self.app_state.borrow_mut();
            if holder.state.bottom_tool.as_deref() == Some(id.as_str()) {
                return;
            }
            tracing::debug!("bottom pane");
            holder.state.bottom_tool = Some(id);
            holder.save(AppStateKey::BottomTool);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let app_state = self.app_state.borrow().state.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_app_state_from_domain(app_state, cx);
                });
            }
        }
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn settings_section_expanded(&self, section: SettingsSection) -> bool {
        !self
            .app_state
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
        tracing::debug!(?section, expanded, "settings section");
        {
            let mut holder = self.app_state.borrow_mut();
            let collapsed = &mut holder.state.collapsed_sections;
            if expanded {
                collapsed.retain(|s| *s != section);
            } else {
                collapsed.push(section);
            }
            holder.save(AppStateKey::CollapsedSections);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let app_state = self.app_state.borrow().state.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_app_state_from_domain(app_state, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn request_settings_focus(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        tracing::debug!(?section, "settings focus requested");
        self.set_settings_section_expanded(section, true, cx);
        self.reveal(RailEntry::Settings, cx);
        cx.emit(ChromeEvent::FocusSettings(section));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::FocusSettings(section));
                });
            }
        }
    }

    pub fn reveal(&mut self, entry: RailEntry, cx: &mut Context<Self>) {
        tracing::debug!(?entry, "reveal requested");
        cx.emit(ChromeEvent::Reveal(entry));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::Reveal(entry));
                });
            }
        }
    }

    pub fn open_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        tracing::debug!(intent = %id, "open intent requested");
        cx.emit(ChromeEvent::OpenIntent(id));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::OpenIntent(id));
                });
            }
        }
    }

    pub fn status(&self) -> Option<&StatusMessage> {
        self.status.as_ref()
    }

    pub fn set_info_status_duration(&mut self, duration: Duration) {
        self.hooks.info_status_duration.set(duration);
    }

    pub fn set_status(
        &mut self,
        message: StatusMessage,
        offline_override: bool,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(kind = ?message.kind, "status message");
        self.status_timer = (message.kind == StatusKind::Info).then(|| {
            let duration = self.hooks.info_status_duration.get();
            cx.spawn(async move |chrome, cx| {
                cx.background_executor().timer(duration).await;
                let _ = chrome.update(cx, |chrome, cx| {
                    chrome.status = None;
                    chrome.status_timer = None;
                    chrome.sync_status_to_compat(cx);
                    cx.notify();
                });
            })
        });
        let disconnected = self
            .connection
            .upgrade()
            .is_some_and(|c| c.read(cx).connection() != Connection::Connected);
        self.status_set_offline = offline_override || disconnected;
        self.status = Some(message);
        self.sync_status_to_compat(cx);
        cx.notify();
    }

    pub fn set_lasting_status(&mut self, message: StatusMessage, cx: &mut Context<Self>) {
        self.set_status(message, false, cx);
        self.status_set_offline = false;
    }

    pub fn clear_status(&mut self, cx: &mut Context<Self>) {
        self.status_timer = None;
        if self.status.take().is_some() {
            self.sync_status_to_compat(cx);
            cx.notify();
        }
    }

    fn clear_offline_error(&mut self, cx: &mut Context<Self>) {
        if self.status_set_offline
            && self
                .status
                .as_ref()
                .is_some_and(|s| s.kind == StatusKind::Error)
        {
            tracing::debug!("clearing a status error set while disconnected");
            self.clear_status(cx);
        }
    }

    fn sync_status_to_compat(&self, cx: &mut Context<Self>) {
        if self.hooks.in_facade() {
            return;
        }
        if let Some(compat) = &self.compat {
            let status = self.status.clone();
            let _ = compat.update(cx, |s, cx| {
                s.sync_status_from_domain(status, cx);
            });
        }
    }

    pub fn set_updater(&mut self, updater: Rc<dyn Updater>, cx: &mut Context<Self>) {
        self.updater = updater;
        self.update_task = None;
        self.update = UpdateState::UpToDate;
        self.sync_update_to_compat(cx);
        self.check_for_updates(cx);
    }

    pub fn update_state(&self) -> &UpdateState {
        &self.update
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.update_task.is_some() || matches!(self.update, UpdateState::RestartRequired { .. })
        {
            return;
        }
        let check = self.updater.check();
        self.update_task = Some(cx.spawn(async move |chrome, cx| {
            let found = check.await;
            let _ = chrome.update(cx, |chrome, cx| {
                chrome.update_task = None;
                if chrome.update != found {
                    tracing::debug!(?found, "update state");
                    chrome.update = found;
                    chrome.sync_update_to_compat(cx);
                    cx.notify();
                }
            });
        }));
    }

    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let version = match &self.update {
            UpdateState::Available { version } | UpdateState::Failed { version, .. } => {
                version.clone()
            }
            UpdateState::UpToDate
            | UpdateState::Installing { .. }
            | UpdateState::RestartRequired { .. } => return,
        };
        tracing::debug!(%version, "installing an update");
        self.update = UpdateState::Installing {
            version: version.clone(),
        };
        let install = self.updater.install(version.clone());
        self.update_task = Some(cx.spawn(async move |chrome, cx| {
            let result = install.await;
            let _ = chrome.update(cx, |chrome, cx| {
                chrome.update_task = None;
                match result {
                    Ok(()) => {
                        chrome.update = UpdateState::RestartRequired {
                            version: version.clone(),
                        };
                        chrome.set_status(
                            StatusMessage::info(format!(
                                "Update v{version} installed. Restart SmithAgents to finish."
                            )),
                            false,
                            cx,
                        );
                    }
                    Err(message) => {
                        tracing::warn!(%version, "the update failed");
                        chrome.update = UpdateState::Failed {
                            version,
                            message: message.clone(),
                        };
                        chrome.set_status(
                            StatusMessage::error(format!("Update failed: {message}")),
                            false,
                            cx,
                        );
                    }
                }
                chrome.sync_update_to_compat(cx);
                cx.notify();
            });
        }));
        self.sync_update_to_compat(cx);
        cx.notify();
    }

    fn sync_update_to_compat(&self, cx: &mut Context<Self>) {
        if self.hooks.in_facade() {
            return;
        }
        if let Some(compat) = &self.compat {
            let update = self.update.clone();
            let _ = compat.update(cx, |s, cx| {
                s.sync_update_from_domain(update, cx);
            });
        }
    }
}

/// Narrow domain-sliced handle bundle cloned into views. Never holds a strong
/// reference to [`ShellState`].
#[derive(Clone)]
pub struct ShellServices {
    pub meta: Entity<WorkspaceMeta>,
    pub connection: Entity<ConnectionState>,
    pub appearance: Entity<AppearanceState>,
    pub agents: Entity<WorkspaceAgentsState>,
    pub intents: Entity<IntentsState>,
    pub plugins: Entity<PluginsState>,
    pub secrets: Entity<SecretsState>,
    pub sign_ins: Entity<SignInsState>,
    pub hosts: Entity<HostsState>,
    pub chats: Entity<ChatsState>,
    pub chrome: Entity<ChromeState>,
    pub command_host: Entity<ShellCommandHost>,
    pub(crate) hooks: Rc<SharedHooks>,
}

/// Routes `Action` batches strictly to owning domain entities and calls
/// `cx.notify()` only on entities whose domain state changed.
pub struct ShellDispatcher;

impl ShellDispatcher {
    pub fn dispatch(services: &ShellServices, action: Action, cx: &mut App) {
        let compat = services.connection.read(cx).compat_weak();
        Self::dispatch_all(services, vec![action], compat.as_ref(), cx);
    }

    pub fn dispatch_all(
        services: &ShellServices,
        actions: Vec<Action>,
        compat: Option<&WeakEntity<ShellState>>,
        cx: &mut App,
    ) {
        let was_connected = services.connection.read(cx).connection() == Connection::Connected;
        let mut conn_changed = false;
        let mut became_connected = false;
        let mut agents_changed = false;
        let mut intents_changed = false;
        let mut plugins_changed = false;
        let mut secrets_changed = false;
        let mut sign_ins_changed = false;
        let mut hosts_changed = false;
        let mut hosts_read_wanted = false;
        let mut added_statuses: Vec<String> = Vec::new();
        let compat_actions = compat.is_some().then(|| actions.clone());

        for action in actions {
            if matches!(
                &action,
                Action::RepoAdded(_) | Action::RepoUpdated(_) | Action::PluginsLoaded { .. }
            ) {
                hosts_read_wanted = true;
            }
            if let Action::RepoAdded(repo) = &action {
                added_statuses.push(repository_added_text(&repo.path));
            }
            if let Action::Snapshot { latest_seq, .. } = &action {
                services.connection.update(cx, |c, _| {
                    c.last_seq = Some(*latest_seq);
                });
            }
            if let Action::Event(ref event) = action {
                let stale = services
                    .connection
                    .read(cx)
                    .last_seq
                    .is_some_and(|last| event.seq <= last);
                if stale {
                    continue;
                }
                let seq = event.seq;
                services.connection.update(cx, |c, _| {
                    c.last_seq = Some(seq);
                });
                if let EventKind::PluginUpdated(status) = &event.kind {
                    let serves_hosts = services
                        .plugins
                        .read(cx)
                        .plugins()
                        .plugin(&status.id)
                        .is_some_and(|plugin| plugin.provides.iter().any(|c| c == "host"));
                    hosts_read_wanted |= serves_hosts;
                }
                match &event.kind {
                    EventKind::AgentCreated(_)
                    | EventKind::AgentUpdated(_)
                    | EventKind::AgentClosed { .. }
                    | EventKind::MessageAppended(_) => {
                        if services
                            .agents
                            .update(cx, |a, cx| a.apply_action(action, cx))
                        {
                            agents_changed = true;
                        }
                    }
                    EventKind::IntentCreated(_)
                    | EventKind::IntentUpdated(_)
                    | EventKind::LimitsUpdated(_) => {
                        if services.intents.update(cx, |i, _| i.apply_action(action)) {
                            intents_changed = true;
                        }
                    }
                    EventKind::PluginUpdated(_)
                    | EventKind::ResourceSynced { .. }
                    | EventKind::ActionRunUpdated(_)
                    | EventKind::AlertRaised(_)
                    | EventKind::AlertRecovered(_)
                    | EventKind::MonitorUpdated(_) => {
                        if services.plugins.update(cx, |p, _| p.apply_action(action)) {
                            plugins_changed = true;
                        }
                    }
                    EventKind::TurnDelta { .. }
                    | EventKind::SecretsUpdated {}
                    | EventKind::SignInsUpdated {}
                    | EventKind::ProgramsUpdated {} => {}
                }
                continue;
            }

            match action {
                Action::ConnectionChanged(conn) => {
                    tracing::debug!(connection = ?conn, "daemon connection changed");
                    let changed = services
                        .connection
                        .update(cx, |c, cx| c.set_connection(conn, cx));
                    if changed {
                        conn_changed = true;
                    }
                    if conn == Connection::Connected {
                        became_connected = true;
                    }
                }
                Action::DaemonHostLoaded(host) => {
                    let changed = services.connection.update(cx, |c, _| {
                        std::mem::replace(&mut c.daemon_host, host) != c.daemon_host
                    });
                    if changed {
                        conn_changed = true;
                    }
                }
                Action::DataPathChanged(path) => {
                    let changed = services.connection.update(cx, |c, _| {
                        std::mem::replace(&mut c.data_path, path) != c.data_path
                    });
                    if changed {
                        conn_changed = true;
                    }
                }
                Action::Snapshot { .. }
                | Action::SelectAgent(_)
                | Action::OpenTab(_)
                | Action::CloseTab(_)
                | Action::RevertOpen { .. }
                | Action::RepoAdded(_)
                | Action::RepoUpdated(_) => {
                    if services
                        .agents
                        .update(cx, |a, cx| a.apply_action(action, cx))
                    {
                        agents_changed = true;
                    }
                }
                Action::IntentsLoaded(_)
                | Action::IntentUpserted(_)
                | Action::AgentDefaultsLoaded(_)
                | Action::FeedbackSettingsLoaded(_)
                | Action::LimitsLoaded(_)
                | Action::LimitsUnknown
                | Action::ProgramsLoaded(_)
                | Action::ProgramsUnknown => {
                    if services.intents.update(cx, |i, _| i.apply_action(action)) {
                        intents_changed = true;
                    }
                }
                Action::PluginsLoaded { .. }
                | Action::PluginsUnknown
                | Action::ToolsLoaded(_)
                | Action::PluginFieldsRead(_)
                | Action::ActionRunsLoaded { .. }
                | Action::ActionRunsOlderLoaded { .. }
                | Action::ActionRunsUpserted(_)
                | Action::ActionRunsUnknown
                | Action::MonitorsReadStarted
                | Action::MonitorsStale
                | Action::MonitorsLoaded { .. }
                | Action::MonitorsUnknown
                | Action::MonitorUpserted(_)
                | Action::MonitorRemoved(_)
                | Action::AlertUpserted(_) => {
                    if services.plugins.update(cx, |p, _| p.apply_action(action)) {
                        plugins_changed = true;
                    }
                }
                Action::SecretsLoaded(_) | Action::SecretsUnknown => {
                    if services.secrets.update(cx, |s, _| s.apply_action(action)) {
                        secrets_changed = true;
                    }
                }
                Action::SignInsLoaded(_) | Action::SignInsUnknown => {
                    if services.sign_ins.update(cx, |s, _| s.apply_action(action)) {
                        sign_ins_changed = true;
                    }
                }
                Action::RepoHostsLoaded(_) | Action::RepoHostsUnknown => {
                    if services.hosts.update(cx, |h, _| h.apply_action(action)) {
                        hosts_changed = true;
                    }
                }
                Action::Event(_) => {}
            }
        }

        if became_connected {
            services
                .agents
                .update(cx, |a, cx| a.refresh_tab_connections(cx));
            if !was_connected {
                services.chrome.update(cx, |chrome, cx| {
                    chrome.clear_offline_error(cx);
                });
            }
        }

        for text in added_statuses {
            services.chrome.update(cx, |chrome, cx| {
                chrome.set_status(StatusMessage::info(text), false, cx);
            });
        }

        let record_cleared = services
            .plugins
            .update(cx, |p, cx| p.clear_unlisted_record(cx));

        let link_changed = services.connection.update(cx, |conn, cx| {
            let latest = conn.current_link_error();
            let changed = latest != conn.link_error;
            conn.link_error = latest;
            conn.sync_error_watch(services.clone(), cx);
            changed
        });

        if conn_changed || link_changed {
            services.connection.update(cx, |_, cx| cx.notify());
        }
        if agents_changed {
            services.agents.update(cx, |_, cx| cx.notify());
        }
        if intents_changed {
            services.intents.update(cx, |_, cx| cx.notify());
        }
        if plugins_changed || record_cleared {
            services.plugins.update(cx, |_, cx| cx.notify());
        }
        if secrets_changed {
            services.secrets.update(cx, |_, cx| cx.notify());
        }
        if sign_ins_changed {
            services.sign_ins.update(cx, |_, cx| cx.notify());
        }
        if hosts_changed {
            services.hosts.update(cx, |_, cx| cx.notify());
        }
        if hosts_read_wanted {
            // Asks the hosts watch; no view observes this.
            services
                .hosts
                .update(cx, |_, cx| cx.emit(HostsEvent::ReadWanted));
        }

        if !services.hooks.in_facade() {
            if let (Some(compat), Some(mut compat_actions)) = (compat, compat_actions) {
                compat_actions.extend(services.agents.update(cx, |a, _| a.take_compat_actions()));
                let tab_ids = services.agents.read(cx).tab_ids_snapshot();
                let link_error = services.connection.read(cx).link_error.clone();
                let polling = services.connection.read(cx).error_watch.is_some();
                let any_changed = conn_changed
                    || link_changed
                    || agents_changed
                    || intents_changed
                    || plugins_changed
                    || secrets_changed
                    || sign_ins_changed
                    || hosts_changed
                    || record_cleared;
                let _ = compat.update(cx, |s, cx| {
                    s.sync_dispatch_from_domain(
                        compat_actions,
                        tab_ids,
                        link_error,
                        polling,
                        record_cleared,
                        any_changed,
                        cx,
                    );
                });
            }
        }
    }
}

fn pump_actions(
    mut actions: mpsc::Receiver<Action>,
    services: ShellServices,
    cx: &mut Context<ConnectionState>,
) -> Task<()> {
    cx.spawn(async move |conn, cx| {
        while let Some(first) = actions.recv().await {
            let mut batch = vec![first];
            while let Ok(next) = actions.try_recv() {
                batch.push(next);
            }
            let compat = conn.read_with(cx, |c, _| c.compat.clone()).ok().flatten();
            cx.update(|cx| {
                ShellDispatcher::dispatch_all(&services, batch, compat.as_ref(), cx);
            });
        }
        tracing::debug!("daemon link channel closed");
    })
}

fn watch_link_error(services: ShellServices, cx: &mut Context<ConnectionState>) -> Task<()> {
    cx.spawn(async move |conn, cx| loop {
        cx.background_executor().timer(LINK_ERROR_POLL).await;
        if conn
            .update(cx, |conn, cx| {
                let compat = conn.compat.clone();
                conn.refresh_link_error(cx);
                let _ = compat;
                let _ = &services;
            })
            .is_err()
        {
            break;
        }
    })
}
