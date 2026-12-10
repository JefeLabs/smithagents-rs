//! GPUI-free shell state: the agent list, open tabs, selection, the
//! connection, the intents, the agent defaults, the limits status, the
//! plugins and their tools ([`PluginsModel`]), the daemon's machine and the
//! path to it, and the daemon's secrets overview (where each secret and
//! each variable of the agent's environment points, never a value), driven
//! by [`Action`]s.
//! Applying one returns the [`Effect`]s the view layer must carry out. Chat
//! content is not kept here; it belongs to the web tab.

use std::cmp::Reverse;

use smithagents_client::remote::PathInUse;
use smithagents_core::action::ActionRun;
use smithagents_core::agent::{Agent, AgentProgram, Repo};
use smithagents_core::daemon::HostInfo;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::hosts::RepoHost;
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::intent::{AgentDefaults, Intent};
use smithagents_core::limits::LimitsStatus;
use smithagents_core::monitor::{Alert, Monitor};
use smithagents_core::plugin::{PluginStatus, ToolInfo};
use smithagents_core::program::ProgramsStatus;
use smithagents_core::secrets::SecretsOverview;
use smithagents_core::sign_ins::SignInsOverview;

use crate::action_runs::ActionRunsModel;
use crate::monitors::MonitorsModel;
use crate::plugins_model::PluginsModel;

/// State of the link to the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Connection {
    #[default]
    Connecting,
    Connected,
    Reconnecting,
}

/// Something that happened: from the daemon, the link, or the user.
// Actions are short-lived values moved straight into `apply`; boxing the
// event would only complicate the public `Action::Event(Event)` shape.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Snapshot {
        agents: Vec<Agent>,
        repos: Vec<Repo>,
        latest_seq: u64,
    },
    Event(Event),
    ConnectionChanged(Connection),
    SelectAgent(AgentId),
    OpenTab(AgentId),
    CloseTab(AgentId),
    /// The view layer could not carry out `OpenTab(id)`: closes `id`'s tab
    /// again and puts the active tab and the selection back to what they were
    /// before it (`active`, `selected`), as far as they still exist.
    RevertOpen {
        id: AgentId,
        active: Option<AgentId>,
        selected: Option<AgentId>,
    },
    RepoAdded(Repo),
    /// A repository as a change answers it (its source control turned on or
    /// off): replaces the repository of that id. One the model does not have
    /// is not added.
    RepoUpdated(Repo),
    /// Every intent, as the link lists them at connect: replaces the list.
    IntentsLoaded(Vec<Intent>),
    /// An intent as a command's answer has it (an event carries it too).
    /// Kept unless the model has a later copy; see [`ShellModel::intents`].
    IntentUpserted(Intent),
    /// The agent defaults, as loaded at connect or as a change answers them.
    AgentDefaultsLoaded(AgentDefaults),
    /// The feedback settings, as loaded at connect or as a change answers them.
    FeedbackSettingsLoaded(FeedbackSettings),
    /// The daemon's limits status, as loaded at connect and read again 5
    /// seconds later and then every 15 seconds while connected: replaces the
    /// status, as a `limits_updated` event does.
    LimitsLoaded(LimitsStatus),
    /// The limits status could not be read at connect, and is sent in the
    /// place of `LimitsLoaded`: drops the status the model has, which may be
    /// from a daemon that has restarted since, so nothing is drawn from it
    /// until a read succeeds. A read that fails while connected sends
    /// nothing, and the last status stays.
    LimitsUnknown,
    /// The machine the daemon runs on, as its health says at each connect;
    /// `None` from a daemon built before it said so. Kept until replaced.
    DaemonHostLoaded(Option<HostInfo>),
    /// How the link reaches a daemon on another machine (pinned HTTPS, or an
    /// SSH port-forward and why), as at each connect; `None` for a daemon
    /// on this computer. Kept until replaced.
    DataPathChanged(Option<PathInUse>),
    /// Every plugin's status and the tools, as the link reads them at
    /// connect, or after a plugin event while they are not known: replaces
    /// both.
    PluginsLoaded {
        plugins: Vec<PluginStatus>,
        tools: Vec<ToolInfo>,
    },
    /// The plugins or the tools could not be read at connect, and this is
    /// sent in the place of `PluginsLoaded`: drops both, which may be from a
    /// daemon that has restarted since, so nothing of the plugins is drawn.
    PluginsUnknown,
    /// The tools, as the link reads them again after a plugin event:
    /// replaces the tools; ignored while the plugins are not known.
    ToolsLoaded(Vec<ToolInfo>),
    /// Plugins' statuses as the link reads them again after `plugin_updated`
    /// events (each plugin the events named; this app's own saves come so too).
    /// Only each resource's `fields` are taken (`PluginsModel::take_fields`).
    PluginFieldsRead(Vec<PluginStatus>),
    /// The daemon's secrets overview, as the link reads it at connect, after
    /// each `secrets_updated` event and after each secrets command: replaces
    /// the overview.
    SecretsLoaded(SecretsOverview),
    /// The overview could not be read at connect, and this is sent in the
    /// place of `SecretsLoaded`: drops the overview, which may be from a
    /// daemon that has restarted since. A read that fails while connected
    /// sends nothing, and the last overview stays.
    SecretsUnknown,
    /// The daemon's sign-ins overview, as the link reads it at connect, after
    /// each `sign_ins_updated` event and after each sign-in command:
    /// replaces the overview.
    SignInsLoaded(SignInsOverview),
    /// The overview could not be read at connect, and this is sent in the
    /// place of `SignInsLoaded`: drops the overview, which may be from a
    /// daemon that has restarted since. A read that fails while connected
    /// sends nothing, and the last overview stays.
    SignInsUnknown,
    /// Each repository's host, as the hosts watch reads them: replaces the list.
    RepoHostsLoaded(Vec<RepoHost>),
    /// The hosts could not be read (a refusal, or no answer in time): drops the list, which
    /// may be out of date. A connection that drops sends nothing: the list stays until the
    /// next read.
    RepoHostsUnknown,
    /// The daemon's programs status, as the link reads it at connect, after
    /// each `programs_updated` event and as the answer of each command that
    /// answers with it (a check, a build, a program's Try again): replaces
    /// the status.
    ProgramsLoaded(ProgramsStatus),
    /// The status could not be read at connect, and this is sent in the
    /// place of `ProgramsLoaded`: drops the status, which may be from a
    /// daemon that has restarted since. A read that fails while connected
    /// sends nothing, and the last status stays.
    ProgramsUnknown,
    /// The runs of plugins' actions, as two listings read at connect give
    /// them: the newest, and those that await a decision. Each is kept
    /// unless the model has a later copy; see
    /// [`ActionRunsModel`](crate::action_runs::ActionRunsModel).
    ActionRunsLoaded {
        newest: Vec<ActionRun>,
        awaiting: Vec<ActionRun>,
    },
    /// The page of runs older than the ones listed so far; an empty one is
    /// the end. `epoch` is the runs'
    /// [`epoch`](crate::action_runs::ActionRunsModel::epoch) when the page
    /// was asked for: a page asked for before the listings were read again,
    /// or before the runs were dropped, is not applied.
    ActionRunsOlderLoaded {
        epoch: u64,
        page: Vec<ActionRun>,
    },
    /// Runs as a command's answer has them (an event carries each too).
    ActionRunsUpserted(Vec<ActionRun>),
    /// The runs could not be read at connect, and this is sent in the place
    /// of `ActionRunsLoaded`: drops the runs, which may be from a daemon
    /// that has restarted since.
    ActionRunsUnknown,
    /// A read of the monitors and the open alerts is starting: clears the
    /// mark that asks for one and what events changed since the last read.
    MonitorsReadStarted,
    /// A person's command may have left the lists wrong (a create that got
    /// no answer): asks for a read. Changes nothing drawn.
    MonitorsStale,
    /// The monitors and the open alerts, as a read gives them; see
    /// [`MonitorsModel::load`].
    MonitorsLoaded {
        monitors: Vec<Monitor>,
        alerts: Vec<Alert>,
        capped: bool,
    },
    /// The lists could not be read: drops them, which may be of a daemon
    /// that has restarted since.
    MonitorsUnknown,
    /// A monitor as a command's answer has it.
    MonitorUpserted(Monitor),
    /// The id of a monitor a delete's answer says is gone.
    MonitorRemoved(String),
    /// An alert as a command's answer has it (a mute).
    AlertUpserted(Alert),
}

/// Work for the view layer after an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    OpenCenterTab(AgentId),
    CloseCenterTab(AgentId),
    FocusCenterTab(AgentId),
    UpdateTabAccent(AgentId),
}

/// The shell's state. Holds open agents only.
#[derive(Debug, Default)]
pub struct ShellModel {
    agents: Vec<Agent>,
    repos: Vec<Repo>,
    selected: Option<AgentId>,
    tabs: Vec<AgentId>,
    active_tab: Option<AgentId>,
    connection: Connection,
    last_seq: Option<u64>,
    intents: Vec<Intent>,
    /// An `IntentsLoaded` was applied.
    intents_loaded: bool,
    agent_defaults: Option<AgentDefaults>,
    feedback_settings: Option<FeedbackSettings>,
    limits: Option<LimitsStatus>,
    daemon_host: Option<HostInfo>,
    data_path: Option<PathInUse>,
    plugins: PluginsModel,
    secrets: Option<SecretsOverview>,
    sign_ins: Option<SignInsOverview>,
    repo_hosts: Option<Vec<RepoHost>>,
    programs: Option<ProgramsStatus>,
    action_runs: ActionRunsModel,
    monitors: MonitorsModel,
    /// Counts the changes to what the shell draws from the model.
    revision: u64,
}

impl ShellModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Open agents, oldest first (ties broken by id).
    pub fn agents(&self) -> Vec<&Agent> {
        let mut agents: Vec<&Agent> = self.agents.iter().collect();
        agents.sort_by_key(|a| (a.created_at, a.id.0));
        agents
    }

    /// The open agent `id`, if the model has it.
    pub fn agent(&self, id: AgentId) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn repos(&self) -> &[Repo] {
        &self.repos
    }

    pub fn selected(&self) -> Option<AgentId> {
        self.selected
    }

    pub fn tabs(&self) -> &[AgentId] {
        &self.tabs
    }

    pub fn active_tab(&self) -> Option<AgentId> {
        self.active_tab
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    /// Every intent the model has, the most recently changed first (ties
    /// broken by id). Of two copies of an intent the model keeps the one
    /// with the later `updated_at`, whatever order they arrive in.
    pub fn intents(&self) -> Vec<&Intent> {
        let mut intents: Vec<&Intent> = self.intents.iter().collect();
        intents.sort_by_key(|i| (Reverse(i.updated_at), i.id.0));
        intents
    }

    /// The intent `id`, if the model has it.
    pub fn intent(&self, id: IntentId) -> Option<&Intent> {
        self.intents.iter().find(|i| i.id == id)
    }

    /// Whether the intent list was loaded (an `IntentsLoaded` was applied
    /// since the app started); before that an empty list means nothing.
    pub fn intents_loaded(&self) -> bool {
        self.intents_loaded
    }

    /// The agent defaults, once loaded.
    pub fn agent_defaults(&self) -> Option<&AgentDefaults> {
        self.agent_defaults.as_ref()
    }

    /// The program an intent with none of its own uses: the defaults', and
    /// while they are unknown the default program.
    pub fn default_program(&self) -> AgentProgram {
        self.agent_defaults()
            .map(|defaults| defaults.program)
            .unwrap_or_default()
    }

    /// The feedback settings, once loaded.
    pub fn feedback_settings(&self) -> Option<&FeedbackSettings> {
        self.feedback_settings.as_ref()
    }

    /// The daemon's limits status, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::LimitsUnknown`]).
    pub fn limits(&self) -> Option<&LimitsStatus> {
        self.limits.as_ref()
    }

    /// The machine the daemon runs on, as the last connect's health said;
    /// kept across a reconnect.
    pub fn daemon_host(&self) -> Option<&HostInfo> {
        self.daemon_host.as_ref()
    }

    /// How the link reaches a daemon on another machine, as at the last
    /// connect; `None` for a daemon on this computer. Kept across a
    /// reconnect.
    pub fn data_path(&self) -> Option<&PathInUse> {
        self.data_path.as_ref()
    }

    /// The daemon's plugins and their tools; kept across a reconnect until
    /// the next connect's load answers, and dropped when it fails
    /// ([`Action::PluginsUnknown`]).
    pub fn plugins(&self) -> &PluginsModel {
        &self.plugins
    }

    /// The daemon's secrets overview, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::SecretsUnknown`]).
    pub fn secrets(&self) -> Option<&SecretsOverview> {
        self.secrets.as_ref()
    }

    /// The daemon's sign-ins overview, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::SignInsUnknown`]).
    pub fn sign_ins(&self) -> Option<&SignInsOverview> {
        self.sign_ins.as_ref()
    }

    /// Each repository's host, once read; gone when a read fails or is not answered in time
    /// ([`Action::RepoHostsUnknown`]). A dropped connection keeps them until the next read.
    pub fn repo_hosts(&self) -> Option<&[RepoHost]> {
        self.repo_hosts.as_deref()
    }

    /// The daemon's programs status, once loaded; kept across a reconnect
    /// until the read at the next connect answers, and gone when that read
    /// fails ([`Action::ProgramsUnknown`]).
    pub fn programs(&self) -> Option<&ProgramsStatus> {
        self.programs.as_ref()
    }

    /// The runs of plugins' actions of the daemon the shell is connected
    /// to, and their news; kept across a reconnect until the next connect's
    /// listings answer, and dropped when they fail
    /// ([`Action::ActionRunsUnknown`]).
    pub fn action_runs(&self) -> &ActionRunsModel {
        &self.action_runs
    }

    /// The monitors and open alerts of the daemon the shell is connected to,
    /// and the news of the alerts raised live; kept across a reconnect until
    /// the next read ends, and dropped when it fails or is not answered in
    /// time ([`Action::MonitorsUnknown`]).
    pub fn monitors(&self) -> &MonitorsModel {
        &self.monitors
    }

    /// Counts the changes to what the shell draws from the model: the agents,
    /// the repositories, the selection, the tabs, the connection, the intents,
    /// the agent defaults, the limits status, the plugins, their tools and
    /// their records' data revisions, the daemon's host, the path, the
    /// secrets overview and the runs of plugins' actions with their news. An
    /// action that leaves it unchanged (a streamed
    /// chunk, a replayed event, an older copy of an intent, a limits status
    /// that differs only in its time, an overview read again unchanged, an
    /// older or the same copy of a run, chat
    /// content the web tab shows) needs no redraw.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn apply(&mut self, action: Action) -> Vec<Effect> {
        let mut effects = Vec::new();
        let changed = match action {
            Action::Snapshot {
                agents,
                repos,
                latest_seq,
            } => {
                self.agents = agents
                    .into_iter()
                    .filter(|a| a.closed_at.is_none())
                    .collect();
                self.repos = repos;
                self.last_seq = Some(latest_seq);
                self.drop_missing_tabs(&mut effects);
                self.fix_selection();
                true
            }
            Action::Event(event) => self.apply_event(event, &mut effects),
            Action::ConnectionChanged(connection) => {
                std::mem::replace(&mut self.connection, connection) != connection
            }
            Action::SelectAgent(id) => {
                let changed = self.has_agent(id) && self.selected != Some(id);
                if changed {
                    self.selected = Some(id);
                }
                changed
            }
            Action::OpenTab(id) => {
                if self.has_agent(id) {
                    self.selected = Some(id);
                    if self.tabs.contains(&id) {
                        effects.push(Effect::FocusCenterTab(id));
                    } else {
                        self.tabs.push(id);
                        effects.push(Effect::OpenCenterTab(id));
                    }
                    self.active_tab = Some(id);
                }
                self.has_agent(id)
            }
            Action::CloseTab(id) => self.close_tab(id, &mut effects),
            Action::RevertOpen {
                id,
                active,
                selected,
            } => {
                self.revert_open(id, active, selected, &mut effects);
                true
            }
            Action::RepoAdded(repo) => {
                match self.repos.iter_mut().find(|r| r.id == repo.id) {
                    Some(existing) => *existing = repo,
                    None => self.repos.push(repo),
                }
                true
            }
            Action::RepoUpdated(repo) => match self.repos.iter_mut().find(|r| r.id == repo.id) {
                Some(existing) if *existing != repo => {
                    *existing = repo;
                    true
                }
                _ => false,
            },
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
            Action::PluginsLoaded { plugins, tools } => self.plugins.load(plugins, tools),
            Action::PluginsUnknown => self.plugins.forget(),
            Action::ToolsLoaded(tools) => self.plugins.load_tools(tools),
            Action::PluginFieldsRead(statuses) => self.plugins.take_fields(statuses),
            Action::DaemonHostLoaded(host) => {
                std::mem::replace(&mut self.daemon_host, host) != self.daemon_host
            }
            Action::DataPathChanged(path) => {
                std::mem::replace(&mut self.data_path, path) != self.data_path
            }
            Action::SecretsLoaded(overview) => {
                let changed = self.secrets.as_ref() != Some(&overview);
                self.secrets = Some(overview);
                changed
            }
            Action::SecretsUnknown => self.secrets.take().is_some(),
            Action::SignInsLoaded(overview) => {
                let changed = self.sign_ins.as_ref() != Some(&overview);
                self.sign_ins = Some(overview);
                changed
            }
            Action::SignInsUnknown => self.sign_ins.take().is_some(),
            Action::RepoHostsLoaded(hosts) => {
                let changed = self.repo_hosts.as_deref() != Some(hosts.as_slice());
                self.repo_hosts = Some(hosts);
                changed
            }
            Action::RepoHostsUnknown => self.repo_hosts.take().is_some(),
            Action::ProgramsLoaded(status) => {
                let changed = self.programs.as_ref() != Some(&status);
                self.programs = Some(status);
                changed
            }
            Action::ProgramsUnknown => self.programs.take().is_some(),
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
            Action::MonitorsStale => {
                self.monitors.mark_stale();
                false
            }
            Action::MonitorsLoaded {
                monitors,
                alerts,
                capped,
            } => self.monitors.load(monitors, alerts, capped),
            Action::MonitorsUnknown => self.monitors.forget(),
            Action::MonitorUpserted(monitor) => self.monitors.upsert_monitor(monitor),
            Action::MonitorRemoved(id) => self.monitors.remove_monitor(&id),
            Action::AlertUpserted(alert) => self.monitors.upsert_alert(alert),
        };
        if changed {
            self.revision += 1;
        }
        effects
    }

    /// Applies one daemon event; returns whether anything the shell draws
    /// changed.
    fn apply_event(&mut self, event: Event, effects: &mut Vec<Effect>) -> bool {
        if self.last_seq.is_some_and(|last| event.seq <= last) {
            return false;
        }
        self.last_seq = Some(event.seq);
        match event.kind {
            EventKind::AgentCreated(agent) | EventKind::AgentUpdated(agent) => {
                if agent.closed_at.is_some() {
                    return self.remove_agent(agent.id, effects);
                }
                let id = agent.id;
                match self.agents.iter_mut().find(|a| a.id == id) {
                    Some(existing) if *existing == agent => false,
                    Some(existing) => {
                        let recolored = existing.color != agent.color;
                        *existing = agent;
                        if recolored && self.tabs.contains(&id) {
                            effects.push(Effect::UpdateTabAccent(id));
                        }
                        true
                    }
                    None => {
                        self.agents.push(agent);
                        true
                    }
                }
            }
            EventKind::AgentClosed { agent_id } => self.remove_agent(agent_id, effects),
            EventKind::IntentCreated(intent) | EventKind::IntentUpdated(intent) => {
                self.upsert_intent(intent)
            }
            EventKind::LimitsUpdated(status) => self.replace_limits(status),
            EventKind::PluginUpdated(status) => self.plugins.apply_update(status),
            EventKind::ResourceSynced {
                plugin_id,
                resource,
                deleted,
                ..
            } => self.plugins.apply_synced(&plugin_id, &resource, deleted),
            // Chat content belongs to the chats domain, which takes it from the agents domain.
            EventKind::MessageAppended(_)
            | EventKind::TurnDelta { .. }
            | EventKind::SecretsUpdated {} => false,
            EventKind::ActionRunUpdated(run) => self.action_runs.upsert(vec![run]),
            // The link reads the sign-in overview again on `sign_ins_updated`
            // and the programs status on `programs_updated`.
            EventKind::ProgramsUpdated {} | EventKind::SignInsUpdated {} => false,
            kind @ (EventKind::AlertRaised(_)
            | EventKind::AlertRecovered(_)
            | EventKind::MonitorUpdated(_)) => self.monitors.apply_event(&kind),
        }
    }

    /// Stores `status` in place of the one the model has; returns whether
    /// it says something else. Its time (`at`) does not count: the daemon
    /// stamps every read with it, so a status read again every 15 seconds
    /// would otherwise always be a change.
    fn replace_limits(&mut self, status: LimitsStatus) -> bool {
        let changed = self.limits.as_ref().is_none_or(|old| {
            // Every member is named: one added later must be decided here.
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

    /// Stores `intent`, or replaces the stored copy unless that one changed
    /// later (a command's answer can land after the event of a later change,
    /// and events replay after a reconnect). Returns whether the stored copy
    /// changed: an identical copy changes nothing.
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

    /// Closes every tab whose agent is gone (one `CloseCenterTab` each, in tab
    /// order), then, if the active tab was among them, focuses at most one
    /// surviving tab: the nearest before it, else the nearest after.
    fn drop_missing_tabs(&mut self, effects: &mut Vec<Effect>) {
        let old = std::mem::take(&mut self.tabs);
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
        self.tabs = kept;
    }

    fn has_agent(&self, id: AgentId) -> bool {
        self.agents.iter().any(|a| a.id == id)
    }

    /// Removes agent `id` and its tab; returns whether the model had it.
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

    /// Closes `id`'s tab if open; returns whether it was. When it was
    /// active, the tab before it (else the one after) becomes active.
    fn close_tab(&mut self, id: AgentId, effects: &mut Vec<Effect>) -> bool {
        let Some(index) = self.tabs.iter().position(|t| *t == id) else {
            return false;
        };
        self.tabs.remove(index);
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

    /// The tab that takes over from a removed one that sat at `index`: the
    /// one before it, else the one after.
    fn neighbour(&self, index: usize) -> Option<AgentId> {
        index
            .checked_sub(1)
            .and_then(|i| self.tabs.get(i))
            .or_else(|| self.tabs.get(index))
            .copied()
    }

    /// See [`Action::RevertOpen`]. The tab that was active is focused again
    /// (one `FocusCenterTab`), else the neighbour as for a close.
    fn revert_open(
        &mut self,
        id: AgentId,
        active: Option<AgentId>,
        selected: Option<AgentId>,
        effects: &mut Vec<Effect>,
    ) {
        if let Some(index) = self.tabs.iter().position(|t| *t == id) {
            self.tabs.remove(index);
            effects.push(Effect::CloseCenterTab(id));
            if self.active_tab == Some(id) {
                let back = active.filter(|tab| self.tabs.contains(tab));
                self.active_tab = back.or_else(|| self.neighbour(index));
                effects.extend(self.active_tab.map(Effect::FocusCenterTab));
            }
        }
        self.selected = selected.filter(|agent| self.has_agent(*agent));
    }
}
